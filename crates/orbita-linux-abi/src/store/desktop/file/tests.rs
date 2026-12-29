use super::*;
use core::sync::atomic::{AtomicUsize, Ordering};
use orbita_fs::FsError;

pub(crate) struct Synthetic {
    pub(crate) len: AtomicUsize,
    pub(crate) calls: AtomicUsize,
    pub(crate) bytes: AtomicUsize,
    pub(crate) fail: AtomicUsize,
    pub(crate) short: AtomicUsize,
    pub(crate) switch: AtomicUsize,
    poisoned: AtomicUsize,
}

impl Synthetic {
    pub(crate) fn new(len: usize) -> Arc<Self> {
        TEST_ROOT.set(Some(4096));
        Arc::new(Self {
            len: AtomicUsize::new(len), calls: AtomicUsize::new(0), bytes: AtomicUsize::new(0),
            fail: AtomicUsize::new(0), short: AtomicUsize::new(0), switch: AtomicUsize::new(0), poisoned: AtomicUsize::new(0),
        })
    }

    pub(crate) fn totals(&self) -> (usize, usize) {
        (self.calls.load(Ordering::Relaxed), self.bytes.load(Ordering::Relaxed))
    }
}

impl FileSource for Synthetic {
    fn load(&self) -> core::result::Result<Arc<Vec<u8>>, FsError> {
        panic!("unexpected whole-file load")
    }

    fn range_len(&self) -> Option<usize> {
        let n = self.len.load(Ordering::Relaxed);
        (n != 0).then_some(n)
    }

    fn range_usage(&self) -> Option<(u64, u64)> {
        let (calls, bytes) = self.totals();
        Some((calls as u64, bytes.div_ceil(512) as u64))
    }

    fn range_failed(&self) -> bool {
        self.poisoned.load(Ordering::Relaxed) != 0
    }

    fn read_at(&self, start: usize, out: &mut [u8]) -> core::result::Result<usize, FsError> {
        assert!(start + out.len() <= self.range_len().unwrap());
        assert!(!out.is_empty() && out.len() <= CHUNK);
        let n = self.calls.fetch_add(1, Ordering::Relaxed) + 1;
        if self.fail.load(Ordering::Relaxed) == n {
            self.poisoned.store(1, Ordering::Relaxed);
            return Err(FsError::Corrupted);
        }
        if self.switch.load(Ordering::Relaxed) == n {
            TEST_ROOT.set(Some(8192));
        }
        for (i, b) in out.iter_mut().enumerate() {
            let at = start + i;
            *b = b"\x7fELF".get(at).copied().unwrap_or((at / 4096 + 1) as u8);
        }
        let done = out.len() - usize::from(self.short.load(Ordering::Relaxed) == n);
        self.bytes.fetch_add(done, Ordering::Relaxed);
        Ok(done)
    }
}

#[test]
fn descriptor_has_the_original_prefix_but_no_independent_launch_or_promotion() {
    let raw = Synthetic::new(279_234_536);
    let mut fs = Store::new();
    let path = "/usr/bin/Fresh";
    fs.attach_desktop_file(path, Rc::new(DesktopFile::open(raw.clone()).unwrap())).unwrap();
    fs.links.insert("/proc/self/exe".into(), path.into());
    assert_eq!(fs.resolve("/proc/self/exe").unwrap(), path);
    assert_eq!(fs.file_len(path), Some(279_234_536));
    assert_eq!(fs.modes.get(path), Some(&0o555));
    assert!(fs.code_file(path, false).is_err());
    assert!(fs.code_file("/proc/self/exe", false).is_err());
    assert!(fs.code_file(path, true).is_err());
    assert!(fs.promote(path).is_err());
    let member = fs.pending.files[path].clone();
    for rights in [1, 3, 5] {
        assert!(member.pages(0, 4096, rights).is_err());
    }
    assert!(member.read(0, MAX_COPY + 1).is_err());
    assert_eq!(raw.totals(), (0, 0));
    assert_eq!(member.read(0, 4).unwrap(), b"\x7fELF");
    assert_eq!(member.read(member.len - 1, 4).unwrap().len(), 1);
    assert!(member.read(member.len, 30).unwrap().is_empty());
    assert_eq!(raw.totals(), (2, 5));
    raw.fail.store(4, Ordering::Relaxed);
    assert_eq!(member.read(1, CHUNK + 10), Err(IO));
    assert!(fs.pending.failed());
    assert_eq!(member.read(0, 4), Err(IO));
    assert_eq!(raw.totals().0, 4);
}

