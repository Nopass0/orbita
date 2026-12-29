use super::super::{Local as Thread, Registers};
use super::*;
use crate::store::Store;

fn call(m: &mut Machine, r: &mut Registers, n: u64, a: [u64; 4]) -> Result<u64> {
    r.rax = n;
    m.signal_call(r, [a[0], a[1], a[2], a[3], 0, 0])
}

fn record(m: &mut Machine, p: u64, code: i32, payload: u64) {
    let mut info = [0; 128];
    info[..4].copy_from_slice(&12u32.to_le_bytes());
    info[4..8].copy_from_slice(&33u32.to_le_bytes());
    info[8..12].copy_from_slice(&code.to_le_bytes());
    info[16..20].copy_from_slice(&1u32.to_le_bytes());
    info[20..24].copy_from_slice(&1000u32.to_le_bytes());
    info[24..32].copy_from_slice(&payload.to_le_bytes());
    m.vm.write(p, &info).unwrap();
}

#[test]
fn self_signal_copies_payload_and_normalizes_the_number() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.vm.put(p, 1 << 9).unwrap();
    for code in [-1, -6, 128, 0, 6, -10] {
        record(&mut m, p + 128, code, 42);
        assert_eq!(call(&mut m, &mut r, 297, [1, 1, 10, p + 128]), Ok(0));
        record(&mut m, p + 128, -1, 99);
        assert_eq!(call(&mut m, &mut r, 297, [1, 1, 10, p + 128]), Ok(0));
        assert_eq!(call(&mut m, &mut r, 128, [p, p + 256, 0, 8]), Ok(10));
        assert_eq!(m.vm.word(p + 256), Ok(10 | (33 << 32)));
        assert_eq!(
            m.vm.word(p + 264).map(|v| v as u32),
            Ok(if code == -6 { 0 } else { code as u32 })
        );
        assert_eq!(m.vm.word(p + 280), Ok(42));
        assert_eq!(m.local.pending, 0);
        assert!(m.local.queued.is_empty());
    }
}

#[test]
fn permission_and_failed_copy_never_queue_or_wake_a_peer() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let worker = m.thread(&r, [0x10100, p + 4096, 0, 0, 0, 0]).unwrap();
    record(&mut m, p, -1, 19);
    for (args, err) in [
        ([1, worker, 10, u64::MAX - 4], 14),
        ([2, worker, 10, p], 3),
        ([1, worker + 55, 10, p], 3),
        ([1, 0, 10, p], 22),
        ([0, worker, 10, p], 22),
        ([1, worker, 65, p], 22),
        ([1, worker, 19, p], 95),
    ] {
        assert_eq!(call(&mut m, &mut r, 297, args), Err(err));
    }
    assert_eq!(call(&mut m, &mut r, 297, [1, worker, 0, p]), Ok(0));
    for code in [0, 128, SI_TKILL] {
        record(&mut m, p, code, 0);
        assert_eq!(call(&mut m, &mut r, 297, [1, worker, 10, p]), Err(1));
    }
    let peer = m.tasks.inactive_local(worker).unwrap();
    assert_eq!(peer.pending, 0);
    assert!(peer.queued.is_empty());
    assert_eq!(m.local.pending, 0);
}

#[test]
fn waiting_thread_receives_the_original_copy() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.vm.put(p, 1 << 9).unwrap();
    call(&mut m, &mut r, 14, [0, p, 0, 8]).unwrap();
    let worker = m.thread(&r, [0x10100, p + 4096, 0, 0, 0, 0]).unwrap();
    assert_eq!(call(&mut m, &mut r, 128, [p, p + 256, 0, 8]), Ok(0));
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.tid, worker);
    record(&mut m, p + 128, -1, 0xfefe);
    call(&mut m, &mut r, 297, [1, 1, 10, p + 128]).unwrap();
    record(&mut m, p + 128, -1, 20);
    assert_eq!(m.local.pending, 0);
    m.exit_thread(0);
    m.rotate(&mut r, false).unwrap();
    assert_eq!((m.tid, r.rax), (1, 10));
    assert_eq!(m.local.pending, 0);
    assert_eq!(m.vm.word(p + 280), Ok(0xfefe));
}

#[test]
fn realtime_fifo_survives_failed_wait_and_stays_bounded() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.vm.put(p, bit(40).unwrap() | bit(64).unwrap()).unwrap();
    for index in 0..LIMIT {
        record(&mut m, p + 128, -1, index as u64);
        let sig = if index == 8 { 40 } else { 64 };
        call(&mut m, &mut r, 297, [1, 1, sig, p + 128]).unwrap();
    }
    assert_eq!(call(&mut m, &mut r, 297, [1, 1, 64, p + 128]), Err(11));
    assert_eq!(call(&mut m, &mut r, 128, [p, u64::MAX, 0, 8]), Err(14));
    assert_eq!(m.local.queued.len(), LIMIT);
    assert_eq!(call(&mut m, &mut r, 128, [p, p + 256, 0, 8]), Ok(40));
    assert_eq!(m.vm.word(p + 280), Ok(8));
    assert_eq!(call(&mut m, &mut r, 234, [1, 1, 64, 0]), Ok(0));
    let other: Thread = m.local.forked();
    assert!(other.queued.is_empty());
    assert_eq!(other.pending, 0);
    for index in (0..LIMIT).filter(|i| *i != 8) {
        assert_eq!(call(&mut m, &mut r, 128, [p, p + 256, 0, 8]), Ok(64));
        assert_eq!(m.vm.word(p + 280), Ok(index as u64));
    }
    assert_eq!(call(&mut m, &mut r, 128, [p, p + 256, 0, 8]), Ok(64));
    assert_eq!(m.vm.word(p + 280), Ok(0));
    assert!(m.local.queued.is_empty());
    assert_eq!(m.local.pending, 0);
}

#[test]
fn replacing_the_image_keeps_pending_but_fork_does_not_inherit_them() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let rt = bit(40).unwrap();
    m.local.mask = rt;
    m.local.parent_info(rt, 99, 1000).unwrap();
    m.local.queue(rt);
    record(&mut m, p + 128, -1, 29);
    call(&mut m, &mut r, 297, [1, 1, 40, p + 128]).unwrap();
    let mut replacement = m.local.child();
    assert_eq!(replacement.pending, 0);
    assert_eq!(replacement.mask, rt);
    assert!(replacement.queued.is_empty());
    replacement.keep_pending(core::mem::take(&mut m.local));
    m.local = replacement;
    m.vm.put(p, rt).unwrap();
    assert_eq!(call(&mut m, &mut r, 128, [p, p + 256, 0, 8]), Ok(40));
    assert_eq!(m.vm.word(p + 272), Ok(99 | 1000 << 32));
    assert_eq!(call(&mut m, &mut r, 128, [p, p + 256, 0, 8]), Ok(40));
    assert_eq!(m.vm.word(p + 280), Ok(29));
    assert!(m.local.queued.is_empty());
    assert_eq!(m.local.pending, 0);
}
