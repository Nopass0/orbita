use super::*;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use orbita_fs::FsError;

static LOCAL: Profile = Profile {
    path: "/programs/Local",
    title: "Local",
    len: (1 << 20) + (64 << 10) + 13,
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
