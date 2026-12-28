//! AP-local user execution. A worker owns one frame until the first syscall,
//! local timer interrupt or exception. Only an exclusive SDK job can use
//! the per-worker service. A peer shares an immutable set of mappings with
//! a BSP user thread and always returns its first stop to the BSP.
//! No kernel pointers, dispatcher globals or ABI objects are shared with a
//! running process. The AP returns to its kernel CR3 before publication.
extern crate alloc;
mod peer;
use crate::{
    cpu::VECTOR_BYTES,
    gdt::{TaskStateSegment, encode_segment},
    msr, smp_ap,
    syscall::ResumeFrame,
};
use alloc::boxed::Box;
use core::{
    arch::asm,
    mem::offset_of,
    num::NonZeroU64,
    sync::atomic::{AtomicPtr, Ordering},
};
pub(crate) use peer::initialize_peer;
pub use peer::{has_tsc_aux, peer_capable};

const TIMER: usize = 0xee;
const GS_KERNEL: u32 = 0xc000_0102;
const SLOTS: usize = 8;

/// Select user workers by zero-based AP index. Give graphics the first two
/// workers when possible, but allow at least two concurrent user processes.
pub fn worker_range(online: usize) -> core::ops::Range<usize> {
    let end = online.min(SLOTS);
    end.saturating_sub(2).min(2)..end
}

/// Leave a just-submitted desktop frame room to claim a helper. This
/// affects new admissions only. Never take away the last process core.
pub fn admissions(online: usize, starting_frame: bool) -> core::ops::Range<usize> {
    let mut range = worker_range(online);
    if starting_frame {
        range.start = range.end.saturating_sub(1).min(2);
    }
    range
}

#[repr(C, align(16))]
struct Switch {
    frame: ResumeFrame,
    saved_sp: u64,
    kernel_root: u64,
    kernel_fx: [u8; VECTOR_BYTES],
    entered: u64,
    stopped: u64,
}

const _: () = {
    assert!(offset_of!(Switch, frame) == 0);
    assert!(offset_of!(Switch, kernel_fx) % 16 == 0);
};

// The Win64 caller passes Switch* in RCX. Only the final read-only
// GPR/FX/iret sequence is common to the BSP and AP entry paths.
// SYSCALL may arrive on an arbitrary user RSP, so no push until SWAPGS
// has made our private save area available. Interrupts use the AP TSS.
vector_asm!(
    r#"
    .section .text
    .global orbita_ap_enter
orbita_ap_enter:
    pushfq
    push rbx
    push rbp
    push rsi
    push rdi
    push r12
    push r13
    push r14
    push r15
    mov r10, rcx
    mov [r10 + {saved_sp}], rsp
    mov rax, cr3
    mov [r10 + {root}], rax
    orb_save_vectors r10, {kernel_fx}
    mov rax, [r10]
    mov cr3, rax
    lfence
    rdtsc
    shl rdx, 32
    or rax, rdx
    mov [r10 + {entered}], rax
    jmp orbita_restore_user

    .macro ap_capture
    swapgs
    lfence
    mov gs:[8], rax
    mov gs:[16], rbx
    mov gs:[24], rcx
    mov gs:[32], rdx
    mov gs:[40], rsi
    mov gs:[48], rdi
    mov gs:[56], rbp
    mov gs:[64], r8
    mov gs:[72], r9
    mov gs:[80], r10
    mov gs:[88], r11
    mov gs:[96], r12
    mov gs:[104], r13
    mov gs:[112], r14
    mov gs:[120], r15
    orb_save_vectors 0, {user_fx}, gs:
    .endm

    .global orbita_ap_request
orbita_ap_request:
    ap_capture
    mov gs:[128], rcx
    mov gs:[136], r11
    mov gs:[144], rsp
    mov ecx, 1
    jmp orbita_ap_leave

    .global orbita_ap_tick
orbita_ap_tick:
    ap_capture
    mov rax, [rsp]
    mov gs:[128], rax
    mov rax, [rsp + 16]
    mov gs:[136], rax
    mov rax, [rsp + 24]
    mov gs:[144], rax
    mov ecx, 2
    jmp orbita_ap_leave

    .global orbita_ap_fault
orbita_ap_fault:
    # Faulted user frames are discarded. Neither the error code nor a
    # potentially invalid user stack is used to restore the worker.
    swapgs
    lfence
    mov ecx, 3
orbita_ap_leave:
    cld
    lfence
    rdtsc
    shl rdx, 32
    or rax, rdx
    mov gs:[{stopped}], rax
    mov rax, cr3
    cmp rax, gs:[0]
    je 5f
    mov ecx, 3
5:
    mov rax, gs:[{root}]
    mov cr3, rax
    orb_restore_vectors 0, {kernel_fx}, gs:
    mov rsp, gs:[{saved_sp}]
    swapgs
    pop r15
    pop r14
    pop r13
    pop r12
    pop rdi
    pop rsi
    pop rbp
    pop rbx
    popfq
    mov eax, ecx
    ret

    .global orbita_ap_spurious
orbita_ap_spurious:
    iretq
"#,
    user_fx = const offset_of!(ResumeFrame, fpu),
    saved_sp = const offset_of!(Switch, saved_sp),
    root = const offset_of!(Switch, kernel_root),
    kernel_fx = const offset_of!(Switch, kernel_fx),
    entered = const offset_of!(Switch, entered),
    stopped = const offset_of!(Switch, stopped),
);

