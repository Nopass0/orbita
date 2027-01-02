//! Verify observable read semantics when the descriptor lookup is reused.
use super::Machine;
use crate::store::Store;

#[test]
fn an_unwatched_read_does_not_resolve_a_redirected_name() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    m.changes.accessed(|| panic!("no queue requested the file name"));
}

#[test]
fn watched_reads_use_the_live_name_and_only_successful_reads_advance_the_cursor() {
    let mut fs = Store::new();
    fs.insert("/tmp/before", b"abcdef".to_vec());
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let (out, event) = (p + 256, p + 512);
    m.vm.write(p, b"/tmp/before\0").unwrap();
    m.vm.write(p + 64, b"/tmp/after\0").unwrap();
    m.vm.write(p + 128, b"/tmp\0").unwrap();
    let fd = m.files(2, [p, 0, 0, 0, 0, 0]).unwrap();
    let alias = m.files(72, [fd, 0, 128, 0, 0, 0]).unwrap();
    let watch = m.event_syscall(294, [0x80800, 0, 0, 0, 0, 0]).unwrap();
    let id = m.event_syscall(254, [watch, p + 128, 1, 0, 0, 0]).unwrap();
    m.files(82, [p, p + 64, 0, 0, 0, 0]).unwrap();
    assert_eq!(m.files(0, [fd, u64::MAX, 2, 0, 0, 0]), Err(14));
    assert_eq!(m.files(17, [fd, out, 2, 9, 0, 0]), Ok(0));
    assert_eq!(m.files(0, [alias, out, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(0, [watch, event, 128, 0, 0, 0]), Err(11));
    assert_eq!(m.files(17, [alias, out, 2, 3, 0, 0]), Ok(2));
    assert_eq!(m.vm.read(out, 2).unwrap(), b"de");
    assert_eq!(m.files(0, [watch, event, 128, 0, 0, 0]), Ok(32));
    assert_eq!(m.vm.word(event).unwrap(), id | 1 << 32);
    assert_eq!(m.vm.read(event + 16, 6).unwrap(), b"after\0");
    assert_eq!(m.files(0, [fd, out, 3, 0, 0, 0]), Ok(3));
    assert_eq!(m.files(0, [alias, out + 3, 9, 0, 0, 0]), Ok(3));
    assert_eq!(m.vm.read(out, 6).unwrap(), b"abcdef");
    assert_eq!(m.files(0, [watch, event, 128, 0, 0, 0]), Ok(32));
    assert_eq!(m.files(0, [alias, out, 3, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(0, [watch, event, 128, 0, 0, 0]), Err(11));
}

#[cfg(not(feature = "tools"))]
#[test]
fn inherited_input_is_shared_across_aliases_and_failed_copies_do_not_consume_it() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.fds.get_mut(&0).unwrap().input = Some(alloc::sync::Arc::new(b"input".to_vec()));
    let alias = m.files(32, [0; 6]).unwrap();
    assert_eq!(m.files(17, [alias, p, 1, 1, 0, 0]), Err(29));
    assert_eq!(m.files(0, [alias, u64::MAX, 5, 0, 0, 0]), Err(14));
    assert_eq!(m.files(0, [0, p, 2, 0, 0, 0]), Ok(2));
    assert_eq!(m.files(0, [alias, p + 2, 4, 0, 0, 0]), Ok(3));
    assert_eq!(m.files(0, [0, p + 5, 4, 0, 0, 0]), Ok(0));
    assert_eq!(m.vm.read(p, 5).unwrap(), b"input");
}
