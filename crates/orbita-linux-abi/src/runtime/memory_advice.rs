//! Exercise the syscall dispatcher and real parent/child memory exchanges.
use super::*;

fn call(m: &mut Machine<'_>, nr: u64, a: u64, b: u64, c: u64) -> Result<u64> {
    m.syscall(
        &mut Registers {
            rax: nr,
            ..Default::default()
        },
        [a, b, c, 0, 0, 0],
    )
}

fn fork(m: &mut Machine<'_>, nr: u64) -> Registers {
    let child = call(m, nr, 0, 0, 0).unwrap();
    let mut regs = Registers {
        rax: child,
        ..Default::default()
    };
    m.rotate(&mut regs, false).unwrap();
    assert_eq!((m.family.pid(), regs.rax), (child, 0));
    regs
}

fn parent(m: &mut Machine<'_>, mut regs: Registers) {
    m.exit = Some(0);
    m.rotate(&mut regs, false).unwrap();
    assert_eq!(m.family.pid(), 1);
}

#[test]
fn protection_key_probe_rejects_invalid_flags_and_reports_no_usable_key() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    for rights in 0..=3 {
        assert_eq!(call(&mut m, 330, 0, rights, 0), Err(28));
        assert_eq!(call(&mut m, 330, 1, rights, 0), Err(22));
    }
    assert_eq!(call(&mut m, 330, 0, 4, 0), Err(22));
    assert_eq!(call(&mut m, 330, 0, u64::MAX, 0), Err(22));
    assert_eq!(call(&mut m, 330, 1 << 32, 0, 0), Err(22));
    assert_eq!(call(&mut m, 330, 0, 1 << 32, 0), Err(22));
}

#[test]
fn advice_rejects_bad_hints_alignment_overflow_holes_and_shared_free() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.mmap([0, PAGE, 3, 0x22, 0, 0]).unwrap();
    let shared = m.mmap([0, PAGE, 3, 0x21, 0, 0]).unwrap();
    m.vm.put(p, 42).unwrap();
    for advice in [0, 1, 2, 3, 8, 10, 11, 14, 15, 16, 17, 18, 19, 22, 23] {
        assert_eq!(call(&mut m, 28, 0, 0, advice), Ok(0));
        assert_eq!(call(&mut m, 28, p + 1, 0, advice), Err(22));
        assert_eq!(call(&mut m, 28, 0, PAGE, advice), Err(12));
        assert_eq!(call(&mut m, 28, p, u64::MAX, advice), Err(22));
        assert_eq!(call(&mut m, 28, p, 1, advice), Ok(0));
    }
    assert_eq!(call(&mut m, 28, 0, 0, u64::MAX), Err(22));
    assert_eq!(call(&mut m, 28, shared, PAGE, 8), Err(22));
    assert_eq!(call(&mut m, 28, shared, PAGE, 4), Err(22));
    assert_eq!(call(&mut m, 28, 0, PAGE, 4), Err(12));
    assert_eq!(call(&mut m, 28, p, 3 * PAGE, 10), Err(12));
    let child = fork(&mut m, 57);
    assert_eq!(m.vm.word(p), Ok(42));
    parent(&mut m, child);
    assert_eq!(call(&mut m, 28, p, 1, 4), Ok(0));
    assert_eq!(m.vm.word(p), Ok(0));
}

#[test]
fn fork_omits_rounded_range_preserves_neighbors_and_reuses_first_hole() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.mmap([0, 4 * PAGE, 3, 0x22, 0, 0]).unwrap();
    let omit = p + PAGE;
    for i in 0..4 {
        m.vm.put(p + i * PAGE, i + 1).unwrap();
    }
    // Advance the parent allocator's first-free hint beyond the omitted VMA.
    m.vm.allocate(PAGE, PAGE, 3).unwrap();
    assert_eq!(call(&mut m, 28, omit, PAGE + 1, 10), Ok(0));
    m.vm.protect(omit, PAGE, 1).unwrap();
    let child = fork(&mut m, 57);
    assert_eq!(m.vm.word(p), Ok(1));
    assert_eq!(m.vm.word(omit), Err(14));
    assert_eq!(m.vm.word(omit + PAGE), Err(14));
    assert_eq!(m.vm.word(omit + 2 * PAGE), Ok(4));
    assert_eq!(m.vm.allocate(2 * PAGE, PAGE, 3), Ok(omit));
    assert_eq!(m.vm.word(omit), Ok(0));
    m.vm.put(omit, 77).unwrap();
    parent(&mut m, child);
    assert_eq!(m.vm.word(omit), Ok(2));
    assert_eq!(call(&mut m, 28, omit, PAGE, 11), Ok(0));
    let second = fork(&mut m, 57);
    assert_eq!(m.vm.word(omit), Ok(2));
    assert_eq!(m.vm.put(omit, 91), Err(14));
    assert_eq!(m.vm.word(omit + PAGE), Err(14));
    parent(&mut m, second);
    assert_eq!(m.vm.word(omit + PAGE), Ok(3));
}

