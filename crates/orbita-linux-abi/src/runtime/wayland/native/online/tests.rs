use super::*;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use orbita_fs::FsError;

static LOCAL: Profile = Profile {
    path: "/programs/Local",
    title: "Local",
    len: (1 << 20) + (64 << 10) + 13,
    #[cfg(feature = "source-tcp-pages")]
    pages: Some([
        0x36, 0xc1, 0x83, 0x53, 0x93, 0xe2, 0xad, 0x0d, 0x8a, 0x18, 0x5c, 0x6c, 0x13, 0xff, 0xbb,
        0x8a, 0x65, 0x99, 0xfb, 0xa6, 0xcb, 0x11, 0x24, 0x5a, 0x9f, 0x64, 0x2c, 0xe9, 0x38, 0xdf,
        0x6f, 0xb0,
    ]),
    // SHA-256 of exactly 1,114,125 ASCII 'a' bytes, including the short tail.
    digest: [
        219, 49, 46, 153, 39, 99, 182, 247, 109, 135, 212, 118, 120, 243, 35, 166, 215, 11, 25,
        218, 213, 66, 52, 151, 186, 247, 34, 192, 109, 201, 64, 47,
    ],
};

#[derive(Default)]
struct Disk {
    reads: AtomicUsize,
    offline: AtomicBool,
    short: bool,
    corrupt: bool,
}

impl FileSource for Disk {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        panic!("no complete load")
    }
    fn range_len(&self) -> Option<usize> {
        Some(LOCAL.len)
    }
    fn range_failed(&self) -> bool {
        self.offline.load(SeqCst)
    }
    fn read_at(&self, offset: usize, out: &mut [u8]) -> Result<usize, FsError> {
        assert!(out.len() <= CHUNK && offset + out.len() <= LOCAL.len);
        self.reads.fetch_add(out.len(), SeqCst);
        out.fill(b'a');
        if self.corrupt && offset + out.len() == LOCAL.len {
            out[0] ^= 1;
        }
        Ok(out.len() - usize::from(self.short))
    }
}

#[test]
fn metadata_only_offers_the_pinned_original() {
    let tg = "/programs/Telegram";
    assert_eq!(
        SourceTcp::candidate(tg, 279_234_536),
        Some("Telegram Desktop 7.5.4")
    );
    assert!(SourceTcp::candidate(tg, 279_234_535).is_none());
    for path in [
        "/home/user/Telegram",
        "/programs/telegram",
        "/programs/discord",
        LOCAL.path,
    ] {
        assert!(SourceTcp::candidate(path, 279_234_536).is_none());
    }
    let file = Arc::new(Disk::default());
    assert!(SourceTcp::begin(tg, file.clone()).is_err());
    assert_eq!(file.reads.load(SeqCst), 0);
}

// Only one previous file is cached. Keep tests that publish a successful
// digest from evicting each other's entries under the parallel runner.
#[cfg(feature = "source-tcp-pair")]
static SUCCESS: Mutex<()> = Mutex::new(());

#[test]
fn slow_and_fast_turns_reuse_only_the_same_immutable_version() {
    #[cfg(feature = "source-tcp-pair")]
    let _guard = SUCCESS.lock();
    let disk = Arc::new(Disk::default());
    let file: Arc<dyn FileSource> = disk.clone();
    let other: Arc<dyn FileSource> = Arc::new(Disk::default());
    let launch = || SourceTcp::new(&LOCAL, file.clone()).unwrap();
    assert!(launch().admit("Local", &file).is_err());
    let mut check = launch();
    assert_eq!(check.percent(), 0);
    let now = AtomicUsize::new(0);
    assert!(
        !check
            .advance(|| now.fetch_add(MAX_US as usize, SeqCst) as u64)
            .unwrap()
    );
    assert_eq!(disk.reads.load(SeqCst), CHUNK);
    assert!(!check.advance(|| 0).unwrap());
    assert_eq!(disk.reads.load(SeqCst), MAX_BYTES + CHUNK);
    assert!(check.advance(|| 0).unwrap());
    assert_eq!(check.percent(), 100);
    check.admit("Local", &file).unwrap();
    assert!(launch().admit("Other", &file).is_err());
    assert!(launch().admit("Local", &other).is_err());
    assert_eq!(SourceTcp::new(&LOCAL, other).unwrap().percent(), 0);
    let mut again = launch();
    assert!(
        again
            .advance(|| panic!("same file requires no reread"))
            .unwrap()
    );
    assert_eq!(disk.reads.load(SeqCst), LOCAL.len);
    disk.offline.store(true, SeqCst);
    assert!(again.admit("Local", &file).is_err());
    assert!(SourceTcp::new(&LOCAL, file).is_err());
}

