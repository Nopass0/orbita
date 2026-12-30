//! Trace shape of a guarded glibc pthread stack. Exercise the normal
//! Linux dispatch and VMA allocator without invoking libc in the kernel.
use super::*;
#[cfg(not(feature = "parallel-quantum"))]
use crate::kernel::PrimaryFault;
use crate::stack::SIZE;

const FLAGS: u64 = 0x20022;
const TOP: u64 = 16 * PAGE;

fn desktop() -> Machine<'static> {
    let mut m = Machine::with_root(Root::Owned(Box::new(Store::new())), false);
    m.start_display(&mut Vec::new()).unwrap();
    let start = m.vm.allocate(SIZE + 2 * PAGE, PAGE, 0).unwrap();
    m.vm.reserve_stack(start + PAGE, 512).unwrap();
    m
}

fn reserve(m: &mut Machine<'_>, len: u64, flags: u64) -> u64 {
    m.syscall(
        &mut Registers {
            rax: 9,
            ..Default::default()
        },
        [0, len + PAGE, 0, flags, u64::MAX, 0],
    )
    .unwrap()
        + PAGE
}

fn enable(m: &mut Machine<'_>, len: u64) -> u64 {
    let low = reserve(m, len, FLAGS);
    call(m, 10, low, len, 3).unwrap();
    low
}

#[test]
fn private_guarded_thread_stack_uses_only_a_checked_single_owner() {
    let len = 40 * PAGE;
    for flags in [FLAGS, 0x22, FLAGS | 0x8000, FLAGS | 0x1000, FLAGS | 0x4000] {
        let mut m = desktop();
        let before = m.vm.resident_kib();
        let low = reserve(&mut m, len, flags);
        assert_eq!(m.vm.word(low), Err(14));
        assert_eq!(call(&mut m, 10, low, len, 3), Ok(0));
        let sparse = flags == FLAGS && !cfg!(feature = "parallel-quantum");
        assert_eq!(
            m.vm.resident_kib() - before,
            if sparse { TOP } else { len } / 1024
        );
        assert_eq!(m.vm.word(low - 1), Err(14));
        assert_eq!(m.vm.word(low), Ok(0));
        assert_eq!(m.vm.put(low + len, 1), Err(14));
    }
    let mut m = desktop();
    m.display = None;
    let before = m.vm.resident_kib();
    enable(&mut m, len);
    assert_eq!(m.vm.resident_kib() - before, len / 1024);
}

#[cfg(not(feature = "parallel-quantum"))]
mod single {
    use super::*;

    #[test]
    fn many_stacks_keep_their_guard_and_do_not_commit_the_gap_or_the_lower_prefix() {
        let mut m = desktop();
        let before = m.vm.resident_kib();
        let mut stacks = Vec::new();
        for _ in 0..16 {
            let low = enable(&mut m, SIZE);
            let gap = m.mmap([0, PAGE, 0, 0x22, u64::MAX, 0]).unwrap();
            stacks.push((low, gap));
        }
        assert_eq!(m.vm.resident_kib() - before, 16 * TOP / 1024);
        assert_eq!(m.vm.pending_worker_pages(), 16 * (SIZE - TOP) / PAGE);
        for &(low, gap) in &stacks {
            assert_eq!(m.vm.readable(low, SIZE as usize), Ok(()));
            assert_eq!(m.vm.writable(low, SIZE as usize), Ok(()));
            assert_eq!(m.vm.word(low), Ok(0));
            assert_eq!(m.vm.word(low + SIZE - TOP - 4), Ok(0));
            assert!(!m.vm.executable_at(low));
            for p in [low - 1, gap] {
                assert!(m.vm.write(p, &[1]).is_err());
                assert!(!matches!(
                    m.vm.stack_fault(p, 6),
                    Some(PrimaryFault::Resolved)
                ));
            }
        }
        assert_eq!(m.vm.resident_kib() - before, 16 * TOP / 1024);
        for (n, &(low, _)) in stacks.iter().enumerate() {
            let at = low + SIZE - TOP - 1;
            assert_eq!(m.primary_fault(at, 6), PrimaryFault::Resolved);
            m.vm.put(at - 7, n as u64).unwrap();
            assert_eq!(m.vm.word(at - 7), Ok(n as u64));
        }
        assert_eq!(m.vm.resident_kib() - before, 32 * TOP / 1024);
        assert_eq!(m.vm.pending_worker_pages(), 16 * (SIZE - 2 * TOP) / PAGE);
        for (low, gap) in stacks {
            m.vm.release(low - PAGE, SIZE + PAGE).unwrap();
            m.vm.release(gap, PAGE).unwrap();
        }
        assert_eq!(m.vm.resident_kib(), before);
    }

