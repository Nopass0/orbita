//! SMP AP (application processor) bring-up.
//!
//! Real multi-core start: the BSP copies a hand-assembled trampoline
//! into low conventional memory (physical 0x8000) and wakes the APs
//! with the classic INIT-SIPI-SIPI sequence through the Local APIC.
//! The trampoline switches the AP 16-bit → 32-bit → 64-bit (reusing the
//! BSP page tables), installs its own stack and calls `ap_entry`,
//! which parks the core in a halt loop after bumping the online
//! counter. All absolute addresses in the trampoline are patched at
//! copy time — the assembler never emits relocations for it.
//!
//! Failure mode is safe: if the sequence misfires, only the AP stays
//! dead — the BSP and the system continue.

extern crate alloc;

use alloc::boxed::Box;
use core::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

/// Cores that reached ap_entry (the BSP counts itself).
pub static ONLINE_CORES: AtomicU32 = AtomicU32::new(1);

/// Physical address of the trampoline (4 KiB aligned, below 1 MiB).
const TRAMPOLINE_PHYS: usize = 0x8000;

/// The SIPI vector encodes address >> 12 (startup page = vector * 4 KiB).
const SIPI_VECTOR: u32 = (TRAMPOLINE_PHYS >> 12) as u32;

/// Assembles the trampoline image with all absolute references bound to
/// `TRAMPOLINE_PHYS` and patched at their recorded positions — no
/// hand-maintained offsets, so edits to the code cannot desync patches.
#[rustfmt::skip]
fn build_trampoline(cr3: u64, cr4: u64, stack_top: u64, entry: u64) -> alloc::vec::Vec<u8> {
    let base = TRAMPOLINE_PHYS;
    let mut t: alloc::vec::Vec<u8> = alloc::vec::Vec::new();
    // marker: writes one char to COM1 so boot logs reveal AP progress.
    fn marker(t: &mut alloc::vec::Vec<u8>, ch: u8) {
        // Real-mode-safe: store the stage byte at physical 0x7000+stage
        // so the BSP can read progress without touching the serial port.
        // mov ax,0x7000; mov es,ax; mov byte [es:idx],ch
        let idx = ch - b'0';
        t.extend_from_slice(&[0xB8, 0x00, 0x70, 0x8E, 0xC0, 0x26, 0xC6, 0x06, idx, 0x00, ch]);
    }

    // ---- 16-bit real mode entry ----
    marker(&mut t, b'1');
    t.extend_from_slice(&[
        0xFA,                                   // cli
        0x31, 0xC0,                             // xor ax, ax
        0x8E, 0xD8,                             // mov ds, ax
        0x8E, 0xC0,                             // mov es, ax
        0x8E, 0xD0,                             // mov ss, ax
    ]);
    marker(&mut t, b'2');
    let lgdt_disp = t.len() + 3; // operand of `0F 01 16 disp16`
    t.extend_from_slice(&[
        0x0F, 0x01, 0x16, 0, 0,                 // lgdt [disp16] (patched)
    ]);
    t.extend_from_slice(&[
        0x66, 0xB8, 0x01, 0x00, 0x00, 0x00,     // mov eax, 1
        0x0F, 0x22, 0xC0,                       // mov cr0, eax
    ]);
    t.extend_from_slice(&[
        0x66, 0xEA, 0, 0, 0, 0, 0x08, 0x00,     // ljmp 0x08:pm, 32-bit offset (patched)
    ]);
    let ljmp16_target = t.len() - 6;
    let pm = base + t.len();

    // ---- 32-bit protected mode ----
    marker(&mut t, b'3');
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
        0x0F, 0x20, 0xE0,                       // mov eax, cr0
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
    let stack_off = t.len();
    t.extend_from_slice(&stack_top.to_le_bytes());
    let entry_off = t.len();
    t.extend_from_slice(&entry.to_le_bytes());
    let _ = (stack_off, entry_off);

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
    put32(&mut t, cr3_disp + 11, cr4 as u32);
    t[stack_imm..stack_imm + 8].copy_from_slice(&stack_top.to_le_bytes());
    t[entry_imm..entry_imm + 8].copy_from_slice(&entry.to_le_bytes());
    t
}

/// Entry point the APs land on (long mode, own stack). Runs queued kernel
/// jobs; interrupts stay disabled, so idle APs spin with `pause` instead of
/// `hlt` (there is no AP-local wake IPI yet).
#[unsafe(no_mangle)]
extern "C" fn ap_entry() -> ! {
    let index = apic_id() as usize;
    if index < AP_STATE.len() {
        AP_STATE[index].apic_id.store(index as u32, Ordering::SeqCst);
    }
    ONLINE_CORES.fetch_add(1, Ordering::SeqCst);
    AP_WORKERS.fetch_add(1, Ordering::SeqCst);
    loop {
        if !run_one_job() {
            core::hint::spin_loop();
        }
    }
}

/// Local APIC ID of the executing core (CPUID leaf 1, `EBX[31:24]`).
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

/// A kernel job runnable on any AP. It must touch only atomics and its own
/// stack: APs share the BSP address space without kernel locks yet.
pub type ApJob = fn();

/// Cache-line padded per-CPU state (avoids false sharing between cores).
#[repr(align(64))]
pub struct ApState {
    pub apic_id: AtomicU32,
    pub jobs_run: AtomicU64,
}

impl ApState {
    const fn new() -> Self {
        Self { apic_id: AtomicU32::new(u32::MAX), jobs_run: AtomicU64::new(0) }
    }
}

/// Per-core bookkeeping, indexed by APIC id (bounded to 8 cores).
pub static AP_STATE: [ApState; 8] = [const { ApState::new() }; 8];

