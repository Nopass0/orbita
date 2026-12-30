use super::super::{BOOT_MS, Exchange, Poll, STEP_MS, V8_REQUEST_LIMIT};
use super::Fragment;

const START: &[u8] = b"OBV1\x01\0\0\0\x01\0\x01\0\x03\0\0\0\0";
const NEXT: &[u8] = b"OBV1\x02\0\0\0\x01\0\x02\0\x05\x01\0\0\0u\0\x01\0\0\0x";
const LAST: &[u8] = b"OBV1\x03\0\0\0\x01\x01\x01\0\x04\x03\0\0\0[2]";
const ACK: &[u8] = b"OBV1\x01\0\0\0\0\0\0\0\0";
const DOM: &[u8] = b"OBV1\x03\0\0\0\0\0\0\0\0[null,[],[],null,false,null,null,0]";

fn send(x: &mut Exchange, data: &[u8], now: u64) {
    assert!(x.send(data.to_vec(), now));
    assert_eq!(
        x.request(V8_REQUEST_LIMIT, now),
        Poll::Ready(Some(data.to_vec()))
    );
}

fn reply(x: &mut Exchange, data: &[u8], now: u64) {
    assert!(x.reply(data, now));
    assert!(x.request(V8_REQUEST_LIMIT, now).is_pending());
    assert_eq!(x.receive(now), Poll::Ready(Some(data.to_vec())));
}

#[test]
fn each_fragment_and_service_spends_the_same_startup_deadline() {
    let mut x = Exchange::new(0);
    send(&mut x, START, 1);
    reply(&mut x, ACK, 10);
    send(&mut x, NEXT, 11);
    reply(&mut x, b"OBV1\x02\0\0\0\x12\x01\0\0\0", 20_000);
    send(&mut x, b"OBV1\x02\0\0\0\x92\x01x", 20_001);
    reply(&mut x, b"OBV1\x02\0\0\0\0\x01\0\0\0", 40_000);
    send(&mut x, LAST, 40_001);
    assert!(!x.closed(BOOT_MS - 1));
    assert!(x.closed(BOOT_MS));
}

#[test]
fn timing_is_negotiated_separately_and_cannot_change_mid_batch() {
    for flags in [0x02, 0x04, 0x06, 0x08, 0x0c, 0x10, 0x18, 0x30, 0x48, 0x54, 0x5a, 0x68, 0x90] {
        let mut start = START.to_vec();
        start[9] = flags;
        assert!(Fragment::first(&start).is_none());
    }
    for flags in [0x20, 0x60, 0x50, 0x58, 0x5c, 0x5e, 0x70, 0x78, 0x7c, 0x7e] {
        let mut start = START.to_vec();
        let mut next = NEXT.to_vec();
        start[9] = flags;
        next[9] = flags;
        let mut fragment = Fragment::first(&start);
        assert_eq!(fragment.is_some(), cfg!(feature = "web-timing"));
        if let Some(frame) = fragment.as_mut() {
            assert!(frame.advance(&next));
            for bit in [0x20, 0x02] {
                let mut frame = Fragment::first(&start).unwrap();
                next[9] = flags ^ bit;
                assert!(!frame.advance(&next));
            }
        }
    }
}

#[test]
fn prototype_site_requires_misses_and_a_stable_request_on_all_fragments() {
    let mut start = START.to_vec();
    start[11] |= 0x80;
    for flags in [0, 0x40, 0x58, 0x5c, 0x7c] {
        start[9] = flags;
        assert!(Fragment::first(&start).is_none());
    }
    start[9] = 0x5e;
    if !cfg!(feature = "web-timing") {
        assert!(Fragment::first(&start).is_none());
        return;
    }
    let mut next = NEXT.to_vec();
    next[9] = start[9];
    assert!(!Fragment::first(&start).unwrap().advance(&next));
    next[11] |= 0x80;
    assert!(Fragment::first(&start).unwrap().advance(&next));
    start[11] |= 0x04; // 1025 commands must still be rejected
    assert!(Fragment::first(&start).is_none());
}

