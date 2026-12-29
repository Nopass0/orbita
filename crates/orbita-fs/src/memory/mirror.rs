//! The disk mirror already validated each component and walked its parent.
//! Carry that parent inode through restore and scan. Re-parsing the path as
//! shell input would trim spaces and could select a different object.
use super::*;

impl MemoryVolume {
    pub(crate) fn mirror_root(&self) -> InodeId {
        InodeId(self.superblock.root_inode)
    }

    pub(crate) fn mirror_entries(&self, parent: InodeId) -> Result<DirectoryListing, FsError> {
        self.list_inode(parent, DirectoryCursor(0), usize::MAX)
    }

    pub(crate) fn mirror_directory(
        &mut self,
        parent: InodeId,
        name: &str,
    ) -> Result<InodeId, FsError> {
        if let Some(inode) = self.lookup_child(parent, name)? {
            let node = self.node(inode)?;
            if node.parent != Some(parent) || !node.metadata.is_directory() {
                return Err(FsError::NotDirectory);
            }
            return Ok(inode);
        }
        let dir = DirectoryHandle(self.handle_for_inode(parent));
        let entry = self.create_directory(dir, name, DirectoryCreateOptions::default())?;
        Ok(entry.inode)
    }

    // Only an ordinary, unaliased user file can carry mode metadata.
    // Never infer a grant from an extension, an executable header or a name.
    pub(crate) fn mirror_home_mode(&self, inode: InodeId) -> Option<u16> {
        let n = self.node(inode).ok()?;
        let m = n.metadata;
        let bits = m.permissions.0;
        (m.is_file() && (1000..u32::MAX).contains(&m.uid)
            && bits <= 0o777 && bits != 0o644 && n.acl.is_none()
            && !self.aliases.get(&inode).is_some_and(|a| !a.is_empty())).then_some(bits)
    }

    pub(crate) fn mirror_file(
        &mut self,
        parent: InodeId,
        name: &str,
        data: Arc<Vec<u8>>,
        mode: Option<u16>,
    ) -> Result<InodeMetadata, FsError> {
        self.mirror_body(parent, name, FileData::Resident(data), mode)
    }

    pub(crate) fn mirror_source(
        &mut self,
        parent: InodeId,
        name: &str,
        size: usize,
        source: Arc<dyn FileSource>,
        mode: Option<u16>,
    ) -> Result<InodeMetadata, FsError> {
        self.mirror_body(parent, name, FileData::deferred(size, source), mode)
    }

    fn mirror_body(
        &mut self,
        parent: InodeId,
        name: &str,
        data: FileData,
        mode: Option<u16>,
    ) -> Result<InodeMetadata, FsError> {
        let existing = self.lookup_child(parent, name)?;
        if let Some(inode) = existing {
            let node = self.node(inode)?;
            if node.parent != Some(parent)
                || !node.metadata.is_file()
                || self
                    .aliases
                    .get(&inode)
                    .is_some_and(|links| !links.is_empty())
            {
                return Err(FsError::PermissionDenied);
            }
        }
        let inode = self.replace_version_at(parent, name, existing, data.len(), || Ok(data))?;
        // An on-disk mode must never replace the permissions of a preloaded
        // system object. Explicit mode restoration applies on creation only.
        if let Some(mode) = mode.filter(|_| existing.is_none()) {
            let n = self.node_mut(inode)?;
            n.metadata.permissions = InodePermissions(mode);
            n.metadata.mode = FileMode(0o100000 | u32::from(mode));
        }
        Ok(self.node(inode)?.metadata)
    }
}
