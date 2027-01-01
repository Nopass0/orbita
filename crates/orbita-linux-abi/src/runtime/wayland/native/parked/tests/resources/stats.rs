//! Use the real mmap dispatcher. A partial first request cannot mark a
//! file complete. A fork shares its family, a new admission never does.
use super::*;
use alloc::string::ToString;
use crate::context::Registers;

fn stats(window: &ParkedDesktop) -> String {
    window.resource_stats().unwrap().to_string()
}

const EMPTY: &str = concat!(
    "opened=0 used=0 opens=0 read=0 mapped=0 first=0 first_bytes=0 ",
    "repeat=0 repeat_bytes=0 partial=0 partial_bytes=0 first_io=0 repeat_io=0"
);

#[test]
fn completed_inputs_count_once_across_borrows_fork_and_reopening() {
    let mut fs = workspace();
    let (short, pages) = inputs(&mut fs, b"data");
    let mut w = admitted(&mut fs, false);
    assert_eq!(stats(&w), EMPTY);
    assert_eq!(pages.reads.load(Ordering::Relaxed), 0);
    let p = w.enter(&mut fs, |app| {
        let m = &mut app.machine;
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let fd = open(m, p, "locales/en-US.pak", 0).unwrap();
        assert_eq!(pages.reads.load(Ordering::Relaxed), 4096);
        let tail = m.mmap([0, 3, 1, 2, fd, 8192]).unwrap();
        assert_eq!(m.vm.read(tail, 5).unwrap(), [0x6b, 0x6b, 0x6b, 0, 0]);
        let start = m.mmap([0, 8195, 1, 2, fd, 0]).unwrap();
        assert_eq!(m.vm.read(start, 4).unwrap(), [0x41; 4]);
        assert_eq!(m.vm.read(start + 8192, 4).unwrap(), [0x6b, 0x6b, 0x6b, 0]);
        assert_eq!(m.files(3, [fd, 0, 0, 0, 0, 0]), Ok(0));
        p
    }).unwrap();
    assert_eq!(stats(&w), concat!(
        "opened=1 used=1 opens=1 read=0 mapped=8198 first=1 first_bytes=8195 ",
        "repeat=0 repeat_bytes=0 partial=1 partial_bytes=3 first_io=4099 repeat_io=0"
    ));
    assert_eq!(pages.reads.load(Ordering::Relaxed), 8198);
    w.enter(&mut fs, |app| {
        let m = &mut app.machine;
        let fd = open(m, p, "locales/en-US.pak", 0).unwrap();
        let short = open(m, p, "launcher.conf", 0).unwrap();
        assert_eq!(m.files(0, [short, p + 100, 2, 0, 0, 0]), Ok(2));
        m.mmap([0, 4, 1, 2, short, 0]).unwrap();
        let mut r = Registers::default();
        let id = m.fork_process(&r, [17, 0, 0, 0, 0, 0]).unwrap();
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.family.pid(), id);
        let addr = m.mmap([0, 12288, 1, 2, fd, 0]).unwrap();
        assert_eq!(m.vm.read(addr + 8192, 4).unwrap(), [0x6b, 0x6b, 0x6b, 0]);
        assert!(!m.vm.executable_at(addr));
        let tail = m.mmap([0, 3, 1, 2, fd, 8192]).unwrap();
        assert_eq!(m.vm.read(tail, 4).unwrap(), [0x6b, 0x6b, 0x6b, 0]);
        assert_eq!(m.files(17, [fd, p, 2, 4096, 0, 0]), Ok(2));
        assert_eq!(m.vm.read(p, 2).unwrap(), [0x6b; 2]);
        m.exit_thread(0);
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.family.pid(), 1);
    }).unwrap();
    assert_eq!(short.reads.load(Ordering::Relaxed), 4);
    let (repeat_io, extra_io) = if cfg!(feature = "source-resource-reuse") { (0, 0) } else { (4099, 5) };
    assert_eq!(pages.reads.load(Ordering::Relaxed), 8198 + repeat_io + extra_io);
    assert_eq!(stats(&w), format!(concat!(
        "opened=2 used=2 opens=3 read=4 mapped=16400 first=2 first_bytes=8199 ",
        "repeat=1 repeat_bytes=8195 partial=2 partial_bytes=6 first_io=4099 repeat_io={}"
    ), repeat_io));
    let before = stats(&w);
    assert_eq!(stats(&admitted(&mut fs, false)), EMPTY);
    assert_eq!(stats(&w), before);
    assert_eq!(pages.reads.load(Ordering::Relaxed), 8198 + repeat_io + extra_io);
}

#[test]
fn no_receipt_without_admission_and_no_credit_for_a_denied_or_stale_load() {
    let mut fs = workspace();
    let (_, pages) = inputs(&mut fs, b"data");
    assert!(window(&mut fs).resource_stats().is_none());
    let mut w = admitted(&mut fs, false);
    w.enter(&mut fs, |app| {
        let m = &mut app.machine;
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let fd = open(m, p, "locales/en-US.pak", 0).unwrap();
        for (len, rights, flags) in [(8195, 5, 2), (8195, 3, 1), (8195, 1, 3), (12289, 1, 2)] {
            assert!(m.mmap([0, len, rights, flags, fd, 0]).is_err());
        }
        pages.bad.store(true, Ordering::Relaxed);
        assert!(m.mmap([0, 8195, 1, 2, fd, 0]).is_err());
    }).unwrap();
    assert_eq!(pages.reads.load(Ordering::Relaxed), 4096);
    assert_eq!(stats(&w), concat!(
        "opened=1 used=0 opens=1 read=0 mapped=0 first=0 first_bytes=0 ",
        "repeat=0 repeat_bytes=0 partial=0 partial_bytes=0 first_io=0 repeat_io=0"
    ));
}