#[test]
fn vfork_shares_an_excluded_page_and_replacement_resets_its_policy() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.mmap([0, PAGE, 3, 0x21, 0, 0]).unwrap();
    m.vm.put(p, 21).unwrap();
    assert_eq!(call(&mut m, 28, p, PAGE, 10), Ok(0));
    let child = fork(&mut m, 58);
    assert_eq!(m.vm.word(p), Ok(21));
    m.vm.put(p, 37).unwrap();
    parent(&mut m, child);
    assert_eq!(m.vm.word(p), Ok(37));
    let private = fork(&mut m, 57);
    assert_eq!(m.vm.word(p), Err(14));
    parent(&mut m, private);
    assert_eq!(m.mmap([p, PAGE, 3, 0x32, 0, 0]), Ok(p));
    m.vm.put(p, 88).unwrap();
    let new_mapping = fork(&mut m, 57);
    assert_eq!(m.vm.word(p), Ok(88));
    parent(&mut m, new_mapping);
}

#[test]
fn uncommitted_reservations_obey_fork_policy_without_allocating_frames() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.mmap([0, 3 * PAGE, 0, 0x22, 0, 0]).unwrap();
    assert_eq!(call(&mut m, 28, p + PAGE, PAGE, 10), Ok(0));
    let child = fork(&mut m, 57);
    assert_eq!(m.vm.protect(p, PAGE, 3), Ok(()));
    assert_eq!(m.vm.protect(p + PAGE, PAGE, 3), Err(12));
    assert_eq!(m.vm.protect(p + 2 * PAGE, PAGE, 3), Ok(()));
    parent(&mut m, child);
    assert_eq!(m.vm.protect(p, 3 * PAGE, 3), Ok(()));
}

#[test]
fn populate_checks_every_existing_page_without_upgrading_or_touching_its_contents() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.mmap([0, 3 * PAGE, 0, 0x22, 0, 0]).unwrap();
    m.vm.protect(p, 2 * PAGE, 3).unwrap();
    m.vm.put(p, 97).unwrap();
    m.vm.put(p + PAGE, 11).unwrap();
    m.vm.protect(p + PAGE, PAGE, 1).unwrap();
    assert_eq!(call(&mut m, 28, p, PAGE, 23), Ok(0));
    assert_eq!(call(&mut m, 28, p, PAGE + 1, 22), Ok(0));
    assert_eq!(call(&mut m, 28, p, PAGE + 1, 23), Err(22));
    for op in [22, 23] {
        assert_eq!(call(&mut m, 28, p + 2 * PAGE, 1, op), Err(22));
    }
    assert_eq!(m.vm.mincore(p, 3 * PAGE, p + 8), Ok(0));
    assert_eq!(m.vm.read(p + 8, 3).unwrap(), [1, 1, 0]);
    assert_eq!(m.vm.put(p + PAGE, 37), Err(14));
    assert_eq!(m.vm.word(p), Ok(97));
    assert_eq!(m.vm.word(p + PAGE), Ok(11));
}

