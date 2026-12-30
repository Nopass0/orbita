//! A borrowed view of the active desktop's home for foreground applications.
//! All operations use the live volume. Neither file bytes nor directory trees
//! are staged before entry. Handles carry no authority outside this login.
use super::*;
mod grant;
pub use grant::DesktopGrant;

const HOME: &str = "/home/user";

/// Match the shell's protected names, including padded literal entries.
pub(super) fn reserved_name(name: &str) -> bool {
    let normalized = name.trim();
    normalized.starts_with(".orbita-") || normalized == ".browser-engine"
}

/// Access to a checked inode. Use [DesktopDescription] to keep it open
/// across scheduler slices or between independently borrowed desktop views.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DesktopHandle {
    inode: InodeId,
    root: InodeId,
    epoch: (usize, u64),
    access: AccessRequest,
    directory: bool,
}

impl DesktopHandle {
    /// Whether the opened object was a directory.
    pub fn is_directory(self) -> bool {
        self.directory
    }
}

/// File access for a single process family, using the logged-in identity.
/// The caller must supply the trusted desktop UID, never a process namespace ID.
pub struct DesktopFiles<'a> {
    fs: &'a mut MemoryVolume,
    uid: u32,
    root: InodeId,
}

// The mutable desktop adapter and read-only version observers must use
// the same login, literal names, parent traversal and ACL checks.
struct Home<'a> {
    fs: &'a MemoryVolume,
    uid: u32,
    root: InodeId,
}

impl<'a> Home<'a> {
    /// Bind to the active aliased home in constant space. Do not inherit an
    /// administrator's elevation or follow a substituted root directory.
    fn bind(fs: &'a MemoryVolume, uid: u32) -> Result<Self, FsError> {
        let session_uid = fs.session.map_or(1000, |session| session.uid);
        if uid != session_uid || uid < 1000 || uid == u32::MAX {
            return Err(FsError::PermissionDenied);
        }
        let top = InodeId(fs.superblock.root_inode);
        let homes = fs.lookup_child(top, "home")?.ok_or(FsError::NotFound)?;
        fs.require_access(top, uid, uid, AccessRequest::EXECUTE)?;
        fs.require_access(homes, uid, uid, AccessRequest::EXECUTE)?;
        let root = fs.lookup_child(homes, "user")?.ok_or(FsError::NotFound)?;
        let node = fs.node(root)?;
        if !node.metadata.is_directory()
            || node.parent != Some(homes)
            || fs
                .session
                .is_some_and(|s| s.homes != homes || s.active != root)
        {
            return Err(FsError::PermissionDenied);
        }
        Ok(Self { fs, uid, root })
    }

    /// Reject aliases and links even when the volume is in single-user mode.
    /// Files marked privileged can never become writable application data.
    fn metadata(&self, inode: InodeId, node: &MemoryNode) -> Result<InodeMetadata, FsError> {
        let m = node.metadata;
        if m.inode != inode {
            return Err(FsError::Corrupted);
        }
        if !matches!(
            node.data,
            MemoryNodeData::File(_) | MemoryNodeData::Directory(_)
        ) || self.fs.aliases.get(&inode).is_some_and(|a| !a.is_empty())
            || m.permissions.0 & 0o6000 != 0
            || node.capabilities != 0
            || node.inheritable_capabilities != 0
        {
            return Err(FsError::PermissionDenied);
        }
        Ok(self.present(m))
    }

    fn present(&self, mut m: InodeMetadata) -> InodeMetadata {
        // Before accounts are enabled the GUI and mirror create local files
        // with zero owner fields. Present those as the local desktop owner
        // only within the verified home, still applying mode bits and ACLs.
        if self.fs.session.is_none() && m.uid == 0 && m.gid == 0 {
            m.uid = self.uid;
            m.gid = self.uid;
        }
        m
    }

