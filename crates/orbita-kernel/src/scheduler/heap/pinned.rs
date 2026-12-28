//! Exact verified storage for an initial, stopped direct-root launch.
//! The owning heap outlives disposal of every parked and active subtree.
//! No page-fault path, user buffer or SDK call can supply this descriptor.
use super::*;
use orbita_linux_abi::profile::PinnedRx;

pub(super) struct Mapping {
    source: PinnedRx,
    // Keep the original frame budget until Desktop::open has finished.
    opening: bool,
    mapped: u64,
}

/// Attach a verified owner before any memory is published in the family.
pub(crate) fn pin_primary(root: u64, source: PinnedRx) -> Option<()> {
    if read_cr3() != root || !direct_context(root) || !owns_context(root) {
        return None;
    }
    let mut guard = SCHEDULER.lock();
    let heap = &mut guard.as_mut()?.states.first_mut()?.heap;
    if heap.root != 0
        || heap.pinned.is_some()
        || heap.pages != 0
        || heap.sparse_frames != 0
        || heap.shared().is_some()
        || heap.parked.iter().any(Option::is_some)
        || heap.fixed.is_some()
        || heap.lease.is_some()
    {
        return None;
    }
    heap.pinned = Some(Mapping {
        source,
        opening: true,
        mapped: 0,
    });
    Some(())
}

/// Stop accepting new source mappings while retaining all existing leases.
pub(crate) fn seal_primary(root: u64) -> Option<u64> {
    if read_cr3() != root || !direct_context(root) || !owns_context(root) {
        return None;
    }
    let mut guard = SCHEDULER.lock();
    let heap = &mut guard.as_mut()?.states.first_mut()?.heap;
    if heap.root != root {
        return None;
    }
    let image = heap.pinned.as_mut()?;
    image.opening = false;
    Some(image.mapped)
}

impl Mapping {
    pub(super) fn loading(&self) -> bool {
        self.opening
    }

    pub(super) fn check_budget(&self, count: usize) -> Option<()> {
        let required = self.mapped / PAGE_SIZE as u64 + count as u64;
        (required <= available_frames()).then_some(())
    }

    pub(super) fn admits(&mut self, at: u64, len: u64, prot: u32, bytes: &[u8]) -> bool {
        self.opening && self.source.admits(at, len, prot, bytes)
    }

    pub(super) fn mapped(&mut self, len: u64) {
        self.mapped += len;
    }

    // The original image may have been relocated during exec or inherited
    // by a parked child. Decide using physical leaves, never a remembered VA.
    pub(super) fn detach(
        &self,
        mem: &mut CloneFrames,
        ledger: &mut sparse::Aliases,
        root: u64,
        at: u64,
        len: u64,
    ) -> Option<()> {
        if !ledger.intersects_pin(mem, root, at, len, self.source.bounds())? {
            return Some(());
        }
        let count = ledger.private_count(mem, root, at, len)?;
        with_fresh_frames(count, |fresh| {
            ledger.private_copy(mem, root, at, len, fresh)
        })?;
        flush(root);
        (!ledger.intersects_pin(mem, root, at, len, self.source.bounds())?).then_some(())
    }
}