unsafe extern "win64" {
    fn orbita_ap_enter(state: *mut Switch) -> u32;
    fn orbita_ap_request();
    fn orbita_ap_tick();
    fn orbita_ap_fault();
    fn orbita_ap_spurious();
}

#[repr(C, packed)]
struct Descriptor {
    limit: u16,
    base: u64,
}

#[repr(C, align(16))]
struct Tables {
    gdt: [u64; 8],
    idt: [[u64; 2]; 256],
    tss: TaskStateSegment,
    stack: [u8; 4096],
}

fn gate(handler: u64) -> [u64; 2] {
    [
        (handler & 0xffff) | (8 << 16) | (0x8e00 << 32) | ((handler & 0xffff0000) << 32),
        handler >> 32,
    ]
}

fn segments(tss: u64) -> [u64; 8] {
    [
        0,
        encode_segment(0, u32::MAX as u64, 0x9b, 2),
        encode_segment(0, u32::MAX as u64, 0x93, 8),
        encode_segment(0, u32::MAX as u64, 0xfb, 0),
        encode_segment(0, u32::MAX as u64, 0xf3, 8),
        encode_segment(0, u32::MAX as u64, 0xfb, 2),
        encode_segment(
            tss,
            (core::mem::size_of::<TaskStateSegment>() - 1) as u64,
            0x89,
            0,
        ),
        tss >> 32,
    ]
}

fn private_tables() -> Box<Tables> {
    let mut t = Box::new(Tables {
        gdt: [0; 8],
        idt: [gate(orbita_ap_fault as *const () as u64); 256],
        tss: TaskStateSegment::EMPTY,
        stack: [0; 4096],
    });
    let rsp0 = t.stack.as_ptr_range().end as u64 & !15;
    t.tss.privilege_stack_table[0] = rsp0;
    // NMI can arrive at CPL0 with the user's RSP still live in SYSCALL.
    // Reserve the lower half for IST1, disjoint from ring-3 IRQ frames.
    // Both paths are assembly-only and never call Rust on these stacks.
    t.tss.interrupt_stack_table[0] = rsp0 - 2048;
    t.gdt = segments(core::ptr::addr_of!(t.tss) as u64);
    t.idt[TIMER] = gate(orbita_ap_tick as *const () as u64);
    t.idt[255] = gate(orbita_ap_spurious as *const () as u64);
    t.idt[2] = t.idt[255];
    t.idt[2][0] |= 1 << 32; // IST1
    t
}

