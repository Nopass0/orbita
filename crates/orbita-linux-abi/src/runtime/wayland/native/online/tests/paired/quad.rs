//! Check ordering, fallback and revocation at every command width.
use super::*;

#[cfg(feature = "source-tcp-cache")]
#[test]
fn faster_media_can_finish_the_tail_but_must_yield_at_the_first_deadline() {
    let _guard = SUCCESS.lock();
    let wide = Wide::new(Pair::Complete);
    let file: Arc<dyn FileSource> = wide.clone();
    let mut check = SourceTcp::new(&LOCAL, file.clone()).unwrap();
    assert!(LOCAL.len > MAX_BYTES && LOCAL.len <= 4 * MAX_BYTES);
    assert!(check.advance_burst(|| 0).unwrap());
    assert_eq!(wide.disk.bytes.load(SeqCst), LOCAL.len);
    assert!(check.ready());

    let slow = Wide::new(Pair::Complete);
    let mut check = SourceTcp::new(&LOCAL, slow.clone()).unwrap();
    let clock = core::cell::Cell::new(100_u64);
    assert!(!check.advance_burst(|| clock.replace(100 + MAX_US)).unwrap());
    assert_eq!(slow.disk.bytes.load(SeqCst), QUAD);
    slow.disk.retired.store(true, SeqCst);
    assert!(check.advance_burst(|| 0).is_err());
    assert_eq!(slow.disk.bytes.load(SeqCst), QUAD);
}

#[cfg(feature = "source-tcp-cache")]
#[test]
fn burst_rejects_a_bad_digest_or_an_interrupted_transfer_without_replay() {
    let _guard = SUCCESS.lock();
    for policy in [Pair::WrongSecondHalf, Pair::Short, Pair::Removed, Pair::Changed] {
        let wide = Wide::new(policy);
        let mut check = SourceTcp::new(&LOCAL, wide.clone()).unwrap();
        assert!(check.advance_burst(|| 0).is_err());
        let done = wide.disk.bytes.load(SeqCst);
        assert_eq!(done, if matches!(policy, Pair::WrongSecondHalf) { LOCAL.len } else { QUAD });
        assert!(check.advance_burst(|| 0).is_err());
        assert_eq!(wide.disk.bytes.load(SeqCst), done);
    }
}

struct Wide {
    disk: Arc<Program>,
    policy: Pair,
    #[cfg(feature = "source-tcp-512k")]
    larger: bool,
    tries: AtomicUsize,
}

impl Wide {
    fn new(policy: Pair) -> Arc<Self> {
        Arc::new(Self {
            disk: Program::new(Pair::Complete),
            policy,
            #[cfg(feature = "source-tcp-512k")]
            larger: false,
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
        #[cfg(feature = "source-tcp-512k")]
        if self.larger {
            self.disk.fill(at, out);
            return Ok(Some(QUAD));
        }
        self.attempt(at, out)
    }

    #[cfg(feature = "source-tcp-512k")]
    fn try_read_512k_at(&self, at: usize, out: &mut [u8]) -> Result<Option<usize>, FsError> {
        assert_eq!(out.len(), HALF_MIB);
        if !self.larger {
            return Ok(None);
        }
        self.attempt(at, out)
    }
}

impl Wide {
    fn attempt(&self, at: usize, out: &mut [u8]) -> Result<Option<usize>, FsError> {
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
            Pair::Oversized => return Ok(Some(out.len() + 1)),
            Pair::Fault => return Err(FsError::Corrupted),
            Pair::Removed => self.disk.retired.store(true, SeqCst),
            Pair::Changed => self.disk.len.store(LOCAL.len - 1, SeqCst),
            Pair::WrongSecondHalf => *out.last_mut().unwrap() ^= 1,
            _ => {}
        }
        Ok(Some(out.len()))
    }
}

#[cfg(feature = "source-tcp-512k")]
fn large(policy: Pair) -> Arc<Wide> {
    let mut source = Wide::new(policy);
    Arc::get_mut(&mut source).unwrap().larger = true;
    source
}

#[cfg(feature = "source-tcp-512k")]
#[test]
fn two_large_commands_or_one_and_two_quads_then_the_unaligned_tail() {
    let _guard = SUCCESS.lock();
    for (policy, capacity, attempts) in [
        (Pair::Complete, HALF_MIB, 2),
        (Pair::Split, HALF_MIB, 2),
        (Pair::Complete, QUAD, 0),
    ] {
        let wide = large(policy);
        let file: Arc<dyn FileSource> = wide.clone();
        let mut check = SourceTcp::new(&LOCAL, file.clone()).unwrap();
        if capacity < HALF_MIB {
            check.buffer.resize(capacity, 0);
        }
        assert_eq!(wide.tries.load(SeqCst), 0);
        assert!(!check.advance(|| 0).unwrap());
        assert_eq!(wide.disk.bytes.load(SeqCst), MAX_BYTES);
        assert_eq!(wide.tries.load(SeqCst), attempts);
        assert_eq!(wide.disk.normal.load(SeqCst), 0);
        assert!(check.advance(|| 0).unwrap());
        assert_eq!(wide.disk.bytes.load(SeqCst), LOCAL.len);
        assert_eq!(wide.disk.attempts.load(SeqCst), 0);
        assert_eq!(wide.disk.normal.load(SeqCst), 2);
        check.admit("Local", &file).unwrap();
    }
}

#[cfg(feature = "source-tcp-512k")]
#[test]
fn a_large_transfer_respects_time_slices_and_verifies_its_last_byte() {
    let wide = large(Pair::WrongSecondHalf);
    let file: Arc<dyn FileSource> = wide.clone();
    let mut check = SourceTcp::new(&LOCAL, file.clone()).unwrap();
    let clock = AtomicUsize::new(0);
    assert!(!check.advance(|| clock.fetch_add(MAX_US as usize, SeqCst) as u64).unwrap());
    assert_eq!(wide.disk.bytes.load(SeqCst), HALF_MIB);
    assert!(check.advance(|| 0).is_err());
    assert_eq!(wide.disk.bytes.load(SeqCst), LOCAL.len);
    assert!(check.admit("Local", &file).is_err());
}

#[cfg(feature = "source-tcp-512k")]
#[test]
fn a_failed_large_command_cannot_retry_with_a_smaller_request() {
    for policy in [Pair::Short, Pair::Oversized, Pair::Fault, Pair::Removed,
        Pair::Changed, Pair::GoneBeforeIo] {
        let wide = large(policy);
        let file: Arc<dyn FileSource> = wide.clone();
        let mut check = SourceTcp::new(&LOCAL, file.clone()).unwrap();
        assert!(check.advance(|| 0).is_err());
        assert_eq!(check.percent(), 0);
        wide.disk.retired.store(false, SeqCst);
        wide.disk.len.store(LOCAL.len, SeqCst);
        assert!(check.advance(|| 0).is_err());
        assert_eq!(wide.tries.load(SeqCst), 1);
        let bytes = if matches!(policy, Pair::GoneBeforeIo) { 0 } else { HALF_MIB };
        assert_eq!(wide.disk.bytes.load(SeqCst), bytes);
        assert_eq!(wide.disk.attempts.load(SeqCst), 0);
        assert_eq!(wide.disk.normal.load(SeqCst), 0);
        assert!(check.admit("Local", &file).is_err());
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
