//! Check ordering, fallback and revocation at every command width.
use super::*;

struct Wide {
    disk: Arc<Program>,
    policy: Pair,
    tries: AtomicUsize,
}

impl Wide {
    fn new(policy: Pair) -> Arc<Self> {
        Arc::new(Self {
            disk: Program::new(Pair::Complete),
            policy,
            tries: AtomicUsize::new(0),
        })
    }
}

impl FileSource for Wide {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        panic!("whole-file load")
    }

    fn range_len(&self) -> Option<usize> {
        self.disk.range_len()
    }

    fn range_failed(&self) -> bool {
        self.disk.range_failed()
    }

    fn read_at(&self, at: usize, out: &mut [u8]) -> Result<usize, FsError> {
        self.disk.read_at(at, out)
    }

    fn try_read_pair_at(&self, at: usize, out: &mut [u8]) -> Result<Option<usize>, FsError> {
        self.disk.try_read_pair_at(at, out)
    }

    fn try_read_quad_at(&self, at: usize, out: &mut [u8]) -> Result<Option<usize>, FsError> {
        assert_eq!(out.len(), QUAD);
        self.tries.fetch_add(1, SeqCst);
        match self.policy {
            Pair::GoneBeforeIo => {
                self.disk.retired.store(true, SeqCst);
                return Ok(None);
            }
            Pair::Split if at == 0 => return Ok(None),
            _ => {}
        }
        self.disk.fill(at, out);
        match self.policy {
            Pair::Short => return Ok(Some(PAIR)),
            Pair::Oversized => return Ok(Some(QUAD + 1)),
            Pair::Fault => return Err(FsError::Corrupted),
            Pair::Removed => self.disk.retired.store(true, SeqCst),
            Pair::Changed => self.disk.len.store(LOCAL.len - 1, SeqCst),
            Pair::WrongSecondHalf => out[QUAD - 1] ^= 1,
            _ => {}
        }
        Ok(Some(QUAD))
    }
}

#[test]
fn one_turn_covers_one_mib_and_a_gap_allows_a_pair_before_any_io() {
    let _guard = SUCCESS.lock();
    for (policy, small, tries, pairs) in [
        (Pair::Complete, false, 4, 0),
        (Pair::Split, false, 4, 2),
        (Pair::Complete, true, 0, 8),
    ] {
        let wide = Wide::new(policy);
        let file: Arc<dyn FileSource> = wide.clone();
        let mut check = SourceTcp::new(&LOCAL, file.clone()).unwrap();
        if small {
            check.buffer.resize(PAIR, 0);
        }
        assert_eq!(wide.tries.load(SeqCst), 0);
        assert!(!check.advance(|| 0).unwrap());
        assert_eq!(wide.disk.bytes.load(SeqCst), MAX_BYTES);
        assert_eq!(wide.tries.load(SeqCst), tries);
        assert_eq!(wide.disk.attempts.load(SeqCst), pairs);
        assert_eq!(wide.disk.normal.load(SeqCst), 0);
        assert!(check.advance(|| 0).unwrap());
        assert_eq!(wide.disk.bytes.load(SeqCst), LOCAL.len);
        assert_eq!(wide.disk.normal.load(SeqCst), 2);
        assert_eq!(wide.tries.load(SeqCst), tries);
        check.admit("Local", &file).unwrap();
    }
}

#[test]
fn expired_turn_stops_after_one_quad_and_corrupt_final_bytes_never_admit() {
    let disk = Wide::new(Pair::WrongSecondHalf);
    let file: Arc<dyn FileSource> = disk.clone();
    let mut check = SourceTcp::new(&LOCAL, file.clone()).unwrap();
    let clock = AtomicUsize::new(0);
    assert!(
        !check
            .advance(|| clock.fetch_add(MAX_US as usize, SeqCst) as u64)
            .unwrap()
    );
    assert_eq!(disk.disk.bytes.load(SeqCst), QUAD);
    assert_eq!(disk.disk.normal.load(SeqCst), 0);
    assert!(check.advance(|| 0).is_err());
    assert_eq!(disk.disk.bytes.load(SeqCst), LOCAL.len);
    assert!(check.admit("Local", &file).is_err());
    assert_eq!(SourceTcp::new(&LOCAL, file).unwrap().percent(), 0);
}

#[test]
fn quad_errors_retirement_and_length_changes_prevent_both_retry_and_fallback() {
    for pair in [
        Pair::Short,
        Pair::Oversized,
        Pair::Fault,
        Pair::Removed,
        Pair::Changed,
        Pair::GoneBeforeIo,
    ] {
        let disk = Wide::new(pair);
        let file: Arc<dyn FileSource> = disk.clone();
        let mut check = SourceTcp::new(&LOCAL, file.clone()).unwrap();
        assert!(check.advance(|| 0).is_err());
        assert_eq!(check.percent(), 0);
        disk.disk.retired.store(false, SeqCst);
        disk.disk.len.store(LOCAL.len, SeqCst);
        assert!(check.advance(|| 0).is_err());
        assert_eq!(disk.tries.load(SeqCst), 1);
        assert_eq!(disk.disk.attempts.load(SeqCst), 0);
        assert_eq!(disk.disk.normal.load(SeqCst), 0);
        assert!(check.admit("Local", &file).is_err());
        assert_eq!(SourceTcp::new(&LOCAL, file).unwrap().percent(), 0);
    }
}