    #[test]
    fn mprotect_guards_replacement_and_advice_never_revive_a_worker_stack() {
        let mut m = desktop();
        let low = enable(&mut m, SIZE);
        let at = low + PAGE * 90;
        let before = m.vm.resident_kib();
        assert_eq!(call(&mut m, 10, at, PAGE, 7), Err(13));
        for error in [0, 1, 2, 3, 5, 7, 20, u64::MAX] {
            assert_eq!(m.vm.stack_fault(at, error), Some(PrimaryFault::Failed));
        }
        assert_eq!(m.vm.resident_kib(), before);
        call(&mut m, 10, at, PAGE, 1).unwrap();
        assert_eq!(m.vm.put(at, 42), Err(14));
        assert_eq!(m.primary_fault(at, 6), PrimaryFault::Denied);
        assert_eq!(m.primary_fault(at + 2 * PAGE, 4), PrimaryFault::Resolved);
        assert_eq!(m.vm.resident_kib(), before + 3 * PAGE / 1024);
        call(&mut m, 10, at, PAGE, 3).unwrap();
        m.vm.put(at, 42).unwrap();
        assert_eq!(m.vm.word(at), Ok(42));
        call(&mut m, 28, at - PAGE, PAGE * 2, 4).unwrap();
        assert_eq!(m.vm.word(at), Ok(0));
        let new = m.mmap([at, PAGE, 0, 0x32, u64::MAX, 0]).unwrap();
        assert_eq!(new, at);
        assert_eq!(m.primary_fault(new, 6), PrimaryFault::Denied);
        assert_eq!(m.vm.word(new), Err(14));
        call(&mut m, 10, new, PAGE, 3).unwrap();
        assert_eq!(m.vm.word(new), Ok(0));
        assert_eq!(m.primary_fault(new, 6), PrimaryFault::Failed);
    }

    #[test]
    fn only_one_fresh_matching_protection_can_consume_a_reservation() {
        let len = 32 * PAGE;
        for change in 0..6 {
            let mut m = desktop();
            let low = reserve(&mut m, len, FLAGS);
            let before = m.vm.resident_kib();
            let (at, n) = match change {
                0 => (low - PAGE, len + PAGE),
                1 => (low, len - PAGE),
                2 => {
                    m.mmap([low, len, 0, 0x32, u64::MAX, 0]).unwrap();
                    (low, len)
                }
                3 => {
                    call(&mut m, 28, low, len, 10).unwrap();
                    (low, len)
                }
                4 => {
                    let _ = reserve(&mut m, len, FLAGS);
                    (low, len)
                }
                _ => {
                    call(&mut m, 10, low, len, 0).unwrap();
                    (low, len)
                }
            };
            call(&mut m, 10, at, n, 3).unwrap();
            assert_eq!(m.vm.resident_kib() - before, n / 1024);
        }
    }

    #[test]
    fn fork_copies_the_resident_suffix_and_only_faults_pages_in_the_active_branch() {
        let mut m = desktop();
        let low = enable(&mut m, SIZE);
        let value = low + SIZE - 16;
        let hole = low + 10 * PAGE;
        let wipe = low + SIZE - PAGE * 2;
        m.vm.put(value, 412).unwrap();
        m.vm.put(wipe, 137).unwrap();
        call(&mut m, 28, hole, PAGE, 10).unwrap();
        call(&mut m, 28, wipe, PAGE, 18).unwrap();
        let old = m.vm.resident_kib();
        let regs = fork(&mut m, 57);
        assert_eq!(m.vm.resident_kib(), old);
        assert_eq!(m.vm.word(wipe), Ok(0));
        assert_eq!(m.vm.word(value), Ok(412));
        assert_eq!(m.vm.word(hole), Err(14));
        assert_eq!(m.primary_fault(hole, 6), PrimaryFault::Denied);
        assert_eq!(m.primary_fault(low + PAGE * 11, 6), PrimaryFault::Resolved);
        m.vm.put(low + PAGE * 11, 555).unwrap();
        m.vm.put(value, 711).unwrap();
        assert_eq!(m.vm.resident_kib(), old + PAGE / 1024);
        parent(&mut m, regs);
        assert_eq!(m.vm.resident_kib(), old);
        assert_eq!(m.vm.word(wipe), Ok(137));
        assert_eq!(m.vm.word(value), Ok(412));
        assert_eq!(m.vm.word(low + PAGE * 11), Ok(0));
        assert_eq!(m.vm.word(hole), Ok(0));
        m.vm.put(hole, 17).unwrap();
        assert_eq!(m.vm.resident_kib(), old + PAGE / 1024);
    }