/// Job slots are claimed with a CAS and cleared before the job runs, so a
/// finished job never leaves garbage behind and the slot is reusable.
const JOB_SLOTS: usize = 16;
static JOB_QUEUE: [AtomicUsize; JOB_SLOTS] = [const { AtomicUsize::new(0) }; JOB_SLOTS];
static JOBS_DONE: AtomicU64 = AtomicU64::new(0);
static AP_WORKERS: AtomicU32 = AtomicU32::new(0);

/// Queue `job` for any AP. Returns false when all slots are occupied.
pub fn submit_job(job: ApJob) -> bool {
    for slot in &JOB_QUEUE {
        if slot
            .compare_exchange(0, job as usize, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            return true;
        }
    }
    false
}

fn run_one_job() -> bool {
    let mut ran = false;
    for slot in &JOB_QUEUE {
        let raw = slot.swap(0, Ordering::AcqRel);
        if raw == 0 {
            continue;
        }
        // SAFETY: only `ApJob` function pointers are stored in the slots.
        let job: ApJob = unsafe { core::mem::transmute(raw) };
        job();
        JOBS_DONE.fetch_add(1, Ordering::Release);
        let index = apic_id() as usize;
        if index < AP_STATE.len() {
            AP_STATE[index].jobs_run.fetch_add(1, Ordering::Relaxed);
        }
        ran = true;
    }
    ran
}

/// Completed jobs since boot (used to join a submitted batch).
pub fn completed_jobs() -> u64 {
    JOBS_DONE.load(Ordering::Acquire)
}

/// APs that reached the worker loop.
pub fn online_workers() -> u32 {
    AP_WORKERS.load(Ordering::SeqCst)
}

/// Keeps the AP stacks alive for the lifetime of the system.
static mut AP_STACKS: [*mut u8; 8] = [core::ptr::null_mut(); 8];
static AP_STACK_COUNT: AtomicU32 = AtomicU32::new(0);

const STACK_BYTES: usize = 16 * 1024;

/// Sends INIT-SIPI-SIPI to all APs and waits (bounded) for them to come
/// online. Returns the number of online cores.
pub fn bring_up_aps(expected: u32, lapic_base: u64) -> u32 {
    unsafe {
        let expected = expected.clamp(1, 8);
        let aps = expected - 1;
        if aps == 0 {
            return ONLINE_CORES.load(Ordering::SeqCst);
        }

        let cr3: u64;
        let cr4: u64;
        core::arch::asm!("mov {}, cr3", out(reg) cr3);
        core::arch::asm!("mov {}, cr4", out(reg) cr4);

        // One stack per AP; the trampoline stack slot is patched before each
        // SIPI so cores never share a stack.
        let mut stack_tops = alloc::vec::Vec::new();
        for _ in 0..aps {
            let stack = alloc::vec![0u8; STACK_BYTES].into_boxed_slice();
            let top = Box::into_raw(stack) as *mut u8 as usize + STACK_BYTES - 256;
            let index = AP_STACK_COUNT.fetch_add(1, Ordering::SeqCst) as usize;
            if index < 8 {
                core::ptr::addr_of_mut!(AP_STACKS[index]).write(top as *mut u8);
            }
            stack_tops.push(top as u64);
        }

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
        for (index, stack_top) in stack_tops.iter().enumerate() {
            let ap = (index + 1) as u32;
            let image = build_trampoline(cr3, cr4, *stack_top, ap_entry as *const () as usize as u64);
            core::ptr::copy_nonoverlapping(
                image.as_ptr(),
                TRAMPOLINE_PHYS as *mut u8,
                image.len(),
            );
            let before = ONLINE_CORES.load(Ordering::SeqCst);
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
                if ONLINE_CORES.load(Ordering::SeqCst) != before {
                    break;
                }
                delay_millis(1);
            }
        }
        delay_millis(5);
        let esr_val = esr.read_volatile();
        let svr_val = spurious.read_volatile();
        let m0 = core::ptr::read_volatile(0x7000 as *const u8);
        let m1 = core::ptr::read_volatile(0x7001 as *const u8);
        let m2 = core::ptr::read_volatile(0x7002 as *const u8);
        let m3 = core::ptr::read_volatile(0x7003 as *const u8);
        let m4 = core::ptr::read_volatile(0x7004 as *const u8);
        if let Some(hook) = { let h = core::ptr::read_volatile(core::ptr::addr_of!(AP_DEBUG2)); h } {
            hook(svr_val as u64, esr_val as u64);
        }
        if let Some(hook) = { let h = core::ptr::read_volatile(core::ptr::addr_of!(AP_DEBUG)); h } {
            hook(
                ((m4 as u64) << 32) | ((m3 as u64) << 24) | ((m2 as u64) << 16) | ((m1 as u64) << 8) | m0 as u64,
                0,
            );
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

/// Installed for kernel-side trampoline diagnostics.
pub static mut AP_DEBUG: Option<fn(u64, u64)> = None;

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
    let checksum_ok = completed == submitted
        && submitted == 2
        && PARALLEL_VALUES[0].load(Ordering::Acquire) == workload_value(1)
        && PARALLEL_VALUES[1].load(Ordering::Acquire) == workload_value(2);
    let mut foreign_cpus = 0;
    for cpu in &PARALLEL_CPUS {
        let id = cpu.load(Ordering::Acquire);
        if id != u32::MAX && id != bsp {
            foreign_cpus += 1;
        }
    }
    ParallelReport { workers: online_workers(), completed, foreign_cpus, checksum_ok }
}
