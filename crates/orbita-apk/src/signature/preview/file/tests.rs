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
        assert!(at + out.len() <= LINKS.len());
        self.calls.fetch_add(1, Relaxed);
        out.copy_from_slice(&LINKS[at..at + out.len()]);
        match self.mode.load(Relaxed) {
            1 => return Ok(out.len() - 1),
            2 => return Ok(out.len() + 1),
            3 => return Err(FsError::Corrupted),
            4 => *out.last_mut().unwrap() ^= 1,
            7 => self.mode.store(6, Relaxed),
            _ => {}
        }
        Ok(out.len())
    }
}

#[cfg(feature = "stream-launch")]
#[test]
fn resident_index_keeps_visuals_and_drops_the_exact_reviewed_snapshot() {
    use super::super::Report;

    let bytes = Arc::new(LINKS.to_vec());
    let mut plain = Report::default();
    let ordinary = Preview::from_snapshot(bytes.clone(), &mut plain).unwrap();
    assert!(plain.modules.is_none());
    let mut captured = Report {
        capture: true,
        modules: None,
    };
    let mut card = Preview::from_snapshot(bytes.clone(), &mut captured).unwrap();
    assert_eq!(card.info.id, ordinary.info.id);
    assert_eq!(card.info.label, ordinary.info.label);
    assert_eq!(card.info.dex_files, ordinary.info.dex_files);
    assert_eq!(card.info.diagnostics.len(), ordinary.info.diagnostics.len());
    drop(ordinary);
    assert_eq!(Arc::strong_count(&bytes), 2);
    let layout = card.work.as_ref().unwrap().layout;
    while !card.advance() {}
    assert!(matches!(card.signature(), Some(Signature::V2(_))));
    assert_eq!(card.file_sha256(), Some(Sha256::digest(&*bytes).into()));
    assert_eq!(Arc::strong_count(&bytes), 1);
    let (_, modules, _) = captured
        .modules
        .unwrap()
        .resume(bytes.len(), layout, |at, out| {
            out.copy_from_slice(bytes.get(at..at + out.len())?);
            Some(out.len())
        })
        .unwrap();
    let reader = modules.scan::<orbita_zip::Error>(|_, _, _| Ok(())).unwrap();
    assert_eq!(reader.files(), card.info.dex_files);
}

#[test]
fn one_page_is_rechecked_and_released_on_completion_or_cancel() {
    let source = Arc::new(Version::default());
    let start = || Preview::from_ranges(LINKS.len(), source.clone()).unwrap();
    let card = start();
    assert_eq!(Arc::strong_count(&source), 2);
    let lookup = source.calls.load(Relaxed);
    assert!(lookup > 1);
    drop(card);
    assert_eq!(Arc::strong_count(&source), 1);
    let mut card = start();
    assert_eq!(source.calls.load(Relaxed), 2 * lookup);
    assert_eq!(card.percent(), 0);
    assert_eq!(card.signature(), None);
    assert_eq!(card.file_sha256(), None);
    assert!(card.advance());
    assert_eq!(card.error(), None);
    assert_eq!(card.percent(), 100);
    assert!(matches!(card.signature(), Some(Signature::V2(_))));
    assert_eq!(card.file_sha256(), Some(Sha256::digest(LINKS).into()));
    assert!(card.advance());
    assert_eq!(source.calls.load(Relaxed), 2 * lookup + 1);
    assert_eq!(Arc::strong_count(&source), 1);
}

#[test]
fn short_read_change_or_revocation_never_publishes_the_signer_or_file_hash() {
    for mode in 1..=7 {
        let source = Arc::new(Version::default());
        let mut card = Preview::from_ranges(LINKS.len(), source.clone()).unwrap();
        let lookup = source.calls.load(Relaxed);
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
            lookup + usize::from(!matches!(mode, 5 | 6))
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

#[test]
fn fragments_replay_crossings_reverse_order_and_repeated_offsets() {
    let bytes: Vec<u8> = (0..2 * TRANSFER + 7).map(|i| (i % 251) as u8).collect();
    for changed in [
        None,
        Some(TRANSFER - 1),
        Some(TRANSFER),
        Some(2 * TRANSFER + 6),
    ] {
        let mut journal = Journal::new(bytes.len()).unwrap();
        journal
            .record(TRANSFER, &bytes[TRANSFER..2 * TRANSFER])
            .unwrap();
        journal
            .record(2 * TRANSFER - 2, &bytes[2 * TRANSFER - 2..])
            .unwrap();
        journal
            .record(TRANSFER - 1, &bytes[TRANSFER - 1..TRANSFER + 3])
            .unwrap();
        journal
            .record(TRANSFER, &bytes[TRANSFER..TRANSFER + 1])
            .unwrap();
        let mut copy = bytes.clone();
        if let Some(pos) = changed {
            copy[pos] ^= 1;
        }
        for (i, page) in copy.chunks(TRANSFER).enumerate() {
            let expected = if changed.is_some_and(|pos| pos / TRANSFER == i) {
                Err(Error::Changed)
            } else {
                Ok(())
            };
            assert_eq!(journal.check(i, page), expected);
        }
    }
}

#[test]
fn differing_reads_of_one_field_cannot_both_match_final_bytes() {
    for bytes in [b"abc", b"abd"] {
        let mut journal = Journal::new(3).unwrap();
        journal.record(0, b"abc").unwrap();
        journal.record(2, b"d").unwrap();
        assert_eq!(journal.check(0, bytes), Err(Error::Changed));
    }
    let mut journal = Journal::new(4).unwrap();
    journal.record(1, b"abc").unwrap();
    assert_eq!(journal.check(0, b"_ab"), Err(Error::Changed));
}

#[test]
fn invalid_requests_leave_the_journal_budget_untouched_and_replays_are_bounded() {
    let mut journal = Journal::new(orbita_zip::MAX_MANIFEST_REPORT).unwrap();
    assert_eq!(journal.record(0, b""), Err(Error::Storage));
    assert_eq!(journal.record(usize::MAX, b"x"), Err(Error::Storage));
    assert_eq!(
        journal.record(0, &alloc::vec![0;TRANSFER+1]),
        Err(Error::Storage)
    );
    for _ in 0..2 * 32768 + 128 {
        journal.record(0, b"x").unwrap();
    }
    assert_eq!(journal.record(0, b"x"), Err(Error::Limit));
    journal.check(0, b"x").unwrap();
}
