use super::super::CheckedSource;
use super::*;
use alloc::vec;
use core::sync::atomic::Ordering::SeqCst;
use spin::Mutex;

const BLOCK: usize = 64 << 10;

struct Shared {
    count: AtomicUsize,
    length: AtomicUsize,
    change: bool,
    size: usize,
}

impl FileSource for Shared {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        panic!("no whole-file read")
    }

    fn range_len(&self) -> Option<usize> {
        Some(self.length.load(SeqCst))
    }

    fn try_shared_block(&self, at: usize) -> Result<Option<Arc<Vec<u8>>>, FsError> {
        assert_eq!(at, 4096);
        self.count.fetch_add(1, SeqCst);
        if self.change {
            self.length.store(BLOCK, SeqCst);
        }
        Ok(Some(Arc::new(vec![12; self.size])))
    }
}

#[test]
fn only_an_exact_live_block_can_cross_the_checked_source() {
    for (size, change) in [
        (BLOCK, true),
        (BLOCK - 1, false),
        (BLOCK + 1, false),
        (BLOCK, false),
    ] {
        let raw = Arc::new(Shared {
            count: AtomicUsize::new(0),
            length: AtomicUsize::new(2 * BLOCK),
            change,
            size,
        });
        let checked = CheckedSource {
            size: 2 * BLOCK,
            source: raw.clone(),
            cache: Mutex::default(),
        };
        for at in [7, BLOCK + 4096, usize::MAX - 4095] {
            assert_eq!(checked.try_shared_block(at), Err(FsError::Corrupted));
        }
        assert_eq!(raw.count.load(SeqCst), 0);
        let result = checked.try_shared_block(4096);
        if change {
            assert_eq!(result, Err(FsError::InvalidHandle));
            assert_eq!(checked.try_shared_block(4096), Err(FsError::InvalidHandle));
        } else if size != BLOCK {
            assert_eq!(result, Err(FsError::Corrupted));
        } else {
            assert_eq!(result.unwrap().unwrap().as_slice(), &[12; BLOCK]);
        }
        assert_eq!(raw.count.load(SeqCst), 1);
    }
}
