use super::*;
use alloc::vec::Vec;

const ADV: &[u8] = &[
    2, 1, 0, 0, 0x69, 0, 0, 0, 0, 2, 11, 2, 1, 6, 3, 3, 0x12, 0x18, 3, 0x19, 0xc2, 3, 0xd8,
];
const HANDLE: u16 = 0x2c;
const DONE: &[u8] = &[4, 0x13, 5, 1, 0x2c, 0, 1, 0];
const DISCONNECT: &[u8] = &[4, 5, 4, 0, 0x2c, 0, 0x13];

fn event(op: u8, data: &[u8]) -> Vec<u8> {
    [&[4, op, data.len() as u8][..], data].concat()
}

fn acl(handle: u16, data: &[u8]) -> Vec<u8> {
    let mut pdu = hci::acl(handle, data).unwrap();
    pdu[1] |= 0x20;
    [&[2][..], &pdu].concat()
}

fn notify(buttons: u8, x: i8) -> Vec<u8> {
    acl(HANDLE, &[27, 9, 0, buttons, x as u8, 0])
}

fn sent(m: &mut VirtualMouse) -> Vec<u8> {
    let mut data = Vec::new();
    m.poll(100, |bytes| {
        data.extend_from_slice(bytes);
        true
    });
    m.poll(110, |_| panic!("duplicate command"));
    assert!(!data.is_empty());
    data
}

fn input(m: &mut VirtualMouse, data: &[u8]) {
    for byte in data {
        m.receive(150, core::slice::from_ref(byte));
    }
}

fn complete(m: &mut VirtualMouse, code: u16, extra: &[u8]) {
    let cmd = sent(m);
    assert_eq!(&cmd[..3], &[1, code as u8, (code >> 8) as u8]);
    input(
        m,
        &event(0x0e, &[&[1, cmd[1], cmd[2], 0][..], extra].concat()),
    );
}

fn scan() -> VirtualMouse {
    let mut m = VirtualMouse::new(0);
    complete(&mut m, 0x0c03, &[]);
    complete(&mut m, 0x0c01, &[]);
    complete(&mut m, 0x2001, &[]);
    complete(&mut m, 0x2002, &[27, 0, 1]);
    complete(&mut m, 0x200b, &[]);
    complete(&mut m, 0x200c, &[]);
    assert_eq!(m.status(), Status::Scanning);
    m
}

fn discover() -> VirtualMouse {
    let mut m = scan();
    input(&mut m, &event(0x3e, ADV));
    complete(&mut m, 0x200c, &[]);
    let cmd = sent(&mut m);
    assert_eq!(&cmd[..4], &[1, 13, 32, 25]);
    assert_eq!(&cmd[10..16], &LAB.address);
    input(&mut m, &[4, 15, 4, 0, 1, 13, 32]);
    input(
        &mut m,
        &event(
            0x3e,
            &[
                1, 0, 0x2c, 0, 0, 0, 0x69, 0, 0, 0, 0, 2, 24, 0, 0, 0, 244, 1, 4,
            ],
        ),
    );
    assert_eq!(m.status(), Status::Discovering);
    m
}

fn part(start: bool, data: &[u8]) -> Vec<u8> {
    let flag = if start { 0x20 } else { 0x10 };
    [&[2, HANDLE as u8, flag, data.len() as u8, 0][..], data].concat()
}

fn ready() -> VirtualMouse {
    subscribed(false)
}

