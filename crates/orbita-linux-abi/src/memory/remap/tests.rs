use super::*;
use crate::context::MAP_CHUNK;
use alloc::vec;
use orbita_abi::context::{ALIAS, COPY_RANGE};

const BASE: u64 = MAP_BASE + MAP_CHUNK - PAGE;

fn mapping(pages: u64, bytes: u64) -> (Memory, Bytes) {
    let file: Bytes = Rc::new(vec![42; bytes as usize].into());
    let mut m = Memory::default();
    m.map(BASE, pages * PAGE, 3).unwrap();
    m.write(BASE, &file[..file.len().min((pages * PAGE) as usize)])
        .unwrap();
    m.protect(BASE, pages * PAGE, 1).unwrap();
    m.remember_file(BASE, pages * PAGE, &file, 0);
    (m, file)
}

#[test]
fn fixed_replacement_cannot_retain_the_old_dump_exclusion() {
    let (mut m, file) = mapping(1, PAGE);
    m.advise(BASE, PAGE, 16).unwrap();
    assert_eq!(m.remap_file(BASE, PAGE, 1, &file, 0), Ok(false));
    assert!(m.areas[m.first(BASE)].dont_dump);
    m.advise(BASE, PAGE, 17).unwrap();
    assert_eq!(m.remap_file(BASE, PAGE, 1, &file, 0), Ok(true));
}

#[test]
fn both_sides_detach_only_the_affected_pages_before_writes_or_prot_none() {
    let (mut m, _file) = mapping(3, 3 * PAGE);
    let old = [BASE, BASE + PAGE, BASE + 2 * PAGE].map(|p| Rc::downgrade(&m.pages[&p]));
    let mut peer = m.fork(1).unwrap();
    assert!(old.iter().all(|p| p.strong_count() == 2));
    // Permission changes that keep the bytes read-only need no data copy.
    m.protect(BASE, 3 * PAGE, 5).unwrap();
    m.protect(BASE, 3 * PAGE, 1).unwrap();
    assert!(old.iter().all(|p| p.strong_count() == 2));
    m.protect(BASE, PAGE, 3).unwrap();
    assert_eq!(m.write(BASE + PAGE - 1, b"ab"), Err(14));
    assert_eq!(m.read(BASE + PAGE - 1, 2).unwrap(), [42; 2]);
    m.write(BASE, b"p").unwrap();
    assert_eq!(peer.read(BASE, 1).unwrap(), [42]);
    assert_eq!(old[0].strong_count(), 1);
    m.exchange(&mut peer).unwrap();
    m.protect(BASE + PAGE, PAGE, 0).unwrap();
    assert_eq!(m.read(BASE + PAGE, 1), Err(14));
    assert_eq!(old[1].strong_count(), 1);
    assert_eq!(old[2].strong_count(), 2);
    m.protect(BASE + PAGE, PAGE, 3).unwrap();
    m.write(BASE + PAGE, b"c").unwrap();
    assert_eq!(peer.read(BASE + PAGE, 1).unwrap(), [42]);
    assert_eq!(peer.read(BASE, 1).unwrap(), b"p");
    drop(peer);
    // The remaining owner may grant writes even without a spare frame.
    m.budget = Some(m.pages.len());
    m.protect(BASE + 2 * PAGE, PAGE, 3).unwrap();
    assert_eq!(old[2].strong_count(), 1);
    drop(m);
    assert!(old.iter().all(|p| p.upgrade().is_none()));
}

#[test]
fn failed_fork_and_detach_preserve_the_snapshot_and_release_temporary_pages() {
    let (mut m, _file) = mapping(3, 2 * PAGE + 3);
    for reject in [
        (|op, at, _, _| op != ALIAS || at == BASE) as fn(u64, u64, u64, u32) -> bool,
        |op, _, _, _| op != COPY_RANGE,
    ] {
        m.page_probe = Some(reject);
        assert_eq!(m.fork(1).err(), Some(12));
        m.page_probe = None;
        assert_eq!(m.areas[m.first(BASE)].file, FileSnapshot::Clean);
        assert!(m.pages.values().all(|p| Rc::strong_count(p) == 1));
        assert_eq!(m.write(BASE, b"x"), Err(14));
    }
    let peer = m.fork(1).unwrap();
    assert!(!Rc::ptr_eq(
        &m.pages[&(BASE + 2 * PAGE)],
        &peer.pages[&(BASE + 2 * PAGE)]
    ));
    m.budget = Some(m.pages.len() + 1);
    for prot in [0, 3] {
        assert_eq!(m.protect(BASE, 2 * PAGE, prot), Err(12));
        assert_eq!(m.areas[m.first(BASE)].file, FileSnapshot::Inherited);
        for at in [BASE, BASE + PAGE] {
            assert!(Rc::ptr_eq(&m.pages[&at], &peer.pages[&at]));
            assert_eq!(m.read(at, 1).unwrap(), [42]);
            assert_eq!(m.write(at, b"x"), Err(14));
        }
    }
    m.budget = None;
    m.protect(BASE, 2 * PAGE, 3).unwrap();
    m.write(BASE + PAGE - 1, b"ok").unwrap();
    assert_eq!(peer.read(BASE + PAGE - 1, 2).unwrap(), [42; 2]);
}