#[test]
fn clone_validates_child_only_addresses_before_publishing_a_pid() {
    const PARENT_TID: u64 = 0x100000;
    const CHILD_TID: u64 = 0x1000000;
    const CLEAR_TID: u64 = 0x200000;
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.mmap([0, 2 * PAGE, 3, 0x22, 0, 0]).unwrap();
    let omitted = p + PAGE;
    m.vm.put(p, 0x1234).unwrap();
    assert_eq!(m.vm.advise(omitted, PAGE, 10), Ok(0));
    let mut r = Registers::default();
    for (flags, stack, dest) in [
        (CHILD_TID, 0, omitted),
        (CLEAR_TID, 0, omitted - 2),
        (0, omitted + 16, 0),
    ] {
        assert_eq!(
            m.fork_process(&r, [flags | PARENT_TID | 17, stack, p, dest, 0, 0]),
            Err(14)
        );
        assert_eq!(m.vm.word(p), Ok(0x1234));
        assert_eq!(m.family.count(), 0);
    }
    let id = m
        .fork_process(&r, [PARENT_TID | 17, 0, omitted, 0, 0, 0])
        .unwrap();
    assert_eq!(m.vm.word(omitted), Ok(id));
    r.rax = id;
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), id);
    assert_eq!(m.vm.word(omitted), Err(14));
    parent(&mut m, r);
}

#[test]
fn an_excluded_restart_record_blocks_private_fork_but_not_shared_vfork() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.mmap([0, PAGE, 3, 0x22, 0, 0]).unwrap();
    assert_eq!(m.rseq(p, 32, 0, 123), Ok(0));
    assert_eq!(m.vm.advise(p, PAGE, 10), Ok(0));
    assert_eq!(call(&mut m, 57, 0, 0, 0), Err(14));
    assert_eq!(m.family.count(), 0);
    let shared = fork(&mut m, 58);
    assert!(m.local.rseq.is_none());
    parent(&mut m, shared);
    assert_eq!(m.vm.advise(p, PAGE, 11), Ok(0));
    let private = fork(&mut m, 57);
    assert!(m.local.rseq.is_some());
    parent(&mut m, private);
}

#[test]
fn wipe_survives_a_grandchild_and_keep_cancels_only_in_the_current_process() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.mmap([0, 4 * PAGE, 3, 0x22, 0, 0]).unwrap();
    let mid = p + PAGE;
    for i in 0..4 {
        m.vm.put(p + PAGE * i, i + 1).unwrap();
    }
    m.vm.put(mid + 2 * PAGE - 8, 71).unwrap();
    assert_eq!(call(&mut m, 28, mid, PAGE + 1, 18), Ok(0));
    m.vm.protect(mid, PAGE, 1).unwrap();
    let child = fork(&mut m, 57);
    assert_eq!(m.vm.word(p), Ok(1));
    assert_eq!(m.vm.word(mid), Ok(0));
    assert_eq!(m.vm.put(mid, 42), Err(14));
    assert_eq!(m.vm.word(mid + PAGE), Ok(0));
    assert_eq!(m.vm.word(mid + 2 * PAGE - 8), Ok(0));
    assert_eq!(m.vm.word(mid + 2 * PAGE), Ok(4));
    m.vm.put(mid + PAGE, 97).unwrap();
    let grandchild = m.vm.fork(2).unwrap();
    assert_eq!(grandchild.word(mid + PAGE), Ok(0));
    drop(grandchild);
    assert_eq!(call(&mut m, 28, mid + PAGE, 1, 19), Ok(0));
    let kept = m.vm.fork(2).unwrap();
    assert_eq!(kept.word(mid + PAGE), Ok(97));
    drop(kept);
    parent(&mut m, child);
    assert_eq!(m.vm.word(mid), Ok(2));
    assert_eq!(m.vm.word(mid + PAGE), Ok(3));
    assert_eq!(m.vm.word(mid + 2 * PAGE - 8), Ok(71));
    let again = m.vm.fork(1).unwrap();
    assert_eq!(again.word(mid + PAGE), Ok(0));
}

