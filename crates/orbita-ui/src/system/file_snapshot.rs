//! An immutable identity and a bounded, caller-owned prefix. A frame
//! never lends a filesystem reference to a worker or another thread.
use alloc::vec::Vec;

/// Stable identity for reading one regular file in bounded portions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FileSnapshot {
    inode: u64,
    generation: u64,
    len: u64,
    // A grant must not become valid again after leaving and re-entering
    // the same home, even if neither the path nor the bytes changed.
    session: Option<(usize, u64)>,
}

impl FileSnapshot {
    /// Use a non-repeating content generation and a stable inode number.
    pub const fn new(inode: u64, generation: u64, len: u64) -> Self {
        Self {
            inode,
            generation,
            len,
            session: None,
        }
    }

    /// File length when the snapshot was selected.
    pub fn size(&self) -> u64 {
        self.len
    }

    /// Select a regular file visible in the current session. Follow
    /// neither a symlink at the final component nor an unverified inode.
    #[cfg(feature = "system")]
    pub fn select(fs: &orbita_fs::MemoryVolume, path: &str) -> Option<Self> {
        let meta = fs.stat_path_nofollow(path).ok()?;
        meta.is_file().then_some(Self {
            inode: meta.inode.0,
            generation: meta.generation,
            len: meta.size_bytes,
            session: None,
        })
    }

    /// Select a literal path for an explicit, read-only external transfer.
    /// This reads only metadata. A new login or an alias in any component
    /// invalidates the offer.
    #[cfg(feature = "system")]
    pub fn share(fs: &orbita_fs::MemoryVolume, path: &str) -> Option<Self> {
        let meta = fs.metadata_literal_file(path).ok()?;
        Some(Self {
            session: Some(fs.desktop_epoch()),
            ..Self::new(meta.inode.0, meta.generation, meta.size_bytes)
        })
    }

    /// Pin a version for an explicit one-file transfer. Confirm the active
    /// user, ACLs and the exact original inode before reading any file data.
    /// The returned Arc is the filesystem's immutable version. The recipient
    /// receives neither a path capability nor a handle into this volume.
    #[cfg(feature = "system")]
    pub fn pin_shared(
        self,
        fs: &mut orbita_fs::MemoryVolume,
        uid: u32,
        path: &str,
    ) -> Option<alloc::sync::Arc<Vec<u8>>> {
        if self.session != Some(fs.desktop_epoch()) {
            return None;
        }
        let mut home = orbita_fs::DesktopFiles::bind(fs, uid).ok()?;
        let file = home
            .open(
                path,
                orbita_fs::AccessRequest::READ,
                None,
                false,
                false,
                false,
            )
            .ok()?;
        let m = home.stat(file).ok()?;
        if !m.is_file()
            || (m.inode.0, m.generation, m.size_bytes) != (self.inode, self.generation, self.len)
        {
            return None;
        }
        let version = home.version(file).ok()?;
        (version.len() as u64 == self.len).then_some(version)
    }

    /// Append the next bounded range. On a renamed, removed or modified
    /// file the destination is unchanged. No file handle is kept open.
    #[cfg(feature = "system")]
    pub fn append(
        self,
        fs: &orbita_fs::MemoryVolume,
        path: &str,
        dest: &mut Vec<u8>,
        maximum: usize,
    ) -> bool {
        let selected = if self.session.is_some() {
            Self::share(fs, path)
        } else {
            Self::select(fs, path)
        };
        if selected != Some(self) || maximum == 0 {
            return false;
        }
        let Some(remaining) = self.len.checked_sub(dest.len() as u64) else {
            return false;
        };
        let amount = remaining.min(maximum as u64) as usize;
        let Ok(chunk) =
            fs.regular_file_range(orbita_fs::InodeId(self.inode), dest.len() as u64, amount)
        else {
            return false;
        };
        if chunk.len() != amount || dest.try_reserve(amount).is_err() {
            return false;
        }
        dest.extend_from_slice(chunk);
        true
    }
}

