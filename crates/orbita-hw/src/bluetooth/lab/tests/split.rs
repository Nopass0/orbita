use super::*;

// Buttons, axes and wheel have separate input report IDs. Handles and
// Report IDs deliberately have different orders.
const MAP: &[u8] = &[
    5, 1, 9, 2, 0xa1, 1, 0x85, 7, 5, 9, 0x19, 1, 0x29, 3, 0x15, 0, 0x25, 1, 0x75, 1, 0x95, 3, 0x81,
    2, 0x85, 3, 5, 1, 0x15, 0x81, 0x25, 0x7f, 0x75, 8, 0x95, 2, 9, 0x30, 9, 0x31, 0x81, 6, 0x85, 4,
    0x95, 1, 9, 0x38, 0x81, 6, 0xc0,
];

fn expect(m: &mut VirtualMouse, request: &[u8]) {
    assert_eq!(
        sent(m),
        [&[2][..], &hci::acl(HANDLE, request).unwrap()].concat()
    );
}

fn exchange(m: &mut VirtualMouse, request: &[u8], reply: &[u8]) {
    expect(m, request);
    input(m, &acl(HANDLE, reply));
    input(m, DONE);
}

fn mapped(last_id: u8) -> VirtualMouse {
    let mut m = discover();
    exchange(
        &mut m,
        &[6, 1, 0, 255, 255, 0, 0x28, 0x12, 0x18],
        &[7, 5, 1, 23, 1],
    );
    exchange(
        &mut m,
        &[8, 6, 1, 23, 1, 3, 0x28],
        &[
            9, 7, 6, 1, 2, 7, 1, 0x4b, 0x2a, 8, 1, 0x10, 9, 1, 0x4d, 0x2a, 12, 1, 0x10, 13, 1,
            0x4d, 0x2a,
        ],
    );
    exchange(
        &mut m,
        &[8, 14, 1, 23, 1, 3, 0x28],
        &[
            9, 7, 16, 1, 0x10, 17, 1, 0x4d, 0x2a, 20, 1, 0x10, 21, 1, 0x4d, 0x2a,
        ],
    );
    exchange(&mut m, &[8, 22, 1, 23, 1, 3, 0x28], &[1, 8, 22, 1, 10]);
    exchange(&mut m, &[10, 7, 1], &[&[11][..], &MAP[..22]].concat());
    exchange(
        &mut m,
        &[12, 7, 1, 22, 0],
        &[&[13][..], &MAP[22..44]].concat(),
    );
    exchange(
        &mut m,
        &[12, 7, 1, 44, 0],
        &[&[13][..], &MAP[44..]].concat(),
    );
    for (cccd, id) in [(10, 3), (14, 7), (18, 4), (22, last_id)] {
        let reference = cccd + 1;
        exchange(
            &mut m,
            &[4, cccd, 1, reference, 1],
            &[5, 1, cccd, 1, 2, 0x29, reference, 1, 8, 0x29],
        );
        exchange(&mut m, &[10, reference, 1], &[11, id, 1]);
    }
    m
}

fn first_enabled() -> VirtualMouse {
    let mut m = mapped(42);
    expect(&mut m, &[18, 14, 1, 1, 0]);
    input(&mut m, &acl(HANDLE, &[19]));
    assert_eq!(m.status(), Status::Discovering);
    assert_eq!(m.sample(), None);
    m
}

fn complete_set() -> VirtualMouse {
    let mut m = first_enabled();
    let press = acl(HANDLE, &[27, 13, 1, 1]);
    input(&mut m, &part(true, &press[5..9]));
    input(&mut m, DONE);
    m.poll(160, |_| panic!("unsolicited fragment still pending"));
    input(&mut m, &part(false, &press[9..]));
    exchange(&mut m, &[18, 10, 1, 1, 0], &[19]);
    expect(&mut m, &[18, 18, 1, 1, 0]);
    input(&mut m, DONE);
    input(&mut m, &press);
    input(&mut m, &acl(HANDLE, &[27, 9, 1, 10, 10]));
    m.poll(180, |_| panic!("notification consumed pending write"));
    assert_eq!(m.sample(), None);
    input(&mut m, &acl(HANDLE, &[19]));
    assert_eq!(m.status(), Status::Ready);
    assert_eq!(m.sample(), Some(Motion::default()));
    m
}

#[test]
fn three_subscriptions_preserve_drag_scroll_and_release_across_fragments() {
    let mut m = complete_set();
    let axes = acl(HANDLE, &[27, 9, 1, 127, 0x81]);
    input(&mut m, &acl(HANDLE, &[27, 13, 1, 5]));
    input(&mut m, &part(true, &axes[5..13]));
    input(&mut m, &part(false, &axes[13..]));
    input(&mut m, &acl(HANDLE, &[27, 17, 1, 0xfe]));
    input(&mut m, &acl(HANDLE, &[27, 21, 1, 0]));
    input(&mut m, &acl(HANDLE, &[27, 13, 1, 0]));
    assert_eq!(
        m.sample(),
        Some(Motion {
            buttons: 5,
            dx: 127,
            dy: -127,
            wheel: -2
        })
    );
    assert_eq!(m.sample(), Some(Motion::default()));
    input(&mut m, &acl(HANDLE, &[27, 13, 1, 1]));
    assert_eq!(m.sample().unwrap().buttons, 1);
    input(&mut m, &axes);
    input(&mut m, DISCONNECT);
    assert_eq!(m.sample(), None);
    assert_eq!(m.status(), Status::Closed);
    let mut replacement = complete_set();
    input(&mut replacement, &axes);
    assert_eq!(replacement.sample().unwrap().buttons, 0);
}

#[test]
fn early_notifications_do_not_extend_the_subscription_deadline() {
    for sent in [false, true] {
        let mut m = first_enabled();
        if sent {
            input(&mut m, DONE);
            expect(&mut m, &[18, 10, 1, 1, 0]);
        }
        for ms in [200, 4_000, 5_149] {
            m.receive(ms, &acl(HANDLE, &[27, 13, 1, 1]));
            assert_eq!(m.status(), Status::Discovering);
            assert_eq!(m.sample(), None);
        }
        m.poll(5_150, |_| panic!("expired write"));
        assert_eq!(m.status(), Status::Closed);
    }
}

#[test]
fn no_partial_mouse_on_duplicate_reference_unsolicited_ack_or_denial() {
    assert_eq!(mapped(7).status(), Status::Closed);
    let mut m = first_enabled();
    input(&mut m, &acl(HANDLE, &[19]));
    assert_eq!(m.status(), Status::Closed);
    for stop in [DISCONNECT.to_vec(), acl(HANDLE, &[1, 18, 10, 1, 5])] {
        let mut m = first_enabled();
        input(&mut m, DONE);
        expect(&mut m, &[18, 10, 1, 1, 0]);
        input(&mut m, &stop);
        assert_eq!(m.status(), Status::Closed);
        assert_eq!(m.sample(), None);
        m.poll(200, |_| panic!("retry"));
    }
}
