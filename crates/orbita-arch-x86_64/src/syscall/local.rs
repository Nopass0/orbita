//! A synchronous, nonblocking reply on the BSP's own trap slot. The
//! scheduler still owns its separate switch frame. No pointer into a Rust
//! stack, the application, or a caller-owned buffer is ever published.
use super::{
    ResumeFrame, Ring3Context, cpu, orbita_last_frame, orbita_ring3_finished, orbita_switch_target,
    orbita_syscall_ring0, ring3_active,
};
use core::{mem::size_of, ptr};

const DEPTH: usize = 4;
const STRIDE: usize = size_of::<Ring3Context>();
const CAPTURE: usize = size_of::<ResumeFrame>();
const IF: u64 = 1 << 9;
const SAME: u64 = 1;

unsafe extern "C" {
    // The trampoline points one slot past the active nesting level.
    static mut orbita_ring3_context_slots: [Ring3Context; DEPTH];
    static mut orbita_ring3_context: *mut Ring3Context;
}

/// Only the scalar inputs used by a same-thread local call.
pub struct LocalCall {
    pub rax: u64,
    pub cr3: u64,
    pub rip: u64,
    pub rsp: u64,
    pub args: [u64; 3],
}

/// A normal fallback is permitted only before the callback ran.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LocalReturn {
    /// Not a dedicated, active x64 BSP SYSCALL frame. No callback.
    Unavailable,
    /// The callback declined. Return to the scheduler without retrying it.
    Declined,
    /// The regular same-context IRETQ path will consume the reply.
    Published,
}

#[derive(Clone, Copy)]
struct Gate {
    flags: u64,
    active: bool,
    kernel: u8,
    finished: u64,
    pending: u64,
    next: usize,
    last: usize,
}

impl Gate {
    fn select(self, base: usize) -> Option<usize> {
        if self.flags & IF != 0
            || !self.active
            || self.kernel != 0
            || self.finished != 0
            || self.pending != 0
        {
            return None;
        }
        slot(base, self.next, self.last)
    }
}

// Check the exact nesting level and the final field in that same slot.
// The level-zero capture used for stopped AP requests cannot match.
fn slot(base: usize, next: usize, last: usize) -> Option<usize> {
    let end = next.checked_sub(base)?;
    (end >= STRIDE
        && end <= DEPTH * STRIDE
        && end.is_multiple_of(STRIDE)
        && last.checked_add(CAPTURE) == Some(next))
    .then(|| end / STRIDE - 1)
}

fn capture(index: usize) -> *mut ResumeFrame {
    // SAFETY: every accepted index is inside the static array. Form the
    // address directly, without a reference to sibling or parent slots.
    unsafe { ptr::addr_of_mut!(orbita_ring3_context_slots[index].user) }
}

unsafe fn answer(
    target: *mut ResumeFrame,
    avx: bool,
    reply: impl FnOnce(LocalCall) -> Option<u64>,
) -> LocalReturn {
    // SAFETY: the caller owns the static capture (or the test's local
    // frame). Copy just the inputs and end the borrow before invoking
    // the callback. Reserved vector bytes never leave this module.
    let frame = unsafe { &*target };
    if frame.code32 != 0 {
        return LocalReturn::Unavailable;
    }
    let args = LocalCall {
        rax: frame.rax,
        cr3: frame.cr3,
        rip: frame.rip,
        rsp: frame.rsp,
        args: [frame.rdi, frame.rsi, frame.rdx],
    };
    // A refusal must leave the original image byte-for-byte intact.
    let Some(result) = reply(args) else {
        return LocalReturn::Declined;
    };
    // SAFETY: the previous borrow is dead and the callback has returned.
    let frame = unsafe { &mut *target };
    frame.clear_unsaved_bytes(avx);
    frame.rax = result;
    frame.rflags = (frame.rflags & 0xcd5) | 0x202;
    let mxcsr = u32::from_le_bytes(frame.fpu[24..28].try_into().unwrap()) & 0xffbf;
    frame.fpu[24..28].copy_from_slice(&mxcsr.to_le_bytes());
    LocalReturn::Published
}

/// Complete a local system call on the current BSP capture. Never use
/// this for a different thread, writable page promotion or root change.
///
/// # Safety
/// Caller runs in the BSP syscall dispatcher with IF masked and exclusive
/// ownership of the trampoline. The callback must check the actual CR3,
/// owner, entry PC, stack and every output byte. It must not access any
/// trap slot, change mappings, schedule, enable interrupts or reenter user
/// code. A declined call must not have written an output or consumed a reply.
#[inline]
pub unsafe fn reply_on_capture(reply: impl FnOnce(LocalCall) -> Option<u64>) -> LocalReturn {
    let flags: u64;
    // SAFETY: the balanced pair uses only our installed kernel stack.
    unsafe { core::arch::asm!("pushfq", "pop {}", out(reg) flags, options(preserves_flags)) };
    // SAFETY: the BSP exclusively owns these gate words until the epilogue.
    let gate = unsafe {
        Gate {
            flags,
            active: ring3_active(),
            kernel: orbita_syscall_ring0,
            finished: orbita_ring3_finished,
            pending: orbita_switch_target,
            next: orbita_ring3_context as usize,
            last: orbita_last_frame as usize,
        }
    };
    // SAFETY: ownership and the no-reentry rule above span the entire reply.
    unsafe { publish(gate, reply) }
}

unsafe fn publish(gate: Gate, reply: impl FnOnce(LocalCall) -> Option<u64>) -> LocalReturn {
    let base = ptr::addr_of_mut!(orbita_ring3_context_slots) as usize;
    let Some(index) = gate.select(base) else {
        return LocalReturn::Unavailable;
    };
    let target = capture(index);
    // SAFETY: the current slot is exclusive, the callback only receives
    // scalar copies and cannot access the slot. End the borrow before the
    // assembly epilogue receives its address.
    let result = unsafe { answer(target, cpu::avx_enabled(), reply) };
    if result == LocalReturn::Published {
        // SAFETY: no fallible step after a successful reply. The existing
        // epilogue clears the tag, rechecks CR3 and uses IRETQ. It consumes
        // the target before the next trap can overwrite this capture.
        unsafe { orbita_switch_target = target as u64 | SAME };
    }
    result
}

// Defensive handoff for the BSP's take_pending_switch() after an unwind.
// Only the static slot just popped by the trampoline may donate an image.
pub(super) unsafe fn take_unwound(target: u64) -> Option<ResumeFrame> {
    let base = ptr::addr_of_mut!(orbita_ring3_context_slots) as usize;
    // SAFETY: same exclusive, stopped BSP contract as the caller.
    let (now, last) = unsafe { (orbita_ring3_context as usize, orbita_last_frame as usize) };
    if target != (last as u64 | SAME) {
        return None;
    }
    let index = slot(base, now.checked_add(STRIDE)?, last)?;
    // SAFETY: regenerate a pointer to a known static slot. Never dereference
    // the integer token or the last-frame pointer supplied to the check.
    Some(unsafe { *capture(index) })
}

#[cfg(test)]
pub(super) mod tests;
