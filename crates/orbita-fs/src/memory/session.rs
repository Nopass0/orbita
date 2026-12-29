//! The GUI exposes a stable `/home/user` mount to built-ins, the shell and
//! native programs. Its backing directory has a permanent on-disk name.
//! The mirror must always see all physical names, including inactive homes.
use super::*;
use alloc::format;

#[derive(Clone, Copy)]
pub(super) struct View {
    pub(super) homes: InodeId,
    pub(super) active: InodeId,
    pub(super) uid: u32,
    elevated: bool,
}

impl MemoryVolume {
    /// Opaque identity for pending GUI writes. A fresh volume or a successful
    /// sign-in invalidates old work, even when returning to the same user.
    pub fn desktop_epoch(&self) -> (usize, u64) {
        (self.instance, self.session_epoch)
    }

    /// Activate a verified desktop identity. UID 1000 adopts the existing
    /// `/home/user`. Every secondary account owns a distinct, nonzero key.
    /// The kernel calls this after checking credentials, never on a path or
    /// UID supplied by an application. Existing data is neither moved nor
    /// erased. A failed switch keeps the previous view active.
    pub fn select_desktop_home(
        &mut self,
        uid: u32,
        home: [u8; 16],
        elevated: bool,
    ) -> Result<(), FsError> {
        if uid < 1000 || uid == u32::MAX || (uid == 1000) != (home == [0; 16]) {
            return Err(FsError::InvalidPath);
        }
        let previous = self.session.take();
        let result = self.prepare_home(uid, home, elevated);
        match result {
            Ok(view) => {
                self.session = Some(view);
                self.watched.clear();
                self.desktop_orphans.clear();
                self.session_epoch = self.session_epoch.wrapping_add(1);
                if previous.is_none_or(|v| v.active != view.active) {
                    // Drop old handle mappings on an identity switch. Keep
                    // the absolute root handle reserved even if no handles
                    // have yet been allocated.
                    self.handles.clear();
                    self.next_handle = self.next_handle.max(self.superblock.root_inode + 1);
                }
                self.revision = self.revision.wrapping_add(1);
                Ok(())
            }
            Err(e) => {
                self.session = previous;
                Err(e)
            }
        }
    }

    /// Return to the unrestricted local workspace after the owner explicitly
    /// disables login with no secondary users. No files are deleted.
    pub fn leave_desktop_home(&mut self) {
        if self.session.take().is_some() {
            self.watched.clear();
            self.desktop_orphans.clear();
            self.session_epoch = self.session_epoch.wrapping_add(1);
            self.handles.clear();
            self.revision = self.revision.wrapping_add(1);
        }
    }

    fn prepare_home(&mut self, uid: u32, home: [u8; 16], elevated: bool) -> Result<View, FsError> {
        let name = if uid == 1000 {
            String::from("user")
        } else {
            format!(".orbita-{:032x}", u128::from_le_bytes(home))
        };
        // create_dir_all traverses real directories only. A symlink in
        // either component must never redirect a login.
        self.create_dir_all(&format!("/home/{name}"))?;
        let root = InodeId(self.superblock.root_inode);
        let homes = self.lookup_child(root, "home")?.ok_or(FsError::NotFound)?;
        let active = self.lookup_child(homes, &name)?.ok_or(FsError::NotFound)?;
        // OrbitaFS mirrors file contents. Re-establish the ownership of
        // restored inodes without following symbolic or cross-tree links.
        let mut stack = alloc::vec![active];
        while let Some(inode) = stack.pop() {
            let n = self.nodes.get_mut(&inode).ok_or(FsError::Corrupted)?;
            n.metadata.uid = uid;
            n.metadata.gid = uid;
            if inode == active {
                n.metadata.permissions = InodePermissions(0o700);
            }
            if let MemoryNodeData::Directory(children) = &n.data {
                let next = children.values().copied().collect::<Vec<_>>();
                for child in next {
                    if self.nodes.get(&child).and_then(|n| n.parent) == Some(inode) {
                        stack.push(child);
                    }
                }
            }
        }
        Ok(View {
            homes,
            active,
            uid,
            elevated,
        })
    }

