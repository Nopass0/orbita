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

enum Version {
    Resident(Weak<Vec<u8>>),
    #[cfg(feature = "source-desktop-disk")]
    Mounted(Weak<dyn orbita_fs::FileSource>),
}

/// Not a grant. Only a matching, freshly authorized version may go to the
/// ordinary source loader. No desktop-wide file lookup during list or hover.
pub struct Selection {
    path: String,
    uid: u32,
    epoch: (usize, u64),
    inode: InodeId,
    version: Option<Version>,
    pub(crate) failure: Option<Failure>,
}

impl Selection {
    /// Select a literal file. Use metadata alone on the program volume.
    /// Only an explicit activation can send the file to the isolated reader.
    pub fn capture(fs: &mut MemoryVolume, uid: u32, path: &str) -> Option<Self> {
        #[cfg(feature = "source-desktop-disk")]
        if source::mounted_program(path) {
            let file = source::selected_source(fs, uid, path).ok()?;
            let meta = fs.metadata_literal_file(path).ok()?;
            return Some(Self {
                path: path.into(),
                uid,
                epoch: fs.desktop_epoch(),
                inode: meta.inode,
                version: Some(Version::Mounted(Arc::downgrade(&file))),
                failure: None,
            });
        }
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
            .map(|()| Version::Resident(Arc::downgrade(&bytes)));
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

    /// Match a visible row without allocating a path or consulting storage.
    pub(crate) fn matches_row(&self, directory: &str, name: &str) -> bool {
        self.path.rsplit_once('/') == Some((directory, name))
    }

    /// A denied selection may display a message, never an executable action.
    pub fn permitted(&self) -> bool {
        self.version.is_some()
    }

    fn same_object(&self, fs: &MemoryVolume, uid: u32, path: &str) -> Result<(), Failure> {
        if !self.matches(path) || self.uid != uid || self.epoch != fs.desktop_epoch()
            || fs.metadata_literal_file(path).map(|m| m.inode) != Ok(self.inode)
        {
            return Err(Failure::Changed);
        }
        Ok(())
    }

    /// True only for a checked, deferred program from the boot volume.
    #[cfg(feature = "source-desktop-disk")]
    pub fn mounted(&self) -> bool {
        matches!(self.version, Some(Version::Mounted(_)))
    }

    /// Recheck this particular file before handing the handle to the boot
    /// catalog. Boot must also recognize that handle, including on dispatch.
    #[cfg(feature = "source-desktop-disk")]
    pub fn resolve_mounted(
        &self, fs: &mut MemoryVolume, uid: u32, path: &str,
    ) -> Result<Arc<dyn orbita_fs::FileSource>, Failure> {
        self.same_object(fs, uid, path)?;
        let Some(Version::Mounted(version)) = &self.version else {
            return Err(Failure::Access);
        };
        let selected = version.upgrade().ok_or(Failure::Changed)?;
        let active = source::selected_source(fs, uid, path).map_err(|_| Failure::Access)?;
        if !Arc::ptr_eq(&selected, &active) {
            return Err(Failure::Changed);
        }
        Ok(active)
    }

    /// Revalidate the exact program and the optional folder from the same
    /// Files action. The offline dispatcher consumes the pair together.
    /// Neither check reads the program or confers a network permission.
    #[cfg(feature = "source-desktop-disk")]
    pub fn resolve_mounted_offline(
        &self,
        fs: &mut MemoryVolume,
        uid: u32,
        path: &str,
        folder: Option<Folder>,
    ) -> Result<(Arc<dyn orbita_fs::FileSource>, Option<orbita_fs::DesktopGrant>), Failure> {
        let source = self.resolve_mounted(fs, uid, path)?;
        let grant = folder.map(|choice| choice.grant(fs, uid)).transpose()?;
        Ok((source, grant))
    }

    /// Recheck the first-click selection on every activation. Replacement bytes do
    /// not count as the selected version, even at the original path.
    pub fn resolve(
        &self,
        fs: &mut MemoryVolume,
        uid: u32,
        path: &str,
    ) -> Result<Arc<Vec<u8>>, Failure> {
        self.same_object(fs, uid, path)?;
        let Some(Version::Resident(version)) = &self.version else {
            return Err(Failure::Access);
        };
        let selected = version.upgrade().ok_or(Failure::Changed)?;
        if !matches!(fs.file_source(path), Err(FsError::Unsupported)) {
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

    #[cfg(feature = "source-desktop-disk")]
    mod mounted {
        use super::*;
        use core::sync::atomic::{AtomicBool, Ordering::SeqCst};

        const PROGRAM: &str = "/programs/Telegram";
        const SIZE: usize = 1 << 20;

        #[derive(Default)]
        struct File(AtomicBool, Option<usize>);

        impl FileSource for File {
            fn range_len(&self) -> Option<usize> {
                Some(self.1.unwrap_or(SIZE))
            }
            fn range_failed(&self) -> bool {
                self.0.load(SeqCst)
            }
            fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
                panic!("opening a menu must not fetch a program")
            }
            fn read_at(&self, _: usize, _: &mut [u8]) -> Result<usize, FsError> {
                panic!("selection and activation only pass handles")
            }
        }

        fn install(fs: &mut MemoryVolume, source: Arc<File>) {
            fs.create_dir_all("/programs").unwrap();
            fs.install_source(PROGRAM, SIZE, source).unwrap();
            fs.set_owner_path(PROGRAM, 0, 0).unwrap();
            fs.set_permissions_path(PROGRAM, InodePermissions(0o555)).unwrap();
        }

        #[test]
        fn compact_original_and_renamed_copy_are_distinct_metadata_only_choices() {
            let mut fs = fixture();
            fs.create_dir_all("/programs").unwrap();
            let names = ["/programs/weston-simple-shm", "/programs/shm"];
            for path in names {
                let file = Arc::new(File(AtomicBool::new(false), Some(31328)));
                fs.install_source(path, 31328, file).unwrap();
                fs.set_owner_path(path, 0, 0).unwrap();
                fs.set_permissions_path(path, InodePermissions(0o555)).unwrap();
            }
            for (path, other) in [(names[0], names[1]), (names[1], names[0])] {
                let choice = Selection::capture(&mut fs, 1000, path).unwrap();
                assert!(choice.mounted() && choice.permitted());
                let selected = choice.resolve_mounted(&mut fs, 1000, path).unwrap();
                assert_eq!(selected.range_len(), Some(31328));
                assert!(Arc::ptr_eq(&selected, &fs.file_source(path).unwrap()));
                assert!(!Arc::ptr_eq(&selected, &fs.file_source(other).unwrap()));
                assert_eq!(choice.resolve_mounted(&mut fs, 1000, other).err(), Some(Failure::Changed));
            }
        }

        #[test]
        fn selecting_and_confirming_a_mounted_file_never_reads_it() {
            let mut fs = fixture();
            let file = Arc::new(File::default());
            install(&mut fs, file.clone());
            let checked = fs.file_source(PROGRAM).unwrap();
            let refs = Arc::strong_count(&checked);
            let choice = Selection::capture(&mut fs, 1000, PROGRAM).unwrap();
            assert!(choice.permitted() && choice.mounted());
            assert_eq!(Arc::strong_count(&checked), refs);
            assert_eq!(choice.resolve(&mut fs, 1000, PROGRAM).err(), Some(Failure::Access));
            let active = choice.resolve_mounted(&mut fs, 1000, PROGRAM).unwrap();
            assert!(Arc::ptr_eq(&active, &checked));
            for (who, path) in [(1000, "/programs/Other"), (1001, PROGRAM), (0, PROGRAM)] {
                assert_eq!(choice.resolve_mounted(&mut fs, who, path).err(), Some(Failure::Changed));
            }
            fs.set_permissions_path(PROGRAM, InodePermissions(0o444)).unwrap();
            assert_eq!(choice.resolve_mounted(&mut fs, 1000, PROGRAM).err(), Some(Failure::Access));
            assert!(Selection::capture(&mut fs, 1000, PROGRAM).is_none());
            fs.set_permissions_path(PROGRAM, InodePermissions(0o555)).unwrap();
            file.0.store(true, SeqCst);
            assert_eq!(choice.resolve_mounted(&mut fs, 1000, PROGRAM).err(), Some(Failure::Access));
            assert!(Selection::capture(&mut fs, 1000, PROGRAM).is_none());
        }

        #[test]
        fn a_mounted_selection_cannot_move_with_a_name_or_login() {
            let mut fs = fixture();
            let file = Arc::new(File::default());
            install(&mut fs, file.clone());
            let saved = fs.file_source(PROGRAM).unwrap();
            let choice = Selection::capture(&mut fs, 1000, PROGRAM).unwrap();
            install(&mut fs, file);
            assert_eq!(choice.resolve_mounted(&mut fs, 1000, PROGRAM).err(), Some(Failure::Changed));
            drop(saved);
            let choice = Selection::capture(&mut fs, 1000, PROGRAM).unwrap();
            fs.create_symlink_path("/programs/Alias", PROGRAM).unwrap();
            for bad in ["/programs/Alias", "/programs/../programs/Telegram", "/programs/Telegram.orbimg"] {
                assert!(Selection::capture(&mut fs, 1000, bad).is_none());
            }
            assert!(!pick(&mut fs).mounted());
            assert_eq!(pick(&mut fs).resolve_mounted(&mut fs, 1000, FILE).err(), Some(Failure::Access));
            fs.select_desktop_home(1000, [0; 16], false).unwrap();
            assert_eq!(choice.resolve_mounted(&mut fs, 1000, PROGRAM).err(), Some(Failure::Changed));
        }
    }

    #[test]
    fn program_row_matches_only_the_selected_parent_and_literal_basename() {
        let mut fs = fixture();
        let file = pick(&mut fs);
        let (parent, name) = FILE.rsplit_once('/').unwrap();
        assert!(file.matches_row(parent, name));
        assert!(!file.matches_row("/programs", name));
        assert!(!file.matches_row(parent, "other"));
        assert!(!file.matches_row("/home/user", "dir with $/weston-simple-shm"));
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
