//! The same digest and time budget apply on both sides of a chunk boundary.
use super::*;

#[cfg(all(feature = "source-tcp-quad", not(feature = "source-tcp-work")))]
mod quad;

#[derive(Clone, Copy)]
enum Pair {
    Complete,
    Split,
    Short,
    Oversized,
    Fault,
    Removed,
    Changed,
    GoneBeforeIo,
    WrongSecondHalf,
}

struct Program {
    pair: Pair,
    len: AtomicUsize,
    retired: AtomicBool,
    attempts: AtomicUsize,
    bytes: AtomicUsize,
    normal: AtomicUsize,
}

impl Program {
    fn new(pair: Pair) -> Arc<Self> {
        Arc::new(Self {
            pair,
            len: AtomicUsize::new(LOCAL.len),
            retired: AtomicBool::new(false),
            attempts: AtomicUsize::new(0),
            bytes: AtomicUsize::new(0),
            normal: AtomicUsize::new(0),
        })
    }
    fn fill(&self, at: usize, out: &mut [u8]) {
        assert_eq!(self.bytes.fetch_add(out.len(), SeqCst), at);
        assert!(at + out.len() <= LOCAL.len);
        out.fill(b'a');
    }
}

impl FileSource for Program {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        panic!("not a whole-file loader")
    }
    fn range_len(&self) -> Option<usize> {
        Some(self.len.load(SeqCst))
    }
    fn range_failed(&self) -> bool {
        self.retired.load(SeqCst)
    }
    fn read_at(&self, at: usize, out: &mut [u8]) -> Result<usize, FsError> {
        assert!(out.len() <= CHUNK);
        self.normal.fetch_add(1, SeqCst);
        self.fill(at, out);
        Ok(out.len())
    }
    fn try_read_pair_at(&self, at: usize, out: &mut [u8]) -> Result<Option<usize>, FsError> {
        assert_eq!(out.len(), PAIR);
        assert!(at + PAIR <= LOCAL.len);
        self.attempts.fetch_add(1, SeqCst);
        match self.pair {
            Pair::GoneBeforeIo => {
                self.retired.store(true, SeqCst);
                return Ok(None);
            }
            Pair::Split if at == 0 => return Ok(None),
            _ => {}
        }
        self.fill(at, out);
        match self.pair {
            Pair::Short => return Ok(Some(CHUNK)),
            Pair::Oversized => return Ok(Some(PAIR + 1)),
            Pair::Fault => return Err(FsError::Corrupted),
            Pair::Removed => self.retired.store(true, SeqCst),
            Pair::Changed => self.len.store(LOCAL.len + 1, SeqCst),
            Pair::WrongSecondHalf => out[CHUNK] ^= 1,
            _ => {}
        }
        Ok(Some(PAIR))
    }
}

#[test]
fn contiguous_and_split_versions_hash_every_byte_once_inside_the_turn() {
    let _guard = SUCCESS.lock();
    for (pair, small, tries, normal) in [
        (Pair::Complete, false, 8, 2),
        (Pair::Split, false, 8, 4),
        (Pair::Complete, true, 0, 18),
    ] {
        let disk = Program::new(pair);
        let file: Arc<dyn FileSource> = disk.clone();
        let mut check = SourceTcp::new(&LOCAL, file.clone()).unwrap();
        assert_eq!(disk.attempts.load(SeqCst), 0);
        assert_eq!(disk.bytes.load(SeqCst), 0);
        if small {
            // The optional allocation failed, leaving just one ordinary chunk.
            check.buffer.resize(CHUNK, 0);
        }
        assert!(!check.advance(|| 0).unwrap());
        assert_eq!(disk.bytes.load(SeqCst), MAX_BYTES);
        assert!(check.advance(|| 0).unwrap());
        assert_eq!(disk.bytes.load(SeqCst), LOCAL.len);
        assert_eq!(disk.attempts.load(SeqCst), tries);
        assert_eq!(disk.normal.load(SeqCst), normal);
        check.admit("Local", &file).unwrap();
        let mut again = SourceTcp::new(&LOCAL, file.clone()).unwrap();
        assert!(again.advance(|| panic!("same immutable version")).unwrap());
        assert_eq!(disk.attempts.load(SeqCst), tries);
        assert_eq!(disk.normal.load(SeqCst), normal);
        disk.retired.store(true, SeqCst);
        assert!(again.admit("Local", &file).is_err());
    }
}

#[test]
fn expired_turn_stops_after_one_pair_and_corrupt_second_halves_never_admit() {
    let disk = Program::new(Pair::WrongSecondHalf);
    let file: Arc<dyn FileSource> = disk.clone();
    let mut check = SourceTcp::new(&LOCAL, file.clone()).unwrap();
    let clock = AtomicUsize::new(0);
    assert!(
        !check
            .advance(|| clock.fetch_add(MAX_US as usize, SeqCst) as u64)
            .unwrap()
    );
    assert_eq!(disk.bytes.load(SeqCst), PAIR);
    assert_eq!(disk.normal.load(SeqCst), 0);
    assert!(check.advance(|| 0).is_err());
    assert_eq!(disk.bytes.load(SeqCst), LOCAL.len);
    assert!(check.admit("Local", &file).is_err());
    assert_eq!(SourceTcp::new(&LOCAL, file).unwrap().percent(), 0);
}

