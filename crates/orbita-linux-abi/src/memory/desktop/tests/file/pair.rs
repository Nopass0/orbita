//! Mixed-length extents and a provider which cannot fall back after I/O.
use super::*;
use core::sync::atomic::AtomicUsize;
use orbita_fs::{FileSource, FsError};

#[derive(Default)]
struct Raw {
    wide: AtomicUsize,
    small: AtomicUsize,
    fault: usize,
}

impl FileSource for Raw {
    fn load(&self) -> core::result::Result<Arc<Vec<u8>>, FsError> { panic!("full load") }
    fn range_len(&self) -> Option<usize> { Some(279_234_536) }

    fn read_at(&self, start: usize, out: &mut [u8]) -> core::result::Result<usize, FsError> {
        assert!(out.len() <= CHUNK);
        self.small.fetch_add(1, Ordering::Relaxed);
        Self::fill(start, out);
        Ok(out.len())
    }

    fn try_read_pair_at(
        &self, start: usize, out: &mut [u8],
    ) -> core::result::Result<Option<usize>, FsError> {
        assert!(start.is_multiple_of(P));
        assert_eq!(out.len(), 2 * CHUNK);
        self.wide.fetch_add(1, Ordering::Relaxed);
        if self.fault == 1 { return Ok(None); }
        Self::fill(start, out);
        match self.fault {
            2 => return Err(FsError::Corrupted),
            3 => return Ok(Some(out.len() - 1)),
            4 => TEST_ROOT.set(Some(8192)),
            5 => { TEST_ROOT.set(None); return Ok(None); }
            _ => {}
        }
        Ok(Some(out.len()))
    }
}

impl Raw {
    fn fill(at: usize, out: &mut [u8]) {
        for (i, b) in out.iter_mut().enumerate() { *b = ((at + i) / P + 1) as u8; }
    }

    fn counts(&self) -> (usize, usize) {
        (self.small.load(Ordering::Relaxed), self.wide.load(Ordering::Relaxed))
    }
}

fn image(four: bool) -> (u64, Vec<Span>) {
    let (size, mut v) = if four { (SPLIT_SIZE, split().to_vec()) } else { (SIZE, spans().to_vec()) };
    let ro = usize::from(!four);
    v[ro].1 += 64 * PAGE;
    v[ro].4.end += 64 * P;
    for s in &mut v[ro + 1..] {
        s.0 += 64 * PAGE;
        s.4.start += 64 * P;
        s.4.end += 64 * P;
    }
    (size + 64 * PAGE, v)
}

fn setup(four: bool, fault: usize) -> (Memory, Arc<Raw>, u64) {
    TEST_ROOT.set(Some(4096));
    let raw = Arc::new(Raw { fault, ..Raw::default() });
    let mut vm = Memory::default();
    let (size, spans) = image(four);
    let base = vm.map_desktop_file(size, raw.clone(), spans.into_iter()).unwrap();
    assert_eq!(raw.counts().1, 0);
    (vm, raw, base)
}

#[test]
fn data_only_on_both_supported_layouts_with_original_permissions() {
    for four in [true, false] {
        let (mut vm, raw, base) = setup(four, 0);
        let at = base + 86 * PAGE;
        let first = base + 64 * PAGE;
        let (calls, _) = raw.counts();
        let resident = vm.pages.len();
        assert!(!vm.fault_primary(at, 6) && !vm.fault_primary(at, 20));
        assert_eq!(raw.counts(), (calls, 0));
        assert!(vm.fault_primary(at, 4));
        assert_eq!(vm.pages.len(), resident + 32);
        assert_eq!(vm.read(first, 1).unwrap(), [65]);
        assert_eq!(vm.read(first + 32 * PAGE - 1, 1).unwrap(), [96]);
        assert!(!vm.executable_at(at));
        assert!(vm.write(at, b"x").is_err());
        assert!(!vm.fault_primary(first + 31 * PAGE, 4));
        assert_eq!(raw.counts(), (calls, 1));
        let rx = base + if four { 115 } else { 22 } * PAGE;
        assert!(vm.fault_primary(rx, 20));
        assert!(vm.executable_at(rx));
        assert_eq!(raw.counts(), (calls + 1, 1));
        let edge = base + if four { 12 } else { 42 } * PAGE;
        assert!(vm.fault_primary(edge, 4));
        assert_eq!(raw.counts(), (calls + 2, 1));
    }
}

