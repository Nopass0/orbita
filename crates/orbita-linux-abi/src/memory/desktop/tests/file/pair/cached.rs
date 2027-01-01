//! Larger groups are confined to the active startup lease. A disk-backed
//! fault without that lease keeps its existing pair or ordinary read size.
use super::*;
use crate::store::desktop::file::{DesktopFile, reuse::Startup};

fn cached(blocks: bool) -> (Memory, u64, Arc<Synthetic>, Arc<Startup>) {
    TEST_ROOT.set(Some(4096));
    let (size, layout) = image(false);
    let raw = Synthetic::new(1 << 20);
    let file: Arc<dyn FileSource> = raw.clone();
    let mut window = Startup::new(&file, layout[1].4.clone(), layout[2].4.clone(), usize::MAX).unwrap();
    if blocks {
        window.enable_blocks(usize::MAX);
    }
    window.collect(0, &source()).unwrap();
    let held = Arc::new(window);
    let mut input = DesktopFile::open(file).unwrap();
    input.startup = Some(Arc::downgrade(&held));
    let mut vm = Memory::default();
    let base = vm.map_open_desktop_file(size, input, layout.into_iter()).unwrap();
    (vm, base, raw, held)
}

#[test]
fn verified_contiguous_data_only_after_the_preceding_read_only_group() {
    let (mut vm, base, raw, _held) = cached(true);
    let at = base + 64 * PAGE;
    assert!(vm.fault_primary(at - 16 * PAGE, 4));
    let before = vm.pages.len();
    assert!(!vm.fault_primary(at, 20));
    assert!(!vm.fault_primary(at, 6));
    assert!(vm.fault_primary(at, 4));
    assert_eq!(vm.pages.len(), before + 64);
    assert_eq!(vm.read(at, 1).unwrap(), [65]);
    assert_eq!(vm.read(at + 64 * PAGE - 1, 1).unwrap(), [128]);
    assert!(!vm.executable_at(at));
    assert!(vm.write(at + 63 * PAGE, b"x").is_err());
    assert_eq!(raw.totals(), (0, 0));
}

#[test]
fn isolated_faults_and_partial_copies_keep_the_old_widths() {
    for (blocks, previous, pages) in [(true, false, 16), (false, true, 32)] {
        let (mut vm, base, raw, _held) = cached(blocks);
        let at = base + 64 * PAGE;
        if previous {
            assert!(vm.fault_primary(at - 16 * PAGE, 4));
        }
        let reads = raw.totals();
        let before = vm.pages.len();
        assert!(vm.fault_primary(at, 4));
        assert_eq!(vm.pages.len(), before + pages);
        assert_eq!(raw.totals(), reads);
    }
}

#[test]
fn released_lease_does_not_increase_device_reads_and_a_different_root_cannot_publish() {
    let (mut vm, base, raw, held) = cached(true);
    let at = base + 64 * PAGE;
    assert!(vm.fault_primary(at - 16 * PAGE, 4));
    let before = vm.pages.len();
    TEST_ROOT.set(Some(8192));
    assert!(!vm.fault_primary(at, 4));
    TEST_ROOT.set(Some(4096));
    assert_eq!(raw.totals(), (0, 0));
    assert_eq!(vm.pages.len(), before);
    drop(held);
    assert!(!vm.fault_primary(at, 4));
    assert_eq!(raw.totals(), (0, 0));

    let (mut vm, base, raw, held) = cached(true);
    let at = base + 64 * PAGE;
    assert!(vm.fault_primary(at - 16 * PAGE, 4));
    let before = vm.pages.len();
    drop(held);
    assert!(vm.fault_primary(at, 4));
    assert_eq!(vm.pages.len(), before + 16);
    assert_eq!(raw.totals(), (1, CHUNK));
}

#[test]
fn under_memory_pressure_publish_only_the_requested_leaf_without_rereading() {
    let (mut vm, base, raw, _held) = cached(true);
    let at = base + 64 * PAGE;
    assert!(vm.fault_primary(at - 16 * PAGE, 4));
    let before = vm.pages.len();
    vm.budget = Some(before + 1);
    assert!(vm.fault_primary(at, 4));
    assert_eq!(vm.pages.len(), before + 1);
    assert_eq!(vm.read(at, 1).unwrap(), [65]);
    assert_eq!(raw.totals(), (0, 0));
}

#[test]
fn missing_leaf_at_the_far_end_prevents_a_larger_publication() {
    let (mut vm, base, raw, _held) = cached(true);
    let at = base + 64 * PAGE;
    vm.release(at + 60 * PAGE, PAGE).unwrap();
    assert!(vm.fault_primary(at - 16 * PAGE, 4));
    let before = vm.pages.len();
    assert!(vm.fault_primary(at, 4));
    assert_eq!(vm.pages.len(), before + 32);
    assert!(!vm.fault_primary(at + 60 * PAGE, 4));
    assert_eq!(raw.totals(), (0, 0));
}
