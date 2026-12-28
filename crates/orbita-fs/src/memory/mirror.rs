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

    pub(crate) fn mirror_file(
        &mut self,
        parent: InodeId,
        name: &str,
        data: Arc<Vec<u8>>,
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
        let inode = self.replace_version_at(parent, name, existing, data.len(), || {
            Ok(FileData::Resident(data))
        })?;
        Ok(self.node(inode)?.metadata)
    }
}
