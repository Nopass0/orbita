use super::{Phase, WireTrace};
use alloc::{format, vec::Vec};

fn packet(seq: u32, kind: u8, tail: &[u8]) -> Vec<u8> {
    let mut out = b"OBV1".to_vec();
    out.extend_from_slice(&seq.to_le_bytes());
    out.push(kind);
    out.extend_from_slice(tail);
    out
}

fn batch(seq: u32, flags: u8, size: u32) -> Vec<u8> {
    let mut data = packet(seq, 1, &[flags, 1 + u8::from(seq == 1), 0]);
    if seq == 1 {
        data.extend_from_slice(&[3, 0, 0, 0, 0]);
    }
    data.push(0);
    data.extend_from_slice(&size.to_le_bytes());
    data.resize(data.len() + size as usize, b' ');
    data
}

fn initial() -> WireTrace {
    let mut trace = WireTrace::new(7);
    trace.request(&batch(1, 0x21, 17));
    trace.reply(&packet(1, 0, b"\0\0\0\0private"));
    assert_eq!(trace.flushes, 1);
    trace
}

#[test]
fn completed_late_script_and_an_interrupted_transfer_stay_distinct() {
    let mut t = initial();
    t.request(&batch(2, 1, 159_623));
    t.reply(&packet(2, 0, b"\x01\0\0\0private"));
    t.request(&batch(3, 1, 5_717_377));
    // Seven kinds are fixed by OBV1. No service payload is retained.
    for kind in [16, 17, 18, 19, 20, 21] {
        t.reply(&packet(3, kind, b"private"));
        assert!(t.phase == Phase::Callback);
        t.request(&packet(3, kind | 128, b"\x01private"));
        assert!(t.phase == Phase::Resumed);
    }
    t.reply(&packet(3, 2, &[]));
    assert_eq!(
        format!("{t}"),
        "7 5 3 2 1 5717377 1 159623 1 21 1 1 1 1 1 1 0"
    );
}

#[test]
fn split_startup_and_callback_replies_do_not_count_as_late_scripts() {
    let mut t = WireTrace::new(73);
    t.request(&batch(1, 0x20, 92));
    t.reply(&packet(1, 0, &[1, 0, 0, 0]));
    t.request(&batch(2, 0x21, 67));
    t.reply(&packet(2, 0, b"\0\0\0\0[]"));
    t.request(&batch(3, 1, 41));
    t.reply(&packet(3, 16, b"private"));
    assert_eq!(format!("{t}"), "73 2 3 1 1 41 0 0 0 16 1 0 0 0 0 0 0");
    t.request(&packet(3, 144, b"\0"));
    t.reply(&packet(3, 0, b"\0\0\0\0[]"));
    assert_eq!(format!("{t}"), "73 4 3 2 1 41 1 41 0 16 1 0 0 0 0 0 0");
    t.request(&batch(4, 1, 0));
    t.reply(&packet(4, 3, &[]));
    assert_eq!(format!("{t}"), "73 6 4 2 1 0 1 41 0 0 0 0 0 0 0 0 0");
}

#[test]
fn only_late_workers_can_report_a_known_terminal_operation() {
    for code in [0, 1, 9, 10, 15, 16, 25, 26, 27, 255] {
        let mut t = initial();
        let mut msg = batch(2, 1 | 64 | 16 | 8, 0);
        msg[11] |= 0x10;
        t.request(&msg);
        t.reply(&packet(2, 2, &[code]));
        if matches!(code, 1..=9 | 16..=26) {
            assert!(t.phase == Phase::Invalid);
            assert!(format!("{t}").ends_with(&format!(" reject {code}")));
        } else {
            assert!(t.phase == Phase::Malformed);
            assert!(!format!("{t}").contains("reject"));
        }
        let mut old = initial();
        old.request(&batch(2, 1, 0));
        old.reply(&packet(2, 2, &[code]));
        assert!(old.phase == Phase::Malformed);
    }
}

#[test]
fn invalid_headers_are_never_counted_as_done_or_mapped_to_strings() {
    for reply in [
        Vec::new(),
        packet(1, 2, &[]),
        packet(2, 2, b"private"),
        packet(2, 23, b"private"),
        packet(2, 0, b"\x02\0\0\0[]"),
        packet(2, 0, &[0; 4]),
    ] {
        let mut t = initial();
        t.request(&batch(2, 1, 1));
        t.reply(&reply);
        assert!(t.phase == Phase::Malformed);
        assert_eq!(t.late_scripts, 0);
        assert!(!format!("{t}").contains("private"));
    }
    let mut t = initial();
    t.request(&batch(4, 1, 12));
    assert!(t.phase == Phase::Malformed);
    t.request_rejected();
    assert!(t.phase == Phase::RequestRejected);
    t.reply_rejected();
    assert!(t.phase == Phase::ReplyRejected);
}
