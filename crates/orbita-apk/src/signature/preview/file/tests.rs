use super::*;
use crate::Signature;
use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use orbita_fs::FsError;

const LINKS: &[u8] = include_bytes!("../../../../tests/links/Links.apk");

#[derive(Default)]
struct Version {
    calls: AtomicUsize,
    mode: AtomicUsize,
}

impl FileSource for Version {
    fn load(&self) -> core::result::Result<Arc<Vec<u8>>, FsError> {
        panic!("file review must not materialize a range source")
    }

    fn range_len(&self) -> Option<usize> {
        Some(LINKS.len() + usize::from(self.mode.load(Relaxed) == 5))
    }

    fn range_failed(&self) -> bool {
        self.mode.load(Relaxed) == 6
    }

    fn read_at(&self, at: usize, out: &mut [u8]) -> core::result::Result<usize, FsError> {
        assert_eq!(at, 0);
        self.calls.fetch_add(1, Relaxed);
        out.copy_from_slice(LINKS);
        match self.mode.load(Relaxed) {
            1 => return Ok(out.len() - 1),
            2 => return Ok(out.len() + 1),
            3 => return Err(FsError::Corrupted),
            4 => out[0] ^= 1,
            7 => self.mode.store(6, Relaxed),
            _ => {}
        }
        Ok(out.len())
    }
}

#[test]
fn one_page_is_rechecked_and_released_on_completion_or_cancel() {
    let source = Arc::new(Version::default());
    let start = || Preview::from_ranges(LINKS.len(), source.clone()).unwrap();
    let card = start();
    assert_eq!(Arc::strong_count(&source), 2);
    drop(card);
    assert_eq!(Arc::strong_count(&source), 1);
    let mut card = start();
    assert_eq!(source.calls.load(Relaxed), 2);
    assert_eq!(card.percent(), 0);
    assert_eq!(card.signature(), None);
    assert_eq!(card.file_sha256(), None);
    assert!(card.advance());
    assert_eq!(card.error(), None);
    assert_eq!(card.percent(), 100);
    assert!(matches!(card.signature(), Some(Signature::V2(_))));
    assert_eq!(card.file_sha256(), Some(Sha256::digest(LINKS).into()));
    assert!(card.advance());
    assert_eq!(source.calls.load(Relaxed), 3);
    assert_eq!(Arc::strong_count(&source), 1);
}

#[test]
fn short_read_change_or_revocation_never_publishes_the_signer_or_file_hash() {
    for mode in 1..=7 {
        let source = Arc::new(Version::default());
        let mut card = Preview::from_ranges(LINKS.len(), source.clone()).unwrap();
        source.mode.store(mode, Relaxed);
        assert!(card.advance());
        let expected = if matches!(mode, 4 | 5) {
            Error::Changed
        } else {
            Error::Storage
        };
        assert_eq!(card.error(), Some(expected));
        assert_eq!(card.file_sha256(), None);
        assert_eq!(card.signature(), None);
        assert!(card.percent() < 100);
        assert_eq!(Arc::strong_count(&source), 1);
        assert!(card.advance());
        assert_eq!(
            source.calls.load(Relaxed),
            if matches!(mode, 5 | 6) { 1 } else { 2 }
        );
    }
}

#[test]
fn invalid_source_fails_before_or_during_zip_lookup_without_a_retry() {
    let source = Arc::new(Version::default());
    for size in [0, orbita_zip::MAX_MANIFEST_REPORT + 1] {
        assert_eq!(
            Preview::from_ranges(size, source.clone()).err(),
            Some(Error::Limit)
        );
    }
    assert_eq!(source.calls.load(Relaxed), 0);
    for mode in [1, 2, 3, 5, 6, 7] {
        let source = Arc::new(Version::default());
        source.mode.store(mode, Relaxed);
        let error = Preview::from_ranges(LINKS.len(), source.clone()).err();
        assert_eq!(
            error,
            Some(if mode == 5 {
                Error::Changed
            } else {
                Error::Storage
            })
        );
        assert_eq!(
            source.calls.load(Relaxed),
            usize::from(!matches!(mode, 5 | 6))
        );
    }
}
