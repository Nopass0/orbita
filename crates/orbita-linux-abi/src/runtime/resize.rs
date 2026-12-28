//! Exercise the actual stopped-process Linux dispatch, including fork policy.
use super::*;

fn resize(m: &mut Machine<'_>, at: u64, old: u64, new: u64, flags: u64) -> Result<u64> {
    m.syscall(
        &mut Registers {
            rax: 25,
            ..Default::default()
        },
        [at, old, new, flags, context::MAP_BASE + PAGE, 0],
    )
}

#[test]
fn grows_in_place_shrinks_and_zeroes_the_new_tail_after_regrowth() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.mmap([0, 1, 3, 0x22, 0, 0]).unwrap();
    m.vm.put(p + PAGE - 8, 0xabcd).unwrap();
    assert_eq!(resize(&mut m, p, 1, PAGE, 1), Ok(p));
    assert_eq!(resize(&mut m, p, 1, 2 * PAGE + 1, 0), Ok(p));
    assert_eq!(m.vm.word(p + PAGE - 8), Ok(0xabcd));
    assert_eq!(m.vm.word(p + PAGE), Ok(0));
    m.vm.put(p + 2 * PAGE, 1234).unwrap();
    assert_eq!(resize(&mut m, p, 3 * PAGE, PAGE + 1, 0), Ok(p));
    assert_eq!(m.vm.word(p + 2 * PAGE), Err(14));
    assert_eq!(resize(&mut m, p, 2 * PAGE, 3 * PAGE, 1), Ok(p));
    assert_eq!(m.vm.word(p + 2 * PAGE), Ok(0));
    assert_eq!(m.vm.word(p + PAGE - 8), Ok(0xabcd));
}

#[test]
fn maymove_relocates_a_middle_subrange_and_preserves_both_neighbours() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    // These anonymous pages can share a single VMA even though neither
    // adjacent page belongs to the requested interval.
    let p = m.mmap([0, 4 * PAGE, 3, 0x22, 0, 0]).unwrap();
    let old = p + PAGE;
    m.vm.put(p, 11).unwrap();
    m.vm.put(old + PAGE - 3, 0x1020304050607080).unwrap();
    m.vm.put(p + 3 * PAGE, 22).unwrap();
    assert_eq!(resize(&mut m, old, 2 * PAGE, 3 * PAGE, 0), Err(12));
    let at = resize(&mut m, old, PAGE + 1, 3 * PAGE, 1).unwrap();
    assert_ne!(old, at);
    assert_eq!(m.vm.word(old), Err(14));
    assert_eq!(m.vm.word(old + PAGE), Err(14));
    assert_eq!(m.vm.word(at + PAGE - 3), Ok(0x1020304050607080));
    assert_eq!(m.vm.word(at + 2 * PAGE), Ok(0));
    assert_eq!(m.vm.word(p), Ok(11));
    assert_eq!(m.vm.word(p + 3 * PAGE), Ok(22));
    assert_eq!(m.mmap([0, 2 * PAGE, 3, 0x22, 0, 0]), Ok(old));
    assert_eq!(m.vm.word(old + PAGE - 3), Ok(0));
}

#[test]
fn move_keeps_readonly_permissions_noexec_seal_and_fork_policy() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.mmap([0, 2 * PAGE, 3, 0x22, 0, 0]).unwrap();
    m.vm.put(p, 42).unwrap();
    m.vm.put(p + PAGE, 99).unwrap();
    m.vm.advise(p, PAGE, 10).unwrap(); // MADV_DONTFORK
    m.vm.noexec(p, PAGE).unwrap();
    m.vm.protect(p, PAGE, 1).unwrap();
    let dest = resize(&mut m, p, PAGE, 2 * PAGE, 1).unwrap();
    assert_ne!(dest, p);
    assert_eq!(m.vm.word(dest), Ok(42));
    assert_eq!(m.vm.word(dest + PAGE), Ok(0));
    assert_eq!(m.vm.put(dest, 3), Err(14));
    assert_eq!(m.vm.put(dest + PAGE, 3), Err(14));
    assert_eq!(m.vm.protect(dest, 2 * PAGE, 5), Err(13));
    let mut child = m.vm.fork(1).unwrap();
    m.vm.exchange(&mut child).unwrap();
    assert_eq!(m.vm.word(dest), Err(14));
    assert_eq!(m.vm.word(dest + PAGE), Err(14));
    assert_eq!(m.vm.word(p + PAGE), Ok(99));
    m.vm.exchange(&mut child).unwrap();
    assert_eq!(m.vm.word(dest), Ok(42));
}

#[test]
fn invalid_requests_and_unsupported_operations_cannot_overwrite_any_mapping() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.mmap([0, PAGE, 3, 0x22, 0, 0]).unwrap();
    let shared = m.mmap([0, PAGE, 3, 0x21, 0, 0]).unwrap();
    m.vm.put(p, 72).unwrap();
    m.vm.put(shared, 81).unwrap();
    for flags in [2, 3, 4, 5, 8, 1 << 32, u64::MAX] {
        assert_eq!(resize(&mut m, p, PAGE, 2 * PAGE, flags), Err(22));
    }
    for (at, old, new) in [
        (p, 0, PAGE),
        (p, PAGE, 0),
        (p + 1, 1, 1),
        (p, u64::MAX, 1),
        (p, 1, u64::MAX),
    ] {
        assert_eq!(resize(&mut m, at, old, new, 1), Err(22));
    }
    assert_eq!(resize(&mut m, shared, PAGE, 2 * PAGE, 1), Err(95));
    assert_eq!(resize(&mut m, p, 2 * PAGE, 3 * PAGE, 1), Err(14));
    assert_eq!(resize(&mut m, shared + PAGE, PAGE, 2 * PAGE, 1), Err(14));
    assert_eq!(m.vm.word(p), Ok(72));
    assert_eq!(m.vm.word(shared), Ok(81));
}
