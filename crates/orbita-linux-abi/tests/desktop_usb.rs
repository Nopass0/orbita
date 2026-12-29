//! Exercise the kernel USB catalog on the host, including its real FAT
//! reader and immutable file handles. No controller or firmware required.
#![cfg(all(
    feature = "source-desktop-disk",
    feature = "source-desktop-volume",
    not(any(feature = "parallel-quantum", feature = "tools", target_os = "orbita"))
))]

extern crate alloc;
extern crate self as orbita_platform;

use medium::{Fixture, SIZE, stage};
use orbita_compat::native::image::source::{MAX_DESKTOP_FILE, desktop_source, mounted_program};
use orbita_fs::{BlockSize, FsCapabilities, FsError, InodePermissions, MemoryVolume, VolumeId};
use orbita_linux_abi::VOLUME_BYTES;
use std::{
    fs::File,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
};

#[path = "desktop_usb/medium.rs"]
mod medium;
// The included source also names kernel-only Cargo features.
#[allow(unexpected_cfgs)]
#[path = "../../orbita-kernel/src/boot/packages/desktop/usb.rs"]
mod usb;

#[cfg(feature = "source-desktop-index")]
#[path = "../../orbita-kernel/src/boot/packages/desktop/index.rs"]
mod index;
#[cfg(feature = "source-desktop-index")]
use orbita_linux_abi::ARCHIVE_INDEX_BYTES;
#[cfg(feature = "source-desktop-index")]
const INDEX: &str = "/system/desktop.idx";

const LIBRARIES: &str = "/system/desktop.tar";
const FIRST: &str = "/programs/AURORA";
const SECOND: &str = "/programs/VIEWER";
static LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());
static FREE: AtomicUsize = AtomicUsize::new(0);

fn log_record_fmt(args: std::fmt::Arguments<'_>) {
    LOG.lock().unwrap().push(args.to_string());
}

mod live {
    pub(crate) mod session {
        pub(crate) mod readonly {
            pub(crate) use crate::medium::{Partition, open};
        }
    }
}

mod abi {
    pub mod foreign {
        pub mod source {
            pub fn micros() -> u64 {
                0
            }
        }
    }
}

struct Allocator;
struct Stats {
    free_bytes: usize,
}
static ALLOCATOR: Allocator = Allocator;
impl Allocator {
    fn stats(&self) -> Stats {
        Stats {
            free_bytes: FREE.load(SeqCst),
        }
    }
}

fn volume() -> MemoryVolume {
    let block_size = BlockSize(4096);
    let mut volume = MemoryVolume::new(
        VolumeId(1),
        block_size,
        262_144,
        FsCapabilities {
            block_size,
            features: &[],
        },
    );
    volume.create_dir_all("/home/user").unwrap();
    volume
}

fn refused_catalogs() {
    for kind in [
        Fixture::LibraryCollision,
        #[cfg(feature = "source-desktop-index")]
        Fixture::MissingIndex,
        #[cfg(feature = "source-desktop-index")]
        Fixture::DuplicateIndex,
        #[cfg(feature = "source-desktop-index")]
        Fixture::ShortIndex,
        #[cfg(feature = "source-desktop-index")]
        Fixture::SharedIndex,
        Fixture::ProgramCollision,
        Fixture::WrongLength,
        Fixture::NoPrograms,
        Fixture::Unreadable,
    ] {
        let (traffic, mount) = stage(kind, None);
        let mut fs = volume();
        assert!(usb::attach(&mut fs).is_err());
        assert!(!mount.is_live());
        assert_eq!(traffic.payload(), [0; 3]);
        for path in [FIRST, SECOND, LIBRARIES] {
            assert!(fs.stat_path_nofollow(path).is_err());
        }
    }
    // The sorted second destination already exists. Keep the original
    // link, and roll back both files installed before the collision.
    let mut fs = volume();
    fs.create_dir_all("/programs").unwrap();
    fs.create_symlink_path(SECOND, "/home/user/link").unwrap();
    let (traffic, mount) = stage(Fixture::Valid, None);
    assert!(usb::attach(&mut fs).is_err());
    assert!(!mount.is_live());
    assert_eq!(traffic.payload(), [0; 3]);
    assert!(fs.stat_path_nofollow(SECOND).is_ok());
    #[cfg(feature = "source-desktop-index")]
    assert!(fs.stat_path_nofollow(INDEX).is_err());
    for path in [FIRST, LIBRARIES] {
        assert_eq!(fs.stat_path_nofollow(path).unwrap_err(), FsError::NotFound);
    }
}