    /// Change the effective write permission for the current session.
    /// This avoids a full walk of the home when root access expires.
    pub fn desktop_elevation(&mut self, elevated: bool) -> Result<(), FsError> {
        let view = self.session.as_mut().ok_or(FsError::PermissionDenied)?;
        view.elevated = elevated;
        Ok(())
    }

    pub(crate) fn has_home_view(&self) -> bool {
        self.session.is_some()
    }

    pub(crate) fn with_physical_homes<T>(&mut self, read: impl FnOnce(&Self) -> T) -> T {
        // The exclusive borrow covers the brief mirror pass. Keep the
        // public API read-only and restore even on a host-side unwind.
        struct Restore<'a>(&'a mut MemoryVolume, Option<View>);
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                self.0.session = self.1;
            }
        }
        let view = self.session.take();
        let guard = Restore(self, view);
        read(guard.0)
    }

    // Check the resolved inode chain, never a string prefix. Both symlink
    // traversal and writes via descriptors end up here. A second name
    // outside the home must not make a system file writable through its
    // home alias or expose private data in another profile.
    pub(super) fn session_access(&self, inode: InodeId, write: bool) -> Result<(), FsError> {
        let Some(view) = self.session else {
            return Ok(());
        };
        self.check_path(view, inode, write)?;
        if let Some(parents) = self.aliases.get(&inode) {
            for &parent in parents {
                self.check_path(view, parent, write)?;
            }
        }
        Ok(())
    }

    fn check_path(&self, view: View, inode: InodeId, write: bool) -> Result<(), FsError> {
        if write && inode == view.homes {
            return Err(FsError::PermissionDenied);
        }
        let mut current = inode;
        let mut left = self.nodes.len();
        while current.0 != self.superblock.root_inode {
            if current == view.active {
                return Ok(());
            }
            let n = self.nodes.get(&current).ok_or(FsError::NotFound)?;
            let parent = n.parent.ok_or(FsError::Corrupted)?;
            if !view.elevated
                && parent.0 == self.superblock.root_inode
                && let Some(MemoryNode {
                    data: MemoryNodeData::Directory(children),
                    ..
                }) = self.nodes.get(&parent)
                && children.get("root") == Some(&current)
            {
                return Err(FsError::PermissionDenied);
            }
            current = parent;
            if current == view.homes {
                return Err(FsError::PermissionDenied);
            }
            left = left.checked_sub(1).ok_or(FsError::Corrupted)?;
        }
        if write && !view.elevated {
            return Err(FsError::PermissionDenied);
        }
        Ok(())
    }

    pub(super) fn session_privileged(&self) -> Result<(), FsError> {
        if self.session.is_some_and(|v| !v.elevated) {
            return Err(FsError::PermissionDenied);
        }
        Ok(())
    }

    pub(super) fn session_new_node(
        &self,
        parent: InodeId,
        node: &mut MemoryNode,
    ) -> Result<(), FsError> {
        if let Some(view) = self.session {
            self.session_access(parent, true)?;
            node.metadata.uid = if view.elevated { 0 } else { view.uid };
            node.metadata.gid = node.metadata.uid;
        }
        Ok(())
    }

    pub(super) fn session_listing(
        &self,
        view: View,
        start: usize,
        limit: usize,
    ) -> Result<DirectoryListing, FsError> {
        let mut result = DirectoryListing::empty();
        result.total_entries = Some(1);
        if start == 0 && limit > 0 {
            let meta = self.node(view.active)?.metadata;
            result.push(DirectoryListingEntry::new(
                "user".to_string(),
                view.active,
                DirectoryRecord::new(file_type_tag(meta.file_type), 4, checksum_name("user")),
                meta,
            ));
        }
        Ok(result)
    }
}