#[test]
fn prototype_flags_are_nested_stable_and_separate_from_step_counts() {
    for options in (0..=7).map(|n| n << 5) {
        let mut start = START.to_vec();
        start[9] = 0x5e;
        start[11] = options;
        let accepted = cfg!(feature = "web-timing") && matches!(options, 0 | 0x80 | 0xc0 | 0xe0);
        assert_eq!(Fragment::first(&start).is_some(), accepted);
        if accepted {
            for flags in [0, 0x80, 0xc0, 0xe0] {
                let mut next = NEXT.to_vec();
                next[9] = start[9];
                next[11] = flags;
                assert_eq!(Fragment::first(&start).unwrap().advance(&next), flags == options);
            }
        }
        start[11] |= 0x04;
        assert!(Fragment::first(&start).is_none());
    }
}

#[test]
fn late_codes_require_api_diagnostics_and_consistent_fragment_flags() {
    let mut start = START.to_vec();
    start[11] |= 0x10;
    start[9] = 0x50;
    assert!(Fragment::first(&start).is_none());
    start[9] |= 8;
    if !cfg!(feature = "web-request-profile") {
        assert!(Fragment::first(&start).is_none());
        return;
    }
    let mut next = NEXT.to_vec();
    next[9] = start[9];
    assert!(!Fragment::first(&start).unwrap().advance(&next));
    next[11] |= 0x10;
    assert!(Fragment::first(&start).unwrap().advance(&next));
    start[11] |= 4;
    assert!(Fragment::first(&start).is_none());
}

#[test]
fn late_throw_refines_only_the_negotiated_late_profile() {
    let mut start = START.to_vec();
    let mut next = NEXT.to_vec();
    start[9] = 0x58;
    next[9] = 0x58;
    start[11] |= 0x08;
    assert!(Fragment::first(&start).is_none());
    start[11] |= 0x10;
    if !cfg!(feature = "web-request-profile") {
        assert!(Fragment::first(&start).is_none());
        return;
    }
    next[11] |= 0x10;
    assert!(!Fragment::first(&start).unwrap().advance(&next));
    next[11] |= 0x08;
    assert!(Fragment::first(&start).unwrap().advance(&next));
    start[11] ^= 0x08;
    assert!(!Fragment::first(&start).unwrap().advance(&next));
}

#[test]
fn exception_counts_neither_enable_pauses_nor_reset_the_cold_deadline() {
    let mut start = START.to_vec();
    start[9] = 0x40;
    if !cfg!(feature = "web-timing") {
        assert!(Fragment::first(&start).is_none());
        return;
    }
    let mut frame = Fragment::first(&start).unwrap();
    assert!(frame.reply(b"OBV1\x01\0\0\0\x16").is_none());
    assert!(!frame.advance(NEXT));
    let mut next = NEXT.to_vec();
    next[9] = 0x40;
    assert!(!Fragment::first(START).unwrap().advance(&next));
    let mut x = Exchange::new(0);
    send(&mut x, &start, 1);
    reply(&mut x, ACK, 2);
    send(&mut x, &next, 3);
    assert!(!x.closed(BOOT_MS - 1));
    assert!(x.closed(BOOT_MS));
}

#[test]
fn only_the_last_done_ends_startup_and_spinning_still_times_out() {
    let mut x = Exchange::new(0);
    send(&mut x, START, 1);
    reply(&mut x, ACK, 2);
    send(&mut x, NEXT, 3);
    reply(&mut x, b"OBV1\x02\0\0\0\0\0\0\0\0", 20_000);
    send(&mut x, LAST, 20_001);
    reply(&mut x, DOM, 40_000);
    send(&mut x, b"OBV1\x04\0\0\0\x01\x01\0\0", 40_001);
    assert!(x.closed(40_001 + STEP_MS));

    let mut x = Exchange::new(0);
    send(&mut x, START, 1);
    assert!(x.reply(ACK, 2));
    assert!(x.closed(2 + STEP_MS));
}