#[test]
fn replacing_trusted_program_pages_with_a_file_never_authorizes_exec_import() {
    let (mut m, file) = mapping(2, 2 * PAGE);
    m.freeze_program(&file, BASE, 0, 2 * PAGE, 1);
    let original = m.fork(1).unwrap();
    assert_eq!(original.program_source(&file, 0, 2 * PAGE, 1), Some(BASE));
    // Even the same file object at the very same virtual address cannot
    // recover the loader's provenance after a replacement.
    m.release(BASE, PAGE).unwrap();
    m.map(BASE, PAGE, 3).unwrap();
    m.write(BASE, &file[..PAGE as usize]).unwrap();
    m.protect(BASE, PAGE, 1).unwrap();
    m.remember_file(BASE, PAGE, &file, 0);
    let after = m.fork(2).unwrap();
    assert!(Rc::ptr_eq(&m.pages[&BASE], &after.pages[&BASE]));
    assert!(!Rc::ptr_eq(&original.pages[&BASE], &after.pages[&BASE]));
    assert_eq!(after.program_source(&file, 0, PAGE, 1), None);
    assert_eq!(after.program_source(&file, 0, 2 * PAGE, 1), None);
    assert_eq!(
        after.program_source(&file, PAGE, PAGE, 1),
        Some(BASE + PAGE)
    );
}

#[test]
fn file_markers_survive_hint_replacement_but_never_cover_partial_or_invalid_ranges() {
    let file: Bytes = Rc::new(vec![7; 4 * PAGE as usize].into());
    let mut m = Memory::default();
    m.map(BASE, 4 * PAGE, 3).unwrap();
    m.write(BASE, &file).unwrap();
    m.protect(BASE, 4 * PAGE, 1).unwrap();
    m.remember_file(BASE, 2 * PAGE - 1, &file, 0);
    m.remember_file(BASE + 2 * PAGE, PAGE, &file, 2 * PAGE);
    // Neither a partial user request nor a short remaining file page is
    // eligible, even if the remaining virtual bytes are readable.
    let short: Bytes = Rc::new(vec![7; PAGE as usize - 1].into());
    m.remember_file(BASE + 3 * PAGE, PAGE, &short, 0);
    for (at, n, offset) in [
        (BASE + PAGE, PAGE, 1),
        (BASE + PAGE, PAGE, u64::MAX),
        (BASE + PAGE + 1, PAGE, 0),
        (BASE + 3 * PAGE, 2 * PAGE, 0),
        (crate::context::HIGH - PAGE, 2 * PAGE, 0),
        (u64::MAX - PAGE + 1, PAGE, 0),
    ] {
        m.remember_file(at, n, &file, offset);
    }
    let first = m.fork(1).unwrap();
    let second = m.fork(2).unwrap();
    for i in 0..4 {
        let p = BASE + i * PAGE;
        for peer in [&first, &second] {
            assert_eq!(Rc::ptr_eq(&m.pages[&p], &peer.pages[&p]), i % 2 == 0);
        }
    }
    m.release(BASE + PAGE, 2 * PAGE).unwrap();
    m.map(BASE + PAGE, 2 * PAGE, 1).unwrap();
    let third = m.fork(3).unwrap();
    for p in [BASE + PAGE, BASE + 2 * PAGE] {
        assert!(!Rc::ptr_eq(&m.pages[&p], &third.pages[&p]));
        assert_eq!(third.read(p, 1).unwrap(), [0]);
        assert_eq!(first.read(p, 1).unwrap(), [7]);
    }
}

#[test]
fn splitting_one_full_vector_reserves_both_cuts_and_full_release_needs_no_growth() {
    let (mut m, _file) = mapping(3, 3 * PAGE);
    let peer = m.fork(1).unwrap();
    m.areas.shrink_to_fit();
    m.protect(BASE + PAGE, PAGE, 3).unwrap();
    assert_eq!(m.areas.len(), 3);
    for i in 0..3 {
        let p = BASE + i * PAGE;
        assert_eq!(Rc::ptr_eq(&m.pages[&p], &peer.pages[&p]), i != 1);
    }
    m.areas.shrink_to_fit();
    let capacity = m.areas.capacity();
    m.release(BASE, 3 * PAGE).unwrap();
    assert!(m.pages.is_empty() && m.areas.is_empty());
    assert_eq!(m.areas.capacity(), capacity);
    assert!(peer.pages.values().all(|p| Rc::strong_count(p) == 1));
}
