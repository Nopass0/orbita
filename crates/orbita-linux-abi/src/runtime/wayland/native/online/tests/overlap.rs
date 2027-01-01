//! Different contents in every 64 KiB half detect reordering as well
//! as skipped and repeated updates. The final 13 bytes are not padding.
use super::*;

#[cfg(feature = "source-tcp-quad")]
mod quad;

static ORDERED: Profile = Profile {
    path: "/programs/Local",
    title: "Local",
    len: 10 * PAIR + 13,
    #[cfg(feature = "source-tcp-pages")]
    pages: None,
    digest: [
        122, 208, 230, 86, 80, 83, 23, 77, 39, 38, 140, 20, 119, 41, 3, 191, 252, 70, 29, 172, 181,
        2, 138, 75, 117, 97, 215, 194, 25, 56, 255, 152,
    ],
};

#[derive(Clone, Copy, PartialEq)]
enum Hook {
    Run,
    Skip,
    Gap,
    Repeat,
    LateRefusal,
    EarlyFailure,
    LateFailure,
    Short,
    Retired,
    RemovedAtGap,
    BadData,
}

struct Stream {
    mode: Hook,
    offset: AtomicUsize,
    ordinary: AtomicUsize,
    offered: AtomicUsize,
    retired: AtomicBool,
}

impl Stream {
    fn new(mode: Hook) -> Arc<Self> {
        Arc::new(Self {
            mode,
            offset: AtomicUsize::new(0),
            ordinary: AtomicUsize::new(0),
            offered: AtomicUsize::new(0),
            retired: AtomicBool::new(false),
        })
    }

    fn fill(&self, at: usize, out: &mut [u8]) {
        assert_eq!(self.offset.fetch_add(out.len(), SeqCst), at);
        assert!(at.is_multiple_of(CHUNK) && at + out.len() <= ORDERED.len);
        for (i, half) in out.chunks_mut(CHUNK).enumerate() {
            half.fill((at / CHUNK + i + 1) as u8);
        }
    }
}

impl FileSource for Stream {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        panic!("no complete load")
    }
    fn range_len(&self) -> Option<usize> {
        Some(ORDERED.len)
    }
    fn range_failed(&self) -> bool {
        self.retired.load(SeqCst)
    }
    fn read_at(&self, at: usize, out: &mut [u8]) -> Result<usize, FsError> {
        assert!(out.len() <= CHUNK);
        self.ordinary.fetch_add(1, SeqCst);
        self.fill(at, out);
        Ok(out.len())
    }
    fn try_read_pair_at(&self, at: usize, out: &mut [u8]) -> Result<Option<usize>, FsError> {
        assert_eq!(out.len(), PAIR);
        self.fill(at, out);
        Ok(Some(PAIR))
    }
    fn try_read_pair_at_with_work(
        &self,
        at: usize,
        out: &mut [u8],
        work: &mut dyn FnMut(),
    ) -> Result<Option<usize>, FsError> {
        assert_eq!(out.len(), PAIR);
        assert!(at >= PAIR);
        self.offered.fetch_add(1, SeqCst);
        match self.mode {
            Hook::Gap if at == PAIR => return Ok(None),
            Hook::RemovedAtGap => {
                self.retired.store(true, SeqCst);
                return Ok(None);
            }
            Hook::EarlyFailure => return Err(FsError::Corrupted),
            Hook::Skip => {}
            _ => work(),
        }
        if self.mode == Hook::LateRefusal {
            return Ok(None);
        }
        self.fill(at, out);
        match self.mode {
            Hook::Repeat => work(),
            Hook::LateFailure => return Err(FsError::Corrupted),
            Hook::Short => return Ok(Some(CHUNK)),
            Hook::Retired => self.retired.store(true, SeqCst),
            Hook::BadData if at == PAIR => out[PAIR - 1] ^= 1,
            _ => {}
        }
        Ok(Some(PAIR))
    }
}

