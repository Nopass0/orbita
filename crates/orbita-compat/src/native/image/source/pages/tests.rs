use super::*;
use alloc::{boxed::Box, vec};
use core::sync::atomic::AtomicUsize;

const SIZE: usize = GROUP + PAGE + 193;

#[derive(Default)]
struct Disk {
    calls: AtomicUsize,
    bytes: AtomicUsize,
    corrupt: AtomicUsize,
    short: AtomicUsize,
    swapped: AtomicUsize,
    retired: AtomicBool,
}

fn value(index: usize) -> u8 {
    (index % 251) as u8
}

impl FileSource for Disk {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        panic!("unexpected whole-file read")
    }
    fn range_len(&self) -> Option<usize> {
        Some(SIZE)
    }
    fn range_failed(&self) -> bool {
        self.retired.load(Ordering::SeqCst)
    }
    fn read_at(&self, at: usize, dst: &mut [u8]) -> Result<usize, FsError> {
        assert!(at.is_multiple_of(PAGE));
        assert!(dst.len() <= GROUP && at + dst.len() <= SIZE);
        assert!(dst.len().is_multiple_of(PAGE) || at + dst.len() == SIZE);
        let call = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        self.bytes.fetch_add(dst.len(), Ordering::SeqCst);
        for (i, byte) in dst.iter_mut().enumerate() {
            *byte = value(at + i);
        }
        if self.corrupt.load(Ordering::SeqCst) == call {
            dst[0] ^= 1;
        }
        if self.short.load(Ordering::SeqCst) == call {
            return Ok(dst.len() - 1);
        }
        if self.swapped.load(Ordering::SeqCst) == call {
            self.retired.store(true, Ordering::SeqCst);
        }
        Ok(dst.len())
    }
}

fn table_for(len: usize) -> &'static [u8] {
    let mut pages = Vec::new();
    for source in (0..len).map(value).collect::<Vec<_>>().chunks(PAGE) {
        pages.extend_from_slice(&Sha256::digest(source));
    }
    Box::leak(pages.into_boxed_slice())
}

fn fixture() -> (Arc<Disk>, Verified) {
    let disk = Arc::new(Disk::default());
    let input = Verified::new(disk.clone(), table_for(SIZE), SIZE).unwrap();
    assert_eq!(disk.calls.load(Ordering::SeqCst), 0);
    (disk, input)
}

#[test]
fn probes_crossings_groups_and_final_unpadded_page_are_exact() {
    let (disk, file) = fixture();
    assert_eq!(file.range_len(), Some(SIZE));
    assert!(file.load().is_err());
    assert_eq!(file.read_at(SIZE, &mut []), Ok(0));
    assert_eq!(disk.calls.load(Ordering::SeqCst), 0);
    for (at, count, commands, verified) in [
        (13, 4, 1, PAGE),
        (PAGE - 3, 9, 2, PAGE * 2),
        (0, GROUP, 1, GROUP),
        (2, GROUP, 3, GROUP + PAGE),
        (GROUP, PAGE + 193, 1, PAGE + 193),
        (SIZE - 1, 1, 1, 193),
    ] {
        let mut out = vec![0; count];
        assert_eq!(file.read_at(at, &mut out), Ok(count));
        assert!(out.iter().enumerate().all(|(i, &b)| b == value(at + i)));
        assert_eq!(disk.calls.swap(0, Ordering::SeqCst), commands);
        assert_eq!(disk.bytes.swap(0, Ordering::SeqCst), verified);
    }
}

#[test]
fn damaged_unrequested_prefix_short_reads_and_replacements_expose_no_bytes() {
    for kind in 0..3 {
        for call in 1..=3 {
            let (disk, file) = fixture();
            let fault = match kind {
                0 => &disk.corrupt,
                1 => &disk.short,
                _ => &disk.swapped,
            };
            fault.store(call, Ordering::SeqCst);
            let mut out = vec![99; GROUP];
            assert!(file.read_at(8, &mut out).is_err());
            assert!(out.iter().all(|b| *b == 0));
            assert!(file.range_failed());
            assert!(file.read_at(0, &mut [1]).is_err());
            assert_eq!(disk.calls.load(Ordering::SeqCst), call);
        }
    }
}

