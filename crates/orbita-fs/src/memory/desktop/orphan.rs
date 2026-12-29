//! An unlinked file belongs to its remaining open descriptions. It has no
//! directory entry, synthetic path, numeric handle or disk mirror record.
//! All fallible work precedes removal of its last link.
use super::*;
use alloc::sync::Weak;
use core::sync::atomic::Ordering;

pub(in crate::memory) struct Orphan {
    node: MemoryNode,
    lease: Weak<Lease>,
    roots: Vec<InodeId>,
}

pub(super) struct Detach {
    slot: usize,
    lease: Arc<Lease>,
    roots: Vec<InodeId>,
    bytes: Arc<Vec<u8>>,
}

impl MemoryVolume {
    pub(in crate::memory) fn live_desktop_orphans(&self) -> impl Iterator<Item = &MemoryNode> {
        self.desktop_orphans
            .iter()
            .filter(|orphan| orphan.lease.strong_count() != 0)
            .map(|orphan| &orphan.node)
    }

    pub(in crate::memory) fn collect_desktop_orphans(&mut self) {
        // Closing the last description sets the flag without borrowing us.
        // Avoid an O(open files) pass every time a running app is resumed.
        if !self.desktop_orphans.is_empty()
            && self.desktop_orphan_sweep.swap(false, Ordering::AcqRel)
        {
            self.desktop_orphans
                .retain(|orphan| orphan.lease.strong_count() != 0);
        }
    }

    fn orphan_slot(&self, inode: InodeId) -> Result<usize, usize> {
        self.desktop_orphans
            .binary_search_by_key(&inode, |o| o.node.metadata.inode)
    }

    // The caller has checked the literal path, parent, type, session,
    // aliases and permissions. Never retain a deferred reference to a disk
    // entry the mirror could now delete or replace.
    pub(super) fn prepare_detach(&mut self, inode: InodeId) -> Result<Option<Detach>, FsError> {
        let Some(lease) = self.live_desktop_lease(inode) else {
            return Ok(None);
        };
        if !lease.can_delete() {
            return Err(FsError::Busy);
        }
        self.collect_desktop_orphans();
        let slot = self.orphan_slot(inode).err().ok_or(FsError::Corrupted)?;
        self.desktop_orphans
            .try_reserve(1)
            .map_err(|_| FsError::NoSpace)?;
        let file = self.node(inode)?;
        let MemoryNodeData::File(data) = &file.data else {
            return Err(FsError::IsDirectory);
        };
        let bytes = data.load()?;
        if bytes.len() as u64 != file.metadata.size_bytes {
            return Err(FsError::Corrupted);
        }
        // A previous move may already have placed the file outside one
        // application's grant. Preserve exactly the same ancestry test as
        // DesktopFiles::stat, including the protected-name boundary.
        let mut roots = Vec::new();
        let mut child = file;
        let mut remaining = self.nodes.len();
        while let Some(parent) = child.parent {
            if child.desktop_names == 0 {
                roots.try_reserve(1).map_err(|_| FsError::NoSpace)?;
                roots.push(parent);
            }
            remaining = remaining.checked_sub(1).ok_or(FsError::Corrupted)?;
            child = self.node(parent)?;
        }
        Ok(Some(Detach {
            slot,
            lease,
            roots,
            bytes,
        }))
    }

    pub(super) fn retire_file(&mut self, inode: InodeId, plan: Option<Detach>) {
        self.watched.invalidate(inode);
        let mut node = self.nodes.remove(&inode).expect("validated regular file");
        self.desktop_leases.remove(&inode);
        if let Some(Detach {
            slot,
            lease,
            roots,
            bytes,
        }) = plan
        {
            node.parent = None;
            node.desktop_names = 0;
            node.data = MemoryNodeData::File(FileData::Resident(bytes));
            node.metadata.generation = self.revision;
            self.desktop_orphans.insert(
                slot,
                Orphan {
                    node,
                    lease: Arc::downgrade(&lease),
                    roots,
                },
            );
            lease.mark_deleted();
        }
    }
}

