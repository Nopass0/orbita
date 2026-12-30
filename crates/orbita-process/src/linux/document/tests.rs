use super::*;
use crate::worker::Channel;
use core::cell::Cell;

const PATH: &[u8] = b"/pkg/v8-engine.orbimg";
const FRAME: Frame<u32> = Frame {
    registers: 51,
    sp: 700,
    fs: 400,
    value: 17,
    retry: true,
};

#[derive(Clone)]
struct Ram {
    data: [u8; 1024],
    now: Cell<u64>,
}

impl Ram {
    fn new() -> Self {
        Self {
            data: [0; 1024],
            now: Cell::new(300),
        }
    }
}

impl Memory for Ram {
    fn read(&self, at: u64, len: usize) -> Option<&[u8]> {
        self.data.get(at as usize..)?.get(..len)
    }
    fn writable(&self, at: u64, len: usize) -> bool {
        at != 0 && self.read(at, len).is_some()
    }
    fn write(&mut self, at: u64, data: &[u8]) -> bool {
        if !self.writable(at, data.len()) {
            return false;
        }
        self.data[at as usize..at as usize + data.len()].copy_from_slice(data);
        true
    }
    fn now(&self) -> u64 {
        self.now.replace(self.now.get() + 1)
    }
}

// Check the whole decision, including the service handoff, TLS, retry,
// register values and every byte of output against the prior single leader.
fn compare(
    doc: &mut Document,
    leader: &mut Linux<u32>,
    ram: &mut Ram,
    nr: u64,
    args: [u64; 6],
) -> Option<Next<u32>> {
    assert_eq!(Channel::Document.syscall(nr, args[0]), Ok(()));
    let mut expected = ram.clone();
    let old = leader.syscall(&mut expected, FRAME, nr, args);
    let new = doc.syscall(ram, || FRAME, nr, args);
    assert_eq!(new, old, "nr={nr} args={args:?}");
    assert_eq!(ram.data, expected.data, "nr={nr} args={args:?}");
    assert_eq!(doc.mask, leader.threads[0].mask);
    assert_eq!(doc.clear, leader.threads[0].clear);
    for (i, action) in leader.actions.iter().enumerate() {
        assert_eq!(doc.actions.get(i).unwrap_or(&[0; 32]), action);
    }
    new
}

#[test]
fn every_allowed_call_matches_a_single_leader_and_nothing_else_escapes() {
    let mut doc = Document::new(11, PATH);
    let mut leader = Linux::new(11, PATH, b"/");
    let mut mem = Ram::new();
    for nr in (0..1024).chain([0x4f52_00be, 0x4f52_00bf, u64::MAX]) {
        for args in [[0; 6], [16, 24, 32, 8, 1, 2], [u64::MAX; 6]] {
            if Channel::Document.syscall(nr, args[0]).is_ok() {
                compare(&mut doc, &mut leader, &mut mem, nr, args);
            } else {
                // Even without the outer errno mapping an unknown operation
                // must never reach streams, page services or the SDK.
                let before = mem.data;
                assert!(
                    matches!(
                        doc.syscall(&mut mem, || FRAME, nr, args),
                        Some(Next::Resume(Frame { value: NOSYS, .. }))
                    ),
                    "nr={nr}"
                );
                assert_eq!(mem.data, before);
            }
        }
    }
}

#[test]
fn signals_are_private_and_queries_and_resets_do_not_allocate() {
    let mut doc = Document::new(11, PATH);
    let mut leader = Linux::new(11, PATH, b"/");
    let mut mem = Ram::new();
    for args in [
        [64, 0, 128, 8, 0, 0],
        [1, 32, 128, 8, 0, 0],
        [9, 32, 128, 8, 0, 0],
        [0, 32, 128, 8, 0, 0],
    ] {
        compare(&mut doc, &mut leader, &mut mem, 13, args);
    }
    assert_eq!(doc.actions.capacity(), 0);
    assert!(mem.write(32, &[255; 32]));
    for args in [
        [64, 32, 1020, 8, 0, 0],
        [64, 32, 128, 8, 0, 0],
        [64, 0, 128, 8, 0, 0],
    ] {
        compare(&mut doc, &mut leader, &mut mem, 13, args);
    }
    assert_eq!(mem.read(128, 32), Some([255; 32].as_slice()));
    for args in [
        [2, 32, 0, 8, 0, 0],
        [0, 0, 96, 8, 0, 0],
        [1, 32, 1020, 8, 0, 0],
    ] {
        compare(&mut doc, &mut leader, &mut mem, 14, args);
    }
    assert_eq!(word(&mem.data[96..]), !(1 << 8 | 1 << 18));
    let mut other = Document::new(12, PATH);
    let mut fresh = Linux::new(12, PATH, b"/");
    compare(&mut other, &mut fresh, &mut mem, 13, [64, 0, 128, 8, 0, 0]);
    compare(&mut other, &mut fresh, &mut mem, 14, [0, 0, 96, 8, 0, 0]);
    assert_eq!(mem.read(128, 32), Some([0; 32].as_slice()));
    assert_eq!(word(&mem.data[96..]), 0);
}

