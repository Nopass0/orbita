//! Signed ABI counts and non-consuming queue checks, compared with Linux.
use super::{Machine, Result};
use crate::store::Store;

const REQUEST: u64 = 0x541b;

fn unread(m: &mut Machine<'_>, fd: u64, dst: u64) -> Result<i32> {
    m.files(16, [fd, REQUEST, dst, 0, 0, 0])?;
    Ok(i32::from_le_bytes(m.vm.read(dst, 4)?.try_into().unwrap()))
}

#[test]
fn both_pipe_ends_see_the_same_unread_bytes_without_consuming_an_edge() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let dst = p + 4092;
    assert_eq!(m.event_syscall(293, [p, 0x800, 0, 0, 0, 0]), Ok(0));
    let fds = m.vm.word(p).unwrap();
    let (r, w) = (fds & 0xffff_ffff, fds >> 32);
    let alias = m.files(32, [r, 0, 0, 0, 0, 0]).unwrap();
    assert_eq!(unread(&mut m, r, dst), Ok(0));
    let ep = m.event_syscall(291, [0; 6]).unwrap();
    m.vm.put(p, 0x8000_0001).unwrap();
    assert_eq!(m.event_syscall(233, [ep, 1, r, p, 0, 0]), Ok(0));
    assert_eq!(m.events.write(w as i32, b"abcde", 1), Ok(5));
    m.vm.write(dst, &[0x51; 4]).unwrap();
    assert_eq!(m.files(16, [r, REQUEST, dst + 1, 0, 0, 0]), Err(14));
    assert_eq!(m.vm.read(dst, 4).unwrap(), [0x51; 4]);
    assert_eq!(unread(&mut m, w, dst), Ok(5));
    assert_eq!(unread(&mut m, alias, dst), Ok(5));
    let wait = [ep, p + 32, 1, 0, 0, 0];
    assert_eq!(m.event_syscall(232, wait), Ok(1));
    assert_eq!(unread(&mut m, r, dst), Ok(5));
    assert_eq!(m.event_syscall(232, wait), Ok(0));
    assert_eq!(m.files(0, [alias, p, 2, 0, 0, 0]), Ok(2));
    for fd in [r, w, alias] {
        assert_eq!(unread(&mut m, fd, dst), Ok(3));
    }
    assert_eq!(m.files(3, [w, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(unread(&mut m, r, dst), Ok(3));
    assert_eq!(m.files(0, [r, p + 2, 3, 0, 0, 0]), Ok(3));
    assert_eq!(unread(&mut m, alias, dst), Ok(0));
    assert_eq!(m.vm.read(p, 5).unwrap(), b"abcde");
}

#[test]
fn local_datagram_reports_the_first_packet_and_seqpacket_reports_the_whole_queue() {
    for (kind, initial, remaining) in [(1, 8, 6), (2, 3, 5), (5, 8, 5)] {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        assert_eq!(m.network(53, [1, kind, 0, p, 0, 0]), Ok(0));
        let fds = m.vm.word(p).unwrap();
        let (r, w) = (fds & 0xffff_ffff, (fds >> 32) as i32);
        assert_eq!(unread(&mut m, r, p), Ok(0));
        assert_eq!(m.events.write(w, b"abc", 1), Ok(3));
        assert_eq!(m.events.write(w, b"defgh", 1), Ok(5));
        assert_eq!(unread(&mut m, r, p), Ok(initial));
        assert_eq!(m.network(45, [r, p + 8, 2, 2, 0, 0]), Ok(2));
        assert_eq!(unread(&mut m, r, p), Ok(initial));
        assert_eq!(m.files(0, [r, p + 8, 2, 0, 0, 0]), Ok(2));
        assert_eq!(m.vm.read(p + 8, 2).unwrap(), b"ab");
        assert_eq!(unread(&mut m, r, p), Ok(remaining));
        assert_eq!(m.network(48, [r, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(unread(&mut m, r, p), Ok(remaining));
    }
}

#[test]
fn named_sockets_do_not_expose_listener_backlog_as_bytes() {
    for kind in [1, 5] {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let name = b"\x01\0\0count";
        let len = name.len() as u64;
        m.vm.write(p, name).unwrap();
        let listener = m.network(41, [1, kind, 0, 0, 0, 0]).unwrap();
        assert_eq!(unread(&mut m, listener, p + 32), Ok(0));
        assert_eq!(m.network(49, [listener, p, len, 0, 0, 0]), Ok(0));
        assert_eq!(unread(&mut m, listener, p + 32), Ok(0));
        assert_eq!(m.network(50, [listener, 2, 0, 0, 0, 0]), Ok(0));
        assert_eq!(unread(&mut m, listener, p + 32), Err(22));
        let client = m.network(41, [1, kind, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.network(42, [client, p, len, 0, 0, 0]), Ok(0));
        assert_eq!(m.events.write(client as i32, b"ab", 1), Ok(2));
        assert_eq!(unread(&mut m, listener, p + 32), Err(22));
        let accepted = m.network(43, [listener, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(unread(&mut m, accepted, p + 32), Ok(2));
    }
}

#[test]
fn regular_files_use_the_shared_cursor_and_keep_the_signed_distance_past_eof() {
    let mut fs = Store::new();
    fs.insert("/data", b"abcd".to_vec());
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.vm.write(p, b"/data\0").unwrap();
    let fd = m.files(2, [p, 0, 0, 0, 0, 0]).unwrap();
    let alias = m.files(32, [fd, 0, 0, 0, 0, 0]).unwrap();
    let dst = p + 13;
    assert_eq!(unread(&mut m, fd, dst), Ok(4));
    assert_eq!(m.files(0, [alias, p + 32, 1, 0, 0, 0]), Ok(1));
    assert_eq!(unread(&mut m, fd, dst), Ok(3));
    assert_eq!(m.files(8, [fd, 3, 2, 0, 0, 0]), Ok(7));
    assert_eq!(unread(&mut m, alias, dst), Ok(-3));
    assert_eq!(m.files(8, [fd, 0, 1, 0, 0, 0]), Ok(7));
    let path = m.files(2, [p, 0x20_0000, 0, 0, 0, 0]).unwrap();
    assert_eq!(unread(&mut m, path, dst), Err(9));
    assert_eq!(unread(&mut m, u64::MAX, dst), Err(9));
    let event = m.event_syscall(290, [2, 0, 0, 0, 0, 0]).unwrap();
    assert_eq!(unread(&mut m, event, dst), Err(25));
    assert_eq!(unread(&mut m, 1, dst), Err(25));
}

#[test]
fn notification_size_includes_alignment_and_is_not_consumed_by_ioctl() {
    let mut fs = Store::new();
    fs.mkdir_all("/watch");
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.vm.write(p, b"/watch\0/watch/a\0").unwrap();
    let fd = m.event_syscall(294, [0x800, 0, 0, 0, 0, 0]).unwrap();
    let _watch = m.event_syscall(254, [fd, p, 256, 0, 0, 0]).unwrap();
    assert_eq!(unread(&mut m, fd, p + 32), Ok(0));
    let _file = m.files(2, [p + 7, 0x42, 0o600, 0, 0, 0]).unwrap();
    assert_eq!(unread(&mut m, fd, p + 32), Ok(32));
    assert_eq!(m.files(0, [fd, p + 64, 31, 0, 0, 0]), Err(22));
    assert_eq!(unread(&mut m, fd, p + 32), Ok(32));
    assert_eq!(m.files(0, [fd, p + 64, 32, 0, 0, 0]), Ok(32));
    assert_eq!(unread(&mut m, fd, p + 32), Ok(0));
}