impl DesktopFiles<'_> {
    /// Remove a regular file name. A live descriptor keeps only that inode
    /// alive, subject to Win64 delete sharing. Directories use remove().
    pub fn unlink_file(&mut self, path: &str) -> Result<(), FsError> {
        let (parent, name) = self.parent(path)?;
        let info = self.lookup(path, AccessRequest::NONE)?;
        if !info.is_file() {
            return Err(FsError::IsDirectory);
        }
        self.fs.session_access(parent, true)?;
        self.fs.session_access(info.inode, true)?;
        let plan = self.fs.prepare_detach(info.inode)?;
        self.fs.release_borrows();
        let revision = self.fs.revision.wrapping_add(1);
        let dir = self.fs.nodes.get_mut(&parent).ok_or(FsError::Corrupted)?;
        let MemoryNodeData::Directory(children) = &mut dir.data else {
            return Err(FsError::Corrupted);
        };
        if children.get(name) != Some(&info.inode) {
            return Err(FsError::Corrupted);
        }
        children.remove(name);
        dir.metadata.generation = revision;
        self.fs.revision = revision;
        self.fs.retire_file(info.inode, plan);
        Ok(())
    }

    fn orphan_index(&self, file: &DesktopDescription) -> Result<usize, FsError> {
        let h = file.handle;
        if h.root != self.root || h.epoch != self.fs.desktop_epoch() || h.directory {
            return Err(FsError::InvalidHandle);
        }
        let index = self
            .fs
            .orphan_slot(h.inode)
            .map_err(|_| FsError::InvalidHandle)?;
        let orphan = &self.fs.desktop_orphans[index];
        if !orphan.lease.ptr_eq(&Arc::downgrade(&file._lease)) {
            return Err(FsError::InvalidHandle);
        }
        if !orphan.roots.contains(&self.root) {
            return Err(FsError::PermissionDenied);
        }
        Ok(index)
    }
}

impl DesktopDescription {
    /// Metadata through an existing description, even after unlink.
    pub fn stat(&self, view: &DesktopFiles<'_>) -> Result<InodeMetadata, FsError> {
        if !self.is_deleted() {
            return view.stat(self.handle);
        }
        let index = view.orphan_index(self)?;
        Ok(view.present(view.fs.desktop_orphans[index].node.metadata))
    }

    /// Query current permissions through an existing description without
    /// reopening an obsolete name. The desktop mount supplies data only.
    /// An orphan must additionally remain within the original grant.
    pub fn check_access(
        &self,
        view: &DesktopFiles<'_>,
        access: AccessRequest,
    ) -> Result<(), FsError> {
        if access.execute && !self.handle.directory {
            return Err(FsError::PermissionDenied);
        }
        if self.is_deleted() {
            let index = view.orphan_index(self)?;
            if (access.read && !self.handle.access.read)
                || (access.write && !self.handle.access.write)
            {
                return Err(FsError::PermissionDenied);
            }
            let node = &view.fs.desktop_orphans[index].node;
            MemoryVolume::check_mode(
                node,
                view.present(node.metadata),
                view.uid,
                view.uid,
                access,
            )?;
        } else {
            let m = view.stat(self.handle)?;
            view.authorize(m.inode, access)?;
        }
        Ok(())
    }

    /// Open the same regular file again through a trusted live descriptor.
    /// The requested access must satisfy both the original grant and the
    /// current ACL. Retain any Windows deletion veto. Never walk its old name.
    pub fn reopen(&self, view: &DesktopFiles<'_>, access: AccessRequest) -> Result<Self, FsError> {
        if self.handle.directory
            || access.execute
            || (!access.read && !access.write)
            || (access.read && !self.handle.access.read)
            || (access.write && !self.handle.access.write)
        {
            return Err(FsError::PermissionDenied);
        }
        self.check_access(view, access)?;
        let mut file = self.clone();
        file.handle.access = access;
        Ok(file)
    }