fn subscribed(fragmented: bool) -> VirtualMouse {
    let mut m = discover();
    let exchanges: &[(&[u8], &[u8])] = &[
        (&[6, 1, 0, 255, 255, 0, 0x28, 0x12, 0x18], &[7, 5, 0, 11, 0]),
        (
            &[8, 6, 0, 11, 0, 3, 0x28],
            &[
                9, 7, 6, 0, 2, 7, 0, 0x4b, 0x2a, 8, 0, 0x10, 9, 0, 0x4d, 0x2a,
            ],
        ),
        (&[8, 10, 0, 11, 0, 3, 0x28], &[1, 8, 10, 0, 10]),
        (
            &[10, 7, 0],
            &[
                11, 5, 1, 9, 2, 0xa1, 1, 0x85, 7, 5, 9, 0x19, 1, 0x29, 3, 0x15, 0, 0x25, 1, 0x75,
                1, 0x95, 3,
            ],
        ),
        (
            &[12, 7, 0, 22, 0],
            &[
                13, 0x81, 2, 0x75, 5, 0x95, 1, 0x81, 3, 5, 1, 0x15, 0x81, 0x25, 0x7f, 0x75, 8,
                0x95, 2, 9, 0x30, 9, 0x31,
            ],
        ),
        (&[12, 7, 0, 44, 0], &[13, 0x81, 6, 0xc0]),
        (&[4, 10, 0, 11, 0], &[5, 1, 10, 0, 2, 0x29, 11, 0, 8, 0x29]),
        (&[10, 11, 0], &[11, 7, 1]),
        (&[18, 10, 0, 1, 0], &[19]),
    ];
    for (query, reply) in exchanges {
        assert_eq!(
            sent(&mut m),
            [&[2][..], &hci::acl(HANDLE, query).unwrap()].concat()
        );
        let packet = acl(HANDLE, reply);
        if fragmented {
            input(&mut m, &part(true, &packet[5..9]));
            input(&mut m, DONE);
            for byte in &packet[9..] {
                m.poll(180, |_| panic!("incomplete ATT response"));
                input(&mut m, &part(false, core::slice::from_ref(byte)));
            }
        } else {
            input(&mut m, &packet);
            m.poll(180, |_| panic!("controller has no ACL credit"));
            input(&mut m, DONE);
        }
    }
    assert_eq!(m.status(), Status::Ready);
    m
}

#[test]
fn full_h4_and_att_sequence_keeps_button_transitions_on_separate_frames() {
    let mut m = ready();
    m.receive(
        200,
        &[
            notify(0, 10),
            notify(0, -15),
            notify(1, 0),
            notify(1, 45),
            notify(0, 0),
        ]
        .concat(),
    );
    assert_eq!(
        m.sample(),
        Some(Motion {
            dx: -5,
            ..Motion::default()
        })
    );
    assert_eq!(
        m.sample(),
        Some(Motion {
            dx: 45,
            buttons: 1,
            ..Motion::default()
        })
    );
    assert_eq!(m.sample(), Some(Motion::default()));
    assert_eq!(m.sample(), Some(Motion::default()));
}

#[test]
fn controller_address_type_service_appearance_and_connectability_are_all_required() {
    for offset in [2, 3, 4, 16, 20] {
        let mut data = ADV.to_vec();
        data[offset] ^= 1;
        assert_eq!(hci::advertises_mouse(LAB, &data), Ok(false));
    }
    let mut m = scan();
    let mut wrong = ADV.to_vec();
    wrong[5] = 1;
    input(&mut m, &event(0x3e, &wrong));
    m.poll(500, |_| panic!("connecting to unknown mouse"));
    m.poll(12_150, |_| panic!("unexpected retry"));
    assert_eq!(m.status(), Status::Closed);
    let mut mixed = wrong;
    mixed[1] = 2;
    mixed.extend_from_slice(&ADV[2..]);
    assert!(hci::advertises_mouse(LAB, &mixed).unwrap());
    mixed.pop();
    assert!(hci::advertises_mouse(LAB, &mixed).is_err());
}

#[test]
fn permission_failure_and_misdirected_packets_do_not_yield_input() {
    let mut m = discover();
    let _ = sent(&mut m);
    input(&mut m, &acl(HANDLE, &[1, 6, 1, 0, 5])); // insufficient authentication
    assert_eq!(m.status(), Status::Closed);
    let mut wrong_cid = notify(1, 2);
    wrong_cid[7] = 5;
    let mut wrong_pb = notify(1, 2);
    wrong_pb[2] = 0x10;
    let mut wrong_len = notify(1, 2);
    wrong_len[5] = 1;
    for bad in [
        acl(HANDLE + 1, &[27, 9, 0, 1, 2, 0]),
        wrong_cid,
        wrong_pb,
        wrong_len,
        vec![2, 1, 0, 255, 255],
        vec![1],
        DONE.to_vec(),
    ] {
        let mut m = ready();
        input(&mut m, &bad);
        assert_eq!(m.status(), Status::Closed);
        assert_eq!(m.sample(), None);
    }
}