#[test]
fn breakpoint_table_source_ordinals_and_parked_resume_keep_the_frame() {
    // Inspected install, base and script. One breakpoint at source 1, line 1.
    let first = b"OBV1\x01\0\0\0\x01\x80\x03\0\x03\x01\x01\0\x01\0\0\0\
        \x03\0\0\0\0\0\0\x05\x01\0\0\0\0\0u\0\x01\0\0\0\x01\0x";
    let last = b"OBV1\x02\0\0\0\x01\x81\x01\0\x01\0\x04\x03\0\0\0\0\0[2]";
    let mut inspected = first.to_vec();
    inspected[9] |= 0x5c;
    let extended = Fragment::first(&inspected);
    assert_eq!(extended.is_some(), cfg!(feature = "web-timing"));
    if let Some(mut fragment) = extended {
        let mut same = last.to_vec();
        same[9] |= 0x5c;
        assert!(fragment.advance(&same));
        same[9] ^= 4;
        assert!(!Fragment::first(&inspected).unwrap().advance(&same));
    }
    let mut x = Exchange::new(0);
    send(&mut x, first, 1);
    reply(&mut x, b"OBV1\x01\0\0\0\x16\x01\0\x01\x01\0\0\0\x01f\0", 10);
    send(&mut x, b"OBV1\x01\0\0\0\x96\x01\x05\0", 50_010);
    reply(&mut x, ACK, 50_011);
    send(&mut x, last, 50_012);
    assert!(!x.closed(BOOT_MS + 49_999));
    assert!(x.closed(BOOT_MS + 50_000));
}

#[test]
fn malformed_done_stale_replies_and_wrong_continuations_close_the_exchange() {
    for bad in [
        &ACK[..12],
        b"OBV1\x01\0\0\0\0\0\0\0\0[]",
        b"OBV1\x01\0\0\0\0\x01\0\0\0", // no author script in the install frame
        b"OBV1\x02\0\0\0\0\0\0\0\0",
        b"OBV1\x02\0\0\0\x12\x01\0\0\0",
        b"OBV1\x01\0\0\0\x16",
    ] {
        let mut x = Exchange::new(0);
        send(&mut x, START, 1);
        assert!(!x.reply(bad, 2));
        assert_eq!(x.receive(2), Poll::Ready(None));
    }
    let mut x = Exchange::new(0);
    send(&mut x, START, 1);
    reply(&mut x, ACK, 2);
    assert!(!x.send(LAST.to_vec(), 3));
    let mut x = Exchange::new(0);
    send(&mut x, START, 1);
    reply(&mut x, ACK, 2);
    send(&mut x, NEXT, 3);
    reply(&mut x, b"OBV1\x02\0\0\0\0\0\0\0\0", 4);
    send(&mut x, LAST, 5);
    assert!(!x.reply(&DOM[..13], 6)); // a final DONE must carry the flush
    let mut x = Exchange::new(0);
    send(&mut x, START, 1);
    reply(&mut x, b"OBV1\x01\0\0\0\x12\x01\0\0\0", 2);
    assert!(!x.send(b"OBV1\x02\0\0\0\x92\x01x".to_vec(), 3));
}

#[test]
fn truncated_install_and_sdk_strict_packets_do_not_select_split_startup() {
    for end in 0..START.len() {
        assert!(Fragment::first(&START[..end]).is_none());
    }
    let strict = b"OBV1\x01\0\0\0\x01\0\x01\0\0\x01\0\0\0\x04\0\0\0xtrue";
    let mut x = Exchange::new(0);
    send(&mut x, strict, 1);
    reply(&mut x, b"OBV1\x01\0\0\0\0true", 2);
    send(&mut x, b"OBV1\x02\0\0\0\x01\0\x01\0\0\x01\0\0\0\x01\0\0\0x1", 3);
    assert!(x.closed(3 + STEP_MS));
}
