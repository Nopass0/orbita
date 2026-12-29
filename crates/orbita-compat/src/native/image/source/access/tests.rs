use super::*;
use alloc::vec;
use core::sync::atomic::{AtomicUsize, Ordering};
use orbita_fs::{BlockSize, FileSource, FsCapabilities, InodePermissions, VolumeId};

#[cfg(feature = "source-desktop-disk")]
mod compact;

const BIN: &str = "/programs/Tg";
const OWN: &str = "/home/user/Downloads/Telegram";
const SIZE: usize = 1024 * 1024 + 1;

struct Disk(AtomicUsize);
impl FileSource for Disk {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Ok(Arc::new(vec![0x5a; SIZE]))
    }
}

fn fixture() -> MemoryVolume {
    let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(4096), 4096, FsCapabilities {
        block_size: BlockSize(4096), features: &[],
    });
    fs.create_dir_all("/home/user/Downloads").unwrap();
    fs.create_dir_all("/programs").unwrap();
    fs
}

#[cfg(feature = "source-desktop-disk")]
#[test]
fn range_authority_is_the_exact_readable_inode_and_active_login() {
    struct Failed;
    impl FileSource for Failed {
        fn load(&self) -> Result<Arc<Vec<u8>>, FsError> { panic!() }
        fn range_len(&self) -> Option<usize> { Some(SIZE) }
        fn range_failed(&self) -> bool { true }
    }
    struct Fixed;
    impl FileSource for Fixed {
        fn load(&self) -> Result<Arc<Vec<u8>>, FsError> { panic!() }
        fn range_len(&self) -> Option<usize> { Some(SIZE) }
    }
    let mut fs = fixture();
    let install = |fs: &mut MemoryVolume, source: Arc<dyn FileSource>| {
        fs.install_source(BIN, SIZE, source).unwrap();
        fs.set_owner_path(BIN, 0, 0).unwrap();
        fs.set_permissions_path(BIN, InodePermissions(0o555)).unwrap();
    };
    install(&mut fs, Arc::new(Disk(AtomicUsize::new(0))));
    assert!(desktop_source(&mut fs, 1000, BIN).is_err());
    install(&mut fs, Arc::new(Failed));
    assert!(matches!(desktop_source(&mut fs, 1000, BIN), Err(FsError::Corrupted)));
    install(&mut fs, Arc::new(Fixed));
    let first = desktop_source(&mut fs, 1000, BIN).unwrap();
    assert!(Arc::ptr_eq(&first, &desktop_source(&mut fs, 1000, BIN).unwrap()));
    for uid in [0, 1001, u32::MAX] {
        assert!(desktop_source(&mut fs, uid, BIN).is_err());
    }
    fs.create_symlink_path("/programs/other", BIN).unwrap();
    for path in [OWN, "/programs/other", "/programs/../programs/Tg"] {
        assert!(desktop_source(&mut fs, 1000, path).is_err());
    }
    fs.set_permissions_path(BIN, InodePermissions(0o444)).unwrap();
    assert!(desktop_source(&mut fs, 1000, BIN).is_err());
    install(&mut fs, Arc::new(Fixed));
    assert!(!Arc::ptr_eq(&first, &desktop_source(&mut fs, 1000, BIN).unwrap()));
}

#[test]
fn mere_directory_lookup_never_reads_a_mounted_program() {
    let mut fs = fixture();
    let disk = Arc::new(Disk(AtomicUsize::new(0)));
    fs.install_source(BIN, SIZE, disk.clone()).unwrap();
    fs.set_owner_path(BIN, 0, 0).unwrap();
    fs.set_permissions_path(BIN, InodePermissions(0o444)).unwrap();
    fs.list_path("/programs").unwrap();
    assert!(desktop_file(&mut fs, 1000, BIN).is_err());
    fs.set_permissions_path(BIN, InodePermissions(0o555)).unwrap();
    for who in [0, 1, 1001, u32::MAX] {
        assert!(desktop_file(&mut fs, who, BIN).is_err());
    }
    fs.create_symlink_path("/programs/alias", BIN).unwrap();
    assert!(desktop_file(&mut fs, 1000, "/programs/alias").is_err());
    assert_eq!(disk.0.load(Ordering::Relaxed), 0);
    let first = desktop_file(&mut fs, 1000, BIN).unwrap();
    authorize_desktop(&mut fs, 1000, BIN, &first).unwrap();
    assert_eq!(disk.0.load(Ordering::Relaxed), 1);
    fs.set_owner_path(BIN, 1000, 1000).unwrap();
    assert!(authorize_desktop(&mut fs, 1000, BIN, &first).is_err());
    fs.set_owner_path(BIN, 0, 0).unwrap();
    fs.install_version(BIN, first.clone()).unwrap();
    assert!(authorize_desktop(&mut fs, 1000, BIN, &first).is_err());
}

#[test]
fn owned_home_file_needs_execution_and_an_unchanged_version() {
    let mut fs = fixture();
    let original = Arc::new(vec![0xa5; SIZE]);
    fs.install_version(OWN, original.clone()).unwrap();
    fs.set_owner_path(OWN, 1000, 1000).unwrap();
    fs.set_permissions_path(OWN, InodePermissions(0o600)).unwrap();
    assert!(desktop_file(&mut fs, 1000, OWN).is_err());
    fs.set_permissions_path(OWN, InodePermissions(0o700)).unwrap();
    authorize_desktop(&mut fs, 1000, OWN, &original).unwrap();
    fs.install_version(OWN, Arc::new((*original).clone())).unwrap();
    assert!(authorize_desktop(&mut fs, 1000, OWN, &original).is_err());
    fs.set_owner_path(OWN, 1001, 1001).unwrap();
    assert!(desktop_file(&mut fs, 1000, OWN).is_err());
}

#[test]
fn refuse_unbounded_or_shadow_paths() {
    assert!(mounted_program("/programs/Telegram"));
    for path in ["telegram", "/programs", "/programs/", "/programs/../Telegram",
                 "/programs/dir/file", "/programs/old.OrBiMg", "/programs/elf",
                 "/programs/v8-engine", "/programs/./file", "/programs/Te\0legram"] {
        assert!(!mounted_program(path));
    }
    let mut fs = fixture();
    let disk = Arc::new(Disk(AtomicUsize::new(0)));
    fs.install_source(BIN, 65536, disk.clone()).unwrap();
    fs.set_owner_path(BIN, 0, 0).unwrap();
    fs.set_permissions_path(BIN, InodePermissions(0o555)).unwrap();
    assert!(desktop_file(&mut fs, 1000, BIN).is_err());
    assert_eq!(disk.0.load(Ordering::Relaxed), 0);
}
