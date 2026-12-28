//! Opt-in private stacks for ordinary x64 foreground commands. The exception
//! hook records a miss. Only the stopped owner can allocate or change PTEs.
use super::{ACTIVE, FILE_REQUEST, Memory, PROCESS, STACK_SIZE, cpu, native, scheduler, syscall};
use core::sync::atomic::Ordering;

mod pages;
pub(super) use pages::Pages;
static GATE: pages::Gate = pages::Gate::new();
const BASE: u64 = native::STACK_BASE;
const _: () = assert!(
    STACK_SIZE == pages::SIZE
        && pages::BLOCK.is_multiple_of(native::PAGE)
        && BASE.is_multiple_of(STACK_SIZE)
);

pub(super) fn arm(root: u64) -> Result<pages::Ticket<'static>, &'static str> {
    GATE.arm(root).ok_or("run: private stack already active")
}

// Only the BSP reaches this hook. No lock, allocation or pointer access on
// the IST. The CPU stub already checked the user code selector.
pub(super) fn capture(address: u64, error: u64) -> bool {
    let Some(offset) = address.checked_sub(BASE) else {
        return false;
    };
    ACTIVE.load(Ordering::Relaxed)
        && !FILE_REQUEST.load(Ordering::Relaxed)
        && syscall::ring3_active()
        && !syscall::switch_pending()
        && GATE.capture(cpu::read_cr3(), offset, error)
}

impl Memory {
    fn zero_stack(&self, offset: u64, len: u64) -> bool {
        self.root != 0
            && self.root == cpu::read_cr3()
            && scheduler::commit_stack(BASE + offset, len, &[]).is_some()
    }

    // Called only after validating the full logical range and permissions.
    // This includes signal frames, preflight checks and a first kernel read.
    pub(super) fn prepare_stack(&self, address: u64, len: usize) -> bool {
        let Some(pages) = &self.stack_pages else {
            return true;
        };
        if len == 0 || address >= BASE + STACK_SIZE {
            return true;
        }
        if address < BASE {
            return len as u64 <= BASE - address;
        }
        pages.transfer(address - BASE, len, |at, bytes| self.zero_stack(at, bytes))
    }
}

pub(super) fn retry(root: u64, offset: u64) -> bool {
    if root != cpu::read_cr3()
        || syscall::switch_pending()
        || FILE_REQUEST.load(Ordering::Relaxed)
        || !scheduler::owns_context(root)
    {
        return false;
    }
    let frame = syscall::captured_frame();
    if frame.cr3 != root || frame.code32 != 0 || frame.rip >= 1 << 47 || frame.rsp >= 1 << 47 {
        return false;
    }
    let slot = PROCESS.lock();
    let Some(process) = slot.as_ref() else {
        return false;
    };
    let memory = &process.memory;
    let Some(pages) = &memory.stack_pages else {
        return false;
    };
    if process.root != root
        || memory.root != root
        || process.exit.is_some()
        || process.question.is_some()
        || !pages.fault(offset, |at, len| memory.zero_stack(at, len))
    {
        return false;
    }
    // A CPL3 data fault captured the interrupted instruction, not a SYSCALL.
    // Resume its exact RIP, GPRs and vector state in the same stopped root.
    super::resume_console(process, &frame)
}
