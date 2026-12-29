//! The executable bytes are inert. Offsets and lengths are the reviewed
//! five-load helper layout, including a gap and a non-page-aligned RELRO end.
use super::*;

const LENGTH: usize = 9_678_384;
const IMAGE: u64 = 2369 * PAGE;
const READS: usize = 14;

fn ranges() -> [Span; 5] {
    [
        (0, 616 * PAGE, 1, 64, 64..2_521_952),
        (616 * PAGE, 1660 * PAGE, 5, 2944, 2_521_984..9_314_736),
        (2276 * PAGE, 83 * PAGE, 3, 432, 9_314_736..9_650_224),
        (2359 * PAGE, 8 * PAGE, 3, 48, 9_650_224..9_670_560),
        (2367 * PAGE, 2 * PAGE, 3, 0, 9_670_656..9_675_784),
    ]
}

#[test]
fn helper_private_edges_and_three_writable_regions_do_not_prefetch_full_code() {
    let mut vm = Memory::default();
    let raw = Synthetic::new(LENGTH);
    let base = vm.map_desktop_file(IMAGE, raw.clone(), ranges().into_iter()).unwrap();
    let edges = P - 64 + 2912 + P - 2944 + 432;
    let private = 335_488 + 20_336 + 5128;
    assert_eq!(raw.totals(), (READS, edges + private));
    assert_eq!(vm.pages.len(), 4 + 83 + 8 + 2);
    assert_eq!(vm.read(base, 64).unwrap(), [0; 64]);
    assert_eq!(vm.read(base + 64, 1).unwrap(), [1]);
    for (at, _, _, gap, file) in ranges() {
        let start = base + at + gap;
        let end = start + file.len() as u64;
        if gap > 0 {
            assert_eq!(vm.read(start - 1, 1).unwrap(), [0]);
        }
        assert_eq!(vm.read(start, 1).unwrap(), [(file.start / P + 1) as u8]);
        assert_eq!(vm.read(end - 1, 2).unwrap(), [((file.end - 1) / P + 1) as u8, 0]);
    }
    let rx = base + 800 * PAGE;
    assert!(!vm.fault_primary(base + 32 * PAGE, 20));
    assert_eq!(raw.totals().0, READS);
    assert!(vm.fault_primary(rx, 20));
    assert_eq!(vm.read(rx, 1).unwrap(), [800u16 as u8]);
    assert!(vm.write(rx, b"x").is_err());
    vm.write(base + IMAGE - 1, b"x").unwrap();
    assert_eq!(vm.read(base + IMAGE - 1, 1).unwrap(), b"x");
}

#[test]
fn helper_last_writable_read_rolls_back_the_whole_new_image() {
    let mut vm = Memory::default();
    let old = vm.allocate(PAGE, PAGE, 3).unwrap();
    vm.write(old, b"stay").unwrap();
    for fail in 1..=READS {
        let raw = Synthetic::new(LENGTH);
        raw.fail.store(fail, Ordering::Relaxed);
        assert!(vm.map_desktop_file(IMAGE, raw.clone(), ranges().into_iter()).is_err());
        assert_eq!(raw.totals().0, fail);
        assert_eq!(Arc::strong_count(&raw), 1);
        assert!(!vm.has_primary());
        assert_eq!((vm.pages.len(), vm.areas.len()), (1, 1));
        assert_eq!(vm.read(old, 4).unwrap(), b"stay");
    }
}

#[test]
fn helper_layout_is_confined_to_the_exact_disk_size_and_never_adds_executable_memory() {
    let mut vm = Memory::default();
    assert!(vm.map_desktop(IMAGE, Arc::new(vec![0; LENGTH]), ranges().into_iter()).is_err());
    for (size, length, rights) in [
        (IMAGE, LENGTH - 1, 3), (IMAGE, LENGTH + 1, 3), (IMAGE + PAGE, LENGTH, 3),
        (IMAGE, LENGTH, 5), (IMAGE, LENGTH, 7),
    ] {
        let raw = Synthetic::new(length);
        let mut rows = ranges();
        rows[4].2 = rights;
        assert!(vm.map_desktop_file(size, raw.clone(), rows.into_iter()).is_err());
        assert_eq!(raw.totals(), (0, 0));
        assert!(vm.areas.is_empty() && vm.pages.is_empty() && !vm.has_primary());
    }
}
