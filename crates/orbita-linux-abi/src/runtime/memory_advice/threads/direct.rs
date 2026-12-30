//! Exercise a checked file mapping with the normal fully resident initial
//! stack. No special argument, environment or thread registration is needed.
use super::*;
use crate::store::desktop::file::tests::Synthetic;
use alloc::sync::Arc;

fn window() -> (Machine<'static>, Arc<Synthetic>) {
    let mut m = Machine::with_root(Root::Owned(Box::new(Store::new())), false);
    m.start_display(&mut Vec::new()).unwrap();
    let file = Synthetic::new(2 << 20);
    let spans = [
        (0, 8 * PAGE, 5, 64, 64..32768),
        (8 * PAGE, 4 * PAGE, 1, 0, 32768..49152),
        (12 * PAGE, PAGE, 3, 0, 49152..50176),
    ];
    let base =
        m.vm.map_desktop_file(13 * PAGE, file.clone(), spans.into_iter())
            .unwrap();
    let exe = crate::image::Loaded {
        base,
        entry: base + PAGE,
        end: base + 14 * PAGE,
        phdr: base + 64,
        phnum: 3,
    };
    let before = m.vm.resident_kib();
    let regs = m
        .start_loaded("/app", &["/app".into()], &[], None, exe)
        .unwrap();
    assert_eq!(m.vm.resident_kib() - before, SIZE / 1024);
    assert_eq!(m.vm.word(regs.rsp), Ok(1));
    assert_eq!(m.vm.stack_range(), None);
    (m, file)
}

#[test]
fn initial_stack_keeps_full_backing_and_workers_use_one_stopped_gate() {
    let (mut m, file) = window();
    let reads = file.totals();
    let image = m.vm.primary_range().unwrap();
    let before = m.vm.resident_kib();
    let low = enable(&mut m, SIZE);
    assert!(low > image.end);
    assert_eq!(m.vm.word(low - 1), Err(14));
    assert_eq!(m.vm.write(image.start, b"x"), Err(14));
    assert_eq!(file.totals(), reads);
    if cfg!(feature = "parallel-quantum") {
        assert_eq!(m.vm.stack_range(), None);
        assert_eq!(m.vm.resident_kib() - before, SIZE / 1024);
        return;
    }
    assert_eq!(m.vm.resident_kib() - before, TOP / 1024);
    assert_eq!(m.vm.stack_range(), Some(low..low + SIZE - TOP));
    assert_eq!(m.vm.stack_fault(image.end, 6), None);
    assert_eq!(m.vm.stack_fault(low - 1, 6), None);
    assert_eq!(m.vm.stack_fault(low + SIZE - TOP, 6), None);
    for _ in 1..21 {
        enable(&mut m, SIZE);
    }
    assert_eq!(m.vm.resident_kib() - before, 21 * TOP / 1024);
    assert_eq!(m.vm.pending_worker_pages(), 42_672);
    assert_eq!(m.vm.primary_range(), Some(image));
    assert_eq!(file.totals(), reads);
}

#[cfg(not(feature = "parallel-quantum"))]
#[test]
fn failed_cluster_can_allocate_just_the_missing_page_without_extending_rights() {
    let (mut m, file) = window();
    let reads = file.totals();
    let low = enable(&mut m, SIZE);
    let at = low + SIZE - TOP - 1;
    let before = m.vm.resident_kib();
    let bounds = m.vm.stack_range().unwrap();
    m.vm.page_probe = Some(|op, _, _, _| op != crate::context::COMMIT);
    assert_eq!(m.primary_fault(at, 6), PrimaryFault::Failed);
    assert_eq!(m.vm.resident_kib(), before);
    assert_eq!(m.vm.stack_range(), Some(bounds.clone()));
    m.vm.page_probe = Some(|op, _, n, _| op != crate::context::COMMIT || n == PAGE);
    assert_eq!(m.primary_fault(at, 20), PrimaryFault::Failed);
    assert_eq!(m.primary_fault(at, 7), PrimaryFault::Failed);
    assert_eq!(m.primary_fault(at, 6), PrimaryFault::Resolved);
    assert_eq!(m.vm.resident_kib() - before, PAGE / 1024);
    assert_eq!(m.vm.stack_range(), Some(low..bounds.end - PAGE));
    assert_eq!(m.vm.read(at - 7, 8).unwrap(), [0; 8]);
    assert!(!m.vm.executable_at(at));
    assert_eq!(m.vm.word(low - 1), Err(14));
    m.vm.page_probe = None;
    m.vm.release(low - PAGE, SIZE + PAGE).unwrap();
    assert_eq!(m.vm.stack_range(), None);
    assert_eq!(m.vm.stack_fault(at, 6), None);
    assert_eq!(m.vm.word(at - 7), Err(14));
    let again = enable(&mut m, SIZE);
    assert_eq!(m.vm.stack_range(), Some(again..again + SIZE - TOP));
    assert_eq!(file.totals(), reads);
}

#[test]
fn absent_image_or_private_display_cannot_start_a_worker_fault_range() {
    for image in [false, true] {
        let mut m = if image {
            let (mut m, _) = window();
            m.display = None;
            m
        } else {
            let mut m = Machine::with_root(Root::Owned(Box::new(Store::new())), false);
            m.start_display(&mut Vec::new()).unwrap();
            m
        };
        let len = TOP * 3;
        let before = m.vm.resident_kib();
        enable(&mut m, len);
        assert_eq!(m.vm.stack_range(), None);
        assert_eq!(m.vm.resident_kib() - before, len / 1024);
    }
}