#[test]
fn short_revoked_and_changed_tail_cannot_finish_or_retry() {
    for (short, corrupt) in [(true, false), (false, true), (false, false)] {
        let disk = Arc::new(Disk {
            short,
            corrupt,
            ..Disk::default()
        });
        let file: Arc<dyn FileSource> = disk.clone();
        let mut check = SourceTcp::new(&LOCAL, file.clone()).unwrap();
        if !short {
            assert!(!check.advance(|| 0).unwrap());
            if !corrupt {
                disk.offline.store(true, SeqCst);
            }
        }
        assert!(check.advance(|| 0).is_err());
        let read = disk.reads.load(SeqCst);
        disk.offline.store(false, SeqCst);
        assert!(check.advance(|| 0).is_err());
        assert_eq!(disk.reads.load(SeqCst), read);
        assert!(check.admit("Local", &file).is_err());
        assert_eq!(SourceTcp::new(&LOCAL, file).unwrap().percent(), 0);
    }
}

#[cfg(feature = "source-tcp-pair")]
mod paired;

#[cfg(feature = "source-tcp-work")]
mod overlap;

/// Only an installed verifying view may avoid the full-file identity read.
#[cfg(feature = "source-tcp-pages")]
#[test]
fn page_admission_binds_the_live_source_and_never_marks_it_whole_file_verified() {
    use alloc::{boxed::Box, vec};
    use orbita_compat::native::image::source::pages::Verified;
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
    fs.create_dir_all("/programs").unwrap();
    let disk = Arc::new(Disk::default());
    let mut pages = Vec::new();
    for page in vec![b'a'; LOCAL.len].chunks(4096) {
        pages.extend_from_slice(&Sha256::digest(page));
    }
    let register = |volume: &mut MemoryVolume, path, data: Vec<u8>| {
        Verified::new(disk.clone(), Box::leak(data.into_boxed_slice()), LOCAL.len)
            .unwrap()
            .install(volume, path)
            .unwrap()
    };
    let receipt = register(&mut fs, LOCAL.path, pages.clone());
    let source = fs.file_source(LOCAL.path).unwrap();
    let open = || {
        SourceTcp::new(&LOCAL, source.clone())
            .unwrap()
            .verify_version(&receipt)
    };
    let mut check = open().unwrap();
    assert_eq!(check.percent(), 100);
    assert!(check.advance(|| panic!("unexpected scan")).unwrap());
    assert_eq!(check.read, 0);
    assert_eq!(disk.reads.load(SeqCst), 0);
    assert!(check.buffer.is_empty());
    assert!(open().unwrap().admit("Other", &source).is_err());
    assert_eq!(SourceTcp::new(&LOCAL, source.clone()).unwrap().percent(), 0);
    assert!(SourceTcp::begin_paged(LOCAL.path, source.clone(), &receipt).is_err());

    *pages.last_mut().unwrap() ^= 1;
    let other = register(&mut fs, "/programs/Other", pages);
    let replaced = fs.file_source("/programs/Other").unwrap();
    assert!(
        SourceTcp::new(&LOCAL, replaced.clone())
            .unwrap()
            .verify_version(&other)
            .is_err()
    );
    assert!(
        SourceTcp::new(&LOCAL, replaced.clone())
            .unwrap()
            .verify_version(&receipt)
            .is_err()
    );
    assert!(open().unwrap().admit("Local", &replaced).is_err());
    assert_eq!(disk.reads.load(SeqCst), 0);
    let mut buffer = [0; 4];
    assert_eq!(source.read_at(4094, &mut buffer), Ok(4));
    assert_eq!(buffer, *b"aaaa");
    assert_eq!(disk.reads.load(SeqCst), 8192);
    open().unwrap().admit("Local", &source).unwrap();
    disk.offline.store(true, SeqCst);
    assert!(check.advance(|| 0).is_err());
    assert!(check.admit("Local", &source).is_err());
}