// Installed once per AP, before its first user instruction. The GDT, IDT
// and TSS remain valid for the lifetime of the processor.
unsafe fn install(lapic: u64) -> *mut Tables {
    let t = Box::leak(private_tables());
    let gdtr = Descriptor {
        limit: 63,
        base: t.gdt.as_ptr() as u64,
    };
    let idtr = Descriptor {
        limit: 4095,
        base: t.idt.as_ptr() as u64,
    };
    unsafe {
        asm!("lgdt [{}]", in(reg) &gdtr, options(nostack, preserves_flags));
        asm!(
            "mov ax, 0x10", "mov ds, ax", "mov es, ax", "mov ss, ax",
            "push 8", "lea rax, [rip + 5f]", "push rax", "retfq", "5:",
            "mov ax, 0x30", "ltr ax", out("rax") _,
        );
        asm!("lidt [{}]", in(reg) &idtr, options(nostack, preserves_flags));
        msr::write(0xc000_0081, (0x18u64 << 48) | (8 << 32));
        msr::write(0xc000_0082, orbita_ap_request as *const () as u64);
        msr::write(0xc000_0084, 0x47702);
        msr::write(0xc000_0080, msr::read(0xc000_0080) | 1);
        // AP-local LAPIC. Keep external LINT sources masked.
        for offset in [0x350, 0x360] {
            ((lapic + offset) as *mut u32).write_volatile(1 << 16);
        }
        ((lapic + 0x80) as *mut u32).write_volatile(0);
        ((lapic + 0xf0) as *mut u32).write_volatile(0x1ff);
        ((lapic + 0x3e0) as *mut u32).write_volatile(0x0b);
    }
    t
}

/// Why this user slice stopped.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum Stop {
    /// A per-worker service completed. Return its result in the resumed RAX.
    Serviced,
    /// The owning processor must service a pending ABI request.
    Request,
    /// The AP-local one-shot expired. The exact instruction can be resumed.
    Preempted,
    /// A user exception terminated the process.
    Fault,
}

/// An execution interval on a single AP, in TSC cycles.
#[derive(Clone, Copy, Debug, Default)]
pub struct Interval {
    /// Hardware local APIC identifier.
    pub cpu: u32,
    /// Timestamp directly before restoring the user frame.
    pub start: u64,
    /// Timestamp when the hardware gate recovered the frame.
    pub end: u64,
}

impl Interval {
    /// Overlap in TSC ticks on two different processors.
    pub fn overlap(self, other: Self) -> u64 {
        if self.cpu == other.cpu {
            return 0;
        }
        self.end
            .min(other.end)
            .saturating_sub(self.start.max(other.start))
    }
}

/// Ordered TSC reading on this CPU. Comparing CPUs requires a synchronized
/// TSC. Bracketing a Rust call also includes transition and kernel time.
#[inline]
pub fn timestamp() -> u64 {
    use core::arch::x86_64::{_mm_lfence, _rdtsc};
    // SAFETY: x86-64 kernel code on CPUs with TSC and SSE2.
    unsafe {
        _mm_lfence();
        let stamp = _rdtsc();
        _mm_lfence();
        stamp
    }
}

/// A completed, exclusively owned user frame.
pub struct Completion {
    /// Last user registers, including the full enabled vector state.
    pub frame: ResumeFrame,
    /// Whether a syscall, timer or fault stopped the process.
    pub reason: Stop,
    /// Processor and timestamps for this quantum.
    pub interval: Interval,
}

/// The first stop of one shared-root thread, after restoring the AP.
/// A fault is terminal. Its register image must never be resumed.
pub struct PeerCompletion {
    /// A pending syscall, a timer stop or a fault. Never `Serviced`.
    pub completion: Completion,
    /// User FS base read from the AP on exit, before restoring kernel TLS.
    pub fs_base: u64,
}