#[test]
fn wipe_is_private_only_and_independent_of_dontfork_vfork_and_renewal() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.mmap([0, 2 * PAGE, 3, 0x22, 0, 0]).unwrap();
    let shared = p + PAGE;
    m.vm.put(p, 15).unwrap();
    assert_eq!(m.mmap([shared, PAGE, 3, 0x31, 0, 0]), Ok(shared));
    assert_eq!(m.vm.advise(p, 2 * PAGE, 18), Err(22));
    assert_eq!(m.vm.advise(shared, PAGE, 19), Ok(0));
    assert_eq!(m.vm.fork(1).unwrap().word(p), Ok(15));
    assert_eq!(m.vm.advise(p, PAGE, 18), Ok(0));
    let child = fork(&mut m, 58);
    assert_eq!(m.vm.word(p), Ok(15));
    m.vm.put(p, 16).unwrap();
    parent(&mut m, child);
    assert_eq!(m.vm.word(p), Ok(16));
    assert_eq!(m.vm.advise(p, PAGE, 10), Ok(0));
    assert_eq!(m.vm.fork(1).unwrap().word(p), Err(14));
    assert_eq!(m.vm.advise(p, PAGE, 11), Ok(0));
    assert_eq!(m.vm.fork(1).unwrap().word(p), Ok(0));
    assert_eq!(m.mmap([p, PAGE, 3, 0x32, 0, 0]), Ok(p));
    m.vm.put(p, 18).unwrap();
    assert_eq!(m.vm.fork(1).unwrap().word(p), Ok(18));
}

#[test]
fn wipe_preserves_reservations_and_inaccessible_backed_pages() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.mmap([0, 2 * PAGE, 0, 0x22, 0, 0]).unwrap();
    m.vm.protect(p, PAGE, 3).unwrap();
    m.vm.put(p, 72).unwrap();
    m.vm.protect(p, PAGE, 0).unwrap();
    assert_eq!(m.vm.advise(p, 2 * PAGE, 18), Ok(0));
    let child = fork(&mut m, 57);
    assert_eq!(m.vm.word(p), Err(14));
    assert_eq!(m.vm.word(p + PAGE), Err(14));
    m.vm.protect(p, 2 * PAGE, 3).unwrap();
    assert_eq!(m.vm.word(p), Ok(0));
    assert_eq!(m.vm.word(p + PAGE), Ok(0));
    parent(&mut m, child);
    m.vm.protect(p, PAGE, 3).unwrap();
    assert_eq!(m.vm.word(p), Ok(72));
}

#[cfg(not(feature = "tools"))]
#[test]
fn wipe_commits_fresh_pages_or_fails_fork_without_touching_the_parent() {
    use orbita_abi::context::COMMIT;
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.mmap([0, PAGE, 3, 0x22, 0, 0]).unwrap();
    m.vm.put(p, 77).unwrap();
    assert_eq!(m.vm.advise(p, PAGE, 18), Ok(0));
    let queued = m.family.count();
    m.vm.page_probe = Some(|op, _, _, _| op != COMMIT);
    assert_eq!(call(&mut m, 57, 0, 0, 0), Err(12));
    assert_eq!(m.family.count(), queued);
    assert_eq!(m.vm.word(p), Ok(77));
    m.vm.page_probe = Some(|op, _, _, _| op == COMMIT);
    let child = fork(&mut m, 57);
    assert_eq!(m.vm.word(p), Ok(0));
    parent(&mut m, child);
    assert_eq!(m.vm.word(p), Ok(77));
}

#[test]
fn empty_mprotect_validates_alignment_and_never_grants_rights() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.mmap([0, PAGE, 0, 0x22, u64::MAX, 0]).unwrap();
    #[cfg(not(feature = "tools"))]
    {
        m.vm.page_probe = Some(|_, _, _, _| panic!("empty range cannot change physical pages"));
    }
    for prot in 0..=5 {
        assert_eq!(call(&mut m, 10, p, 0, prot), Ok(0));
        assert_eq!(call(&mut m, 10, p + PAGE, 0, prot), Ok(0));
        assert_eq!(call(&mut m, 10, p + 1, 0, prot), Err(22));
    }
    assert_eq!(call(&mut m, 10, p, 0, u64::MAX), Err(22));
    #[cfg(not(feature = "tools"))]
    for prot in [6, 7] {
        assert_eq!(call(&mut m, 10, p, 0, prot), Err(13));
        assert_eq!(call(&mut m, 10, p, PAGE, prot), Err(13));
    }
    assert_eq!(m.vm.word(p), Err(14));
    assert_eq!(m.vm.put(p, 99), Err(14));
    assert!(!m.vm.executable_at(p));
}

#[cfg(all(feature = "worker-pages", not(any(feature = "tools", target_os = "orbita"))))]
mod threads;
