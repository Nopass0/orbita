use super::*;
use crate::FileRead;
use alloc::boxed::Box;

struct Body {
    data: &'static [u8],
    transferred: AtomicUsize,
    sync: AtomicUsize,
    fail: bool,
}

impl Body {
    fn new(data: &'static [u8], fail: bool) -> Arc<Self> {
        Arc::new(Self {
            data,
            transferred: AtomicUsize::new(0),
            sync: AtomicUsize::new(0),
            fail,
        })
    }
}

struct Steps(Arc<Body>, usize);

impl FileSource for Body {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        self.sync.fetch_add(1, Ordering::Relaxed);
        Ok(Arc::new(self.data.to_vec()))
    }

    fn begin(self: Arc<Self>) -> Result<Option<Box<dyn FileRead>>, FsError> {
        Ok(Some(Box::new(Steps(self, 0))))
    }
}

impl FileRead for Steps {
    fn step(&mut self, n: usize) -> Result<Option<Arc<Vec<u8>>>, FsError> {
        if self.0.fail && self.1 != 0 {
            return Err(IO);
        }
        let bytes = n.min(self.0.data.len() - self.1);
        self.0.transferred.fetch_add(bytes, Ordering::Relaxed);
        self.1 += bytes;
        Ok((self.1 == self.0.data.len()).then(|| Arc::new(self.0.data.to_vec())))
    }
}

fn open(fs: &MemoryVolume) -> Box<dyn FileRead> {
    fs.file_source("/data").unwrap().begin().unwrap().unwrap()
}

#[test]
fn steps_never_publish_partial_bytes_and_share_the_completed_file() {
    let mut fs = volume();
    let body = Body::new(b"abcdef", false);
    fs.install_source("/data", 6, body.clone()).unwrap();
    let mut read = open(&fs);
    let i = fs.metadata_literal_file("/data").unwrap().inode;
    assert_eq!(body.transferred.load(Ordering::Relaxed), 0);
    for n in [2, 4] {
        assert_eq!(read.step(2), Ok(None));
        assert!(fs.cached_version(i).is_none());
        assert_eq!(body.transferred.load(Ordering::Relaxed), n);
    }
    let a = read.step(3).unwrap().unwrap();
    assert_eq!(a.as_slice(), b"abcdef");
    assert_eq!(read.step(2), Err(FsError::Corrupted));
    assert!(Arc::ptr_eq(&a, &fs.file_version("/data").unwrap()));
    assert!(Arc::ptr_eq(&a, &open(&fs).step(1).unwrap().unwrap()));
    assert_eq!(body.transferred.load(Ordering::Relaxed), 6);
    assert_eq!(body.sync.load(Ordering::Relaxed), 0);
    drop(a);
    assert!(fs.cached_version(i).is_none());
}

#[test]
fn cached_concurrent_completion_cancels_unfinished_io() {
    let mut fs = volume();
    let body = Body::new(b"original", false);
    fs.install_source("/data", 8, body.clone()).unwrap();
    let mut read = open(&fs);
    assert_eq!(read.step(1), Ok(None));
    let file = fs.file_version("/data").unwrap();
    assert!(Arc::ptr_eq(&file, &read.step(4).unwrap().unwrap()));
    assert_eq!(body.transferred.load(Ordering::Relaxed), 1);
    assert_eq!(body.sync.load(Ordering::Relaxed), 1);
}

#[test]
fn an_old_reader_pins_its_source_after_rename_replacement_and_unlink() {
    let mut fs = volume();
    fs.install_source("/data", 4, Body::new(b"orig", false)).unwrap();
    let mut read = open(&fs);
    assert_eq!(read.step(2), Ok(None));
    fs.rename_path("/data", "/renamed").unwrap();
    fs.install_source("/renamed", 4, Body::new(b"next", false)).unwrap();
    let new = fs.file_version("/renamed").unwrap();
    fs.remove_path("/renamed").unwrap();
    let old = read.step(2).unwrap().unwrap();
    assert_eq!(old.as_slice(), b"orig");
    assert_eq!(new.as_slice(), b"next");
}

#[test]
fn cancellation_short_or_long_transfers_and_io_failure_do_not_poison_later_reads() {
    let mut fs = volume();
    for (data, fail, err) in [
        (b"ab".as_slice(), false, FsError::Corrupted),
        (b"abcd".as_slice(), false, FsError::Corrupted),
        (b"abc".as_slice(), true, IO),
    ] {
        fs.install_source("/data", 3, Body::new(data, fail)).unwrap();
        let i = fs.metadata_literal_file("/data").unwrap().inode;
        assert_eq!(open(&fs).step(1), Ok(None));
        assert_eq!(open(&fs).step(0), Err(FsError::Corrupted));
        let mut read = open(&fs);
        assert_eq!(read.step(1), Ok(None));
        assert_eq!(read.step(4), Err(err));
        assert_eq!(read.step(4), Err(FsError::Corrupted));
        assert!(fs.cached_version(i).is_none());
    }
    let body = Source::new(b"abc");
    fs.install_source("/data", 3, body.clone()).unwrap();
    assert!(fs.file_source("/data").unwrap().begin().unwrap().is_none());
    assert_eq!(body.calls(), 0);
    assert_eq!(fs.file_version("/data").unwrap().as_slice(), b"abc");
}