#[test]
fn ordered_hash_survives_skipped_work_a_gap_and_no_spare() {
    let _guard = SUCCESS.lock();
    for (mode, spare, offered, active, normal) in [
        (Hook::Run, true, 8, 8, 1),
        (Hook::Skip, true, 8, 0, 1),
        (Hook::Gap, true, 7, 6, 3),
        (Hook::Run, false, 0, 0, 1),
    ] {
        let stream = Stream::new(mode);
        let file: Arc<dyn FileSource> = stream.clone();
        let mut check = SourceTcp::new(&ORDERED, file.clone()).unwrap();
        if !spare {
            // The first allocation succeeded, the optional one did not.
            check.buffer.resize(PAIR, 0);
        }
        assert_eq!(stream.offset.load(SeqCst), 0);
        assert!(!check.advance(|| 0).unwrap());
        assert_eq!(stream.offset.load(SeqCst), MAX_BYTES);
        assert!(check.advance(|| 0).unwrap());
        assert_eq!(stream.offset.load(SeqCst), ORDERED.len);
        assert_eq!(stream.ordinary.load(SeqCst), normal);
        assert_eq!(stream.offered.load(SeqCst), offered);
        assert_eq!(check.prior.active_bytes, active * PAIR);
        check.admit("Local", &file).unwrap();
    }
}

#[test]
fn timeout_drains_the_previous_pair_before_returning() {
    let _guard = SUCCESS.lock();
    let stream = Stream::new(Hook::Run);
    let file: Arc<dyn FileSource> = stream.clone();
    let mut check = SourceTcp::new(&ORDERED, file.clone()).unwrap();
    let clock = AtomicUsize::new(0);
    let now = || clock.fetch_add(MAX_US as usize, SeqCst) as u64;
    let mut prefix = Sha256::new();
    for i in 0..10 {
        assert!(!check.advance(now).unwrap());
        assert_eq!(stream.offset.load(SeqCst), (i + 1) * PAIR);
        for half in 1..=2 {
            prefix.update(alloc::vec![(2*i+half) as u8; CHUNK]);
        }
        assert_eq!(check.hash.clone().finalize(), prefix.clone().finalize());
    }
    assert!(check.advance(now).unwrap());
    assert_eq!(stream.offered.load(SeqCst), 0);
    assert_eq!(check.prior.active_bytes, 0);
    check.admit("Local", &file).unwrap();
}

#[test]
fn failed_or_invalid_callbacks_and_corrupt_bytes_are_terminal() {
    for mode in [
        Hook::EarlyFailure,
        Hook::LateFailure,
        Hook::Repeat,
        Hook::LateRefusal,
        Hook::Short,
        Hook::Retired,
        Hook::RemovedAtGap,
        Hook::BadData,
    ] {
        let stream = Stream::new(mode);
        let file: Arc<dyn FileSource> = stream.clone();
        let mut check = SourceTcp::new(&ORDERED, file.clone()).unwrap();
        if mode == Hook::BadData {
            assert!(!check.advance(|| 0).unwrap());
        }
        assert!(check.advance(|| 0).is_err());
        let read = stream.offset.load(SeqCst);
        let offers = stream.offered.load(SeqCst);
        if mode == Hook::BadData {
            assert_eq!(read, ORDERED.len);
            assert_eq!(check.prior.active_bytes, 8 * PAIR);
        } else {
            assert_eq!(offers, 1);
            assert_eq!(stream.ordinary.load(SeqCst), 0);
            assert!(read == PAIR || read == 2 * PAIR);
        }
        stream.retired.store(false, SeqCst);
        assert!(check.advance(|| 0).is_err());
        assert_eq!(stream.offset.load(SeqCst), read);
        assert_eq!(stream.offered.load(SeqCst), offers);
        assert!(check.admit("Local", &file).is_err());
        assert_eq!(SourceTcp::new(&ORDERED, file).unwrap().percent(), 0);
    }
}