fn last_log() -> String {
    LOG.lock()
        .unwrap()
        .iter()
        .rev()
        .find(|line| line.starts_with("desktop-disk:"))
        .unwrap()
        .clone()
}

// The kernel publishes exactly one catalog. Exercise failed attempts
// before the sole successful registration, all in the same test process.
#[test]
fn protected_usb_catalog_tracks_each_original_source_and_retires_together() {
    refused_catalogs();
    let archive =
        std::env::var_os("ORBITA_DESKTOP_SYSTEM_VOLUME").map(|path| File::open(path).unwrap());
    let with_archive = archive.is_some();
    let (traffic, mount) = stage(Fixture::Valid, archive);
    let mut fs = volume();
    assert_eq!(usb::attach(&mut fs), Ok(2), "{:?}", LOG.lock().unwrap());
    drop(mount);
    for (path, len, mode) in [
        (LIBRARIES, VOLUME_BYTES, 0o444),
        (FIRST, SIZE, 0o555),
        (SECOND, SIZE, 0o555),
    ] {
        let meta = fs.metadata_literal_file(path).unwrap();
        assert_eq!((meta.uid, meta.gid, meta.permissions.0), (0, 0, mode));
        assert_eq!(meta.size_bytes, len as u64);
    }
    fs.create_symlink_path("/programs/alias", FIRST).unwrap();
    for path in [
        "/programs/alias",
        "/programs/aurora",
        "/programs/../programs/AURORA",
        "/programs/AURORA.orbimg",
        "/home/user/AURORA",
        LIBRARIES,
    ] {
        assert!(usb::disk_source(&fs, path).is_err());
    }
    let first = usb::disk_source(&fs, FIRST).unwrap();
    let second = usb::disk_source(&fs, SECOND).unwrap();
    let system = fs.file_source(LIBRARIES).unwrap();
    assert!(Arc::ptr_eq(
        &first,
        &desktop_source(&mut fs, 1000, FIRST).unwrap()
    ));
    assert!(desktop_source(&mut fs, 1001, FIRST).is_err());
    fs.set_permissions_path(FIRST, InodePermissions(0o444))
        .unwrap();
    assert!(desktop_source(&mut fs, 1000, FIRST).is_err());
    fs.set_permissions_path(FIRST, InodePermissions(0o555))
        .unwrap();
    #[cfg(feature = "source-desktop-index")]
    let index = fs.file_source(INDEX).unwrap();
    #[cfg(feature = "source-desktop-index")]
    {
        assert!(matches!(system.load(), Err(FsError::Unsupported)));
        assert!(matches!(index.load(), Err(FsError::NoSpace)));
        assert_eq!(traffic.index.load(SeqCst), 0);
        assert!(usb::disk_source(&fs, INDEX).is_err());
        for path in [LIBRARIES, INDEX] {
            let meta = fs.metadata_literal_file(path).unwrap();
            assert_eq!((meta.uid, meta.gid, meta.permissions.0), (0, 0, 0o444));
            fs.set_permissions_path(path, InodePermissions(0o644))
                .unwrap();
            assert!(usb::system_files(&fs).is_err());
            assert!(usb::disk_source(&fs, FIRST).is_err());
            fs.set_permissions_path(path, InodePermissions(0o444))
                .unwrap();
            fs.set_owner_path(path, 1000, 0).unwrap();
            assert!(usb::system_files(&fs).is_err());
            fs.set_owner_path(path, 0, 0).unwrap();
        }
        let (tar, checked) = usb::system_files(&fs).unwrap();
        assert!(Arc::ptr_eq(&tar, &system));
        assert!(Arc::ptr_eq(&checked, &index));
    }
    #[cfg(not(feature = "source-desktop-index"))]
    assert!(matches!(system.load(), Err(FsError::NoSpace)));
    assert!(matches!(first.load(), Err(FsError::Unsupported)));
    for file in [&first, &second] {
        assert_eq!(file.range_len(), Some(SIZE));
        assert_eq!(file.range_usage(), Some((0, 0)));
        assert_eq!(file.read_at(SIZE, &mut []), Ok(0));
        assert_eq!(file.read_at(SIZE, &mut [0]), Err(FsError::Corrupted));
    }
    usb::report("before", 3, "AURORA");
    assert!(last_log().contains("stage=before time_us=3 metadata_commands=0 metadata_sectors=0 commands=0 sectors=0 reads=0 bytes=0"));
    assert_eq!(traffic.payload(), [0; 3]);

    #[cfg(feature = "source-desktop-index")]
    let kept = {
        assert!(
            LOG.lock()
                .unwrap()
                .iter()
                .any(|line| line == "desktop-archive: stage=before time_us=3 sectors=0 wait_ns=0")
        );
        FREE.store(ARCHIVE_INDEX_BYTES + (8 << 20), SeqCst);
        let bytes = index.load().unwrap();
        assert_eq!(bytes.len(), ARCHIVE_INDEX_BYTES);
        assert!(Arc::ptr_eq(&bytes, &index.load().unwrap()));
        assert_eq!(traffic.index.load(SeqCst), ARCHIVE_INDEX_BYTES);
        assert_eq!(traffic.payload(), [0; 3]);
        let authenticated = orbita_linux_abi::DesktopArchive::new(system.clone(), bytes.clone());
        assert_eq!(
            authenticated.is_ok(),
            std::env::var_os("ORBITA_DESKTOP_SYSTEM_INDEX").is_some()
        );
        assert_eq!(system.range_usage(), Some((0, 0)));
        if with_archive {
            assert_eq!(system.read_at(0, &mut [0; 4096]), Ok(4096));
            assert_eq!(traffic.payload(), [0, 0, 4096]);
        }
        Some(bytes)
    };
    #[cfg(not(feature = "source-desktop-index"))]
    let kept = with_archive.then(|| {
        FREE.store(VOLUME_BYTES + (8 << 20), SeqCst);
        let bytes = system.load().unwrap();
        assert_eq!(bytes.len(), VOLUME_BYTES);
        assert!(Arc::ptr_eq(&bytes, &system.load().unwrap()));
        assert_eq!(traffic.payload(), [0, 0, VOLUME_BYTES]);
        bytes
    });
    let mut data = [0; 1024];
    assert_eq!(first.read_at(4096, &mut data), Ok(1024));
    assert_eq!(data, [0xaa; 1024]);
    assert_eq!(traffic.payload()[..2], [1024, 0]);
    assert_eq!(second.range_usage(), Some((0, 0)));
    usb::report("first", 7, "AURORA");
    let report = last_log();
    assert!(!report.contains("metadata_commands=0 "));
    assert!(report.contains(" commands=1 sectors=2 reads=1 bytes=1024 extents=1 errors=0"));
    usb::report("first", 7, "VIEWER");
    assert!(last_log().contains("metadata_commands=0 metadata_sectors=0 commands=0 sectors=0"));
    assert_eq!(second.read_at(SIZE - 512, &mut data[..512]), Ok(512));
    assert_eq!(data[..512], [0x55; 512]);
    assert_eq!(traffic.payload()[..2], [1024, 512]);

    // Even if the same source is reinstalled, the new checked inode
    // handle has no authority to represent the one discovered at boot.
    fs.install_source(SECOND, SIZE, second.clone()).unwrap();
    assert!(usb::disk_source(&fs, SECOND).is_err());
    assert!(Arc::ptr_eq(&first, &usb::disk_source(&fs, FIRST).unwrap()));
    #[cfg(feature = "source-desktop-index")]
    {
        fs.install_source(INDEX, ARCHIVE_INDEX_BYTES, index.clone())
            .unwrap();
        assert!(usb::disk_source(&fs, FIRST).is_err());
        assert!(usb::system_files(&fs).is_err());
    }
    fs.install_source(LIBRARIES, VOLUME_BYTES, system.clone())
        .unwrap();
    assert!(usb::disk_source(&fs, FIRST).is_err());

    // A change between DMA and publication must discard the data and
    // invalidate outstanding program and system handles together.
    traffic.revoke.store(true, SeqCst);
    assert!(first.read_at(0, &mut data).is_err());
    assert_eq!(data, [0; 1024]);
    assert!(first.range_failed() && second.range_failed() && system.range_failed());
    let after = traffic.payload();
    assert!(second.read_at(0, &mut data).is_err());
    if let Some(kept) = kept {
        #[cfg(feature = "source-desktop-index")]
        {
            assert_eq!(kept.len(), ARCHIVE_INDEX_BYTES);
            assert!(index.range_failed());
            assert!(matches!(index.load(), Err(FsError::InvalidHandle)));
        }
        #[cfg(not(feature = "source-desktop-index"))]
        assert_eq!(kept.len(), VOLUME_BYTES);
        assert!(matches!(system.load(), Err(FsError::InvalidHandle)));
        data.fill(1);
        assert_eq!(system.read_at(0, &mut data), Err(FsError::InvalidHandle));
        assert_eq!(data, [0; 1024]);
    }
    assert_eq!(traffic.payload(), after);
}