#[test]
fn lengths_owner_and_exact_transfers_are_checked_before_publication() {
    for len in [0, 1, (1 << 20) - 1, MAX_DESKTOP_FILE + 1] {
        let source = Synthetic::new(len);
        assert!(DesktopFile::open(source.clone()).is_err());
        assert_eq!(source.totals(), (0, 0));
    }
    for root in [None, Some(0)] {
        let source = Synthetic::new(MAX_DESKTOP_FILE);
        TEST_ROOT.set(root);
        assert!(DesktopFile::open(source).is_err());
    }
    for case in 0..4 {
        let raw = Synthetic::new(MAX_DESKTOP_FILE);
        let file = DesktopFile::open(raw.clone()).unwrap();
        match case {
            0 => TEST_ROOT.set(None),
            1 => raw.len.store(MAX_DESKTOP_FILE - 1, Ordering::Relaxed),
            2 => raw.short.store(1, Ordering::Relaxed),
            _ => raw.switch.store(1, Ordering::Relaxed),
        }
        let result = file.visit(4096..8192, 0, |_| -> Result<()> { panic!("invalid leaf") });
        assert_eq!(result, Err(IO));
        assert!(file.failed());
        TEST_ROOT.set(Some(4096));
        assert!(file.copy(0..4).is_err());
        assert_eq!(raw.totals().0, usize::from(case >= 2));
    }
}

#[test]
fn mapping_and_descriptor_share_completed_io_and_transport_failure() {
    let raw = Synthetic::new(2 << 20);
    let file = DesktopFile::open(raw.clone()).unwrap();
    let image = DesktopFile::open(raw.clone()).unwrap();
    assert_eq!(file.io_usage(), Some((0, 0)));
    raw.fail.store(2, Ordering::Relaxed);
    assert_eq!(image.copy(0..2 * CHUNK), Err(IO));
    assert!(file.failed() && image.failed());
    assert_eq!(file.io_usage(), Some((2, 128)));
    assert_eq!(file.copy(0..4), Err(IO));
    assert_eq!(raw.totals(), (2, CHUNK));

    let raw = Synthetic::new(2 << 20);
    let file = DesktopFile::open(raw.clone()).unwrap();
    raw.switch.store(1, Ordering::Relaxed);
    assert_eq!(file.copy(0..4096), Err(IO));
    assert_eq!(file.io_usage(), Some((1, 8)));
    assert!(file.failed());
    TEST_ROOT.set(Some(4096));
    raw.len.store(0, Ordering::Relaxed);
    assert_eq!(file.io_usage(), None);
}

#[test]
#[ignore = "requires the pinned local system-only volume"]
fn pinned_volume_keeps_the_main_deferred_and_the_interpreter_authorized() {
    let path = std::env::var_os("ORBITA_DESKTOP_SYSTEM_VOLUME").unwrap();
    let system = DesktopSystem::new(Arc::new(std::fs::read(path).unwrap())).unwrap();
    let raw = Synthetic::new(279_234_536);
    let main = "/usr/bin/Fresh";
    let mut fs = system.mount_file(main, raw.clone()).unwrap();
    fs.links.insert("/proc/self/exe".into(), main.into());
    assert_eq!(fs.command_images.len(), 1);
    assert!(fs.code_file(crate::image::command::INTERPRETER, true).unwrap().plan().is_some());
    assert!(fs.code_file("/proc/self/exe", false).is_err());
    assert_eq!(raw.totals(), (0, 0));
    assert_eq!(fs.pending.files[main].read(0, 4).unwrap(), b"\x7fELF");
    assert_eq!(raw.totals(), (1, 4));
}