#[cfg(test)]
mod accounts {
    use super::*;

    fn setup() -> MemoryVolume {
        let mut fs = MemoryVolume::new(
            VolumeId(7),
            BlockSize(512),
            256,
            FsCapabilities {
                block_size: BlockSize(512),
                features: &[],
            },
        );
        for dir in ["/home/user", "/root", "/etc"] {
            fs.create_dir_all(dir).unwrap();
        }
        fs.replace_file_path("/home/user/notes", b"owner").unwrap();
        fs.replace_file_path("/etc/config", b"system").unwrap();
        fs.replace_file_path("/root/notes", b"root only").unwrap();
        fs.select_desktop_home(1000, [0; 16], false).unwrap();
        fs
    }

    #[test]
    fn home_is_an_alias_and_old_inode_access_is_revoked() {
        let mut fs = setup();
        let old = fs.stat_path("/home/user/notes").unwrap();
        assert_eq!(old.uid, 1000);
        fs.select_desktop_home(1001, [1; 16], false).unwrap();
        assert_eq!(
            fs.regular_file_range(old.inode, 0, 16),
            Err(FsError::PermissionDenied)
        );
        assert_eq!(
            fs.read_file_path("/home/user/notes"),
            Err(FsError::NotFound)
        );
        fs.create_dir_all("/home/user/docs").unwrap();
        fs.replace_file_path("/home/user/docs/notes", b"second")
            .unwrap();
        fs.create_symlink_path("/home/user/link", "docs/notes")
            .unwrap();
        assert_eq!(fs.read_file_path("/home/user/link").unwrap(), b"second");
        fs.replace_file_path("/home/user/link", b"ok").unwrap();
        assert_eq!(fs.read_file_path("/home/user/docs/notes").unwrap(), b"ok");
        assert_eq!(fs.stat_path("/home/user/link").unwrap().uid, 1001);
        assert_eq!(fs.list_path("/home").unwrap().entries[0].name, "user");
        assert_eq!(fs.list_path("/home").unwrap().entries.len(), 1);
        fs.select_desktop_home(1000, [0; 16], false).unwrap();
        assert_eq!(fs.read_file_path("/home/user/notes").unwrap(), b"owner");
        assert_eq!(
            fs.read_file_path("/home/.orbita-01010101010101010101010101010101/docs/notes"),
            Err(FsError::PermissionDenied)
        );
        fs.leave_desktop_home();
        assert_eq!(fs.list_path("/home").unwrap().entries.len(), 2);
    }

    #[test]
    fn denied_operations_never_detach_or_truncate_files() {
        let mut fs = setup();
        let old = fs.stat_path("/home/user/notes").unwrap().inode;
        fs.create_symlink_path("/home/user/protected", "/etc/config")
            .unwrap();
        let initial_inodes = fs.nodes.len();
        let denied = Err(FsError::PermissionDenied);
        assert_eq!(fs.rename_path("/home/user/notes", "/etc/notes"), denied);
        assert_eq!(fs.rename_path("/etc/config", "/home/user/config"), denied);
        assert_eq!(fs.rename_path("/home", "/home/user/old"), denied);
        assert_eq!(fs.create_dir_all("/etc/dir"), denied);
        assert_eq!(
            fs.create_symlink_path("/etc/symlink", "/home/user/notes"),
            denied
        );
        assert_eq!(
            fs.create_hard_link_path("/etc/config", "/home/user/root"),
            denied
        );
        assert_eq!(
            fs.replace_file_path("/home/user/protected", b"other"),
            denied
        );
        assert_eq!(fs.replace_file_path("/etc/config", b"other"), denied);
        assert_eq!(fs.create_file_path("/etc/config", b"other"), denied);
        assert_eq!(fs.remove_path("/etc/config"), denied);
        assert_eq!(fs.set_owner_inode(old, 0, 0), denied);
        assert_eq!(
            fs.set_permissions_inode(old, InodePermissions(0o4755)),
            denied
        );
        assert_eq!(fs.set_capabilities_path("/home/user/notes", 1), denied);
        assert_eq!(
            fs.read_file_path("/root/notes"),
            Err(FsError::PermissionDenied)
        );
        assert_eq!(fs.read_file_path("/etc/config").unwrap(), b"system");
        assert_eq!(fs.read_file_path("/home/user/notes").unwrap(), b"owner");
        assert!(
            fs.list_path("/")
                .unwrap()
                .entries
                .iter()
                .all(|e| e.name != "root")
        );
        assert_eq!(fs.nodes.len(), initial_inodes);
        fs.desktop_elevation(true).unwrap();
        assert_eq!(fs.read_file_path("/root/notes").unwrap(), b"root only");
        fs.replace_file_path("/etc/config", b"changed").unwrap();
        assert_eq!(fs.rename_path("/home", "/other"), denied);
        fs.desktop_elevation(false).unwrap();
        assert_eq!(fs.read_file_path("/etc/config").unwrap(), b"changed");
        assert_eq!(fs.replace_file_path("/etc/config", b"wrong"), denied);
    }

