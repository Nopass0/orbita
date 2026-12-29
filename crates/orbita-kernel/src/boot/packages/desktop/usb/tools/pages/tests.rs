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

fn value(index: usize) -> u8 { (index % 251) as u8 }

impl FileSource for Disk {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> { panic!("unexpected whole-file read") }
    fn range_len(&self) -> Option<usize> { Some(SIZE) }
    fn range_failed(&self) -> bool { self.retired.load(Ordering::SeqCst) }
    fn read_at(&self, at: usize, dst: &mut [u8]) -> Result<usize, FsError> {
        assert!(at.is_multiple_of(PAGE));
        assert!(dst.len() <= GROUP && at + dst.len() <= SIZE);
        assert!(dst.len().is_multiple_of(PAGE) || at + dst.len() == SIZE);
        let call = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        self.bytes.fetch_add(dst.len(), Ordering::SeqCst);
        for (i, byte) in dst.iter_mut().enumerate() { *byte = value(at + i); }
        if self.corrupt.load(Ordering::SeqCst) == call { dst[0] ^= 1; }
        if self.short.load(Ordering::SeqCst) == call { return Ok(dst.len() - 1); }
        if self.swapped.load(Ordering::SeqCst) == call { self.retired.store(true, Ordering::SeqCst); }
        Ok(dst.len())
    }
}

fn table() -> &'static [u8] {
    let mut pages = Vec::new();
    for source in (0..SIZE).map(value).collect::<Vec<_>>().chunks(PAGE) {
        pages.extend_from_slice(&Sha256::digest(source));
    }
    Box::leak(pages.into_boxed_slice())
}

fn fixture() -> (Arc<Disk>, Verified) {
    let disk = Arc::new(Disk::default());
    let input = Verified::new(disk.clone(), table(), SIZE).unwrap();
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
        (13, 4, 1, PAGE), (PAGE - 3, 9, 2, PAGE * 2),
        (0, GROUP, 1, GROUP), (2, GROUP, 3, GROUP + PAGE),
        (GROUP, PAGE + 193, 1, PAGE + 193), (SIZE - 1, 1, 1, 193),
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
            let fault = match kind { 0 => &disk.corrupt, 1 => &disk.short, _ => &disk.swapped };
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
    assert!(Verified::new(disk.clone(), table(), SIZE + 1).is_err());
    assert!(Verified::new(disk.clone(), &table()[32..], SIZE).is_err());
    for (offset, count) in [(0, GROUP + 1), (SIZE - 1, 2), (usize::MAX, 2)] {
        let mut dst = vec![0xdd; count];
        assert!(file.read_at(offset, &mut dst).is_err());
        assert!(dst.iter().all(|b| *b == 0));
    }
    assert_eq!(disk.calls.load(Ordering::SeqCst), 0);
    let mut pages = table().to_vec();
    for i in 0..32 { pages.swap(i, i + 32); }
    let source = Verified::new(disk, Box::leak(pages.into_boxed_slice()), SIZE).unwrap();
    assert!(source.read_at(0, &mut [0xaa; 4]).is_err());
    assert!(source.range_failed());
}
