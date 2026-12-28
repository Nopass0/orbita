//! AP-local user execution. A worker owns one frame until the first syscall,
//! local timer interrupt or exception. Independent services can finish
//! in the stopped context. Shared kernel services return to the BSP.
//! No kernel pointers, dispatcher globals or ABI objects are shared with a
//! running process. The AP returns to its kernel CR3 before publication.
extern crate alloc;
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
    sync::atomic::{AtomicBool, Ordering},
};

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

// Installed once per AP, before its first user instruction. The GDT, IDT
// and TSS remain valid for the lifetime of the processor.
unsafe fn install(lapic: u64) {
    let t = Box::leak(Box::new(Tables {
        gdt: [0; 8],
        idt: [gate(orbita_ap_fault as *const () as u64); 256],
        tss: TaskStateSegment::EMPTY,
        stack: [0; 4096],
    }));
    t.tss.privilege_stack_table[0] = t.stack.as_ptr_range().end as u64 & !15;
    t.gdt = segments(core::ptr::addr_of!(t.tss) as u64);
    t.idt[TIMER] = gate(orbita_ap_tick as *const () as u64);
    t.idt[255] = gate(orbita_ap_spurious as *const () as u64);
    t.idt[2] = t.idt[255];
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

/// A completed, exclusively owned user frame.
pub struct Completion {
    /// Last user registers, including the full enabled vector state.
    pub frame: ResumeFrame,
    /// Whether a syscall, timer or fault stopped the process.
    pub reason: Stop,
    /// Processor and timestamps for this quantum.
    pub interval: Interval,
}

/// Initial register state for the entry point of an isolated ELF.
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

enum Slot {
    Free,
    Submitted(u32, ResumeFrame),
    Running,
    Returned(u32, Completion),
}

impl Slot {
    fn begin(&mut self) -> Option<(u32, ResumeFrame)> {
        if !matches!(self, Self::Submitted(..)) {
            return None;
        }
        let Self::Submitted(owner, frame) = core::mem::replace(self, Self::Running) else {
            unreachable!()
        };
        Some((owner, frame))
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
}

static WORK: [spin::Mutex<Slot>; SLOTS] = [const { spin::Mutex::new(Slot::Free) }; SLOTS];
static INSTALLED: [AtomicBool; SLOTS] = [const { AtomicBool::new(false) }; SLOTS];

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
    // SAFETY: this worker is the sole owner of its descriptor tables, LAPIC
    // and frame. submit() requires the private CR3 to stay alive until collect.
    let reason = unsafe {
        if !INSTALLED[slot].swap(true, Ordering::Relaxed) {
            install(lapic);
        }
        msr::write(GS_KERNEL, core::ptr::addr_of_mut!(state) as u64);
        let lvt = (lapic + 0x320) as *mut u32;
        let count = (lapic + 0x380) as *mut u32;
        lvt.write_volatile(TIMER as u32);
        count.write_volatile(1_000_000);
        let reason = orbita_ap_enter(&mut state);
        lvt.write_volatile((1 << 16) | TIMER as u32);
        count.write_volatile(0);
        msr::write(GS_KERNEL, 0);
        if reason == 2 {
            ((lapic + 0xb0) as *mut u32).write_volatile(0);
        }
        reason
    };
    state.frame.clear_unsaved_bytes(crate::cpu::avx_enabled());
    let reason = match reason {
        1 if SERVICE.get().is_some() => {
            // The task is stopped. Reinstall only its private address space,
            // never the BSP syscall/trampoline globals. Restore the kernel root
            // before making the result visible, even on a delegated request.
            let service = SERVICE.get().unwrap();
            let reply = unsafe {
                asm!("mov cr3, {}", in(reg) state.frame.cr3, options(nostack, preserves_flags));
                let reply = service(slot, owner, state.frame.rax, state.frame.rdi);
                asm!("mov cr3, {}", in(reg) state.kernel_root, options(nostack, preserves_flags));
                reply
            };
            match reply {
                Some(value) => { state.frame.rax = value; Stop::Serviced }
                None => Stop::Request,
            }
        }
        1 => Stop::Request,
        2 => Stop::Preempted,
        _ => Stop::Fault,
    };
    let result = Completion {
        frame: state.frame,
        reason,
        interval: Interval {
            cpu,
            start: state.entered,
            end: state.stopped,
        },
    };
    *WORK[slot].lock() = Slot::Returned(owner, result);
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
    let mut work = WORK[slot].lock();
    if !matches!(*work, Slot::Free) {
        return false;
    }
    *work = Slot::Submitted(pid, *frame);
    if smp_ap::submit_if_idle(slot, worker) {
        return true;
    }
    *work = Slot::Free;
    false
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
        let mut slot = Slot::Submitted(5, initial(0xa000, 0x1000_0000, 0x107f_fff0));
        let (pid, mut frame) = slot.begin().unwrap();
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