/// Reasons a staged read cannot continue with the selected identity.
#[derive(Debug)]
pub(crate) enum ReadFault {
    Changed,
    Capacity,
}

impl FileSnapshot {
    /// Bound foreground copying work on desktop, x86 phone and ARM.
    pub(crate) const CHUNK: usize = 256 * 1024;

    /// A true result means the prefix now contains the entire file.
    /// The caller first validates against the corresponding codec size cap.
    pub(crate) fn read_step(
        self,
        sys: &dyn super::SystemPort,
        path: &str,
        output: &mut Vec<u8>,
    ) -> Result<bool, ReadFault> {
        self.read_step_bounded(sys, path, output, Self::CHUNK)
    }

    /// Foreground workflows can request smaller steps without changing the
    /// identity check or the upper bound used by background decoders.
    pub(crate) fn read_step_bounded(
        self,
        sys: &dyn super::SystemPort,
        path: &str,
        output: &mut Vec<u8>,
        maximum: usize,
    ) -> Result<bool, ReadFault> {
        let amount = maximum.min(Self::CHUNK);
        if amount == 0 {
            return Err(ReadFault::Capacity);
        }
        let len = usize::try_from(self.len).map_err(|_| ReadFault::Capacity)?;
        if output.is_empty() {
            output
                .try_reserve_exact(len)
                .map_err(|_| ReadFault::Capacity)?;
        }
        let end = output.len().saturating_add(amount).min(len);
        if sys.copy_file_chunk(path, self, output, amount) && output.len() == end {
            Ok(end == len)
        } else {
            Err(ReadFault::Changed)
        }
    }
}

#[cfg(all(test, feature = "system"))]
#[test]
fn named_acl_mask_and_parent_search_are_rechecked_at_document_approval() {
    use crate::system::ShellPort;
    use orbita_fs::{ACL_GROUP_OBJ, ACL_MASK, ACL_OTHER, ACL_USER, ACL_USER_OBJ, AclEntry};
    let mut port = ShellPort::demo("VM", "CPU");
    let fs = &mut port.fs;
    let dir = "/home/user/Shared";
    let path = "/home/user/Shared/input.txt";
    fs.create_dir_all(dir).unwrap();
    fs.replace_file_path(path, b"chosen").unwrap();
    fs.set_owner_path(path, 2000, 2000).unwrap();
    let acl = |mask| {
        [
            AclEntry::new(ACL_USER_OBJ, 0, 6),
            AclEntry::new(ACL_USER, 1000, 4),
            AclEntry::new(ACL_GROUP_OBJ, 0, 0),
            AclEntry::new(ACL_MASK, 0, mask),
            // A named user must never fall back to these world-readable bits.
            AclEntry::new(ACL_OTHER, 0, 4),
        ]
    };
    fs.set_acl_path(path, &acl(0)).unwrap();
    let denied = FileSnapshot::share(fs, path).unwrap();
    assert!(denied.pin_shared(fs, 1000, path).is_none());
    fs.set_acl_path(path, &acl(4)).unwrap();
    let allowed = FileSnapshot::share(fs, path).unwrap();
    assert_eq!(
        allowed.pin_shared(fs, 1000, path).unwrap().as_slice(),
        b"chosen"
    );
    fs.set_acl_path(
        dir,
        &[
            AclEntry::new(ACL_USER_OBJ, 0, 6),
            AclEntry::new(ACL_GROUP_OBJ, 0, 0),
            AclEntry::new(ACL_OTHER, 0, 0),
        ],
    )
    .unwrap();
    // File data, owner and its own ACL are intact. Withdrawing search on
    // a parent between drag and Run must still invalidate access.
    assert!(allowed.pin_shared(fs, 1000, path).is_none());
}