/// Initial register state for an isolated user program.
pub fn initial(root: u64, entry: u64, sp: u64) -> ResumeFrame {
    let mut f = ResumeFrame::zeroed();
    f.cr3 = root;
    f.rip = entry;
    f.rsp = sp;
    f.rflags = 0x202;
    f.fpu[..2].copy_from_slice(&0x037fu16.to_le_bytes());
    f.fpu[24..28].copy_from_slice(&0x1f80u32.to_le_bytes());
    f
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Owner {
    Sdk(u32),
    Peer { token: NonZeroU64, fs_base: u64 },
}

enum Slot {
    Free,
    Submitted(Owner, ResumeFrame),
    Running,
    Returned(u32, Completion),
    PeerReturned(NonZeroU64, PeerCompletion),
}

impl Slot {
    fn submit(
        &mut self,
        owner: Owner,
        frame: &ResumeFrame,
        enqueue: impl FnOnce() -> bool,
    ) -> bool {
        if !matches!(self, Self::Free) {
            return false;
        }
        *self = Self::Submitted(owner, *frame);
        if enqueue() {
            return true;
        }
        *self = Self::Free;
        false
    }

    fn begin(&mut self) -> Option<(Owner, ResumeFrame)> {
        if !matches!(self, Self::Submitted(..)) {
            return None;
        }
        let Self::Submitted(owner, frame) = core::mem::replace(self, Self::Running) else {
            unreachable!()
        };
        Some((owner, frame))
    }

    fn stopped(
        owner: Owner,
        mut result: Completion,
        fs_base: u64,
        service: impl FnOnce(u32, &ResumeFrame) -> Option<u64>,
    ) -> Self {
        match owner {
            Owner::Sdk(pid) => {
                if result.reason == Stop::Request
                    && let Some(value) = service(pid, &result.frame)
                {
                    result.frame.rax = value;
                    result.reason = Stop::Serviced;
                }
                Self::Returned(pid, result)
            }
            Owner::Peer { token, .. } => {
                if !matches!(result.reason, Stop::Request | Stop::Preempted)
                    || !peer::valid_addresses(&result.frame, fs_base)
                {
                    result.reason = Stop::Fault;
                }
                Self::PeerReturned(
                    token,
                    PeerCompletion {
                        completion: result,
                        fs_base,
                    },
                )
            }
        }
    }

    fn collect(&mut self, owner: u32) -> Option<Completion> {
        if !matches!(self, Self::Returned(id, _) if *id == owner) {
            return None;
        }
        let Self::Returned(_, result) = core::mem::replace(self, Self::Free) else {
            unreachable!()
        };
        Some(result)
    }

    fn collect_peer(&mut self, token: u64) -> Option<PeerCompletion> {
        if !matches!(self, Self::PeerReturned(id, _) if id.get() == token) {
            return None;
        }
        let Self::PeerReturned(_, result) = core::mem::replace(self, Self::Free) else {
            unreachable!()
        };
        Some(result)
    }
}

static WORK: [spin::Mutex<Slot>; SLOTS] = [const { spin::Mutex::new(Slot::Free) }; SLOTS];
// Each slot's processor alone installs and accesses its permanent tables.
static TABLES: [AtomicPtr<Tables>; SLOTS] =
    [const { AtomicPtr::new(core::ptr::null_mut()) }; SLOTS];

/// Handle one independent syscall with its private address space active.
/// Arguments are worker slot, PID, operation and user request address.
/// Returning None delegates the untouched frame to the BSP.
pub type WorkerService = unsafe fn(usize, u32, u64, u64) -> Option<u64>;
static SERVICE: spin::Once<WorkerService> = spin::Once::new();

/// Install the kernel's per-worker syscall dispatcher once.
///
/// # Safety
/// The dispatcher must validate all user ranges itself, must not keep user
/// references, and may only touch state owned by this slot or synchronized
/// data. It runs with interrupts disabled under the private CR3.
pub unsafe fn install_service(service: WorkerService) {
    SERVICE.call_once(|| service);
}

// IF is clear. The caller owns this CPU's LAPIC, tables and SWAPGS slot.
// Both entry paths use the same GPR/FX/AVX gate and one-shot timer.
unsafe fn run(lapic: u64, state: &mut Switch) -> Stop {
    unsafe {
        let lvt = (lapic + 0x320) as *mut u32;
        let count = (lapic + 0x380) as *mut u32;
        lvt.write_volatile(TIMER as u32);
        count.write_volatile(1_000_000);
        let reason = orbita_ap_enter(state);
        lvt.write_volatile((1 << 16) | TIMER as u32);
        count.write_volatile(0);
        if reason == 2 {
            ((lapic + 0xb0) as *mut u32).write_volatile(0);
        }
        match reason {
            1 => Stop::Request,
            2 => Stop::Preempted,
            _ => Stop::Fault,
        }
    }
}

fn worker() {
    let cpu = smp_ap::apic_id();
    let Some(slot) = smp_ap::AP_STATE
        .iter()
        .position(|s| s.apic_id.load(Ordering::Acquire) == cpu)
    else {
        return;
    };
    let Some((owner, frame)) = WORK[slot].lock().begin() else {
        return;
    };
    let lapic = crate::user_timer::LAPIC.load(Ordering::Acquire);
    let mut state = Switch {
        frame,
        kernel_fx: [0; VECTOR_BYTES],
        saved_sp: 0,
        kernel_root: 0,
        entered: 0,
        stopped: 0,
    };
    // SAFETY: this worker owns its descriptor tables, LAPIC and frame.
    // Both submission contracts pin the root until the matching collect.
    let (reason, fs_base) = unsafe {
        let mut tables = TABLES[slot].load(Ordering::Relaxed);
        if tables.is_null() {
            tables = install(lapic);
            TABLES[slot].store(tables, Ordering::Relaxed);
        }
        match owner {
            Owner::Sdk(_) => {
                msr::write(GS_KERNEL, core::ptr::addr_of_mut!(state) as u64);
                let reason = run(lapic, &mut state);
                msr::write(GS_KERNEL, 0);
                (reason, 0)
            }
            Owner::Peer { fs_base, .. } => peer::enter(slot, lapic, tables, &mut state, fs_base),
        }
    };
    state.frame.clear_unsaved_bytes(crate::cpu::avx_enabled());
    let result = Completion {
        frame: state.frame,
        reason,
        interval: Interval {
            cpu,
            start: state.entered,
            end: state.stopped,
        },
    };
    let stopped = Slot::stopped(owner, result, fs_base, |pid, frame| {
        let service = SERVICE.get()?;
        // SAFETY: only the exclusive SDK branch invokes this closure.
        // The kernel root is back in place before publication.
        unsafe {
            asm!("mov cr3, {}", in(reg) frame.cr3, options(nostack, preserves_flags));
            let reply = service(slot, pid, frame.rax, frame.rdi);
            asm!("mov cr3, {}", in(reg) state.kernel_root, options(nostack, preserves_flags));
            reply
        }
    });
    *WORK[slot].lock() = stopped;
}

/// Try to transfer an isolated address space to a specific idle worker.
/// Failed transfers leave the original frame entirely under BSP ownership.
///
/// # Safety
/// The BSP must supply a valid user frame and an exclusive private root
/// mapping all kernel memory. Do not access or free its user mappings until
/// [`collect`] returns the corresponding completion.
pub unsafe fn submit(slot: usize, pid: u32, frame: &ResumeFrame) -> bool {
    if slot >= smp_ap::online_workers() as usize || slot >= SLOTS || !crate::user_timer::available()
    {
        return false;
    }
    WORK[slot].lock().submit(Owner::Sdk(pid), frame, || {
        smp_ap::submit_if_idle(slot, worker)
    })
}

/// Try to run one 64-bit Linux thread alongside its BSP peer. The AP
/// reports logical CPU 1 in TSC_AUX when supported. A false result means
/// no instruction was run and the caller retains the frame.
/// On success the BSP must join exactly once via [`collect_peer`], even on
/// faults, cancellation or timeout. Never replay an accepted frame.
///
/// # Safety
/// The BSP must supply a fresh nonzero token bound to this thread, process
/// generation and root, and a validated user frame and FS base. The live
/// kernel-selected CR3 must map all kernel memory and have no global user
/// entries. Until both threads stop and the AP result is collected, pin
/// this root and all backing memory, freeze mappings and permissions, and
/// exclude Rust references to user data and all other execution of either
/// thread. Only the two user threads may access shared application bytes.
pub unsafe fn submit_peer(slot: usize, token: u64, frame: &ResumeFrame, fs_base: u64) -> bool {
    let Some(token) = NonZeroU64::new(token) else {
        return false;
    };
    if !peer_capable(slot) || !peer::valid_entry(frame, fs_base) {
        return false;
    }
    WORK[slot]
        .lock()
        .submit(Owner::Peer { token, fs_base }, frame, || {
            smp_ap::submit_if_idle(slot, worker)
        })
}

/// Collect the matching peer's first stop after its kernel CR3, vectors,
/// TLS and MSRs have been restored. A miss never consumes a result.
pub fn collect_peer(slot: usize, token: u64) -> Option<PeerCompletion> {
    WORK.get(slot)?.lock().collect_peer(token)
}

/// Take a completed quantum without waiting or consuming another PID's result.
pub fn collect(slot: usize, pid: u32) -> Option<Completion> {
    WORK.get(slot)?.lock().collect(pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_registers_and_kernel_scratch_do_not_overlap() {
        assert_eq!(offset_of!(Switch, saved_sp), 928);
        assert_eq!(offset_of!(Switch, kernel_root), 936);
        assert_eq!(offset_of!(Switch, kernel_fx), 944);
        assert_eq!(offset_of!(Switch, entered), 1712);
        assert_eq!(offset_of!(Switch, stopped), 1720);
        assert_eq!(size_of::<Switch>(), 1728);
    }

    #[test]
    fn worker_selection_reserves_raster_capacity_on_larger_hosts() {
        assert_eq!(worker_range(0), 0..0);
        assert_eq!(worker_range(1), 0..1);
        assert_eq!(worker_range(2), 0..2);
        assert_eq!(worker_range(3), 1..3);
        assert_eq!(worker_range(4), 2..4);
        assert_eq!(worker_range(6), 2..6);
        assert_eq!(worker_range(16), 2..8);
        assert_eq!(admissions(0, true), 0..0);
        assert_eq!(admissions(1, true), 0..1);
        assert_eq!(admissions(2, true), 1..2);
        assert_eq!(admissions(3, true), 2..3);
        assert_eq!(admissions(3, false), 1..3);
        assert_eq!(admissions(5, true), 2..5);
    }

    #[test]
    fn stopped_frame_belongs_to_exactly_one_process() {
        let mut slot = Slot::Submitted(Owner::Sdk(5), initial(0xa000, 0x1000_0000, 0x107f_fff0));
        let (Owner::Sdk(pid), mut frame) = slot.begin().unwrap() else {
            panic!()
        };
        assert_eq!(pid, 5);
        assert_eq!(frame.cr3, 0xa000);
        assert_eq!(frame.rflags, 0x202);
        assert_eq!(frame.fpu[24..28], 0x1f80u32.to_le_bytes());
        assert_eq!(frame.ymm_hi, [0; 256]);
        frame.ymm_hi[255] = 0x42;
        assert!(slot.begin().is_none());
        assert!(slot.collect(pid).is_none());
        slot = Slot::Returned(
            pid,
            Completion {
                frame,
                reason: Stop::Preempted,
                interval: Interval::default(),
            },
        );
        assert!(slot.collect(6).is_none());
        let returned = slot.collect(5).unwrap().frame;
        assert_eq!(returned.rsp, 0x107f_fff0);
        assert_eq!(returned.ymm_hi[255], 0x42);
        assert!(slot.collect(5).is_none());
        assert!(matches!(slot, Slot::Free));
    }

    fn peer(token: u64, fs_base: u64) -> Owner {
        Owner::Peer {
            token: NonZeroU64::new(token).unwrap(),
            fs_base,
        }
    }

    fn result(reason: Stop, frame: ResumeFrame) -> Completion {
        Completion {
            reason,
            frame,
            interval: Interval {
                cpu: 7,
                start: 5,
                end: 40,
            },
        }
    }

    #[test]
    fn a_busy_worker_does_not_transfer_or_replace_a_frame() {
        let frame = initial(0x1000, 0x8000, 0x9000);
        let owner = peer(5, 0xa000);
        let mut slot = Slot::Free;
        assert!(!slot.submit(owner, &frame, || false));
        assert!(matches!(slot, Slot::Free));
        assert!(slot.submit(owner, &frame, || true));
        assert!(!slot.submit(Owner::Sdk(5), &frame, || panic!()));
        assert_eq!(slot.begin().unwrap().0, owner);
        assert!(!slot.submit(owner, &frame, || panic!()));
        assert!(slot.begin().is_none());
        assert!(slot.collect_peer(5).is_none());
        assert!(slot.collect(5).is_none());
    }

    #[test]
    fn all_peer_stops_bypass_sdk_and_keep_the_full_token_and_tls() {
        let mut slot = Slot::Free;
        for (generation, reason) in [Stop::Request, Stop::Preempted, Stop::Fault]
            .into_iter()
            .enumerate()
        {
            let token = ((generation as u64 + 1) << 48) | 5;
            let mut frame = initial(0x1000, 0x8000, 0x9000);
            frame.rax = 0x1001;
            frame.ymm_hi[255] = 0xa5;
            assert!(slot.submit(peer(token, 0xa000), &frame, || true));
            let (owner, saved) = slot.begin().unwrap();
            assert_eq!(owner, peer(token, 0xa000));
            slot = Slot::stopped(owner, result(reason, saved), 0xb000, |_, _| panic!());
            assert!(!slot.submit(Owner::Sdk(5), &frame, || panic!()));
            assert!(slot.collect(5).is_none());
            assert!(slot.collect_peer(0).is_none());
            assert!(slot.collect_peer(5).is_none());
            assert!(slot.collect_peer(token + 1).is_none());
            assert!(slot.collect_peer(token - (1 << 48)).is_none());
            let stop = slot.collect_peer(token).unwrap();
            assert_eq!(stop.fs_base, 0xb000);
            assert_eq!(stop.completion.reason, reason);
            assert_eq!(stop.completion.interval.cpu, 7);
            assert_eq!(stop.completion.frame.cr3, 0x1000);
            assert_eq!(stop.completion.frame.rax, 0x1001);
            assert_eq!(stop.completion.frame.ymm_hi[255], 0xa5);
            assert!(slot.collect_peer(token).is_none());
        }
    }

    #[test]
    fn only_an_exclusive_request_can_call_the_sdk_service() {
        let frame = initial(0x1000, 0x8000, 0x9000);
        for reply in [Some(7), None] {
            let mut slot =
                Slot::stopped(Owner::Sdk(5), result(Stop::Request, frame), 0, |pid, f| {
                    assert_eq!((pid, f.cr3), (5, 0x1000));
                    reply
                });
            assert!(slot.collect_peer(5).is_none());
            let completed = slot.collect(5).unwrap();
            assert_eq!(
                completed.reason,
                if reply.is_some() {
                    Stop::Serviced
                } else {
                    Stop::Request
                }
            );
            assert_eq!(completed.frame.rax, reply.unwrap_or(0));
        }
        for reason in [Stop::Preempted, Stop::Fault] {
            let mut slot = Slot::stopped(Owner::Sdk(5), result(reason, frame), 0, |_, _| panic!());
            assert_eq!(slot.collect(5).unwrap().reason, reason);
        }
    }

    #[test]
    fn malformed_peer_stops_are_terminal() {
        for (reason, rip, rsp, fs) in [
            (Stop::Serviced, 1, 1, 0),
            (Stop::Request, 1 << 47, 1, 0),
            (Stop::Preempted, 1, u64::MAX, 0),
            (Stop::Request, 1, 1, 1 << 47),
        ] {
            let stop = result(reason, initial(0x1000, rip, rsp));
            let mut slot = Slot::stopped(peer(1, 0), stop, fs, |_, _| panic!());
            assert_eq!(slot.collect_peer(1).unwrap().completion.reason, Stop::Fault);
        }
    }

    #[test]
    fn overlap_requires_distinct_cores_and_live_intervals() {
        let a = Interval {
            cpu: 2,
            start: 20,
            end: 50,
        };
        let b = Interval {
            cpu: 3,
            start: 35,
            end: 60,
        };
        assert_eq!(a.overlap(b), 15);
        assert_eq!(b.overlap(a), 15);
        assert_eq!(a.overlap(Interval { cpu: 2, ..b }), 0);
        assert_eq!(a.overlap(Interval { start: 50, ..b }), 0);
        assert_eq!(a.overlap(Interval { end: 34, ..b }), 0);
    }

    #[test]
    fn nmi_uses_its_own_aligned_stack_even_during_syscall_entry() {
        let tables = private_tables();
        let rsp0 = tables.tss.privilege_stack_table[0];
        let nmi = tables.tss.interrupt_stack_table[0];
        let stack = tables.stack.as_ptr_range();
        assert!(stack.start as u64 + 1024 <= nmi);
        assert!(nmi + 1024 <= rsp0 && rsp0 <= stack.end as u64);
        assert_eq!((rsp0 | nmi) & 15, 0);
        assert_eq!((tables.idt[2][0] >> 32) & 7, 1);
        assert_eq!((tables.idt[TIMER][0] >> 32) & 7, 0);
        assert_eq!(tables.idt[2][0] & !(1 << 32), tables.idt[255][0]);
        assert_eq!(tables.idt[2][1], tables.idt[255][1]);
    }

    #[test]
    fn private_gdt_and_interrupt_gate_use_full_kernel_addresses() {
        let addr = 0xffff_8000_1234_abcd;
        let gdt = segments(addr);
        assert_eq!(gdt[7], addr >> 32);
        assert_eq!((gdt[6] >> 40) & 255, 0x89);
        assert_eq!(gdt[6] & 65535, 103);
        assert_eq!(gdt[5] >> 40 & 255, 0xfb);
        let [lo, hi] = gate(addr);
        assert_eq!(lo, 0x1234_8e00_0008_abcd);
        assert_eq!(hi, 0xffff_8000);
    }
}
