//! SMP AP (application processor) bring-up.
//!
//! Real multi-core start: the BSP copies a hand-assembled trampoline
//! into low conventional memory (physical 0x8000) and wakes the APs
//! with the classic INIT-SIPI-SIPI sequence through the Local APIC.
//! The trampoline switches the AP 16-bit → 32-bit → 64-bit (reusing the
//! BSP page tables), installs its own stack and calls `ap_entry`,
//! which starts its kernel worker after bumping the online
//! counter. All absolute addresses in the trampoline are patched at
//! copy time — the assembler never emits relocations for it.
//!
//! Failure mode is safe: if the sequence misfires, only the AP stays
//! dead — the BSP and the system continue.

extern crate alloc;

use alloc::{boxed::Box, collections::VecDeque};
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

/// Cores that reached ap_entry (the BSP counts itself).
pub static ONLINE_CORES: AtomicU32 = AtomicU32::new(1);

/// Physical address of the trampoline (4 KiB aligned, below 1 MiB).
pub const TRAMPOLINE_PHYS: usize = 0x8000;

/// The SIPI vector encodes address >> 12 (startup page = vector * 4 KiB).
const SIPI_VECTOR: u32 = (TRAMPOLINE_PHYS >> 12) as u32;

static USER_STATE_INIT: spin::Once<fn() -> bool> = spin::Once::new();
static REJECTED_APS: AtomicU32 = AtomicU32::new(0);

/// Install the per-CPU register setup callback before bringing up APs.
/// The first callback is retained. It runs with interrupts disabled on
/// each AP after SSE initialization and must confirm that the BSP's
/// user-state format is usable there. Rejected APs never accept work.
pub fn set_user_state_init(init: fn() -> bool) {
    USER_STATE_INIT.call_once(|| init);
}

fn compatible_user_state(init: Option<fn() -> bool>, avx: bool) -> bool {
    init.map_or(!avx, |setup| setup())
}

