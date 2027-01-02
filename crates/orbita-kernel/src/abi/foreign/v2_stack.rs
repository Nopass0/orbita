//! Private stacks for ordinary x64 foreground commands. The exception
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

#[cfg(feature = "test-win-bss")]
pub(super) use pages::bss::Bss;

#[cfg(feature = "test-win-bss")]
pub(super) fn bss_plan(program: &native::Program<'_>) -> Option<Bss> {
    if program.platform() != super::Platform::Windows
        || program.ia32()
        || program.thread_environment().is_some()
        || program.imports().iter().any(|call| call.interactive())
    {
        return None;
    }
    program
        .regions()
        .iter()
        .filter_map(|region| {
            let (offset, data) = region.initial();
            Bss::section(
                native::BASE..native::GATES,
                region.address(),
                region.length(),
                region.rights(),
                offset,
                data.len(),
            )
        })
        .max_by_key(Bss::span)
}

pub(super) fn arm(root: u64) -> Result<pages::Ticket<'static>, &'static str> {
    GATE.arm(root).ok_or("run: private stack already active")
}

// Only the BSP reaches this hook. No lock, allocation or pointer access on
// the IST. The CPU stub already checked the user code selector.
pub(super) fn capture(address: u64, error: u64) -> bool {
    if !ACTIVE.load(Ordering::Relaxed)
        || FILE_REQUEST.load(Ordering::Relaxed)
        || !syscall::ring3_active()
        || syscall::switch_pending()
    {
        return false;
    }
    if let Some(offset) = address.checked_sub(BASE) {
        return GATE.capture(cpu::read_cr3(), offset, error);
    }
    #[cfg(feature = "test-win-bss")]
    return GATE.capture_bss(cpu::read_cr3(), address, error);
    #[cfg(not(feature = "test-win-bss"))]
    false
}

impl Memory {
    fn zero_stack(&self, offset: u64, len: u64) -> bool {
        self.root != 0
            && self.root == cpu::read_cr3()
            && scheduler::commit_stack(BASE + offset, len, &[]).is_some()
    }

    #[cfg(feature = "test-win-bss")]
    fn zero_section(&self, address: u64, len: u64) -> bool {
        self.root != 0
            && self.root == cpu::read_cr3()
            && scheduler::commit_image(address, len, 3, &[]).is_some()
    }

    fn repair(&self, stack: &Pages, offset: u64) -> bool {
        #[cfg(feature = "test-win-bss")]
        if let Some(at) = offset.checked_sub(STACK_SIZE) {
            return self.bss.as_ref().is_some_and(|section| {
                section.fault(at, |start, bytes| self.zero_section(start, bytes))
            });
        }
        stack.fault(offset, |at, len| self.zero_stack(at, len))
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
            if len as u64 > BASE - address {
                return false;
            }
            #[cfg(feature = "test-win-bss")]
            if let Some(section) = &self.bss {
                return section.transfer(address, len, |at, n| self.zero_section(at, n));
            }
            return true;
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
        || !memory.repair(pages, offset)
    {
        return false;
    }
    // A CPL3 data fault captured the interrupted instruction, not a SYSCALL.
    // Resume its exact RIP, GPRs and vector state in the same stopped root.
    super::resume_console(process, &frame)
}
