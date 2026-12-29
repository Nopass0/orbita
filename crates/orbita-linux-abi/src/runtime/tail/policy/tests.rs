use super::*;
use crate::{context::Registers, memory::PAGE, prelude::*, store::Store};

fn call(m: &mut Machine, nr: u64, args: [u64; 6]) -> Result<u64> {
    let mut regs = Registers { rax: nr, ..Default::default() };
    m.dispatch(&mut regs, args).expect("policy calls are synchronous")
}

#[test]
fn genuine_rw_rx_transitions_preserve_bytes_and_deny_writes_until_downgrade() {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let page = call(&mut m, 9, [0, 2 * PAGE, 3, 34, u64::MAX, 0]).unwrap();
    assert!(m.tail.policy.report().is_none());
    m.vm.put(page, 123456789).unwrap();
    assert_eq!(call(&mut m, 10, [page, 1, 5, 0, 0, 0]), Ok(0));
    assert!(m.vm.executable_at(page));
    assert_eq!(m.vm.put(page, 13), Err(14));
    assert_eq!(m.vm.word(page), Ok(123456789));
    m.vm.put(page + PAGE, 123456789).unwrap();
    assert!(!m.vm.executable_at(page + PAGE));
    assert_eq!(call(&mut m, 10, [page, PAGE, 5, 0, 0, 0]), Ok(0));
    assert_eq!(call(&mut m, 10, [page, 2 * PAGE, 7, 0, 0, 0]), Err(13));
    assert_eq!(m.vm.word(page + PAGE), Ok(123456789));
    assert_eq!(call(&mut m, 10, [page, PAGE, 3, 0, 0, 0]), Ok(0));
    assert!(!m.vm.executable_at(page));
    m.vm.put(page, 13).unwrap();
    assert_eq!(call(&mut m, 10, [page, 0, 5, 0, 0, 0]), Ok(0));
    assert_eq!(call(&mut m, 10, [page, PAGE, 6, 0, 0, 0]), Err(13));
    let text = m.tail.policy.report().unwrap().to_string();
    assert_eq!(text, concat!(
        "rw_rx=1 rx_rw=1 map_wx=0 map_rwx=0 protect_wx=1 protect_rwx=1 ",
        "first_wx=Protect/Rwx/Outer/Anonymous/Mixed memfd_exec=0 memfd_overlap=0 anon_name=0 ",
        "landlock_version=0 errata=0 create=0 other=0 add=0 restrict=0"
    ));
}

#[test]
fn policy_reports_uncommitted_protected_and_missing_ranges_without_invalidating_them() {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let p = call(&mut m, 9, [0, 2 * PAGE, 0, 34, u64::MAX, 0]).unwrap();
    assert_eq!(call(&mut m, 10, [p, PAGE, 7, 0, 0, 0]), Err(13));
    assert_eq!(m.vm.read(p, 1), Err(14));
    assert_eq!(m.vm.write(p, &[0]), Err(14));
    assert!(!m.vm.executable_at(p));
    assert_eq!(m.vm.policy_range(p, 2 * PAGE), (Source::Anonymous, Access::None));
    m.vm.noexec(p, PAGE).unwrap();
    assert_eq!(m.vm.policy_range(p, 2 * PAGE), (Source::Mixed, Access::None));
    assert_eq!(call(&mut m, 10, [p, 2 * PAGE, 5, 0, 0, 0]), Err(13));
    m.vm.release(p, PAGE).unwrap();
    for (at, len) in [(p, 2 * PAGE), (p + 1, 1), (p, 0), (p + PAGE, u64::MAX)] {
        assert_eq!(m.vm.policy_range(at, len), (Source::Unmapped, Access::Unknown));
    }
    let text = m.tail.policy.report().unwrap().to_string();
    assert!(text.contains("first_wx=Protect/Rwx/Outer/Anonymous/None "));
    assert!(text.starts_with("rw_rx=0 rx_rw=0 "));
}

#[test]
fn denied_map_keeps_the_previous_mapping_and_preserves_first_class_across_retries() {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let p = m.vm.allocate(PAGE, PAGE, 3).unwrap();
    m.vm.put(p, 42).unwrap();
    for rights in [6, 7, 7] {
        assert_eq!(call(&mut m, 9, [p, PAGE, rights, 0x32, u64::MAX, 0]), Err(13));
        assert_eq!(m.vm.word(p), Ok(42));
        assert!(!m.vm.executable_at(p));
    }
    assert_eq!(call(&mut m, 10, [p, PAGE, 8, 0, 0, 0]), Err(22));
    let text = m.tail.policy.report().unwrap().to_string();
    assert!(text.contains("map_wx=1 map_rwx=2 protect_wx=0 protect_rwx=0 first_wx=Map/Wx/Outer "));
}