#[test]
fn bad_geometry_is_rejected_without_reads_and_pages_do_not_alias() {
    let (disk, file) = fixture();
    assert!(Verified::new(disk.clone(), table_for(SIZE), SIZE + 1).is_err());
    assert!(Verified::new(disk.clone(), &table_for(SIZE)[32..], SIZE).is_err());
    for (offset, count) in [(0, GROUP + 1), (SIZE - 1, 2), (usize::MAX, 2)] {
        let mut dst = vec![0xdd; count];
        assert!(file.read_at(offset, &mut dst).is_err());
        assert!(dst.iter().all(|b| *b == 0));
    }
    assert_eq!(disk.calls.load(Ordering::SeqCst), 0);
    let mut pages = table_for(SIZE).to_vec();
    for i in 0..32 {
        pages.swap(i, i + 32);
    }
    let source = Verified::new(disk, Box::leak(pages.into_boxed_slice()), SIZE).unwrap();
    assert!(source.read_at(0, &mut [0xaa; 4]).is_err());
    assert!(source.range_failed());
}

#[cfg(feature = "source-verified-pair")]
mod paired {
    use super::*;

    const WIDE: usize = 2 * GROUP;
    const LEN: usize = PAGE + WIDE;

    #[derive(Clone, Copy)]
    enum Mode {
        Complete,
        Decline,
        Corrupt(usize),
        Short,
        Swap,
        Fault,
    }

    struct Pair {
        mode: Mode,
        calls: AtomicUsize,
        retired: AtomicBool,
    }

    impl FileSource for Pair {
        fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
            panic!("unexpected full read")
        }
        fn range_len(&self) -> Option<usize> {
            Some(LEN)
        }
        fn range_failed(&self) -> bool {
            self.retired.load(Ordering::Acquire)
        }
        fn read_at(&self, at: usize, dst: &mut [u8]) -> Result<usize, FsError> {
            assert!(dst.len() <= GROUP);
            self.calls.fetch_add(1, Ordering::Relaxed);
            for (i, byte) in dst.iter_mut().enumerate() {
                *byte = value(at + i);
            }
            Ok(dst.len())
        }
        fn try_read_pair_at(&self, at: usize, dst: &mut [u8]) -> Result<Option<usize>, FsError> {
            assert_eq!((at, dst.len()), (PAGE, WIDE));
            if matches!(self.mode, Mode::Decline) {
                return Ok(None);
            }
            self.calls.fetch_add(1, Ordering::Relaxed);
            for (i, byte) in dst.iter_mut().enumerate() {
                *byte = value(at + i);
            }
            match self.mode {
                Mode::Corrupt(index) => dst[index] ^= 1,
                Mode::Short => return Ok(Some(WIDE - 1)),
                Mode::Swap => self.retired.store(true, Ordering::Release),
                Mode::Fault => return Err(FsError::InvalidHandle),
                _ => {}
            }
            Ok(Some(WIDE))
        }
    }

    fn fixture(mode: Mode) -> (Arc<Pair>, Verified) {
        let disk = Arc::new(Pair {
            mode,
            calls: AtomicUsize::new(0),
            retired: AtomicBool::new(false),
        });
        let file = Verified::new(disk.clone(), table_for(LEN), LEN).unwrap();
        (disk, file)
    }

    #[test]
    fn one_command_returns_the_exact_same_verified_pages_as_two_reads() {
        let (disk, file) = fixture(Mode::Complete);
        let mut pair = vec![0; WIDE];
        assert_eq!(file.try_read_pair_at(PAGE, &mut pair), Ok(Some(WIDE)));
        assert_eq!(disk.calls.load(Ordering::Relaxed), 1);
        let (disk, file) = fixture(Mode::Decline);
        let mut ordinary = vec![0; WIDE];
        assert_eq!(file.try_read_pair_at(PAGE, &mut ordinary), Ok(None));
        assert_eq!(file.try_read_pair_at(512, &mut ordinary), Ok(None));
        assert_eq!(
            file.try_read_pair_at(PAGE, &mut ordinary[..GROUP]),
            Ok(None)
        );
        assert!(file.try_read_pair_at(usize::MAX, &mut ordinary).is_err());
        assert_eq!(disk.calls.load(Ordering::Relaxed), 0);
        for (i, chunk) in ordinary.chunks_mut(GROUP).enumerate() {
            assert_eq!(file.read_at(PAGE + i * GROUP, chunk), Ok(GROUP));
        }
        assert_eq!(disk.calls.load(Ordering::Relaxed), 2);
        assert_eq!(pair, ordinary);
    }

    #[test]
    fn any_unverified_page_or_failed_command_retires_both_paths_and_clears_output() {
        for mode in [
            Mode::Corrupt(0),
            Mode::Corrupt(GROUP),
            Mode::Corrupt(WIDE - 1),
            Mode::Short,
            Mode::Swap,
            Mode::Fault,
        ] {
            let (disk, file) = fixture(mode);
            let mut out = vec![0xaa; WIDE];
            assert!(file.try_read_pair_at(PAGE, &mut out).is_err());
            assert!(out.iter().all(|b| *b == 0));
            assert!(file.range_failed());
            assert!(file.try_read_pair_at(PAGE, &mut out).is_err());
            assert!(file.read_at(PAGE, &mut out[..4]).is_err());
            assert_eq!(disk.calls.load(Ordering::Relaxed), 1);
        }
    }
}

