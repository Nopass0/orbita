//! The disk mirror already validated each component and walked its parent.
//! Carry that parent inode through restore and scan. Re-parsing the path as
//! shell input would trim spaces and could select a different object.
use super::*;
use crate::FileTimes;

#[derive(Clone, Copy, Default)]
pub(crate) struct HomeAttributes {
    pub mode: Option<u16>,
    pub times: FileTimes,
}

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

    // Permissions have priority. Older readers require zero padding
    // after a mode record, including for a non-executable private file.
    pub(crate) fn mirror_home_attributes(&self, inode: InodeId) -> HomeAttributes {
        let Ok(n) = self.node(inode) else {
            return HomeAttributes::default();
        };
        let m = n.metadata;
        let bits = m.permissions.0;
        if !m.is_file() || !(1000..u32::MAX).contains(&m.uid) || bits > 0o777
            || n.acl.is_some() || self.aliases.get(&inode).is_some_and(|a| !a.is_empty())
        {
            return HomeAttributes::default();
        }
        if bits == 0o644 {
            HomeAttributes { mode: None, times: m.times }
        } else {
            HomeAttributes { mode: Some(bits), times: FileTimes::default() }
        }
    }

    pub(crate) fn mirror_file(
        &mut self,
        parent: InodeId,
        name: &str,
        data: Arc<Vec<u8>>,
        home: Option<HomeAttributes>,
    ) -> Result<InodeMetadata, FsError> {
        self.mirror_body(parent, name, FileData::Resident(data), home)
    }

    pub(crate) fn mirror_source(
        &mut self,
        parent: InodeId,
        name: &str,
        size: usize,
        source: Arc<dyn FileSource>,
        home: Option<HomeAttributes>,
    ) -> Result<InodeMetadata, FsError> {
        self.mirror_body(parent, name, FileData::deferred(size, source), home)
    }

    fn mirror_body(
        &mut self,
        parent: InodeId,
        name: &str,
        data: FileData,
        home: Option<HomeAttributes>,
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
        if let Some(home) = home.filter(|_| existing.is_none()) {
            let n = self.node_mut(inode)?;
            if let Some(mode) = home.mode {
                n.metadata.permissions = InodePermissions(mode);
                n.metadata.mode = FileMode(0o100000 | u32::from(mode));
            } else {
                n.metadata.times = home.times;
            }
        }
        Ok(self.node(inode)?.metadata)
    }
}