#[test]
fn private_futex_uses_the_original_deadline_and_last_waiter_rule() {
    let mut doc = Document::new(11, PATH);
    let mut leader = Linux::new(11, PATH, b"/");
    let mut mem = Ram::new();
    for (op, timeout, nanos, result) in [
        (128, 0, 0, INTERRUPT),
        (129, 0, 0, 0),
        (138, 0, 0, 0),
        (137, 32, 300, TIMEOUT),
        (137, 32, 301, TIMEOUT),
        (137, 32, 302, INTERRUPT),
        (128, 32, 1, TIMEOUT),
        (128, 32, 2, INTERRUPT),
        (128, 32, 1_000_000_000, INVALID),
        (128, 1016, 0, FAULT),
    ] {
        mem.now.set(300);
        assert!(mem.write(40, &u64::to_le_bytes(nanos)));
        let next = compare(
            &mut doc,
            &mut leader,
            &mut mem,
            202,
            [16, op, 0, timeout, 0, 1],
        );
        assert!(matches!(next,Some(Next::Resume(frame)) if frame.value == result));
    }
}

#[test]
fn tls_paths_and_affinity_require_a_valid_user_range() {
    let mut doc = Document::new(11, PATH);
    let mut leader = Linux::new(11, PATH, b"/");
    let mut mem = Ram::new();
    assert!(mem.write(64, b"/proc/self/exe\0"));
    for (nr, args) in [
        (79, [500, 2, 0, 0, 0, 0]),
        (79, [1023, 2, 0, 0, 0, 0]),
        (79, [500, 1, 0, 0, 0, 0]),
        (89, [64, 560, 5, 0, 0, 0]),
        (89, [64, 512, 128, 0, 0, 0]),
        (89, [64, 1023, 10, 0, 0, 0]),
        (158, [0x1002, 240, 0, 0, 0, 0]),
        (158, [0x1002, u64::MAX, 0, 0, 0, 0]),
        (158, [0x1003, 600, 0, 0, 0, 0]),
        (158, [0x1003, 1020, 0, 0, 0, 0]),
        (204, [0, 8, 624, 0, 0, 0]),
        (204, [0, 8, 1020, 0, 0, 0]),
        (204, [0, 2, 624, 0, 0, 0]),
    ] {
        compare(&mut doc, &mut leader, &mut mem, nr, args);
    }
    assert_eq!(mem.read(500, 2), Some(b"/\0".as_slice()));
    assert_eq!(mem.read(512, PATH.len()), Some(PATH));
    assert_eq!(mem.read(560, 5), Some(&PATH[..5]));
    assert_eq!(word(&mem.data[600..]), FRAME.fs);
    assert_eq!(word(&mem.data[624..]), 1);
}

#[test]
fn page_clock_identity_and_exit_calls_do_not_snapshot_the_thread() {
    let mut doc = Document::new(11, PATH);
    let mut mem = Ram::new();
    let unexpected = || -> Frame<u32> { panic!("unneeded FS_BASE read") };
    for nr in [
        9, 10, 11, 12, 28, 39, 63, 96, 102, 104, 107, 108, 201, 228, 229, 302, 318,
    ] {
        assert_eq!(doc.syscall(&mut mem, unexpected, nr, [0; 6]), None);
    }
    for nr in [60, 231] {
        assert_eq!(
            doc.syscall(&mut mem, unexpected, nr, [511; 6]),
            Some(Next::Exit(255))
        );
    }
}