#[test]
fn registration_binds_measured_table_to_one_live_source_without_reading_program() {
    use orbita_fs::{BlockSize, FsCapabilities, VolumeId};
    let block = BlockSize(4096);
    let mut fs = MemoryVolume::new(
        VolumeId(1),
        block,
        4096,
        FsCapabilities {
            block_size: block,
            features: &[],
        },
    );
    fs.create_dir_all("/programs").unwrap();
    let path = "/programs/client";
    let (disk, view) = fixture();
    let root: [u8; 32] = Sha256::digest(table_for(SIZE)).into();
    let seal = view.install(&mut fs, path).unwrap();
    let original = fs.file_source(path).unwrap();
    assert!(seal.matches(&original, SIZE, &root));
    assert!(!seal.matches(&original, SIZE - 1, &root));
    assert!(!seal.matches(&original, SIZE, &[0; 32]));
    assert!(matches!(
        fixture().1.install(&mut fs, path),
        Err(FsError::AlreadyExists)
    ));
    assert_eq!(disk.calls.load(Ordering::SeqCst), 0);

    let second = Verified::new(disk.clone(), table_for(SIZE), SIZE)
        .unwrap()
        .install(&mut fs, "/programs/second")
        .unwrap();
    assert!(!second.matches(&original, SIZE, &root));
    fs.remove_path(path).unwrap();
    fs.install_source(path, SIZE, disk.clone()).unwrap();
    let replaced = fs.file_source(path).unwrap();
    assert!(!seal.matches(&replaced, SIZE, &root));
    assert_eq!(disk.calls.load(Ordering::SeqCst), 0);

    // A retained old handle is still verified, and fails closed on a bad page.
    disk.corrupt.store(1, Ordering::SeqCst);
    let mut buf = [0xaa; 12];
    assert!(original.read_at(12, &mut buf).is_err());
    assert_eq!(buf, [0; 12]);
    assert!(!seal.matches(&original, SIZE, &root));
    assert!(original.read_at(12, &mut buf).is_err());
    assert_eq!(disk.calls.load(Ordering::SeqCst), 1);
}
