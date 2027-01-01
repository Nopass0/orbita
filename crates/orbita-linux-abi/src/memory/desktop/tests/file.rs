use super::*;
use crate::store::desktop::file::{CHUNK, TEST_ROOT, tests::Synthetic};
use core::sync::atomic::Ordering;

#[cfg(any(feature = "source-rx32", feature = "launch-groups"))]
mod groups;
#[cfg(feature = "source-r128")]
mod pair;
#[cfg(feature = "source-tools")]
mod tool;

#[test]
fn split_disk_reads_only_edges_and_private_data_and_rolls_back_the_last_read() {
    let mut vm = Memory::default();
    let old = vm.allocate(PAGE, PAGE, 3).unwrap();
    vm.write(old, b"keep").unwrap();
    let raw = Synthetic::new(307_981_736);
    raw.fail.store(7, Ordering::Relaxed);
    assert!(vm.map_desktop_file(SPLIT_SIZE, raw.clone(), split().into_iter()).is_err());
    assert_eq!(raw.totals().0, 7);
    assert!(!vm.has_primary());
    assert_eq!((vm.pages.len(), vm.areas.len()), (1, 1));
    assert_eq!(vm.read(old, 4).unwrap(), b"keep");
    assert_eq!(Arc::strong_count(&raw), 1);

    let raw = Synthetic::new(307_981_736);
    let base = vm.map_desktop_file(SPLIT_SIZE, raw.clone(), split().into_iter()).unwrap();
    let edges = (P - 64) + 17 + (P - 320) + 29;
    let writable = (P - 448) + P + 71 + P + 123;
    assert_eq!(raw.totals(), (7, edges + writable));
    assert_eq!(vm.pages.len(), 1 + 11);
    assert_eq!(vm.read(base + 35 * PAGE + 319, 2).unwrap(), [0, 35]);
    assert_eq!(vm.read(base + 87 * PAGE + 122, 2).unwrap(), [86, 0]);
    assert_eq!(vm.read(base + 88 * PAGE, P).unwrap(), [0; P]);
    assert!(!vm.fault_primary(base + 20 * PAGE, 20));
    assert_eq!(raw.totals().0, 7);
    let rx = base + 42 * PAGE;
    assert!(vm.fault_primary(rx, 20));
    assert_eq!(vm.read(rx, 4).unwrap(), [42; 4]);
    let pages = if cfg!(feature = "source-rx32") { 8 } else { 12 };
    assert_eq!(raw.totals(), (8, edges + writable + pages * P));
}

#[test]
fn file_maps_only_private_edges_and_shares_the_original_group_on_low_memory_retry() {
    let raw = Synthetic::new(279_234_536);
    let mut vm = Memory::default();
    let base = vm.map_desktop_file(SIZE, raw.clone(), spans().into_iter()).unwrap();
    assert_eq!(base % ALIGN, 0);
    assert_eq!(vm.pages.len(), 7);
    assert_eq!(raw.totals(), (5, (P - 64) + 17 + 29 + (P - 448) + P + 71));
    assert_eq!(vm.read(base, 64).unwrap(), [0; 64]);
    assert_eq!(vm.read(base + 64, 4).unwrap(), [1; 4]);
    assert_eq!(vm.read(base + 81 * PAGE, 448).unwrap(), [0; 448]);
    assert_eq!(vm.read(base + 81 * PAGE + 448, 4).unwrap(), [81; 4]);
    assert_eq!(vm.read(base + 83 * PAGE + 71, 4).unwrap(), [0; 4]);
    assert_eq!(vm.read(base + 84 * PAGE, 4).unwrap(), [0; 4]);
    for at in [base - PAGE, base + 34 * PAGE, base + 80 * PAGE, base + SIZE] {
        assert_eq!(vm.read(at, 1), Err(EFAULT));
        assert!(!vm.fault_primary(at, 20));
    }
    let rx = base + 20 * PAGE;
    let ro = base + 42 * PAGE;
    assert!(!vm.fault_primary(rx, 6));
    assert!(!vm.fault_primary(ro, 20));
    assert_eq!(raw.totals().0, 5);
    vm.budget = Some(8);
    let before = raw.totals().1;
    assert!(vm.fault_primary(rx, 20));
    assert_eq!(vm.read(rx, 4).unwrap(), [21; 4]);
    assert_eq!(vm.pages.len(), 8);
    let group = if cfg!(feature = "source-rx32") { CHUNK / 2 } else { CHUNK };
    assert_eq!(raw.totals(), (6, before + group));
    assert!(!vm.fault_primary(ro, 20));
    assert_eq!(raw.totals().0, 6);
}

