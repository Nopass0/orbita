//! Only Origin::Reader can request this address space. Its two authenticated
//! images run synchronously on the BSP, before the selected process exists.
#[cfg(feature = "desktop-source-reader-root")]
use super::{Host, native};
use super::{CloneFrames, Root, Startup, cpu, desktop, paging_setup, scheduler};

pub(super) fn idle() -> bool {
    !cfg!(feature = "parallel-quantum")
        && desktop::stack_bsp()
        && paging_setup::kernel_root_active()
        && scheduler::foreground_free()
}

pub(super) fn eligible(start: &Startup, entry: u64, stack_bytes: u64) -> bool {
    super::reader_admission::eligible(start, entry, stack_bytes) && idle()
}

impl Root {
    pub(super) fn owns_reader(&self, root: u64) -> bool {
        root != 0
            && desktop::stack_bsp()
            && cpu::read_cr3() == root
            && scheduler::direct_context(root)
            && scheduler::owns_context(root)
            && self
                .direct
                .as_ref()
                .is_some_and(|owner| owner.address() == root && owner.validate(&CloneFrames::new()))
    }
}

/// The device fills a temporary kernel buffer. Check the stopped owner
/// once again before copying any byte to the original reader's stack.
#[cfg(feature = "desktop-source-reader-root")]
pub(super) struct Destination<'a> {
    pub(super) guard: &'a Root,
    pub(super) root: u64,
    pub(super) memory: &'a mut super::Memory,
}

#[cfg(feature = "desktop-source-reader-root")]
impl Host for Destination<'_> {
    fn write(&mut self, address: u64, bytes: &[u8]) -> bool {
        let top = native::STACK_BASE + native::STACK_SIZE;
        !bytes.is_empty()
            && address >= top - 2 * native::PAGE
            && address
                .checked_add(bytes.len() as u64)
                .is_some_and(|end| end <= top)
            && self.memory.root == self.root
            && super::source_io::owner(self.root)
            && self.guard.owns_reader(self.root)
            && self.memory.write(address, bytes)
    }

    fn read(&self, _: u64, _: usize) -> Option<&[u8]> {
        None
    }
    fn nanos(&self) -> u64 {
        self.memory.nanos()
    }
    fn unix(&self) -> Option<u64> {
        None
    }
    fn random(&mut self, _: &mut [u8]) -> bool {
        false
    }
}
