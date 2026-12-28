use super::*;
use crate::{context::MAP_CHUNK, stack::SIZE};

fn reserve(vm: &mut Memory) -> u64 {
    vm.allocate(SIZE + 2 * PAGE, PAGE, 0).unwrap() + PAGE
}

fn initial() -> (Memory, u64) {
    let mut vm = Memory::default();
    let low = reserve(&mut vm);
    vm.reserve_stack(low, 808).unwrap();
    (vm, low)
}

#[test]
fn stack_never_publishes_a_guard_or_an_unchecked_reservation() {
    let mut vm = Memory::default();
    let low = reserve(&mut vm);
    for (at, n) in [
        (low, 0),
        (low, SIZE + 1),
        (low + 1, 400),
        (low - PAGE, 400),
        (low + PAGE, 400),
        (0, 400),
        (u64::MAX, 400),
    ] {
        assert!(vm.reserve_stack(at, n).is_err());
    }
    vm.protect(low + PAGE, PAGE, 3).unwrap();
    vm.write(low + PAGE, b"existing").unwrap();
    assert!(vm.reserve_stack(low, 400).is_err());
    assert_eq!(vm.read(low + PAGE, 8).unwrap(), b"existing");
    assert!(vm.stack_range().is_none());

    let (mut vm, low) = initial();
    let top = low + SIZE;
    assert_eq!(vm.pages.len(), 16);
    assert_eq!(vm.stack_range(), Some(low..top - CLUSTER));
    assert!(vm.reserve_stack(low, 32).is_err());
    assert_eq!(vm.writable(low, SIZE as usize), Ok(()));
    assert_eq!(vm.map(low + PAGE, PAGE, 3), Err(17));
    for at in [low - 1, top, 0, u64::MAX] {
        assert_eq!(vm.stack_fault(at, 6), None);
        assert!(vm.write(at, &[1]).is_err());
        assert!(vm.read(at, 1).is_err());
    }
    for error in (0..256).chain([u64::MAX]) {
        if !matches!(error, 4 | 6) {
            assert_eq!(vm.stack_fault(low, error), Some(PrimaryFault::Failed));
        }
    }
    assert_eq!(vm.pages.len(), 16);
    assert!(!vm.executable_at(top - 1));
    assert_eq!(vm.stack_fault(low + 1, 4), Some(PrimaryFault::Resolved));
    assert_eq!(vm.pages.len(), 17);
    assert!(!vm.executable_at(low));
    assert_eq!(vm.read(low, 17).unwrap(), [0; 17]);
    assert_eq!(vm.stack_fault(low + 1, 4), None);
    assert_eq!(vm.stack_range(), Some(low + PAGE..top - CLUSTER));
    assert_eq!(
        vm.stack_fault(top - CLUSTER - 1, 6),
        Some(PrimaryFault::Resolved)
    );
    assert_eq!(vm.pages.len(), 33);
    assert_eq!(vm.protect(low, SIZE, 7), Err(13));
    assert!(!vm.executable_at(low));
}

#[test]
fn checked_copyin_stages_zeros_and_copyout_commits_only_touched_pages() {
    let (mut vm, low) = initial();
    let edge = low + SIZE - CLUSTER;
    vm.write(edge, b"XY").unwrap();
    let mut bytes = [0xff; 8];
    vm.copy_out_for_update(edge - 6, &mut bytes).unwrap();
    assert_eq!(bytes, [0, 0, 0, 0, 0, 0, b'X', b'Y']);
    assert_eq!(vm.pages.len(), 16);
    vm.write(edge - PAGE - 3, b"12345").unwrap();
    assert_eq!(vm.pages.len(), 18);
    assert_eq!(vm.read(edge - PAGE - 5, 8).unwrap(), b"\0\012345\0");
    assert_eq!(vm.read(edge, 2).unwrap(), b"XY");

    let before = vm.pages.len();
    let mut secret = [0xa5; 7];
    assert!(vm.copy_out(low - 1, &mut secret).is_err());
    assert_eq!(secret, [0xa5; 7]);
    assert!(vm.write(low - 1, &[7; 4]).is_err());
    assert_eq!(vm.pages.len(), before);
    let output = vm.allocate(PAGE, PAGE, 3).unwrap();
    vm.mincore(low, SIZE, output).unwrap();
    let bits = vm.read(output, (SIZE / PAGE) as usize).unwrap();
    assert_eq!(bits.iter().filter(|&&b| b == 1).count(), before);
    assert_eq!(vm.pages.len(), before + 1);

    // A mincore result may itself split a pending area before the query.
    vm.mincore(low, SIZE, low + 3 * PAGE - 1).unwrap();
    let bits = vm.read(low + 3 * PAGE - 1, (SIZE / PAGE) as usize).unwrap();
    assert_eq!(&bits[..5], &[0, 0, 1, 1, 0]);
    assert_eq!(bits.iter().filter(|&&b| b == 1).count(), before + 2);
}