#[test]
fn disk_fork_and_protect_cannot_overwrite_source_or_change_the_parent() {
    let raw = Synthetic::new(2 << 20);
    let mut vm = Memory::default();
    let base = vm.map_desktop_file(SIZE, raw.clone(), spans().into_iter()).unwrap();
    let ro = base + 42 * PAGE;
    let rx = base + 12 * PAGE;
    let mut child = vm.fork(1).unwrap();
    assert!(!child.fault_primary(rx, 20));
    vm.exchange(&mut child).unwrap();
    assert!(vm.protect(rx, PAGE, 7).is_err());
    vm.protect(ro, PAGE, 3).unwrap();
    vm.write(ro, b"C").unwrap();
    assert!(!vm.executable_at(ro));
    vm.exchange(&mut child).unwrap();
    assert!(vm.fault_primary(ro, 4));
    assert_eq!(vm.read(ro, 1).unwrap(), [43]);
    assert!(vm.write(ro, b"P").is_err());
    assert!(!vm.executable_at(ro));
    assert!(vm.fault_primary(rx, 20));
}

#[test]
fn partial_disk_or_wrong_root_never_publishes_a_mapping_or_a_missing_leaf() {
    for n in 1..=5 {
        let raw = Synthetic::new(1 << 20);
        raw.fail.store(n, Ordering::Relaxed);
        let mut vm = Memory::default();
        let old = vm.allocate(PAGE, PAGE, 3).unwrap();
        vm.write(old, b"keep").unwrap();
        assert!(vm.map_desktop_file(SIZE, raw.clone(), spans().into_iter()).is_err());
        assert_eq!(raw.totals().0, n);
        assert!(!vm.has_primary());
        assert_eq!((vm.pages.len(), vm.areas.len()), (1, 1));
        assert_eq!(vm.read(old, 4).unwrap(), b"keep");
        assert_eq!(Arc::strong_count(&raw), 1);
    }
    for mode in 0..3 {
        let raw = Synthetic::new(1 << 20);
        let mut vm = Memory::default();
        let base = vm.map_desktop_file(SIZE, raw.clone(), spans().into_iter()).unwrap();
        match mode {
            0 => raw.short.store(6, Ordering::Relaxed),
            1 => raw.switch.store(6, Ordering::Relaxed),
            _ => TEST_ROOT.set(None),
        }
        let at = base + 20 * PAGE;
        assert!(!vm.fault_primary(at, 20));
        assert!(!vm.executable_at(at));
        TEST_ROOT.set(Some(4096));
        assert!(!vm.fault_primary(at, 20));
        assert_eq!(vm.pages.len(), 7);
        assert_eq!(raw.totals().0, if mode == 2 { 5 } else { 6 });
    }
}

#[test]
fn long_writable_segment_streams_without_touching_full_rx_or_read_only_pages() {
    let raw = Synthetic::new(279_234_536);
    let mut vm = Memory::default();
    const RX: usize = 240 << 20;
    const R: usize = 20 << 20;
    const RW: usize = 3 * CHUNK + 135;
    let start = RX + R;
    let size = (start + 4 * CHUNK) as u64;
    let rows = [
        (0, RX as u64, 5, 64, 64..RX),
        (RX as u64, R as u64, 1, 0, RX..start),
        (start as u64, (4 * CHUNK) as u64, 3, 0, start..start + RW),
    ];
    let base = vm.map_desktop_file(size, raw.clone(), rows.into_iter()).unwrap();
    assert_eq!(raw.totals(), (5, P - 64 + RW));
    assert_eq!(vm.pages.len(), 1 + 4 * CHUNK / P);
    assert_eq!(vm.read(base + start as u64 + RW as u64, 4).unwrap(), [0; 4]);
    assert_eq!(vm.read(base + size - 1, 1).unwrap(), [0]);
}

