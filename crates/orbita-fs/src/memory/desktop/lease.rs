//! Independent applications borrow the volume one at a time. Each of their
//! live descriptors must remain visible to a later borrower of the same inode,
//! even through a different path in another selected folder.
use super::*;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

pub(in crate::memory) struct Lease {
    pub(super) epoch: (usize, u64),
    deleted: AtomicBool,
    blockers: AtomicUsize,
    collect: Arc<AtomicBool>,
}

impl Lease {
    pub(super) fn can_delete(&self) -> bool {
        self.blockers.load(Ordering::Acquire) == 0
    }

    pub(super) fn mark_deleted(&self) {
        self.deleted.store(true, Ordering::Release);
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        // Descriptors can close outside the scheduler slice that owns the
        // volume. Never retain a pointer to the volume or call back into it.
        if *self.deleted.get_mut() {
            self.collect.store(true, Ordering::Release);
        }
    }
}

struct DenyDelete(Arc<Lease>);

impl Drop for DenyDelete {
    fn drop(&mut self) {
        self.0.blockers.fetch_sub(1, Ordering::Release);
    }
}

/// An open application file or directory. Copies of its access handle do
/// not prolong the lease. Retain the description itself until the final
/// duplicate, inherited reference or pending descriptor transfer is closed.
#[derive(Clone)]
pub struct DesktopDescription {
    pub(super) handle: DesktopHandle,
    pub(super) _lease: Arc<Lease>,
    _deny: Option<Arc<DenyDelete>>,
}

impl DesktopDescription {
    /// An ordinary handle never authorizes access to a detached inode.
    pub fn handle(&self) -> DesktopHandle {
        self.handle
    }

    /// Link state is shared across independent process tables. Call stat
    /// with the current view before reporting it to an application.
    pub fn is_deleted(&self) -> bool {
        self._lease.deleted.load(Ordering::Acquire)
    }

    /// Register FILE_SHARE_DELETE denial while opening a Win64 file.
    /// A duplicate retains the restriction until its final copy closes.
    pub fn deny_delete(mut self) -> Self {
        if self._deny.is_none() {
            self._lease.blockers.fetch_add(1, Ordering::AcqRel);
            self._deny = Some(Arc::new(DenyDelete(self._lease.clone())));
        }
        self
    }
}

impl MemoryVolume {
    pub(in crate::memory) fn desktop_busy(&self, inode: InodeId) -> bool {
        self.live_desktop_lease(inode).is_some()
    }

    pub(super) fn check_delete_share(&self, inode: InodeId) -> Result<(), FsError> {
        if self
            .live_desktop_lease(inode)
            .is_some_and(|lease| !lease.can_delete())
        {
            return Err(FsError::Busy);
        }
        Ok(())
    }

    pub(super) fn live_desktop_lease(&self, inode: InodeId) -> Option<Arc<Lease>> {
        self.desktop_leases
            .get(&inode)
            .and_then(alloc::sync::Weak::upgrade)
            .filter(|lease| lease.epoch == self.desktop_epoch())
    }

    fn acquire_desktop_lease(&mut self, inode: InodeId) -> Arc<Lease> {
        if let Some(live) = self.live_desktop_lease(inode) {
            return live;
        }
        let current = self.desktop_epoch();
        // Amortize weak-reference cleanup over distinct inode opens.
        // If 255 files stay live, repeatedly reopening a 256th file must
        // not scan the entire registry on every call.
        if self.desktop_leases.len() >= self.desktop_lease_sweep {
            self.desktop_leases
                .retain(|_, lease| lease.upgrade().is_some_and(|live| live.epoch == current));
            self.desktop_lease_sweep = self.desktop_leases.len().saturating_mul(2).max(256);
        }
        let lease = Arc::new(Lease {
            epoch: current,
            deleted: AtomicBool::new(false),
            blockers: AtomicUsize::new(0),
            collect: self.desktop_orphan_sweep.clone(),
        });
        self.desktop_leases.insert(inode, Arc::downgrade(&lease));
        lease
    }
}

impl DesktopFiles<'_> {
    /// Open for a descriptor table that can outlive this volume borrow.
    /// Lookup, access checks, creation and truncation are identical to
    /// [DesktopFiles::open]. A lease grants no additional I/O permissions.
    pub fn open_description(
        &mut self,
        path: &str,
        access: AccessRequest,
        create: Option<u16>,
        exclusive: bool,
        truncate: bool,
        directory: bool,
    ) -> Result<DesktopDescription, FsError> {
        let handle = self.open(path, access, create, exclusive, truncate, directory)?;
        let lease = self.fs.acquire_desktop_lease(handle.inode);
        Ok(DesktopDescription {
            handle,
            _lease: lease,
            _deny: None,
        })
    }
}

#[cfg(test)]
mod tests;
