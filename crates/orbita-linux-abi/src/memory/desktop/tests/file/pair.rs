//! Mixed-length extents and a provider which cannot fall back after I/O.
use super::*;
use core::sync::atomic::AtomicUsize;
use orbita_fs::{FileSource, FsError};

#[cfg(all(
    feature = "source-cache-r256",
    not(any(feature = "launch-touch", feature = "launch-groups"))
))]
mod cached;
mod text;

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

fn expanded(four: bool, rights: u32, extra: usize) -> (u64, Vec<Span>) {
    let (size, mut v) = if four { (SPLIT_SIZE, split().to_vec()) } else { (SIZE, spans().to_vec()) };
    let index = v.iter().position(|s| s.2 == rights).unwrap();
    let bytes = extra * P;
    v[index].1 += bytes as u64;
    v[index].4.end += bytes;
    for s in &mut v[index + 1..] {
        s.0 += bytes as u64;
        s.4.start += bytes;
        s.4.end += bytes;
    }
    (size + bytes as u64, v)
}

fn image(four: bool) -> (u64, Vec<Span>) {
    expanded(four, 1, 64)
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

// Exercise both policies on the same two layouts. The sequential policy
// requires a complete resident predecessor before the first wide read.
fn target(vm: &mut Memory, base: u64, page: u64) -> u64 {
    if cfg!(feature = "source-r128-seq") {
        assert!(vm.fault_primary(base + 48 * PAGE, 4));
        base + 64 * PAGE
    } else {
        base + page * PAGE
    }
}

#[test]
fn data_only_on_both_supported_layouts_with_original_permissions() {
    for four in [true, false] {
        let (mut vm, raw, base) = setup(four, 0);
        let at = target(&mut vm, base, 86);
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
    let at = target(&mut vm, base, 91);
    let resident = vm.pages.len();
    vm.budget = Some(resident + 1);
    #[cfg(feature = "source-r128-profile")]
    vm.group_probe().unwrap().begin();
    assert!(vm.fault_primary(at, 4));
    assert_eq!(vm.pages.len(), resident + 1);
    assert_eq!(vm.read(at, 1).unwrap(), [((at - base) / PAGE + 1) as u8]);
    assert_eq!(raw.counts().1, 1);
    #[cfg(feature = "source-r128-profile")]
    {
        let report = vm.group_probe().unwrap().finish().unwrap();
        assert_eq!(report.wide_reads(), 1);
        assert!(alloc::format!("{report}").contains("r_reads=1 r_bytes=131072 r_max=131072 r_pages=1 "));
    }
    vm.budget = None;
    assert!(vm.fault_primary(at + PAGE, 4));
    assert_eq!(raw.counts().1, 1);
}

#[test]
fn pair_refusal_only_before_io_and_no_crossing_an_unmapped_hole() {
    for fault in [0, 1] {
        let (mut vm, raw, base) = setup(false, fault);
        let at = target(&mut vm, base, 84);
        let hole = base + if at == base + 64 * PAGE { 84 } else { 65 } * PAGE;
        if fault == 0 { vm.release(hole, PAGE).unwrap(); }
        let (calls, _) = raw.counts();
        let resident = vm.pages.len();
        assert!(vm.fault_primary(at, 4));
        assert_eq!(vm.pages.len(), resident + 16);
        assert_eq!(raw.counts(), (calls + 1, fault));
        if fault == 0 { assert_eq!(vm.read(hole, 1), Err(EFAULT)); }
    }
}

#[test]
fn no_retry_or_publication_after_transport_or_owner_failure() {
    for fault in 2..=5 {
        let (mut vm, raw, base) = setup(false, fault);
        let at = target(&mut vm, base, 68);
        let (calls, _) = raw.counts();
        let resident = vm.pages.len();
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
    let at = target(&mut vm, base, 70);
    assert_eq!(vm.read(at, 3).unwrap(), [((at - base) / PAGE + 1) as u8; 3]);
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
    assert_eq!(vm.read(at, 1).unwrap(), [((at - base) / PAGE + 1) as u8]);
    assert_eq!(raw.counts().1, 1);
}

#[cfg(feature = "source-r128-seq")]
#[test]
fn widen_only_on_a_forward_boundary_after_a_resident_ro_group() {
    let (mut vm, raw, base) = setup(false, 0);
    let (initial, _) = raw.counts();
    // A cold, aligned miss alone is not a reason to fetch the next 64 KiB.
    assert!(vm.fault_primary(base + 64 * PAGE, 4));
    assert_eq!(raw.counts(), (initial + 1, 0));
    assert!(vm.fault_primary(base + 80 * PAGE, 4));
    assert_eq!(raw.counts(), (initial + 2, 0));
    // The first page of the next pair now follows a full resident group.
    assert!(vm.fault_primary(base + 96 * PAGE + 128, 4));
    assert_eq!(raw.counts(), (initial + 2, 1));
    assert_eq!(vm.read(base + 127 * PAGE, 1).unwrap(), [128]);
    assert!(!vm.executable_at(base + 127 * PAGE));
    assert!(vm.write(base + 127 * PAGE, b"x").is_err());
}

#[cfg(feature = "source-r128-seq")]
#[test]
fn isolated_late_hole_and_replaced_predecessors_keep_the_ordinary_width() {
    for case in 0..5 {
        let (mut vm, raw, base) = setup(false, 0);
        let mut at = target(&mut vm, base, 64);
        let before = at - PAGE;
        match case {
            0 => at += PAGE,
            1 => at += 18 * PAGE,
            2 => vm.release(before, PAGE).unwrap(),
            3 => vm.release(at - 16 * PAGE, PAGE).unwrap(),
            _ => {
                vm.protect(before, PAGE, 3).unwrap();
                vm.write(before, b"Z").unwrap();
                vm.protect(before, PAGE, 1).unwrap();
            }
        }
        let (small, _) = raw.counts();
        let resident = vm.pages.len();
        assert!(vm.fault_primary(at, 4));
        assert_eq!(raw.counts(), (small + 1, 0));
        assert_eq!(vm.pages.len(), resident + 16);
    }
}

#[cfg(feature = "source-r128-next")]
#[test]
fn distant_publication_between_adjacent_faults_suppresses_read_ahead() {
    for four in [true, false] {
        let (mut vm, raw, base) = setup(four, 0);
        let at = target(&mut vm, base, 64);
        // First access unrelated executable pages in the same image. The
        // preceding read-only group remains resident but is no longer recent.
        let text = if four { 112 } else { 17 };
        assert!(vm.fault_primary(base + text * PAGE, 20));
        let (calls, wide) = raw.counts();
        assert!(vm.fault_primary(at, 4));
        assert_eq!(raw.counts(), (calls + 1, wide));
        assert!(!vm.pages.contains_key(&(at + 16 * PAGE)));
    }
}

#[cfg(feature = "source-r128-next")]
#[test]
fn a_fork_cannot_borrow_the_parent_read_hint() {
    let (mut vm, raw, base) = setup(false, 0);
    let at = target(&mut vm, base, 64);
    let mut child = vm.fork(1).unwrap();
    vm.exchange(&mut child).unwrap();
    let (calls, wide) = raw.counts();
    assert!(vm.fault_primary(at, 4));
    assert_eq!(raw.counts(), (calls + 1, wide));
    vm.exchange(&mut child).unwrap();
    assert!(vm.fault_primary(at, 4));
    assert_eq!(raw.counts(), (calls + 1, wide + 1));
}