#[cfg(feature = "source-tcp-cache")]
#[test]
fn checked_file_cache_does_not_grant_writable_text_or_share_private_writes() {
    use crate::store::desktop::file::{DesktopFile, reuse::Startup};
    use orbita_fs::FileSource;
    let raw = Synthetic::new(1 << 20);
    let file: Arc<dyn FileSource> = raw.clone();
    let mut window = Startup::new(&file, spans()[1].4.clone(), spans()[2].4.clone(), usize::MAX).unwrap();
    window.enable_blocks(usize::MAX);
    window.collect(0, &source()).unwrap();
    let captured = Arc::new(window);
    let mut input = DesktopFile::open(file).unwrap();
    input.startup = Some(Arc::downgrade(&captured));
    let mut vm = Memory::default();
    let base = vm.map_open_desktop_file(SIZE, input, spans().into_iter()).unwrap();
    let (rx, ro, rw) = (base + 20 * PAGE, base + 42 * PAGE, base + 81 * PAGE + 448);
    assert!(vm.fault_primary(rx, 20));
    assert!(vm.executable_at(rx));
    assert_eq!(vm.read(rx, 1).unwrap(), [21]);
    assert!(vm.write(rx, b"x").is_err());
    assert!(!vm.fault_primary(ro, 20));
    assert!(vm.fault_primary(ro, 4));
    assert!(!vm.executable_at(ro));
    assert!(vm.write(ro, b"x").is_err());
    assert_eq!(vm.read(rw, 1).unwrap(), [81]);
    vm.write(rw, b"x").unwrap();
    assert!(!vm.executable_at(rw));
    assert_eq!(vm.read(rw, 1).unwrap(), b"x");
    assert_eq!(raw.totals(), (0, 0));
    drop(captured);
    assert_eq!(vm.read(rx, 1).unwrap(), [21]);
    assert!(vm.fault_primary(base + 77 * PAGE, 4));
    assert!(raw.totals().0 > 0);
}

#[cfg(feature = "source-tcp-reuse")]
#[test]
fn retained_disk_ranges_populate_private_bytes_and_r_faults_without_seeding_rx() {
    use crate::store::desktop::file::{DesktopFile, reuse::Startup};
    use orbita_fs::FileSource;
    let raw = Synthetic::new(1 << 20);
    let file: Arc<dyn FileSource> = raw.clone();
    let mut window = Startup::new(&file, spans()[1].4.clone(), spans()[2].4.clone(), usize::MAX).unwrap();
    let bytes = source();
    for (n, chunk) in bytes.chunks(CHUNK).enumerate() {
        window.collect(n * CHUNK, chunk).unwrap();
    }
    let captured = Arc::new(window);
    let mut input = DesktopFile::open(file).unwrap();
    input.startup = Some(Arc::downgrade(&captured));
    let mut vm = Memory::default();
    let base = vm.map_open_desktop_file(SIZE, input, spans().into_iter()).unwrap();
    assert_eq!(raw.totals(), (2, P - 64 + 17));
    assert_eq!(vm.read(base + 81 * PAGE, 448).unwrap(), [0; 448]);
    assert_eq!(vm.read(base + 81 * PAGE + 448, 4).unwrap(), [81; 4]);
    assert_eq!(vm.read(base + 83 * PAGE + 71, 4).unwrap(), [0; 4]);
    let (rx, ro) = (base + 20 * PAGE, base + 42 * PAGE);
    assert!(!vm.fault_primary(ro, 20));
    assert!(vm.fault_primary(ro, 4));
    assert_eq!(vm.read(ro, 1).unwrap(), [43]);
    assert_eq!(raw.totals().0, 2);
    assert!(vm.write(ro, b"x").is_err() && !vm.executable_at(ro));
    assert!(vm.fault_primary(rx, 20));
    assert_eq!(raw.totals().0, 3);
    assert!(vm.executable_at(rx));
    drop(captured);
    assert!(vm.fault_primary(base + 77 * PAGE, 4));
    assert!(raw.totals().0 > 3);
}