    fn authorize(&self, inode: InodeId, request: AccessRequest) -> Result<InodeMetadata, FsError> {
        let node = self.fs.node(inode)?;
        let m = self.metadata(inode, node)?;
        MemoryVolume::check_mode(node, m, self.uid, self.uid, request)?;
        Ok(m)
    }

    /// Check each directory before looking up its child. Only absolute,
    /// canonical names in the stable desktop mount are accepted.
    fn lookup(&self, path: &str, request: AccessRequest) -> Result<InodeMetadata, FsError> {
        let mut at = self.root;
        if path != HOME {
            let tail = path
                .strip_prefix("/home/user/")
                .ok_or(FsError::PermissionDenied)?;
            for name in tail.split('/') {
                self.name(at, name)?;
                if !self.authorize(at, AccessRequest::EXECUTE)?.is_directory() {
                    return Err(FsError::NotDirectory);
                }
                let next = self.fs.lookup_child(at, name)?.ok_or(FsError::NotFound)?;
                if self.fs.node(next)?.parent != Some(at) {
                    return Err(FsError::PermissionDenied);
                }
                at = next;
            }
        }
        self.authorize(at, request)
    }

    fn name(&self, parent: InodeId, name: &str) -> Result<(), FsError> {
        valid(name)?;
        // These are the desktop's own preferences and browser history,
        // not ordinary data of the launched application.
        if parent == self.root && reserved_name(name) {
            return Err(FsError::PermissionDenied);
        }
        Ok(())
    }
}

impl MemoryVolume {
    /// Check an owned literal entry as the active desktop user, without
    /// elevation. Enforce the same path and ACL rules as [DesktopFiles].
    /// The returned metadata conveys no authority over a later version.
    pub fn desktop_owned(
        &self,
        path: &str,
        request: AccessRequest,
    ) -> Result<InodeMetadata, FsError> {
        let uid = self.session.map_or(1000, |session| session.uid);
        let metadata = Home::bind(self, uid)?.lookup(path, request)?;
        if metadata.uid != uid {
            return Err(FsError::PermissionDenied);
        }
        Ok(metadata)
    }
}

impl<'a> DesktopFiles<'a> {
    /// Bind to the active aliased home in constant space. Do not inherit an
    /// administrator's elevation or follow a substituted root directory.
    pub fn bind(fs: &'a mut MemoryVolume, uid: u32) -> Result<Self, FsError> {
        let root = Home::bind(fs, uid)?.root;
        fs.collect_desktop_orphans();
        Ok(Self { fs, uid, root })
    }