/// Assembles the trampoline image with all absolute references bound to
/// `TRAMPOLINE_PHYS` and patched at their recorded positions — no
/// hand-maintained offsets, so edits to the code cannot desync patches.
#[rustfmt::skip]
fn build_trampoline(cr3: u64, cr4: u64, stack_top: u64, entry: u64) -> alloc::vec::Vec<u8> {
    let base = TRAMPOLINE_PHYS;
    let mut t: alloc::vec::Vec<u8> = alloc::vec::Vec::new();
    // ---- 16-bit real mode entry ----
    t.extend_from_slice(&[
        0xFA,                                   // cli
        0x31, 0xC0,                             // xor ax, ax
        0x8E, 0xD8,                             // mov ds, ax
        0x8E, 0xC0,                             // mov es, ax
        0x8E, 0xD0,                             // mov ss, ax
    ]);
    let lgdt_disp = t.len() + 3; // operand of `0F 01 16 disp16`
    t.extend_from_slice(&[
        0x0F, 0x01, 0x16, 0, 0,                 // lgdt [disp16] (patched)
    ]);
    t.extend_from_slice(&[
        0x66, 0xB8, 0x23, 0x00, 0x00, 0x00,     // PE | MP | NE, clear EM and TS
        0x0F, 0x22, 0xC0,                       // mov cr0, eax
    ]);
    t.extend_from_slice(&[
        0x66, 0xEA, 0, 0, 0, 0, 0x08, 0x00,     // ljmp 0x08:pm, 32-bit offset (patched)
    ]);
    let ljmp16_target = t.len() - 6;
    let pm = base + t.len();

    // ---- 32-bit protected mode ----
    t.extend_from_slice(&[
        0xB8, 0x18, 0x00, 0x00, 0x00,           // mov eax, 0x18 (data)
        0x8E, 0xD8,                             // mov ds, ax
        0x8E, 0xC0,                             // mov es, ax
        0x8E, 0xD0,                             // mov ss, ax
    ]);
    let cr3_disp = t.len() + 1; // disp32 of `A1 disp32`
    t.extend_from_slice(&[
        0xA1, 0, 0, 0, 0,                       // mov eax, [cr3 slot] (patched)
        0x0F, 0x22, 0xD8,                       // mov cr3, eax
        0x0F, 0x20, 0xE0,                       // mov eax, cr4
        0x25, 0xFF, 0xFF, 0xFB, 0xFF,           // and eax, ~OSXSAVE
    ]);
    let cr4_disp = t.len() + 1;
    t.extend_from_slice(&[
        0x0D, 0x00, 0x00, 0x00, 0x00,           // or eax, cr4 (patched: PAE + SSE + PGE)
        0x0F, 0x22, 0xE0,                       // mov cr4, eax
    ]);
    t.extend_from_slice(&[
        0xB9, 0x80, 0x00, 0x00, 0xC0,           // mov ecx, 0xC0000080
        0x0F, 0x32,                             // rdmsr
        0x0D, 0x00, 0x01, 0x00, 0x00,           // or eax, 0x100 (LME)
        0x0F, 0x30,                             // wrmsr
    ]);
    t.extend_from_slice(&[
        0x0F, 0x20, 0xC0,                       // mov eax, cr0
        0x0D, 0x00, 0x00, 0x00, 0x80,           // or eax, 0x80000000 (PG)
        0x0F, 0x22, 0xC0,                       // mov cr0, eax
    ]);
    t.extend_from_slice(&[
        0xEA, 0, 0, 0, 0, 0x10, 0x00,           // ljmp 0x10:lm (patched)
    ]);
    let ljmp32_target = t.len() - 6;
    let lm = base + t.len();

    // ---- 64-bit long mode ----
    let stack_imm = t.len() + 2; // imm64 after `48 B8`
    t.extend_from_slice(&[
        0x48, 0xB8, 0,0,0,0,0,0,0,0,            // mov rax, imm64 stack (patched)
        0x48, 0x89, 0xC4,                       // mov rsp, rax
        0x48, 0xB8, 0,0,0,0,0,0,0,0,            // mov rax, imm64 entry (patched)
    ]);
    t.extend_from_slice(&[
        0x48, 0x83, 0xEC, 0x20,                 // Win64 shadow space
        0xDB, 0xE3,                             // fninit
        0xC7, 0x04, 0x24, 0x80, 0x1F, 0, 0,     // mov dword ptr [rsp], 0x1f80
        0x0F, 0xAE, 0x14, 0x24,                 // ldmxcsr [rsp]
        0xFF, 0xD0,                             // call rax
        0xF4,                                   // hlt
        0xEB, 0xFD,                             // jmp $
    ]);
    let entry_imm = stack_imm + 10 + 3;

    // ---- GDT + descriptor + data slots ----
    let gdt_off = (t.len() + 15) & !15;
    t.resize(gdt_off, 0);
    let gdt: [u8; 32] = [
        0,0,0,0,0,0,0,0,
        0xFF,0xFF,0x00,0x00,0x00,0x9A,0xCF,0x00, // 0x08: 32-bit code (D=1, L=0)
        0xFF,0xFF,0x00,0x00,0x00,0x9A,0xAF,0x00, // 0x10: 64-bit code (L=1)
        0xFF,0xFF,0x00,0x00,0x00,0x92,0xCF,0x00, // 0x18: data
    ];
    t.extend_from_slice(&gdt);
    let gdt_desc_off = t.len();
    t.extend_from_slice(&(31u16).to_le_bytes());
    t.extend_from_slice(&((base + gdt_off) as u32).to_le_bytes());
    let cr3_off = t.len();
    t.extend_from_slice(&cr3.to_le_bytes());
    // ---- patch absolute references ----
    fn put16(t: &mut alloc::vec::Vec<u8>, at: usize, v: u16) {
        t[at..at + 2].copy_from_slice(&v.to_le_bytes());
    }
    fn put32(t: &mut alloc::vec::Vec<u8>, at: usize, v: u32) {
        t[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    put16(&mut t, lgdt_disp, (base + gdt_desc_off) as u16);
    put32(&mut t, ljmp16_target, pm as u32);
    put32(&mut t, ljmp32_target, lm as u32);
    put32(&mut t, cr3_disp, (base + cr3_off) as u32);
    // Rust may use SSE2 before the per-AP callback can inspect CPUID.
    // OSXSAVE requires a separate decision and XCR0 write on this core.
    let baseline = (cr4 as u32 & !(1 << 18)) | (1 << 5) | (1 << 9) | (1 << 10);
    put32(&mut t, cr4_disp, baseline);
    t[stack_imm..stack_imm + 8].copy_from_slice(&stack_top.to_le_bytes());
    t[entry_imm..entry_imm + 8].copy_from_slice(&entry.to_le_bytes());
    t
}

/// Entry point the APs land on (long mode, own stack). Runs queued kernel
/// jobs; interrupts stay disabled, so idle APs spin with `pause` instead of
/// `hlt` (there is no AP-local wake IPI yet).
#[unsafe(no_mangle)]
extern "C" fn ap_entry() -> ! {
    if !compatible_user_state(USER_STATE_INIT.get().copied(), crate::cpu::avx_enabled()) {
        // Past the trampoline and on our own stack. The next AP can
        // safely reuse its startup page, but this AP has no worker slot.
        REJECTED_APS.fetch_add(1, Ordering::Release);
        crate::cpu::halt_forever();
    }
    // Startup is serialized and the firmware IDs need not be contiguous.
    let slot = AP_WORKERS.load(Ordering::Relaxed) as usize;
    let state = &AP_STATE[slot];
    // SAFETY: still private, after vector setup and before publication.
    // A failed peer probe leaves this AP available to ordinary jobs.
    if cfg!(feature = "parallel-quantum") {
        unsafe { crate::ap_user::initialize_peer(slot) };
    }
    state.apic_id.store(apic_id(), Ordering::Release);
    AP_WORKERS.fetch_add(1, Ordering::Release);
    ONLINE_CORES.fetch_add(1, Ordering::Release);
    loop {
        if let Some(job) = state.pop() {
            job();
            state.running.store(false, Ordering::Release);
            state.jobs_run.fetch_add(1, Ordering::Relaxed);
            JOBS_DONE.fetch_add(1, Ordering::Release);
        } else {
            core::hint::spin_loop();
        }
    }
}

/// Local APIC id of the executing core (CPUID leaf 1, `EBX[31:24]`).
pub fn apic_id() -> u32 {
    #[cfg(target_arch = "x86_64")]
    {
        core::arch::x86_64::__cpuid(1).ebx >> 24
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        0
    }
}

/// Kernel job with interrupts masked. Use exclusively owned data or synchronized
/// mailboxes. Only the dedicated user gate may load a private application root.
pub type ApJob = fn();

/// Cache-line padded per-CPU state (avoids false sharing between cores).
#[repr(align(64))]
pub struct ApState {
    pub apic_id: AtomicU32,
    pub jobs_run: AtomicU64,
    queue: spin::Mutex<VecDeque<ApJob>>,
    pending: AtomicBool,
    running: AtomicBool,
}

impl ApState {
    const fn new() -> Self {
        Self {
            apic_id: AtomicU32::new(u32::MAX),
            jobs_run: AtomicU64::new(0),
            queue: spin::Mutex::new(VecDeque::new()),
            pending: AtomicBool::new(false),
            running: AtomicBool::new(false),
        }
    }

    fn push(&self, job: ApJob) -> bool {
        self.enqueue(job, false)
    }

    fn enqueue(&self, job: ApJob, idle_only: bool) -> bool {
        let mut queue = self.queue.lock();
        if queue.len() == JOB_SLOTS
            || (idle_only && (!queue.is_empty() || self.running.load(Ordering::Acquire))) {
            return false;
        }
        queue.push_back(job);
        self.pending.store(true, Ordering::Release);
        true
    }

    fn pop(&self) -> Option<ApJob> {
        if !self.pending.load(Ordering::Acquire) {
            return None;
        }
        let mut queue = self.queue.lock();
        let job = queue.pop_front();
        if job.is_some() {
            self.running.store(true, Ordering::Release);
        }
        self.pending.store(!queue.is_empty(), Ordering::Release);
        job
    }
}

/// Per-core bookkeeping, in startup order (bounded to seven APs).
pub static AP_STATE: [ApState; 8] = [const { ApState::new() }; 8];

const JOB_SLOTS: usize = 16;
static NEXT_WORKER: AtomicUsize = AtomicUsize::new(0);
static JOBS_DONE: AtomicU64 = AtomicU64::new(0);
static AP_WORKERS: AtomicU32 = AtomicU32::new(0);

// Indices are assigned contiguously by ap_entry, independent of APIC IDs.
// The per-worker user context uses this same stable index.
fn online_worker(index: usize) -> Option<&'static ApState> {
    AP_STATE.get(index).filter(|cpu| cpu.apic_id.load(Ordering::Acquire) != u32::MAX)
}

/// Queue work on a specific online worker (zero-based) to isolate long jobs.
pub fn submit_to(index: usize, job: ApJob) -> bool {
    online_worker(index).is_some_and(|cpu| cpu.push(job))
}

/// Submit a latency-sensitive or speculative job only to an idle AP.
/// The pop and admission checks share the same lock so a worker that has
/// just taken a long graphics job cannot appear idle between the two.
pub fn submit_if_idle(index: usize, job: ApJob) -> bool {
    online_worker(index).is_some_and(|cpu| cpu.enqueue(job, true))
}

/// Distributes work round-robin over the online APs, skipping full queues.
pub fn submit_job(job: ApJob) -> bool {
    let workers = online_workers() as usize;
    if workers == 0 {
        return false;
    }
    let first = NEXT_WORKER.fetch_add(1, Ordering::Relaxed) % workers;
    AP_STATE.iter().filter(|cpu| cpu.apic_id.load(Ordering::Acquire) != u32::MAX)
        .cycle().skip(first).take(workers).any(|cpu| cpu.push(job))
}

/// Completed jobs since boot (used to join a submitted batch).
pub fn completed_jobs() -> u64 {
    JOBS_DONE.load(Ordering::Acquire)
}

/// APs that reached the worker loop.
pub fn online_workers() -> u32 {
    AP_WORKERS.load(Ordering::SeqCst)
}

const STACK_BYTES: usize = 256 * 1024;

/// Sends INIT-SIPI-SIPI to all APs and waits (bounded) for them to come
/// online. Returns the number of online cores.
///
/// # Safety
/// Called once on the BSP with mapped xAPIC MMIO, a reserved trampoline
/// page and distinct firmware-verified AP IDs excluding the BSP.
pub unsafe fn bring_up_aps(ids: &[u8], lapic_base: u64) -> u32 {
    unsafe {
        if ids.is_empty() {
            return online_cores();
        }
        let cr3: u64;
        let cr4: u64;
        core::arch::asm!("mov {}, cr3", out(reg) cr3);
        core::arch::asm!("mov {}, cr4", out(reg) cr4);

        // ---- INIT-SIPI-SIPI through the Local APIC ICR, one AP at a time so
        // the shared trampoline always carries the starting core's stack. ----
        let icr_hi = (lapic_base + 0x310) as *mut u32;
        let icr = (lapic_base + 0x300) as *mut u32;
        let spurious = (lapic_base + 0xF0) as *mut u32;
        let esr = (lapic_base + 0x280) as *mut u32;
        esr.write_volatile(0); // clear error status
        let svr = spurious.read_volatile();
        if svr & 0x100 == 0 {
            spurious.write_volatile(0x1FF); // software-enable the APIC
        }
        let sipi = 0x4600 | (SIPI_VECTOR & 0xFF);
        if cr3 > u32::MAX as u64 { return online_cores(); }
        for &id in ids.iter().take(AP_STATE.len()) {
            let ap = u32::from(id);
            let stack = alloc::vec![0u8; STACK_BYTES].into_boxed_slice();
            // A delayed SIPI may still start using the stack after a timeout.
            let top = (Box::leak(stack).as_mut_ptr() as usize + STACK_BYTES) & !15;
            let image = build_trampoline(cr3, cr4, top as u64, ap_entry as *const () as usize as u64);
            core::ptr::copy_nonoverlapping(
                image.as_ptr(),
                TRAMPOLINE_PHYS as *mut u8,
                image.len(),
            );
            let before = ONLINE_CORES.load(Ordering::SeqCst);
            let rejected = REJECTED_APS.load(Ordering::Acquire);
            icr_hi.write_volatile(ap << 24);
            icr.write_volatile(0x0000_4500); // INIT to this AP
            wait_delivery(lapic_base);
            delay_millis(10);
            for _ in 0..2 {
                icr_hi.write_volatile(ap << 24);
                icr.write_volatile(sipi);
                wait_delivery(lapic_base);
                delay_millis(2);
            }
            // Do not reuse the trampoline until this core owns its stack.
            for _ in 0..200 {
                if ONLINE_CORES.load(Ordering::Acquire) != before
                    || REJECTED_APS.load(Ordering::Acquire) != rejected
                {
                    break;
                }
                delay_millis(1);
            }
            // A late AP may still be fetching the shared trampoline.
            if ONLINE_CORES.load(Ordering::Acquire) == before
                && REJECTED_APS.load(Ordering::Acquire) == rejected
            {
                break;
            }
        }
        delay_millis(5);
        let esr_val = esr.read_volatile();
        let svr_val = spurious.read_volatile();
        if let Some(hook) = { let h = core::ptr::read_volatile(core::ptr::addr_of!(AP_DEBUG2)); h } {
            hook(svr_val as u64, esr_val as u64);
        }
    }
    ONLINE_CORES.load(Ordering::SeqCst)
}

/// Waits until the ICR delivery-status bit clears.
fn wait_delivery(lapic_base: u64) {
    let icr = (lapic_base + 0x300) as *mut u32;
    for _ in 0..100_000 {
        if unsafe { icr.read_volatile() } & (1 << 12) == 0 {
            return;
        }
        core::hint::spin_loop();
    }
}

/// Rough millisecond delay (calibrated for emulated hardware).
fn delay_millis(ms: usize) {
    for _ in 0..ms {
        for _ in 0..200_000 {
            core::hint::spin_loop();
        }
    }
}

/// Second diagnostic hook: (spurious, esr) after the SIPI sequence.
pub static mut AP_DEBUG2: Option<fn(u64, u64)> = None;

/// Current online core count.
pub fn online_cores() -> u32 {
    ONLINE_CORES.load(Ordering::SeqCst)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_submission_rejects_pending_and_current_jobs() {
        let state = ApState::new();
        assert!(state.enqueue(workload_0, true));
        assert!(!state.enqueue(workload_1, true));
        assert!(state.pop().is_some());
        assert!(!state.enqueue(workload_1, true));
        state.running.store(false, Ordering::Release);
        assert!(state.enqueue(workload_1, true));
    }

    #[test]
    fn worker_queues_are_independent_bounded_and_reusable() {
        let a = ApState::new();
        let b = ApState::new();
        for _ in 0..JOB_SLOTS { assert!(a.push(workload_0)); }
        assert!(!a.push(workload_1));
        assert!(b.pop().is_none());
        assert!(b.push(workload_1));
        for _ in 0..JOB_SLOTS { assert!(a.pop().is_some()); }
        assert!(a.pop().is_none());
        assert!(a.push(workload_1));
        assert!(b.pop().is_some());
    }

    #[test]
    fn paging_preserves_cr0_and_long_mode_calls_with_win64_shadow_space() {
        let image = build_trampoline(0xb000, 0x668, 0x2000, 0x3000);
        let enable_paging = [0x0f, 0x20, 0xc0, 0x0d, 0, 0, 0, 0x80, 0x0f, 0x22, 0xc0];
        assert!(image.windows(enable_paging.len()).any(|w| w == enable_paging));
        let call = [
            0x48, 0x83, 0xec, 0x20, // reserve Win64 shadow space
            0xdb, 0xe3, // fninit
            0xc7, 4, 0x24, 0x80, 0x1f, 0, 0, // default MXCSR
            0x0f, 0xae, 0x14, 0x24, // ldmxcsr [rsp]
            0xff, 0xd0, // call rax
        ];
        assert!(image.windows(call.len()).any(|w| w == call));
    }

    #[test]
    fn aps_start_with_sse_and_never_inherit_osxsave_from_the_bsp() {
        for cr4 in [0x48, 0x668, 0x40668] {
            let image = build_trampoline(0xb000, cr4, 0x2000, 0x3000);
            let cr0 = [0x66, 0xb8, 0x23, 0, 0, 0, 0x0f, 0x22, 0xc0];
            let cr4 = [
                0x25, 0xff, 0xff, 0xfb, 0xff, // clear OSXSAVE
                0x0d, 0x68, 0x06, 0, 0, // set OSFXSR, OSXMMEXCPT and PAE
                0x0f, 0x22, 0xe0,
            ];
            assert!(image.windows(cr0.len()).any(|w| w == cr0));
            assert!(image.windows(cr4.len()).any(|w| w == cr4));
        }
    }

    #[test]
    fn ap_admission_requires_the_selected_state_format() {
        assert!(compatible_user_state(None, false));
        assert!(!compatible_user_state(None, true));
        for avx in [false, true] {
            assert!(!compatible_user_state(Some(|| false), avx));
            assert!(compatible_user_state(Some(|| true), avx));
        }
    }

    #[test]
    fn trampoline_patches_far_jump_targets_not_selectors() {
        let image = build_trampoline(0x1000, 0x668, 0x2000, 0x3000);
        let mut found = 0;
        let mut index = 0;
        while index + 7 <= image.len() {
            if image[index] == 0xEA {
                let target = u32::from_le_bytes(image[index + 1..index + 5].try_into().unwrap());
                let selector = u16::from_le_bytes(image[index + 5..index + 7].try_into().unwrap());
                assert!(selector == 0x08 || selector == 0x10, "selector {selector:#x}");
                assert_eq!(target as usize, TRAMPOLINE_PHYS + index + 7, "target at {index}");
                found += 1;
                index += 7;
            } else {
                index += 1;
            }
        }
        assert_eq!(found, 2, "expected protected-mode and long-mode far jumps");
    }

    #[test]
    fn trampoline_gdt_orders_32_bit_then_64_bit_code() {
        let image = build_trampoline(0x1000, 0x668, 0x2000, 0x3000);
        // The GDT follows the code and starts on a 16-byte boundary with a
        // null descriptor; the next two descriptors are the 32- and 64-bit
        // code segments (L bit is bit 5 of the high flags byte).
        let mut offset = 0;
        while offset + 32 <= image.len() {
            if image[offset..offset + 8] == [0; 8]
                && image[offset + 13] == 0x9A
                && image[offset + 21] == 0x9A
            {
                assert_eq!(image[offset + 14] & 0x20, 0, "first code segment is 32-bit");
                assert_eq!(image[offset + 22] & 0x20, 0x20, "second code segment is 64-bit");
                return;
            }
            offset += 1;
        }
        panic!("GDT not found");
    }

    #[test]
    fn trampoline_patches_the_cr3_slot_not_the_data_selector() {
        let image = build_trampoline(0x1234_5000, 0x668, 0x2000, 0x3000);
        // The data selector immediate must stay 0x18.
        assert!(image.windows(5).any(|window| window == [0xB8, 0x18, 0x00, 0x00, 0x00]));
        // CR4 carries the BSP's SSE/PGE/PAE bits, not just PAE.
        assert!(image.windows(5).any(|window| window == [0x0D, 0x68, 0x06, 0x00, 0x00]));
        // The `A1 disp32` operand points at the 8-byte CR3 slot.
        let mut found = false;
        for index in 0..image.len() - 5 {
            if image[index] != 0xA1 {
                continue;
            }
            let operand = u32::from_le_bytes(image[index + 1..index + 5].try_into().unwrap()) as usize;
            assert!(operand >= TRAMPOLINE_PHYS && operand + 8 <= TRAMPOLINE_PHYS + image.len());
            let slot = &image[operand - TRAMPOLINE_PHYS..operand - TRAMPOLINE_PHYS + 8];
            assert_eq!(u64::from_le_bytes(slot.try_into().unwrap()), 0x1234_5000);
            found = true;
        }
        assert!(found, "mov eax, [cr3 slot] not found");
    }
}

/// Outcome of the boot-time parallel execution check.
pub struct ParallelReport {
    pub workers: u32,
    pub completed: u32,
    pub foreign_cpus: u32,
    pub checksum_ok: bool,
}

static PARALLEL_VALUES: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
static PARALLEL_CPUS: [AtomicU32; 2] = [AtomicU32::new(u32::MAX), AtomicU32::new(u32::MAX)];

/// Deterministic, side-effect-free workload shared by the AP job and the BSP
/// reference so the self-test can verify the result, not just completion.
fn workload_value(seed: u64) -> u64 {
    let mut value = seed;
    for i in 0..250_000u64 {
        value = value
            .wrapping_mul(6364136223846793005)
            .wrapping_add(i ^ 0x9e37_79b9_7f4a_7c15);
    }
    value
}

fn workload_0() {
    PARALLEL_VALUES[0].store(workload_value(1), Ordering::Release);
    PARALLEL_CPUS[0].store(apic_id(), Ordering::Release);
}

fn workload_1() {
    PARALLEL_VALUES[1].store(workload_value(2), Ordering::Release);
    PARALLEL_CPUS[1].store(apic_id(), Ordering::Release);
}

/// Submit two independent jobs and verify that APs both ran them and produced
/// the BSP's reference values. Returns zeros when no AP is online.
pub fn parallel_self_test() -> ParallelReport {
    let empty = ParallelReport { workers: online_workers(), completed: 0, foreign_cpus: 0, checksum_ok: false };
    if online_workers() == 0 {
        return empty;
    }
    let bsp = apic_id();
    let before = completed_jobs();
    let mut submitted = 0u32;
    if submit_job(workload_0) {
        submitted += 1;
    }
    if submit_job(workload_1) {
        submitted += 1;
    }
    let mut spins = 0u64;
    while completed_jobs() < before + u64::from(submitted) && spins < 500_000_000 {
        core::hint::spin_loop();
        spins += 1;
    }
    let completed = (completed_jobs() - before) as u32;
    let cpus = PARALLEL_CPUS.each_ref().map(|cpu| cpu.load(Ordering::Acquire));
    let valid = |id| id != u32::MAX && id != bsp;
    let foreign_cpus = u32::from(valid(cpus[0])) + u32::from(valid(cpus[1]) && cpus[0] != cpus[1]);
    let checksum_ok = completed == 2 && submitted == 2 && cpus.into_iter().all(valid)
        && foreign_cpus == online_workers().min(2)
        && PARALLEL_VALUES[0].load(Ordering::Acquire) == workload_value(1)
        && PARALLEL_VALUES[1].load(Ordering::Acquire) == workload_value(2);
    ParallelReport { workers: online_workers(), completed, foreign_cpus, checksum_ok }
}