#[test]
fn pair_errors_retirement_and_length_changes_prevent_both_retry_and_fallback() {
    for pair in [
        Pair::Short,
        Pair::Oversized,
        Pair::Fault,
        Pair::Removed,
        Pair::Changed,
        Pair::GoneBeforeIo,
    ] {
        let disk = Program::new(pair);
        let file: Arc<dyn FileSource> = disk.clone();
        let mut check = SourceTcp::new(&LOCAL, file.clone()).unwrap();
        assert!(check.advance(|| 0).is_err());
        assert_eq!(check.percent(), 0);
        disk.retired.store(false, SeqCst);
        disk.len.store(LOCAL.len, SeqCst);
        assert!(check.advance(|| 0).is_err());
        assert_eq!(disk.attempts.load(SeqCst), 1);
        assert_eq!(disk.normal.load(SeqCst), 0);
        assert!(check.admit("Local", &file).is_err());
        assert_eq!(SourceTcp::new(&LOCAL, file).unwrap().percent(), 0);
    }
}

#[cfg(feature = "source-tcp-reuse")]
#[test]
fn admission_alone_can_publish_a_complete_window_and_never_carries_it_over() {
    let _guard = SUCCESS.lock();
    for pair in [Pair::Complete, Pair::Split] {
        let disk = Program::new(pair);
        let file: Arc<dyn FileSource> = disk.clone();
        let mut check = SourceTcp::new(&LOCAL, file.clone()).unwrap();
        check.startup = Startup::new(&file, 65_540..500_000, 700_011..LOCAL.len, usize::MAX);
        assert_eq!(disk.bytes.load(SeqCst), 0);
        assert!(!check.advance(|| 0).unwrap());
        assert!(check.advance(|| 0).unwrap());
        let window = check.admit_capture("Local", &file).unwrap().unwrap();
        assert!(window.matches(&file));
        assert_eq!(disk.bytes.load(SeqCst), LOCAL.len);
        let again = SourceTcp::new(&LOCAL, file.clone()).unwrap();
        assert!(again.admit_capture("Local", &file).unwrap().is_none());
        assert_eq!(disk.bytes.load(SeqCst), LOCAL.len);
    }
}

#[cfg(feature = "source-tcp-cache")]
#[test]
fn complete_capture_can_be_abandoned_without_restarting_or_relaxing_admission() {
    let _guard = SUCCESS.lock();
    for pressure in [false, true] {
        let disk = Program::new(Pair::Complete);
        let file: Arc<dyn FileSource> = disk.clone();
        let mut check = SourceTcp::new(&LOCAL, file.clone()).unwrap();
        let mut capture = Startup::new(&file, 4..64, 80..144, usize::MAX).unwrap();
        capture.enable_blocks(usize::MAX);
        check.startup = Some(capture);
        assert!(!check.advance(|| 0).unwrap());
        assert!(!check.startup.as_ref().unwrap().matches(&file));
        check.release_under_pressure(if pressure { 0 } else { usize::MAX });
        assert!(check.advance(|| 0).unwrap());
        let receipt = check.admit_capture("Local", &file).unwrap();
        assert_eq!(receipt.is_some(), !pressure);
        assert_eq!(disk.bytes.load(SeqCst), LOCAL.len);
        let later = SourceTcp::new(&LOCAL, file.clone()).unwrap();
        assert!(later.admit_capture("Local", &file).unwrap().is_none());
    }
    let corrupt = Arc::new(Disk { corrupt: true, ..Disk::default() });
    let file: Arc<dyn FileSource> = corrupt.clone();
    let mut check = SourceTcp::new(&LOCAL, file.clone()).unwrap();
    let mut capture = Startup::new(&file, 4..64, 80..144, usize::MAX).unwrap();
    capture.enable_blocks(usize::MAX);
    check.startup = Some(capture);
    assert!(!check.advance(|| 0).unwrap());
    assert_eq!(check.advance(|| 0), Err(DENIED));
    assert!(check.admit_capture("Local", &file).is_err());
    assert_eq!(corrupt.reads.load(SeqCst), LOCAL.len);
}

#[cfg(feature = "source-tcp-reuse")]
#[test]
fn retained_prefixes_never_override_revocation_or_a_tail_digest_mismatch() {
    let _guard = SUCCESS.lock();
    for pair in [Pair::WrongSecondHalf, Pair::Removed, Pair::Changed, Pair::Short] {
        let disk = Program::new(pair);
        let file: Arc<dyn FileSource> = disk.clone();
        let mut check = SourceTcp::new(&LOCAL, file.clone()).unwrap();
        check.startup = Startup::new(&file, 4..64, 80..144, usize::MAX);
        while let Ok(false) = check.advance(|| 0) {}
        assert!(check.admit_capture("Local", &file).is_err());
    }
    let corrupt = Arc::new(Disk { corrupt: true, ..Disk::default() });
    let file: Arc<dyn FileSource> = corrupt.clone();
    let mut check = SourceTcp::new(&LOCAL, file.clone()).unwrap();
    check.startup = Startup::new(&file, 4..64, 80..144, usize::MAX);
    assert!(!check.advance(|| 0).unwrap());
    assert!(check.startup.as_ref().unwrap().matches(&file));
    assert_eq!(check.advance(|| 0), Err(DENIED));
    assert!(check.admit_capture("Local", &file).is_err());
    assert_eq!(corrupt.reads.load(SeqCst), LOCAL.len);
}