    fn home(&self) -> Home<'_> {
        // Preserve a narrower directory selected by DesktopGrant.
        Home {
            fs: self.fs,
            uid: self.uid,
            root: self.root,
        }
    }

    /// Physical login identity. The caller may project it into a process
    /// namespace for display, never in the other direction for authorization.
    pub fn login_uid(&self) -> u32 {
        self.uid
    }

    fn metadata(&self, inode: InodeId, node: &MemoryNode) -> Result<InodeMetadata, FsError> {
        self.home().metadata(inode, node)
    }

    fn present(&self, m: InodeMetadata) -> InodeMetadata {
        self.home().present(m)
    }

    fn authorize(&self, inode: InodeId, request: AccessRequest) -> Result<InodeMetadata, FsError> {
        self.home().authorize(inode, request)
    }

    /// Check each directory before looking up its child. Only absolute,
    /// canonical names in the stable desktop mount are accepted.
    pub fn lookup(&self, path: &str, request: AccessRequest) -> Result<InodeMetadata, FsError> {
        self.home().lookup(path, request)
    }

    fn name(&self, parent: InodeId, name: &str) -> Result<(), FsError> {
        self.home().name(parent, name)
    }

    fn parent<'b>(&self, path: &'b str) -> Result<(InodeId, &'b str), FsError> {
        let (dir, name) = path.rsplit_once('/').ok_or(FsError::InvalidPath)?;
        let m = self.lookup(dir, AccessRequest::CREATE)?;
        self.name(m.inode, name)?;
        if !m.is_directory() {
            return Err(FsError::NotDirectory);
        }
        if m.permissions.0 & 0o1000 != 0 && m.uid != self.uid {
            return Err(FsError::PermissionDenied);
        }
        Ok((m.inode, name))
    }

    fn create(&mut self, path: &str, mode: u16, directory: bool) -> Result<InodeMetadata, FsError> {
        let (at, name) = self.parent(path)?;
        let parent = DirectoryHandle(self.fs.handle_for_inode(at));
        let bits = mode & 0o777;
        let permissions = InodePermissions(bits);
        let inode = if directory {
            self.fs
                .create_directory(
                    parent,
                    name,
                    DirectoryCreateOptions {
                        permissions,
                        mode: FileMode(0o040000 | bits as u32),
                        exclusive: true,
                        ..Default::default()
                    },
                )?
                .inode
        } else {
            self.fs
                .create_file(
                    parent,
                    name,
                    FileCreateOptions {
                        permissions,
                        mode: FileMode(0o100000 | bits as u32),
                        exclusive: true,
                        ..Default::default()
                    },
                )?
                .inode
        };
        let node = self.fs.node_mut(inode)?;
        node.metadata.uid = self.uid;
        node.metadata.gid = self.uid;
        Ok(node.metadata)
    }

    /// Make one directory with the caller's already-masked permissions.
    pub fn mkdir(&mut self, path: &str, mode: u16) -> Result<(), FsError> {
        self.create(path, mode, true).map(|_| ())
    }

    /// Publish an immutable file exclusively as this login, mode 0600.
    /// Never replace an existing name or copy a reviewed payload. Check
    /// quota and inherited ACLs before attaching bytes to the new inode.
    pub fn create_private_version(
        &mut self,
        path: &str,
        data: Arc<Vec<u8>>,
    ) -> Result<(), FsError> {
        let block_size = self.block_size();
        let required = (data.len() as u64).div_ceil(block_size.as_u64());
        if required > self.space().free_blocks {
            return Err(FsError::NoSpace);
        }
        let inode = self.create(path, 0o600, false)?.inode;
        if let Err(error) = self.authorize(inode, AccessRequest::READ_WRITE) {
            self.remove(path, false)?;
            return Err(error);
        }
        let node = self.fs.node_mut(inode)?;
        node.data = MemoryNodeData::File(FileData::Resident(data));
        MemoryVolume::update_file_blocks(node, block_size);
        Ok(())
    }

    /// Open an existing object or create a regular file. Check all requested
    /// rights and object types before any truncation or publication.
    pub fn open(
        &mut self,
        path: &str,
        access: AccessRequest,
        create: Option<u16>,
        exclusive: bool,
        truncate: bool,
        directory: bool,
    ) -> Result<DesktopHandle, FsError> {
        if access.execute || (truncate && !access.write) || (directory && create.is_some()) {
            return Err(FsError::PermissionDenied);
        }
        let m = match self.lookup(path, AccessRequest::NONE) {
            Ok(_) if create.is_some() && exclusive => return Err(FsError::AlreadyExists),
            Ok(m) => {
                if directory && !m.is_directory() {
                    return Err(FsError::NotDirectory);
                }
                if m.is_directory() && (access.write || create.is_some()) {
                    return Err(FsError::IsDirectory);
                }
                let granted = self.authorize(m.inode, access)?;
                if truncate {
                    self.fs.truncate_inode(granted.inode, 0)?;
                }
                granted
            }
            Err(FsError::NotFound) => self.create(path, create.ok_or(FsError::NotFound)?, false)?,
            Err(e) => return Err(e),
        };
        Ok(DesktopHandle {
            inode: m.inode,
            root: self.root,
            epoch: self.fs.desktop_epoch(),
            directory: m.is_directory(),
            access,
        })
    }

    /// Check the actual inode chain, including when a caller retained a handle
    /// across a rename or an old mount. Never reopen a name after replacement.
    pub fn stat(&self, file: DesktopHandle) -> Result<InodeMetadata, FsError> {
        self.checked_node(file).map(|(_, metadata)| metadata)
    }

    // Keep the checked leaf only during this immutable volume borrow.
    // Each new call validates the login, lineage and leaf policy again.
    fn checked_node(&self, file: DesktopHandle) -> Result<(&MemoryNode, InodeMetadata), FsError> {
        if file.epoch != self.fs.desktop_epoch() || file.root != self.root {
            return Err(FsError::InvalidHandle);
        }
        let leaf = self.fs.node(file.inode)?;
        let mut at = file.inode;
        let mut child = leaf;
        let mut remaining = self.fs.nodes.len();
        while at != self.root {
            at = child.parent.ok_or(FsError::PermissionDenied)?;
            // Reuse the visited node. A rename of this file or an ancestor
            // can cross the protected boundary after the original open.
            if at == self.root && child.desktop_names != 0 {
                return Err(FsError::PermissionDenied);
            }
            remaining = remaining.checked_sub(1).ok_or(FsError::Corrupted)?;
            if at != self.root {
                child = self.fs.node(at)?;
            }
        }
        Ok((leaf, self.metadata(file.inode, leaf)?))
    }

    /// Borrow directly from the current native inode, including changes
    /// through another open description.
    pub fn read(&self, file: DesktopHandle, start: u64, limit: usize) -> Result<&[u8], FsError> {
        if !file.access.read {
            return Err(FsError::InvalidHandle);
        }
        let (node, _) = self.checked_node(file)?;
        self.fs.read_node_range(node, start, limit)
    }

    /// Pin the current native bytes for a private memory mapping.
    pub fn version(&self, file: DesktopHandle) -> Result<Arc<Vec<u8>>, FsError> {
        if !file.access.read {
            return Err(FsError::InvalidHandle);
        }
        let (node, _) = self.checked_node(file)?;
        match &node.data {
            MemoryNodeData::File(data) => data.load(),
            _ => Err(FsError::IsDirectory),
        }
    }

    /// Write directly to the inode. None picks the current EOF atomically.
    pub fn write(
        &mut self,
        file: DesktopHandle,
        start: Option<u64>,
        bytes: &[u8],
    ) -> Result<u64, FsError> {
        if !file.access.write {
            return Err(FsError::InvalidHandle);
        }
        let size = self.stat(file)?.size_bytes;
        let at = start.unwrap_or(size);
        let end = at.checked_add(bytes.len() as u64).ok_or(FsError::NoSpace)?;
        if !bytes.is_empty() {
            self.fs.write_file_at(file.inode, at, bytes)?;
        }
        Ok(end)
    }

    /// Resize a writable regular file with zero-filled growth.
    pub fn resize(&mut self, file: DesktopHandle, size: u64) -> Result<(), FsError> {
        if !file.access.write {
            return Err(FsError::InvalidHandle);
        }
        self.stat(file)?;
        self.fs.resize_file_at(file.inode, size)
    }

    /// Flush using Orbita's regular file operation.
    pub fn flush(&mut self, file: DesktopHandle) -> Result<(), FsError> {
        self.stat(file)?;
        self.fs.flush_inode(file.inode)
    }

    /// Enumerate a directory using the caller's native directory handle.
    pub fn entries(&self, file: DesktopHandle) -> Result<Vec<DirectoryListingEntry>, FsError> {
        if !file.access.read {
            return Err(FsError::InvalidHandle);
        }
        self.stat(file)?;
        let mut listing = self
            .fs
            .list_inode(file.inode, DirectoryCursor(0), usize::MAX)?;
        listing.entries.retain_mut(|entry| {
            let Some(meta) = self.listed(file.inode, &entry.name, entry.inode) else {
                return false;
            };
            entry.metadata = meta;
            true
        });
        Ok(listing.entries)
    }

    /// Size of an allocation unit without walking the volume for free space.
    pub fn block_size(&self) -> BlockSize {
        self.fs.geometry.block_size
    }

    /// Report space on this volume. This walks filesystem metadata only when
    /// requested by the process. Opening an application never calls it.
    pub fn space(&self) -> VolumeSpaceStats {
        self.fs.space_stats()
    }

    /// Change ordinary owner permissions through an already resolved handle.
    /// Update ACL class entries together with the mode. Preserve named entries,
    /// the owning group behind a mask, and any default directory ACL.
    pub fn chmod(&mut self, file: DesktopHandle, mode: u16) -> Result<(), FsError> {
        let m = self.stat(file)?;
        if m.uid != self.uid || mode & !0o777 != 0 {
            return Err(FsError::PermissionDenied);
        }
        let node = self.fs.node_mut(m.inode)?;
        Self::set_mode(node, mode);
        Ok(())
    }

    fn set_mode(node: &mut MemoryNode, mode: u16) {
        let m = node.metadata;
        if let Some(acl) = node.acl.as_mut() {
            let masked = acl.iter().any(|e| e.tag == crate::ACL_MASK);
            for entry in acl {
                let shift = match entry.tag {
                    crate::ACL_USER_OBJ => 6,
                    crate::ACL_MASK => 3,
                    crate::ACL_GROUP_OBJ if !masked => 3,
                    crate::ACL_OTHER => 0,
                    _ => continue,
                };
                entry.permissions = ((mode >> shift) & 7) as u8;
            }
        }
        let bits = mode | (m.permissions.0 & 0o1000);
        node.metadata.permissions = InodePermissions(bits);
        node.metadata.mode = FileMode((m.mode.0 & !0o7777) | u32::from(bits));
    }

    /// Remove an entry of the expected type, never the mount point.
    pub fn remove(&mut self, path: &str, directory: bool) -> Result<(), FsError> {
        let (dir, name) = self.parent(path)?;
        let info = self.lookup(path, AccessRequest::NONE)?;
        if directory != info.is_directory() {
            return Err(if directory {
                FsError::NotDirectory
            } else {
                FsError::IsDirectory
            });
        }
        let parent = DirectoryHandle(self.fs.handle_for_inode(dir));
        self.fs.remove_entry(parent, name)
    }

    /// Rename within the same home under the native volume's replacement rules.
    pub fn rename(&mut self, old: &str, new: &str) -> Result<(), FsError> {
        let (old_parent, old_name) = self.parent(old)?;
        let (new_parent, new_name) = self.parent(new)?;
        let source = self.lookup(old, AccessRequest::NONE)?;
        match self.lookup(new, AccessRequest::NONE) {
            Ok(_) if new == old => return Ok(()),
            Err(FsError::NotFound) => {}
            Ok(_) => return Err(FsError::AlreadyExists),
            Err(e) => return Err(e),
        }
        self.fs.check_delete_share(source.inode)?;
        // Do not pass a checked name back through the shell path parser.
        // Its whitespace/alias rules could select a different directory.
        let src = DirectoryHandle(self.fs.handle_for_inode(old_parent));
        let dst = DirectoryHandle(self.fs.handle_for_inode(new_parent));
        self.fs.rename_entry(src, old_name, dst, new_name)
    }
}

fn valid(name: &str) -> Result<(), FsError> {
    if name == "." || name == ".." || name.contains('\0') {
        return Err(FsError::InvalidName);
    }
    validate_name(name)
}

mod lease;
pub use lease::DesktopDescription;
pub(super) use lease::Lease;
mod orphan;
pub(super) use orphan::Orphan;
mod replace;
mod scan;

#[cfg(test)]
mod allocation_tests;
#[cfg(test)]
mod tests;