    #[test]
    fn hard_links_preserve_restrictions_across_parent_moves_and_unlinks() {
        let mut fs = setup();
        fs.create_dir_all("/home/user/work").unwrap();
        fs.create_dir_all("/home/user/save").unwrap();
        fs.rename_path("/home/user/notes", "/home/user/work/main")
            .unwrap();
        fs.create_hard_link_path("/home/user/work/main", "/home/user/copy")
            .unwrap();
        fs.create_hard_link_path("/home/user/work/main", "/home/user/spare")
            .unwrap();
        fs.rename_path("/home/user/copy", "/home/user/save/copy")
            .unwrap();
        fs.remove_path("/home/user/work/main").unwrap();
        fs.remove_path("/home/user/work").unwrap();
        fs.remove_path("/home/user/spare").unwrap();
        assert_eq!(fs.read_file_path("/home/user/save/copy").unwrap(), b"owner");

        fs.desktop_elevation(true).unwrap();
        fs.create_hard_link_path("/home/user/save/copy", "/etc/secondary")
            .unwrap();
        fs.desktop_elevation(false).unwrap();
        let denied = Err(FsError::PermissionDenied);
        assert_eq!(
            fs.replace_file_path("/home/user/save/copy", b"changed"),
            denied
        );
        assert_eq!(fs.replace_file_path("/etc/secondary", b"changed"), denied);
        fs.select_desktop_home(1001, [1; 16], true).unwrap();
        assert_eq!(
            fs.read_file_path("/etc/secondary"),
            Err(FsError::PermissionDenied)
        );
        fs.select_desktop_home(1000, [0; 16], true).unwrap();
        fs.remove_path("/etc/secondary").unwrap();
        fs.desktop_elevation(false).unwrap();
        fs.replace_file_path("/home/user/save/copy", b"mine")
            .unwrap();
        fs.remove_path("/home/user/save/copy").unwrap();
        assert!(fs.aliases.is_empty());
    }

    #[test]
    fn malformed_home_and_failed_switch_keep_previous_access() {
        let mut fs = setup();
        fs.leave_desktop_home();
        let key = "/home/.orbita-02020202020202020202020202020202";
        fs.create_symlink_path(key, "/root").unwrap();
        fs.select_desktop_home(1000, [0; 16], false).unwrap();
        for uid in [0, 25, 999, 1000, 1002, u32::MAX] {
            assert!(fs.select_desktop_home(uid, [2; 16], false).is_err());
        }
        assert!(fs.select_desktop_home(1002, [0; 16], false).is_err());
        assert_eq!(fs.read_file_path("/home/user/notes").unwrap(), b"owner");
        assert_eq!(
            fs.read_file_path("/root/notes"),
            Err(FsError::PermissionDenied)
        );
    }
}