#[test]
fn unsupported_landlock_and_invalid_vma_requests_never_expose_guest_data_or_claim_support() {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let p = m.vm.allocate(PAGE, PAGE, 3).unwrap();
    m.vm.write(p, b"private]data").unwrap();
    for (attr, size, flags) in [(0, 0, 1), (0, 0, 2), (p, 8, 0), (p, 8, 1), (0, 8, 0)] {
        assert_eq!(call(&mut m, 444, [attr, size, flags, 0, 0, 0]), Err(38));
    }
    for nr in [445, 446] {
        assert_eq!(call(&mut m, nr, [1, p, 0, 0, 0, 0]), Err(38));
    }
    assert_eq!(call(&mut m, 157, [0x53564d41, 0, p, PAGE, p, 0]), Err(22));
    assert_eq!(m.vm.read(p, 12).unwrap(), b"private]data");
    let text = m.tail.policy.report().unwrap().to_string();
    assert!(text.ends_with("first_wx=none memfd_exec=0 memfd_overlap=0 anon_name=1 landlock_version=1 errata=1 create=1 other=2 add=1 restrict=1"));
    assert!(!text.contains("private"));
    assert!(!text.contains(&p.to_string()));
}

#[test]
fn executable_alias_attempts_are_denied_even_after_all_writers_are_sealed() {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let name = m.vm.allocate(PAGE, PAGE, 3).unwrap();
    m.vm.write(name, b"private-data\0").unwrap();
    let fd = call(&mut m, 319, [name, 3, 0, 0, 0, 0]).unwrap();
    let dup = call(&mut m, 32, [fd, 0, 0, 0, 0, 0]).unwrap();
    let other = call(&mut m, 319, [name, 3, 0, 0, 0, 0]).unwrap();
    for file in [fd, other] {
        call(&mut m, 77, [file, 2 * PAGE, 0, 0, 0, 0]).unwrap();
    }
    let rw = call(&mut m, 9, [0, PAGE, 3, 1, fd, PAGE]).unwrap();
    let ro = call(&mut m, 9, [0, PAGE, 1, 1, dup, PAGE]).unwrap();
    m.vm.put(rw, 123456789).unwrap();
    assert_eq!(m.vm.word(ro), Ok(123456789));
    // Another offset, a same-named object and MAP_PRIVATE are not
    // additional writable aliases, even if they use the same descriptor.
    for (file, offset, flags) in [(dup, 0, 1), (other, PAGE, 1), (fd, PAGE, 2)] {
        assert_eq!(call(&mut m, 9, [0, PAGE, 5, flags, file, offset]), Err(1));
    }
    assert_eq!(m.tail.policy.memfd_overlap, 0);
    assert_eq!(call(&mut m, 9, [0, 2 * PAGE, 5, 1, dup, 0]), Err(1));
    assert_eq!(m.tail.policy.memfd_overlap, 1);
    assert_eq!(call(&mut m, 10, [ro, PAGE, 5, 0, 0, 0]), Err(13));
    assert_eq!(call(&mut m, 72, [dup, 1033, 8, 0, 0, 0]), Err(16));
    assert_eq!(call(&mut m, 10, [rw, PAGE, 1, 0, 0, 0]), Ok(0));
    assert_eq!(call(&mut m, 9, [0, PAGE, 5, 1, fd, PAGE]), Err(1));
    assert_eq!(m.tail.policy.memfd_overlap, 1);
    for area in [rw, ro] {
        call(&mut m, 11, [area, PAGE, 0, 0, 0, 0]).unwrap();
    }
    assert_eq!(call(&mut m, 72, [fd, 1033, 15, 0, 0, 0]), Ok(0));
    assert_eq!(call(&mut m, 18, [dup, name, 1, PAGE, 0, 0]), Err(1));
    assert_eq!(call(&mut m, 9, [0, PAGE, 3, 1, fd, PAGE]), Err(1));
    assert_eq!(call(&mut m, 9, [0, PAGE, 5, 1, dup, PAGE]), Err(1));
    let ro = call(&mut m, 9, [0, PAGE, 1, 1, fd, PAGE]).unwrap();
    assert_eq!(m.vm.word(ro), Ok(123456789));
    assert_eq!(call(&mut m, 10, [ro, PAGE, 5, 0, 0, 0]), Err(13));
    assert!(!m.vm.executable_at(ro));
    let text = m.tail.policy.report().unwrap().to_string();
    assert!(text.contains("first_wx=none memfd_exec=6 memfd_overlap=1 "));
    assert!(!text.contains("private-data"));
}

#[test]
fn a_parked_parent_writer_is_counted_without_treating_the_childs_read_only_view_as_a_writer() {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let name = m.vm.allocate(PAGE, PAGE, 3).unwrap();
    let fd = call(&mut m, 319, [name, 3, 0, 0, 0, 0]).unwrap();
    call(&mut m, 77, [fd, PAGE, 0, 0, 0, 0]).unwrap();
    let rw = call(&mut m, 9, [0, PAGE, 3, 1, fd, 0]).unwrap();
    let mut regs = Registers::default();
    let child = m.fork_process(&regs, [17, 0, 0, 0, 0, 0]).unwrap();
    regs.rax = child;
    m.rotate(&mut regs, false).unwrap();
    assert_eq!(m.family.pid(), child);
    assert_eq!(call(&mut m, 10, [rw, PAGE, 1, 0, 0, 0]), Ok(0));
    assert_eq!(call(&mut m, 9, [0, PAGE, 5, 1, fd, 0]), Err(1));
    assert_eq!(m.tail.policy.memfd_overlap, 1);
    assert_eq!(call(&mut m, 72, [fd, 1033, 8, 0, 0, 0]), Err(16));
}
