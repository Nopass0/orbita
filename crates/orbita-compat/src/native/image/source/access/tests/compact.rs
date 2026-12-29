//! Exercise the immutable compact path through the same checked wrapper as FAT.
use super::*;
use core::sync::atomic::AtomicBool;

struct Ranges {
    size: usize,
    reads: AtomicUsize,
    revoked: AtomicBool,
    short: bool,
}

impl FileSource for Ranges {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        panic!("a mounted program cannot fall back to an unrestricted load")
    }
    fn range_len(&self) -> Option<usize> {
        Some(self.size)
    }
    fn range_failed(&self) -> bool {
        self.revoked.load(Ordering::Relaxed)
    }
    fn read_at(&self, offset: usize, out: &mut [u8]) -> Result<usize, FsError> {
        assert_eq!((offset, out.len()), (0, self.size));
        self.reads.fetch_add(1, Ordering::Relaxed);
        out.fill(42);
        Ok(self.size - usize::from(self.short))
    }
}

fn publish(fs: &mut MemoryVolume, size: usize, short: bool) -> Arc<Ranges> {
    let disk = Arc::new(Ranges {
        size, reads: AtomicUsize::new(0), revoked: AtomicBool::new(false), short,
    });
    fs.install_source(BIN, size, disk.clone()).unwrap();
    fs.set_owner_path(BIN, 0, 0).unwrap();
    fs.set_permissions_path(BIN, InodePermissions(0o555)).unwrap();
    disk
}

#[test]
fn only_activation_transfers_one_range_and_no_recheck_touches_the_device() {
    let mut fs = fixture();
    let disk = publish(&mut fs, 31328, false);
    let file = selected_source(&mut fs, 1000, BIN).unwrap();
    assert!(desktop_source(&mut fs, 1000, BIN).is_err());
    assert!(selected_source(&mut fs, 0, BIN).is_err());
    assert!(selected_source(&mut fs, 1001, BIN).is_err());
    assert!(selected_source(&mut fs, 1000, "/programs/../programs/Tg").is_err());
    assert_eq!(disk.reads.load(Ordering::Relaxed), 0);
    let app = CompactFile::read(&mut fs, 1000, BIN, file.clone(), &file).unwrap();
    let bytes = app.bytes();
    assert_eq!(bytes.len(), 31328);
    assert!(bytes.iter().all(|&b| b == 42));
    for _ in 0..3 {
        app.authorize(&mut fs, 1000, BIN, &bytes, &file).unwrap();
    }
    assert!(app.authorize(&mut fs, 1000, BIN, &Arc::new((*bytes).clone()), &file).is_err());
    assert!(app.authorize(&mut fs, 1001, BIN, &bytes, &file).is_err());
    fs.set_permissions_path(BIN, InodePermissions(0o444)).unwrap();
    assert!(app.authorize(&mut fs, 1000, BIN, &bytes, &file).is_err());
    fs.set_permissions_path(BIN, InodePermissions(0o555)).unwrap();
    app.authorize(&mut fs, 1000, BIN, &bytes, &file).unwrap();
    disk.revoked.store(true, Ordering::Relaxed);
    assert!(app.authorize(&mut fs, 1000, BIN, &bytes, &file).is_err());
    assert_eq!(disk.reads.load(Ordering::Relaxed), 1);
}

#[test]
fn replacement_and_return_to_same_login_cannot_resurrect_a_selection() {
    let mut fs = fixture();
    let old = publish(&mut fs, 4096, false);
    let first = selected_source(&mut fs, 1000, BIN).unwrap();
    let app = CompactFile::read(&mut fs, 1000, BIN, first.clone(), &first).unwrap();
    let bytes = app.bytes();
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    assert!(app.authorize(&mut fs, 1000, BIN, &bytes, &first).is_err());
    // A fresh gesture in the same account is legal, but a non-elevated
    // desktop has no authority to publish a replacement on the boot volume.
    assert!(Arc::ptr_eq(&first, &selected_source(&mut fs, 1000, BIN).unwrap()));
    assert!(matches!(fs.install_source(BIN, 4096, old.clone()), Err(FsError::PermissionDenied)));
    fs.leave_desktop_home();
    let other = publish(&mut fs, 4096, false);
    let second = selected_source(&mut fs, 1000, BIN).unwrap();
    assert!(CompactFile::read(&mut fs, 1000, BIN, first.clone(), &second).is_err());
    assert!(CompactFile::read(&mut fs, 1000, BIN, second.clone(), &first).is_err());
    assert!(app.authorize(&mut fs, 1000, BIN, &bytes, &second).is_err());
    assert_eq!(old.reads.load(Ordering::Relaxed), 1);
    assert_eq!(other.reads.load(Ordering::Relaxed), 0);
}

#[test]
fn compact_limits_exclude_short_transfers_and_the_large_reader_boundary() {
    let mut fs = fixture();
    publish(&mut fs, MIN_COMPACT_FILE - 1, false);
    assert!(selected_source(&mut fs, 1000, BIN).is_err());
    for (len, short, ok) in [
        (MIN_COMPACT_FILE, true, false),
        (crate::MAX_FILE - 1, false, true),
        (crate::MAX_FILE, false, false),
    ] {
        let disk = publish(&mut fs, len, short);
        let file = selected_source(&mut fs, 1000, BIN).unwrap();
        let app = CompactFile::read(&mut fs, 1000, BIN, file.clone(), &file);
        assert_eq!(app.is_ok(), ok);
        assert_eq!(desktop_source(&mut fs, 1000, BIN).is_ok(), len >= crate::MAX_FILE);
        assert_eq!(disk.reads.load(Ordering::Relaxed), usize::from(len < crate::MAX_FILE));
    }
}