    #[test]
    fn failed_initial_commit_leaves_the_whole_reservation_inaccessible() {
        let mut m = desktop();
        let low = reserve(&mut m, SIZE, FLAGS);
        let before = (m.vm.resident_kib(), m.vm.stack_range());
        m.vm.page_probe = Some(|op, _, _, _| op != crate::context::COMMIT);
        assert_eq!(call(&mut m, 10, low, SIZE, 3), Err(12));
        assert_eq!(m.vm.word(low), Err(14));
        assert_eq!(m.vm.word(low + SIZE - 8), Err(14));
        assert_eq!(m.vm.word(low - 1), Err(14));
        assert_eq!(before, (m.vm.resident_kib(), m.vm.stack_range()));
    }

    #[test]
    fn clone_validates_tls_and_publishes_tid_on_a_deferred_worker_page() {
        let mut m = desktop();
        let low = enable(&mut m, SIZE);
        let sp = low + SIZE - 128;
        let tid = low + PAGE * 2 - 2;
        let tls = low + SIZE - 256;
        let flags = 0x10100 | 0x80000 | 0x100000 | 0x200000;
        let regs = Registers::default();
        let before = m.vm.resident_kib();
        assert_eq!(m.thread(&regs, [flags, sp, low - 1, tid, tls, 0]), Err(14));
        assert_eq!(m.vm.resident_kib(), before);
        let id = m.thread(&regs, [flags, sp, tid, tid, tls, 0]).unwrap();
        assert_eq!(m.vm.resident_kib() - before, 2 * PAGE / 1024);
        assert_eq!(m.vm.read(tid, 4).unwrap(), (id as u32).to_le_bytes());
        assert_eq!(m.vm.word(low - 8), Err(14));
    }

    #[test]
    fn mremap_of_an_interior_span_respects_the_neighboring_stack_pages() {
        let mut m = desktop();
        let low = enable(&mut m, SIZE);
        let at = low + 20 * PAGE;
        m.vm.put(at - 8, 111).unwrap();
        m.vm.put(at + 10 * PAGE, 222).unwrap();
        let dest = m.vm.mremap(at, 10 * PAGE, 11 * PAGE, 1).unwrap();
        assert_ne!(dest, at);
        assert_eq!(m.vm.word(dest), Ok(0));
        assert_eq!(m.vm.word(at), Err(14));
        assert_eq!(m.vm.word(at - 8), Ok(111));
        assert_eq!(m.vm.word(at + 10 * PAGE), Ok(222));
    }

    #[test]
    fn mremap_preserves_a_sparse_stack_and_its_guard_after_move() {
        let mut m = desktop();
        let size = 64 * PAGE;
        let low = enable(&mut m, size);
        m.vm.put(low + size - 8, 567).unwrap();
        m.vm.put(low + PAGE, 123).unwrap();
        let blocked = m.vm.map(low + size, PAGE, 1).unwrap();
        let dest = m.vm.mremap(low, size, size * 2, 1).unwrap();
        assert_ne!(dest, low);
        assert_eq!(m.vm.word(low), Err(14));
        assert_eq!(m.vm.word(low - 8), Err(14));
        assert_eq!(m.vm.word(dest + size - 8), Ok(567));
        assert_eq!(m.vm.word(dest + PAGE), Ok(123));
        assert_eq!(m.vm.word(dest + size), Ok(0));
        assert_eq!(m.vm.put(blocked, 1), Err(14));
    }
}

#[cfg(all(feature = "source-desktop-disk", not(feature = "demand-stack")))]
mod direct;