#[test]
fn unmap_replacement_and_mprotect_revoke_a_pending_stack_claim() {
    let (mut vm, low) = initial();
    let at = low + 50 * PAGE;
    vm.protect(at, PAGE, 1).unwrap();
    assert!(vm.write(at, b"bad").is_err());
    assert_eq!(vm.stack_fault(at, 6), Some(PrimaryFault::Denied));
    assert_eq!(vm.stack_fault(at, 4), Some(PrimaryFault::Failed));
    vm.protect(at, PAGE, 0).unwrap();
    assert_eq!(vm.stack_fault(at, 4), Some(PrimaryFault::Denied));
    let before = vm.pages.len();
    // Downward clusters cannot cross the protected page.
    assert_eq!(
        vm.stack_fault(at + 2 * PAGE, 6),
        Some(PrimaryFault::Resolved)
    );
    assert_eq!(vm.pages.len(), before + 2);
    assert_eq!(vm.read(at, 1), Err(EFAULT));
    vm.protect(at, PAGE, 3).unwrap();
    vm.write(at, b"private").unwrap();
    vm.release(at, PAGE).unwrap();
    assert_eq!(vm.stack_fault(at, 4), Some(PrimaryFault::Denied));
    vm.map(at, PAGE, 0).unwrap();
    assert_eq!(vm.stack_fault(at, 6), Some(PrimaryFault::Denied));
    vm.protect(at, PAGE, 3).unwrap();
    assert_eq!(vm.read(at, 7).unwrap(), [0; 7]);
    vm.write(at, b"new data").unwrap();
    assert_eq!(vm.stack_fault(at, 6), Some(PrimaryFault::Failed));
    assert_eq!(vm.read(at, 8).unwrap(), b"new data");

    vm.release(low, SIZE).unwrap();
    assert!(vm.stack_range().is_none());
    assert!(vm.fault_ranges().is_none());
    vm.map(low, SIZE, 0).unwrap();
    assert_eq!(vm.stack_fault(at, 6), None);
    assert!(vm.read(at, 1).is_err());
}

#[test]
fn fork_and_exchange_preserve_private_pages_holes_and_parent_ownership() {
    let (mut vm, low) = initial();
    let resident = low + 32 * PAGE;
    let fault = low + 128 * PAGE;
    let hole = low + 11 * PAGE;
    vm.write(resident, b"parent").unwrap();
    vm.advise(hole, PAGE, 10).unwrap();
    let mut other = vm.fork(1).unwrap();
    assert_eq!(other.stack_range(), vm.stack_range());
    assert_eq!(other.stack_fault(fault, 6), Some(PrimaryFault::Failed));
    assert!(other.write(fault, b"bad").is_err());
    vm.exchange(&mut other).unwrap();
    assert_eq!(vm.stack_fault(hole, 6), Some(PrimaryFault::Denied));
    assert_eq!(vm.read(resident, 6).unwrap(), b"parent");
    vm.write(resident, b"child!").unwrap();
    assert_eq!(vm.stack_fault(fault, 6), Some(PrimaryFault::Resolved));
    vm.write(fault, b"child!").unwrap();
    vm.exchange(&mut other).unwrap();
    assert_eq!(vm.read(resident, 6).unwrap(), b"parent");
    assert_eq!(vm.read(fault, 6).unwrap(), [0; 6]);
    vm.write(fault, b"parent").unwrap();
    vm.write(hole, b"kept").unwrap();
    vm.exchange(&mut other).unwrap();
    assert_eq!(vm.read(fault, 6).unwrap(), b"child!");
    assert_eq!(vm.read(resident, 6).unwrap(), b"child!");
    assert_eq!(vm.read(hole, 1), Err(EFAULT));
    vm.advise(low, 11 * PAGE, 10).unwrap();
    vm.advise(hole + PAGE, SIZE - 12 * PAGE, 10).unwrap();
    let excluded = vm.fork(2).unwrap();
    assert_eq!(excluded.stack_range(), None);
}

#[test]
fn commit_failure_leaves_zero_contents_guards_and_metadata_intact() {
    let mut vm = Memory::default();
    let low = reserve(&mut vm);
    vm.budget = Some((MAP_CHUNK / PAGE) as usize);
    assert_eq!(vm.reserve_stack(low, MAP_CHUNK + PAGE), Err(ENOMEM));
    assert!(vm.pages.is_empty());
    assert_eq!(vm.stack_range(), None);
    assert_eq!(vm.read(low, 1), Err(EFAULT));
    vm.reserve_stack(low, 8).unwrap();
    let saved = vm.stack_range();
    vm.budget = Some(16);
    assert_eq!(vm.stack_fault(low, 6), Some(PrimaryFault::Failed));
    assert_eq!(vm.write(low, b"x"), Err(ENOMEM));
    assert_eq!(vm.stack_range(), saved);
    assert_eq!(vm.pages.len(), 16);
    assert_eq!(vm.read(low, 1).unwrap(), [0]);
    vm.budget = None;
    assert_eq!(vm.advise(low, 2 * PAGE, 22), Ok(0));
    assert_eq!(vm.advise(low + 2 * PAGE, PAGE, 23), Ok(0));
    assert_eq!(vm.pages.len(), 19);
    vm.write(low, b"x").unwrap();
    assert_eq!(vm.read(low, 2).unwrap(), [b'x', 0]);
}

#[test]
fn stack_residency_counts_initial_commit_and_grow_on_fault_without_guards() {
    let (mut vm, low) = initial();
    let kib = |pages: usize| pages as u64 * PAGE / 1024;
    assert_eq!(vm.resident_kib(), kib(16));
    vm.write(low + PAGE, b"x").unwrap();
    assert_eq!(vm.resident_kib(), kib(17));
    let at = low + 128 * PAGE;
    assert_eq!(vm.stack_fault(at, 6), Some(PrimaryFault::Resolved));
    let peak = kib(vm.pages.len());
    assert!(peak > kib(17));
    assert_eq!(vm.resident_kib(), peak);
    let child = vm.fork(1).unwrap();
    assert_eq!(child.resident_kib(), peak);
    vm.release(low - PAGE, SIZE + 2 * PAGE).unwrap();
    assert_eq!(vm.resident_kib(), 0);
    assert_eq!(vm.peak_resident_kib(), peak);
}
