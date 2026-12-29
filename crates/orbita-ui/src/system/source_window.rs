//! One explicit Files selection. Holding a selection cannot keep a replaced
//! file's payload alive, start a reader, or authorize a later login.
use alloc::{
    string::String,
    sync::{Arc, Weak},
    vec::Vec,
};
use orbita_abi::image::command::delivery_name;
use orbita_compat::native::image::source;
use orbita_fs::{AccessRequest, DesktopFiles, FsError, InodeId, MemoryVolume};

fn authorize(fs: &mut MemoryVolume, uid: u32, path: &str, bytes: &Arc<Vec<u8>>) -> Result<(), FsError> {
    #[cfg(feature = "source-desktop")]
    if bytes.len() > orbita_compat::MAX_FILE {
        return source::authorize_desktop(fs, uid, path, bytes);
    }
    source::authorize(fs, uid, path, bytes)
}

mod folder;
pub use folder::Folder;

/// The user-visible failure class, independent of kernel diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The selection no longer designates the same file and login.
    Changed,
    /// The desktop owner is not allowed to run this file.
    Access,
    /// The application or one of its required components was refused.
    Unavailable,
}

/// Not a grant. Only a matching, freshly authorized version may go to the
/// ordinary source loader. No desktop-wide file lookup during list or hover.
pub struct Selection {
    path: String,
    uid: u32,
    epoch: (usize, u64),
    inode: InodeId,
    version: Option<Weak<Vec<u8>>>,
    pub(crate) failure: Option<Failure>,
}

impl Selection {
    /// Select only a literal, readable, local file. The four-byte signature
    /// routes the gesture. Only the isolated reader interprets the source.
    pub fn capture(fs: &mut MemoryVolume, uid: u32, path: &str) -> Option<Self> {
        let name = path.strip_prefix("/home/user/")?.rsplit('/').next()?;
        if name.contains('.') || !delivery_name(name) {
            return None;
        }
        let meta = fs.metadata_literal_file(path).ok()?;
        // The registered name is never used as a fallback for a file.
        if name.eq_ignore_ascii_case("telegram")
            && (!cfg!(feature = "source-desktop") || meta.size_bytes <= orbita_compat::MAX_FILE as u64)
        {
            return None;
        }
        if !matches!(fs.file_source(path), Err(FsError::Unsupported)) {
            return None;
        }
        DesktopFiles::bind(fs, uid)
            .ok()?
            .lookup(path, AccessRequest::READ)
            .ok()?;
        let bytes = fs.file_version(path).ok()?;
        if !bytes.starts_with(b"\x7fELF") {
            return None;
        }
        let version = authorize(fs, uid, path, &bytes)
            .ok()
            .map(|()| Arc::downgrade(&bytes));
        Some(Self {
            path: path.into(),
            uid,
            epoch: fs.desktop_epoch(),
            inode: meta.inode,
            failure: version.is_none().then_some(Failure::Access),
            version,
        })
    }

    /// Never apply a selection to another row after a directory change.
    pub fn matches(&self, path: &str) -> bool {
        self.path == path
    }

    /// A denied selection may display a message, never an executable action.
    pub fn permitted(&self) -> bool {
        self.version.is_some()
    }

