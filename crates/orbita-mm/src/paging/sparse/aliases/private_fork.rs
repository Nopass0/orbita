//! The private fork path only runs on stopped roots. A pending write must
//! resolve under the same address-space and physical-reference guards.
use super::super::{BASE, END, LEVELS, NO_EXEC, PAGE, checked_path, duplicate::Pool, private};
use super::{ADDR_MASK, Aliases, FrameMemory, USER, WRITABLE, index, runs};

impl Aliases {
    /// Additional frames committed by private forks in this family.
    pub fn pending_writes(&self) -> usize {
        self.deferred.0
    }

    /// Inherit one table's worth of private writable NX anonymous memory.
    /// Supply the vacant child's fresh tables, as in [Self::map_program].
    /// The active parent must be flushed on success even if a later range
    /// fails, as both roots lose their hardware write permissions here.
    #[allow(clippy::too_many_arguments)]
    pub fn fork_private(
        &mut self,
        mem: &mut dyn FrameMemory,
        parent: u64,
        child: u64,
        at: u64,
        len: u64,
        tables: &[u64],
        live: impl FnMut(u64) -> bool,
    ) -> Option<()> {
        self.map_stopped(
            mem,
            (parent, at),
            (child, at),
            len,
            private::DEFERRED,
            tables,
            live,
            None,
        )
    }

    /// Like [Self::fork_private], using the kernel persistent allocator
    /// for both stopped roots, all tables and all source data pages.
    /// Keep the entire family pinned through validation and publication.
    pub fn fork_private_persistent(
        &mut self,
        mem: &mut dyn FrameMemory,
        parent: u64,
        child: u64,
        at: u64,
        len: u64,
        tables: &[u64],
    ) -> Option<()> {
        self.fork_from_pool(&crate::PERSISTENT_FRAMES, mem, parent, child, at, len, tables)
    }

    #[allow(clippy::too_many_arguments)]
    pub(in super::super) fn fork_from_pool(
        &mut self,
        pool: &Pool,
        mem: &mut dyn FrameMemory,
        parent: u64,
        child: u64,
        at: u64,
        len: u64,
        tables: &[u64],
    ) -> Option<()> {
        self.map_stopped(
            mem,
            (parent, at),
            (child, at),
            len,
            private::DEFERRED,
            tables,
            |frame| pool.lock().as_mut().is_some_and(|p| p.ledger.owns(frame)),
            Some(pool),
        )
    }

    /// Recover a write-protection fault in a user instruction. Refuse any
    /// read, non-present, supervisor, reserved-bit or instruction-fetch fault.
    /// This also serves a prevalidated kernel copyout with error bits 7.
    /// The closure may issue a single exclusively owned data frame. The
    /// caller retains that frame if this function fails. No mapping or
    /// reference count changes on failure. Invalidate the page before use.
    /// True means the original page was copied, false means a sole owner
    /// recovered write access without allocating.
    #[allow(clippy::too_many_arguments)]
    pub fn resolve_write(
        &mut self,
        mem: &mut dyn FrameMemory,
        root: u64,
        address: u64,
        error: u64,
        mut live: impl FnMut(u64) -> bool,
        allocate: impl FnOnce() -> Option<u64>,
    ) -> Option<bool> {
        if error != 7 || !(BASE..END).contains(&address) || !live(root) {
            return None;
        }
        let (chain, depth) = checked_path(mem, root, address, &mut live)?;
        if depth != LEVELS.len() {
            return None;
        }
        let table = chain[depth];
        let slot = index(address, 12);
        let value = mem.frame_mut(table)?[slot];
        let old = value & ADDR_MASK;
        if !runs::valid(value) || !private::pending(value) || !live(old) || chain.contains(&old) {
            return None;
        }
        let copy = self.count(old) != 0;
        let target = if copy {
            let new = allocate()?;
            if new == 0
                || new & !ADDR_MASK != 0
                || new == old
                || chain.contains(&new)
                || !live(new)
                || self.count(new) != 0
            {
                return None;
            }
            // Keep fault-handler stack usage bounded independently of page
            // size. Source and fresh target remain unpublished to other CPUs.
            const WORDS: usize = 16;
            for i in (0..(PAGE as usize / 8)).step_by(WORDS) {
                let mut part = [0; WORDS];
                part.copy_from_slice(&mem.frame(old)?[i..i + WORDS]);
                mem.frame_mut(new)?[i..i + WORDS].copy_from_slice(&part);
            }
            new
        } else {
            old
        };
        mem.frame_mut(table)?[slot] =
            target | super::super::PRIVATE | super::super::PRESENT | USER | WRITABLE | NO_EXEC;
        if copy {
            let retired = self.release(old);
            debug_assert!(!retired);
        }
        Some(copy)
    }
}
