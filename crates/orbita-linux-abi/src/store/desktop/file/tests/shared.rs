use super::*;
use alloc::vec;

struct Blocks {
    state: u8,
    calls: AtomicUsize,
    small: AtomicUsize,
    payload: Arc<Vec<u8>>,
}

impl FileSource for Blocks {
    fn load(&self) -> core::result::Result<Arc<Vec<u8>>, FsError> {
        panic!("no load")
    }

    fn range_len(&self) -> Option<usize> {
        Some(1 << 21)
    }

    fn try_shared_block(&self, at: usize) -> core::result::Result<Option<Arc<Vec<u8>>>, FsError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        assert_eq!(at, CHUNK);
        match self.state {
            0 => return Ok(None),
            1 => return Err(FsError::Corrupted),
            2 => return Ok(Some(Arc::new(vec![9; CHUNK - 1]))),
            3 => TEST_ROOT.set(Some(8192)),
            _ => (),
        }
        Ok(Some(self.payload.clone()))
    }

    fn read_at(&self, _: usize, out: &mut [u8]) -> core::result::Result<usize, FsError> {
        self.small.fetch_add(1, Ordering::Relaxed);
        out.fill(77);
        Ok(out.len())
    }
}

fn bind(state: u8) -> (Arc<Blocks>, DesktopFile) {
    TEST_ROOT.set(Some(4096));
    let raw = Arc::new(Blocks {
        state,
        calls: AtomicUsize::new(0),
        small: AtomicUsize::new(0),
        payload: Arc::new(vec![42; CHUNK]),
    });
    let target = DesktopFile::open(raw.clone()).unwrap();
    (raw, target)
}

#[test]
fn install_uses_the_pinned_buffer_without_creating_scratch() {
    let (raw, file) = bind(4);
    let value = file.visit(CHUNK..2 * CHUNK, 0, |data| {
        assert_eq!(data.as_ptr(), raw.payload.as_ptr());
        assert_eq!(data.len(), CHUNK);
        Ok(data[7])
    });
    assert_eq!(value, Ok(42));
    assert!(file.scratch.take().is_empty());
    assert_eq!(raw.calls.load(Ordering::Relaxed), 1);
    assert_eq!(raw.small.load(Ordering::Relaxed), 0);
}

#[test]
fn loss_of_owner_short_and_failed_blocks_do_not_fall_back_or_publish() {
    for state in [1, 2, 3] {
        let (raw, file) = bind(state);
        for _ in 0..2 {
            let result: Result<()> = file.visit(CHUNK..2 * CHUNK, 0, |_| panic!("published"));
            assert_eq!(result, Err(IO));
            TEST_ROOT.set(Some(4096));
        }
        assert_eq!(raw.calls.load(Ordering::Relaxed), 1);
        assert_eq!(raw.small.load(Ordering::Relaxed), 0);
    }
}

#[test]
fn early_decline_and_edges_keep_the_ordinary_scratch_path() {
    let (raw, file) = bind(0);
    assert_eq!(file.visit(CHUNK..2 * CHUNK, 0, |b| Ok(b[0])), Ok(77));
    assert_eq!(
        file.visit(0..17, 4, |b| Ok((b.len(), b[3], b[4]))),
        Ok((21, 0, 77))
    );
    assert_eq!(raw.calls.load(Ordering::Relaxed), 1);
    assert_eq!(raw.small.load(Ordering::Relaxed), 2);
}

#[test]
fn a_rejected_publication_does_not_repeat_device_io() {
    let (raw, file) = bind(4);
    let result: Result<()> = file.visit(CHUNK..2 * CHUNK, 0, |_| Err(NO_MEMORY));
    assert_eq!(result, Err(NO_MEMORY));
    assert_eq!(raw.calls.load(Ordering::Relaxed), 1);
    assert_eq!(raw.small.load(Ordering::Relaxed), 0);
}