    /// Recheck the first-click selection on every activation. Replacement bytes do
    /// not count as the selected version, even at the original path.
    pub fn resolve(
        &self,
        fs: &mut MemoryVolume,
        uid: u32,
        path: &str,
    ) -> Result<Arc<Vec<u8>>, Failure> {
        if !self.matches(path) || self.uid != uid || self.epoch != fs.desktop_epoch() {
            return Err(Failure::Changed);
        }
        let selected = self
            .version
            .as_ref()
            .ok_or(Failure::Access)?
            .upgrade()
            .ok_or(Failure::Changed)?;
        if fs.metadata_literal_file(path).map(|m| m.inode) != Ok(self.inode)
            || !matches!(fs.file_source(path), Err(FsError::Unsupported))
        {
            return Err(Failure::Changed);
        }
        let active = fs.file_version(path).map_err(|_| Failure::Changed)?;
        if !Arc::ptr_eq(&selected, &active) {
            return Err(Failure::Changed);
        }
        authorize(fs, uid, path, &active).map_err(|_| Failure::Access)?;
        Ok(active)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbita_fs::{BlockSize, FileSource, FsCapabilities, InodePermissions, VolumeId};

    const FILE: &str = "/home/user/dir with $/weston-simple-shm";
    const ELF: &[u8] = include_bytes!("../../../orbita-compat/tests/examples/hello.elf");

    fn fixture() -> MemoryVolume {
        let mut fs = MemoryVolume::new(
            VolumeId(1),
            BlockSize(512),
            8192,
            FsCapabilities {
                block_size: BlockSize(512),
                features: &[],
            },
        );
        fs.create_dir_all("/home/user/dir with $").unwrap();
        fs.create_file_path(FILE, ELF).unwrap();
        fs.set_permissions_path(FILE, InodePermissions(0o700))
            .unwrap();
        fs
    }

    #[test]
    #[cfg(feature = "source-desktop")]
    fn large_home_program_is_pinned_and_rechecked_without_requesting_registered_rights() {
        let mut fs = fixture();
        let mut data = alloc::vec![0; orbita_compat::MAX_FILE + 8];
        data[..4].copy_from_slice(&ELF[..4]);
        let version = Arc::new(data);
        let path = "/home/user/Telegram";
        fs.install_version(path, version.clone()).unwrap();
        fs.set_permissions_path(path, InodePermissions(0o700)).unwrap();
        let selected = Selection::capture(&mut fs, 1000, path).unwrap();
        assert!(Arc::ptr_eq(&selected.resolve(&mut fs, 1000, path).unwrap(), &version));
        fs.set_permissions_path(path, InodePermissions(0o600)).unwrap();
        assert_eq!(selected.resolve(&mut fs, 1000, path).err(), Some(Failure::Access));
    }

    fn pick(fs: &mut MemoryVolume) -> Selection {
        Selection::capture(fs, 1000, FILE).unwrap()
    }

    #[test]
    fn literal_choice_binds_the_exact_version_and_releases_an_unlinked_body() {
        let mut fs = fixture();
        let first = fs.file_version(FILE).unwrap();
        let before = Arc::strong_count(&first);
        let choice = pick(&mut fs);
        assert!(choice.permitted());
        assert_eq!(before, Arc::strong_count(&first));
        let active = choice.resolve(&mut fs, 1000, FILE).unwrap();
        assert!(Arc::ptr_eq(&first, &active));
        let stale = pick(&mut fs);
        fs.install_version(FILE, Arc::new(ELF.to_vec())).unwrap();
        assert_eq!(stale.resolve(&mut fs, 1000, FILE), Err(Failure::Changed));
        let stale = pick(&mut fs);
        let weak = Arc::downgrade(&fs.file_version(FILE).unwrap());
        fs.install_version(FILE, first).unwrap();
        assert!(weak.upgrade().is_none());
        assert_eq!(stale.resolve(&mut fs, 1000, FILE), Err(Failure::Changed));
    }

    #[test]
    fn same_bytes_at_a_new_inode_or_a_new_login_do_not_count_as_a_selection() {
        let mut fs = fixture();
        let original = fs.file_version(FILE).unwrap();
        let choice = pick(&mut fs);
        fs.rename_path(FILE, "/home/user/moved").unwrap();
        fs.install_version(FILE, original).unwrap();
        fs.set_permissions_path(FILE, InodePermissions(0o700))
            .unwrap();
        assert_eq!(choice.resolve(&mut fs, 1000, FILE), Err(Failure::Changed));
        let choice = pick(&mut fs);
        fs.select_desktop_home(1000, [0; 16], false).unwrap();
        assert_eq!(choice.resolve(&mut fs, 1000, FILE), Err(Failure::Changed));
    }

    #[test]
    fn changed_path_identity_or_access_never_reaches_admission() {
        let mut fs = fixture();
        let choice = pick(&mut fs);
        assert!(!choice.matches("/home/user/other"));
        assert_eq!(
            choice.resolve(&mut fs, 1000, "/home/user/other"),
            Err(Failure::Changed)
        );
        assert_eq!(
            pick(&mut fs).resolve(&mut fs, 1001, FILE),
            Err(Failure::Changed)
        );
        let choice = pick(&mut fs);
        fs.set_permissions_path(FILE, InodePermissions(0o400))
            .unwrap();
        assert_eq!(choice.resolve(&mut fs, 1000, FILE), Err(Failure::Access));
        let denied = pick(&mut fs);
        assert!(!denied.permitted());
        fs.set_permissions_path(FILE, InodePermissions(0o700))
            .unwrap();
        assert_eq!(denied.resolve(&mut fs, 1000, FILE), Err(Failure::Access));
        let choice = pick(&mut fs);
        fs.set_owner_path(FILE, 1001, 1001).unwrap();
        fs.set_permissions_path(FILE, InodePermissions(0o777))
            .unwrap();
        assert_eq!(choice.resolve(&mut fs, 1000, FILE), Err(Failure::Access));
        assert!(!pick(&mut fs).permitted());
    }

    #[test]
    fn aliases_reserved_names_documents_and_deferred_files_are_never_executable_gestures() {
        struct Cold;
        impl FileSource for Cold {
            fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
                panic!("a file selection fetched a disk payload")
            }
        }
        let mut fs = fixture();
        assert!(Selection::capture(&mut fs, 0, FILE).is_none());
        assert!(Selection::capture(&mut fs, 1001, FILE).is_none());
        for name in [
            "telegram",
            "V8-engine",
            "elf",
            "evil.sh",
            "a.exe",
            "x.orbimg",
            ".hidden",
            "cat;id",
            "cat.txt",
        ] {
            let path = alloc::format!("/home/user/{name}");
            fs.create_file_path(&path, ELF).unwrap();
            fs.set_permissions_path(&path, InodePermissions(0o700))
                .unwrap();
            assert!(Selection::capture(&mut fs, 1000, &path).is_none());
        }
        fs.create_file_path("/home/user/plain", b"hello").unwrap();
        fs.install_source("/home/user/disk", ELF.len(), Arc::new(Cold))
            .unwrap();
        fs.create_symlink_path("/home/user/link", FILE).unwrap();
        fs.create_symlink_path("/home/user/folder", "/home/user/dir with $")
            .unwrap();
        for bad in [
            "/home/user/plain",
            "/home/user/link",
            "/home/user/disk",
            "/home/user/folder/weston-simple-shm",
            "/home/user/../user/dir with $/weston-simple-shm",
        ] {
            assert!(Selection::capture(&mut fs, 1000, bad).is_none());
        }
        let selected = pick(&mut fs);
        fs.create_hard_link_path(FILE, "/home/user/hard").unwrap();
        assert!(Selection::capture(&mut fs, 1000, FILE).is_none());
        assert_eq!(selected.resolve(&mut fs, 1000, FILE), Err(Failure::Changed));
    }
}