#[test]
fn disconnect_overflow_and_partial_timeout_clear_held_and_queued_buttons() {
    for stop in [
        DISCONNECT.to_vec(),
        [2, 0x2c, 0x20].to_vec(),
        (0..QUEUE + 2)
            .flat_map(|n| notify((n % 2) as u8, 1))
            .collect::<Vec<u8>>(),
    ] {
        let mut m = ready();
        input(&mut m, &notify(1, 0));
        assert_eq!(m.sample().unwrap().buttons, 1);
        assert_eq!(m.sample().unwrap().buttons, 1);
        input(&mut m, &notify(1, 4));
        input(&mut m, &stop);
        m.poll(5150, |_| panic!("reconnect"));
        assert_eq!(m.sample(), None);
        assert_eq!(m.status(), Status::Closed);
    }
}

#[test]
fn backpressure_and_initialization_fail_closed() {
    let mut m = VirtualMouse::new(0);
    m.poll(10, |req| {
        assert_eq!(req, &[1, 3, 12, 0]);
        false
    });
    assert_eq!(sent(&mut m), [1, 3, 12, 0]);
    input(&mut m, &[4, 14, 4, 1, 3, 12, 1]);
    assert_eq!(m.status(), Status::Closed);
    let mut m = VirtualMouse::new(0);
    complete(&mut m, 0x0c03, &[]);
    complete(&mut m, 0x0c01, &[]);
    complete(&mut m, 0x2001, &[]);
    complete(&mut m, 0x2002, &[26, 0, 1]);
    assert_eq!(m.status(), Status::Closed);
    assert!(hci::event(&[14, 255, 1]).is_err());
    assert!(hci::acl(0x0f00, &[1]).is_err());
    assert!(hci::acl(HANDLE, &[1; 24]).is_err());
}

#[test]
fn fragmented_discovery_credit_and_reports_progress_only_at_message_boundaries() {
    let mut m = subscribed(true);
    let press = notify(1, 35);
    let release = notify(0, 0);
    m.receive(200, &part(true, &press[5..13]));
    assert_eq!(m.sample(), Some(Motion::default()));
    m.receive(201, &[part(false, &press[13..]), release].concat());
    let motion = m.sample().unwrap();
    assert_eq!((motion.buttons, motion.dx), (1, 35));
    assert_eq!(m.sample(), Some(Motion::default()));
    m.poll(6000, |_| panic!("unexpected work"));
    assert_eq!(m.status(), Status::Ready);
}

#[test]
fn slow_acl_continuations_do_not_extend_the_h4_deadline() {
    let mut m = ready();
    input(&mut m, &notify(1, 0));
    assert_eq!(m.sample().unwrap().buttons, 1);
    let release = notify(0, 1);
    let head = part(true, &release[5..10]);
    m.receive(200, &head[..1]);
    m.receive(4000, &head[1..]);
    m.receive(5199, &part(false, &release[10..14]));
    assert_eq!(m.sample().unwrap().buttons, 1);
    m.receive(5200, &part(false, &release[14..]));
    assert_eq!(m.status(), Status::Closed);
    assert_eq!(m.sample(), None);
}

#[test]
fn incomplete_report_is_discarded_on_disconnect_or_wrong_continuation() {
    let report = notify(1, 4);
    let mut wrong_handle = part(false, &report[10..]);
    wrong_handle[1] += 1;
    for stop in [DISCONNECT.to_vec(), wrong_handle, notify(1, 3)] {
        let mut m = ready();
        input(&mut m, &notify(1, 0));
        assert_eq!(m.sample().unwrap().buttons, 1);
        input(&mut m, &report);
        input(&mut m, &part(true, &report[5..10]));
        input(&mut m, &stop);
        assert_eq!(m.status(), Status::Closed);
        input(&mut m, &part(false, &report[10..]));
        assert_eq!(m.sample(), None);
        assert!(m.session.link.is_none());
    }
}

mod split;