#[test]
fn enomem_publishes_only_one_verified_leaf_and_counts_full_transfer() {
    let (mut vm, raw, base) = setup(false, 0);
    let resident = vm.pages.len();
    let at = base + 91 * PAGE;
    vm.budget = Some(resident + 1);
    #[cfg(feature = "source-r128-profile")]
    vm.group_probe().unwrap().begin();
    assert!(vm.fault_primary(at, 4));
    assert_eq!(vm.pages.len(), resident + 1);
    assert_eq!(vm.read(at, 1).unwrap(), [92]);
    assert_eq!(raw.counts().1, 1);
    #[cfg(feature = "source-r128-profile")]
    {
        let report = vm.group_probe().unwrap().finish().unwrap();
        assert_eq!(report.wide_reads(), 1);
        assert!(alloc::format!("{report}").contains("r_reads=1 r_bytes=131072 r_max=131072 r_pages=1 "));
    }
    vm.budget = None;
    assert!(vm.fault_primary(at - PAGE, 4));
    assert_eq!(raw.counts().1, 1);
}

#[test]
fn pair_refusal_only_before_io_and_no_crossing_an_unmapped_hole() {
    for fault in [0, 1] {
        let (mut vm, raw, base) = setup(false, fault);
        let hole = base + 65 * PAGE;
        if fault == 0 { vm.release(hole, PAGE).unwrap(); }
        let (calls, _) = raw.counts();
        let resident = vm.pages.len();
        assert!(vm.fault_primary(base + 84 * PAGE, 4));
        assert_eq!(vm.pages.len(), resident + 16);
        assert_eq!(raw.counts(), (calls + 1, fault));
        if fault == 0 { assert_eq!(vm.read(hole, 1), Err(EFAULT)); }
    }
}

#[test]
fn no_retry_or_publication_after_transport_or_owner_failure() {
    for fault in 2..=5 {
        let (mut vm, raw, base) = setup(false, fault);
        let (calls, _) = raw.counts();
        let resident = vm.pages.len();
        let at = base + 68 * PAGE;
        assert!(!vm.fault_primary(at, 4));
        TEST_ROOT.set(Some(4096));
        assert!(!vm.fault_primary(at, 4));
        assert_eq!(vm.pages.len(), resident);
        assert_eq!(raw.counts(), (calls, 1));
    }
}

#[test]
fn resident_or_non_hardware_reads_do_not_widen_and_cow_stays_private() {
    let mut vm = Memory::default();
    let (size, spans) = image(false);
    let base = vm.map_desktop(size, source(), spans.into_iter()).unwrap();
    let resident = vm.pages.len();
    assert!(vm.fault_primary(base + 70 * PAGE, 4));
    assert_eq!(vm.pages.len(), resident + 16);

    let (mut vm, raw, base) = setup(false, 0);
    let at = base + 70 * PAGE;
    assert_eq!(vm.read(at, 3).unwrap(), [71; 3]);
    assert_eq!(raw.counts().1, 0);
    let mut child = vm.fork(1).unwrap();
    assert!(!child.fault_primary(at, 4));
    vm.exchange(&mut child).unwrap();
    vm.protect(at, PAGE, 3).unwrap();
    vm.write(at, b"C").unwrap();
    assert!(!vm.executable_at(at));
    assert_eq!(raw.counts().1, 0);
    vm.exchange(&mut child).unwrap();
    assert!(vm.fault_primary(at, 4));
    assert_eq!(vm.read(at, 1).unwrap(), [71]);
    assert_eq!(raw.counts().1, 1);
}