#[cfg(all(test, feature = "system"))]
#[test]
fn sharing_pins_only_the_approved_version_and_rechecks_owner_and_permissions() {
    use crate::system::ShellPort;
    use alloc::sync::Arc;
    use orbita_fs::InodePermissions;
    let mut port = ShellPort::demo("VM", "CPU");
    let fs = &mut port.fs;
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    let path = "/home/user/book.txt";
    let original = Arc::new(alloc::vec![42; 128 * 1024]);
    fs.install_version(path, original.clone()).unwrap();
    let share = FileSnapshot::share(fs, path).unwrap();
    assert!(
        FileSnapshot::select(fs, path)
            .unwrap()
            .pin_shared(fs, 1000, path)
            .is_none()
    );
    assert!(share.pin_shared(fs, 1001, path).is_none());
    let pinned = share.pin_shared(fs, 1000, path).unwrap();
    assert!(Arc::ptr_eq(&original, &pinned));
    fs.replace_file_path(path, &alloc::vec![43; original.len()])
        .unwrap();
    assert!(share.pin_shared(fs, 1000, path).is_none());
    assert_eq!(pinned.as_ref(), original.as_ref());
    fs.set_permissions_path(path, InodePermissions(0)).unwrap();
    assert!(
        FileSnapshot::share(fs, path)
            .unwrap()
            .pin_shared(fs, 1000, path)
            .is_none()
    );
    fs.set_permissions_path(path, InodePermissions(0o600))
        .unwrap();
    let fresh = FileSnapshot::share(fs, path).unwrap();
    assert!(fresh.pin_shared(fs, 1000, path).is_some());
    fs.create_hard_link_path(path, "/home/user/alias.txt")
        .unwrap();
    assert!(fresh.pin_shared(fs, 1000, path).is_none());
    fs.remove_path("/home/user/alias.txt").unwrap();
    let fresh = FileSnapshot::share(fs, path).unwrap();
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    assert!(fresh.pin_shared(fs, 1000, path).is_none());
}

#[cfg(all(test, feature = "system"))]
#[test]
fn android_share_cannot_resume_after_returning_to_the_same_home() {
    use crate::system::ShellPort;
    let mut port = ShellPort::demo("VM", "CPU");
    let fs = &mut port.fs;
    let path = "/home/user/selected.txt";
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    fs.replace_file_path(path, b"abcdef").unwrap();
    let offer = FileSnapshot::share(fs, path).unwrap();
    let mut data = Vec::new();
    assert!(offer.append(fs, path, &mut data, 3));
    fs.select_desktop_home(1001, [1; 16], false).unwrap();
    fs.replace_file_path(path, b"second").unwrap();
    assert!(!offer.append(fs, path, &mut data, 3));
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    assert!(!offer.append(fs, path, &mut data, 3));
    assert_eq!(data, b"abc");
    let fresh = FileSnapshot::share(fs, path).unwrap();
    assert_ne!(offer, fresh);
    data.clear();
    assert!(fresh.append(fs, path, &mut data, 6));
    assert_eq!(data, b"abcdef");
}

#[cfg(all(test, feature = "system"))]
#[test]
fn android_sharing_refuses_parent_links_final_links_and_two_names() {
    use orbita_fs::{BlockSize, FsCapabilities, MemoryVolume, VolumeId};
    let block = BlockSize(4096);
    let mut fs = MemoryVolume::new(
        VolumeId(1),
        block,
        4096,
        FsCapabilities {
            block_size: block,
            features: &[],
        },
    );
    fs.create_dir_all("/home/user/notes").unwrap();
    let path = "/home/user/notes/mine.txt";
    fs.replace_file_path(path, b"data").unwrap();
    assert_eq!(FileSnapshot::share(&fs, path).unwrap().size(), 4);
    fs.create_symlink_path("/home/user/alias", "/home/user/notes")
        .unwrap();
    assert!(FileSnapshot::share(&fs, "/home/user/alias/mine.txt").is_none());
    fs.create_symlink_path("/home/user/alias.txt", path)
        .unwrap();
    assert!(FileSnapshot::share(&fs, "/home/user/alias.txt").is_none());
    fs.create_hard_link_path(path, "/home/user/second.txt")
        .unwrap();
    assert!(FileSnapshot::share(&fs, path).is_none());
}
