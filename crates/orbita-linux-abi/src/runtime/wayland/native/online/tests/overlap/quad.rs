//! Full commands and fallback pairs can alternate within a single hash.
use super::*;

const WIDTH: usize = 2 * PAIR;

struct Quads(Arc<Stream>);

impl FileSource for Quads {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        panic!("no separate file preparation")
    }

    fn range_len(&self) -> Option<usize> {
        self.0.range_len()
    }

    fn range_failed(&self) -> bool {
        self.0.range_failed()
    }

    fn read_at(&self, at: usize, out: &mut [u8]) -> Result<usize, FsError> {
        self.0.read_at(at, out)
    }

    fn try_read_pair_at(&self, at: usize, out: &mut [u8]) -> Result<Option<usize>, FsError> {
        self.0.try_read_pair_at(at, out)
    }

    fn try_read_pair_at_with_work(
        &self,
        at: usize,
        out: &mut [u8],
        work: &mut dyn FnMut(),
    ) -> Result<Option<usize>, FsError> {
        self.0.try_read_pair_at_with_work(at, out, work)
    }

    fn try_read_quad_at(&self, at: usize, out: &mut [u8]) -> Result<Option<usize>, FsError> {
        assert_eq!(out.len(), WIDTH);
        self.0.fill(at, out);
        Ok(Some(WIDTH))
    }

    fn try_read_quad_at_with_work(
        &self,
        at: usize,
        out: &mut [u8],
        work: &mut dyn FnMut(),
    ) -> Result<Option<usize>, FsError> {
        assert_eq!(out.len(), WIDTH);
        self.0.offered.fetch_add(1, SeqCst);
        match self.0.mode {
            Hook::Gap if at == WIDTH => return Ok(None),
            Hook::EarlyFailure => return Err(FsError::Corrupted),
            Hook::Skip => {}
            _ => work(),
        }
        if self.0.mode == Hook::LateRefusal {
            return Ok(None);
        }
        self.0.fill(at, out);
        match self.0.mode {
            Hook::Repeat => work(),
            Hook::Short => return Ok(Some(PAIR)),
            Hook::LateFailure => return Err(FsError::Corrupted),
            Hook::Retired => self.0.retired.store(true, SeqCst),
            Hook::BadData if at == WIDTH => out[WIDTH - 1] ^= 1,
            _ => {}
        }
        Ok(Some(WIDTH))
    }
}

#[test]
fn overlap_covers_only_previous_bytes_including_mixed_command_widths() {
    let _guard = SUCCESS.lock();
    for (mode, spare, active, offers) in [
        (Hook::Run, true, 3 * WIDTH, 3),
        (Hook::Gap, true, 3 * WIDTH + PAIR, 5),
        (Hook::Skip, true, 0, 3),
        (Hook::Run, false, 0, 0),
    ] {
        let stream = Stream::new(mode);
        let file: Arc<dyn FileSource> = Arc::new(Quads(stream.clone()));
        let mut check = SourceTcp::new(&ORDERED, file.clone()).unwrap();
        if !spare {
            check.buffer.resize(WIDTH, 0);
        }
        assert_eq!(stream.offset.load(SeqCst), 0);
        assert!(!check.advance(|| 0).unwrap());
        assert_eq!(stream.offset.load(SeqCst), MAX_BYTES);
        assert!(check.advance(|| 0).unwrap());
        assert_eq!(stream.offset.load(SeqCst), ORDERED.len);
        assert_eq!(stream.ordinary.load(SeqCst), 1);
        assert_eq!(check.prior.active_bytes, active);
        assert_eq!(stream.offered.load(SeqCst), offers);
        check.admit("Local", &file).unwrap();
    }
}

#[test]
fn a_deadline_flushes_even_the_first_quad_before_returning_to_the_shell() {
    let _guard = SUCCESS.lock();
    let stream = Stream::new(Hook::Run);
    let file: Arc<dyn FileSource> = Arc::new(Quads(stream.clone()));
    let mut check = SourceTcp::new(&ORDERED, file.clone()).unwrap();
    let clock = AtomicUsize::new(0);
    let now = || clock.fetch_add(MAX_US as usize, SeqCst) as u64;
    let mut prefix = Sha256::new();
    for i in 0..5 {
        assert!(!check.advance(now).unwrap());
        assert_eq!(stream.offset.load(SeqCst), (i + 1) * WIDTH);
        for part in 1..=4 {
            prefix.update(alloc::vec![(4 * i + part) as u8; CHUNK]);
        }
        assert_eq!(check.hash.clone().finalize(), prefix.clone().finalize());
    }
    assert!(check.advance(now).unwrap());
    assert_eq!(check.prior.active_bytes, 0);
    check.admit("Local", &file).unwrap();
}

#[test]
fn errors_after_delayed_work_never_issue_a_fallback_or_admit_the_program() {
    let _guard = SUCCESS.lock();
    for mode in [
        Hook::EarlyFailure,
        Hook::LateFailure,
        Hook::LateRefusal,
        Hook::Short,
        Hook::Repeat,
        Hook::Retired,
        Hook::BadData,
    ] {
        let stream = Stream::new(mode);
        let file: Arc<dyn FileSource> = Arc::new(Quads(stream.clone()));
        let mut check = SourceTcp::new(&ORDERED, file.clone()).unwrap();
        if mode == Hook::BadData {
            assert!(!check.advance(|| 0).unwrap());
        }
        assert!(check.advance(|| 0).is_err());
        let at = stream.offset.load(SeqCst);
        if mode == Hook::BadData {
            assert_eq!(at, ORDERED.len);
        } else {
            assert!(at == WIDTH || at == 2 * WIDTH);
            assert_eq!(stream.offered.load(SeqCst), 1);
            assert_eq!(stream.ordinary.load(SeqCst), 0);
        }
        stream.retired.store(false, SeqCst);
        assert!(check.advance(|| 0).is_err());
        assert_eq!(stream.offset.load(SeqCst), at);
        assert!(check.admit("Local", &file).is_err());
        assert_eq!(SourceTcp::new(&ORDERED, file).unwrap().percent(), 0);
    }
}