    /// Read through the original access grant. No filename is required.
    pub fn read<'a>(
        &self,
        view: &'a DesktopFiles<'_>,
        start: u64,
        limit: usize,
    ) -> Result<&'a [u8], FsError> {
        if !self.is_deleted() {
            return view.read(self.handle, start, limit);
        }
        let bytes = self.bytes(view)?;
        let start = usize::try_from(start)
            .unwrap_or(usize::MAX)
            .min(bytes.len());
        Ok(&bytes[start..start + limit.min(bytes.len() - start)])
    }

    fn bytes<'a>(&self, view: &'a DesktopFiles<'_>) -> Result<&'a Arc<Vec<u8>>, FsError> {
        if !self.handle.access.read {
            return Err(FsError::InvalidHandle);
        }
        let index = view.orphan_index(self)?;
        let MemoryNodeData::File(FileData::Resident(data)) =
            &view.fs.desktop_orphans[index].node.data
        else {
            return Err(FsError::Corrupted);
        };
        Ok(data)
    }

    /// A private mapping retains a snapshot independently of link state.
    pub fn version(&self, view: &DesktopFiles<'_>) -> Result<Arc<Vec<u8>>, FsError> {
        if !self.is_deleted() {
            return view.version(self.handle);
        }
        self.bytes(view).cloned()
    }

    /// None chooses the current EOF. An unlinked file still consumes its
    /// quota, but no mutation dirties or resurrects a disk name.
    pub fn write(
        &self,
        view: &mut DesktopFiles<'_>,
        start: Option<u64>,
        bytes: &[u8],
    ) -> Result<u64, FsError> {
        if !self.is_deleted() {
            return view.write(self.handle, start, bytes);
        }
        if !self.handle.access.write {
            return Err(FsError::InvalidHandle);
        }
        let size = self.stat(view)?.size_bytes;
        let start = start.unwrap_or(size);
        let end = start
            .checked_add(bytes.len() as u64)
            .ok_or(FsError::NoSpace)?;
        if !bytes.is_empty() {
            let len = usize::try_from(size.max(end)).map_err(|_| FsError::NoSpace)?;
            self.edit(view, FileChange::Write(len), |data| {
                data[start as usize..end as usize].copy_from_slice(bytes)
            })?;
        }
        Ok(end)
    }

    /// Resize an open file with zero-filled growth and copy-on-write.
    pub fn resize(&self, view: &mut DesktopFiles<'_>, size: u64) -> Result<(), FsError> {
        if !self.is_deleted() {
            return view.resize(self.handle, size);
        }
        if !self.handle.access.write {
            return Err(FsError::InvalidHandle);
        }
        let len = usize::try_from(size).map_err(|_| FsError::NoSpace)?;
        self.edit(view, FileChange::Resize(len), |_| {})
    }

    /// Preallocate dense storage through the exclusive byte offset `end`.
    /// The current volume charges the reservation to the original inode,
    /// including after unlink. Return whether the visible file grew. With
    /// `keep_size`, readers still stop at the original end of file.
    pub fn allocate(
        &self,
        view: &mut DesktopFiles<'_>,
        end: u64,
        keep_size: bool,
    ) -> Result<bool, FsError> {
        if !self.handle.access.write {
            return Err(FsError::InvalidHandle);
        }
        let current = self.stat(view)?;
        if !self.is_deleted() {
            return view.fs.allocate_file_at(self.handle.inode, end, keep_size);
        }
        if !current.is_file() {
            return Err(FsError::IsDirectory);
        }
        if end <= current.size_bytes {
            return Ok(false);
        }
        let end = usize::try_from(end).map_err(|_| FsError::NoSpace)?;
        self.edit(view, FileChange::Allocate { end, keep_size }, |_| {})?;
        Ok(!keep_size)
    }

    fn edit(
        &self,
        view: &mut DesktopFiles<'_>,
        change: FileChange,
        edit: impl FnOnce(&mut [u8]),
    ) -> Result<(), FsError> {
        view.fs.collect_desktop_orphans();
        let index = view.orphan_index(self)?;
        let block_size = view.fs.geometry.block_size;
        let meta = view.fs.desktop_orphans[index].node.metadata;
        let plan = change.plan(meta, block_size)?;
        if plan.blocks > meta.blocks && plan.blocks - meta.blocks > view.fs.build_space_stats().free_blocks {
            return Err(FsError::NoSpace);
        }
        let node = &mut view.fs.desktop_orphans[index].node;
        let MemoryNodeData::File(data) = &mut node.data else {
            return Err(FsError::Corrupted);
        };
        edit(data.editable(plan.size, plan.capacity_for(data), true)?);
        MemoryVolume::update_file_blocks(node, block_size);
        node.metadata.blocks = plan.blocks;
        if plan.updates_mtime {
            crate::memory::clock::stamp(view.fs.file_clock, &mut node.metadata, false);
        }
        Ok(())
    }

    /// Detached contents are already resident. There is no name to flush
    /// to persistent storage, and the last close discards them.
    pub fn flush(&self, view: &mut DesktopFiles<'_>) -> Result<(), FsError> {
        if !self.is_deleted() {
            return view.flush(self.handle);
        }
        view.orphan_index(self).map(|_| ())
    }

    /// Preserve open grants while applying owner mode and ACL changes to
    /// future reopens of this inode only.
    pub fn chmod(&self, view: &mut DesktopFiles<'_>, mode: u16) -> Result<(), FsError> {
        if !self.is_deleted() {
            return view.chmod(self.handle, mode);
        }
        let index = view.orphan_index(self)?;
        let node = &view.fs.desktop_orphans[index].node;
        if view.present(node.metadata).uid != view.uid || mode & !0o777 != 0 {
            return Err(FsError::PermissionDenied);
        }
        let node = &mut view.fs.desktop_orphans[index].node;
        DesktopFiles::set_mode(node, mode);
        node.metadata.generation = node.metadata.generation.wrapping_add(1);
        Ok(())
    }
}

mod times;

#[cfg(test)]
mod tests;
