use super::*;

const DEVICE: [u8; 18] = [
    18, 1, 0, 2, 0xe0, 1, 1, 64, 9, 0x12, 0x70, 0, 0, 1, 0, 0, 0, 1,
];
const CONFIG: [u8; 39] = [
    9, 2, 39, 0, 1, 1, 0, 0x80, 50, 9, 4, 0, 0, 3, 0xe0, 1, 1, 0, 7, 5, 0x81, 3, 8, 0, 1, 7, 5,
    0x82, 2, 64, 0, 0, 7, 5, 2, 2, 64, 0, 0,
];
const VERSION: [u8; 14] = [14, 12, 1, 1, 16, 0, 12, 0x34, 0x12, 12, 0x77, 0, 0xcd, 0xab];
const FEATURES: [u8; 14] = [14, 12, 1, 3, 16, 0, 0, 0, 0, 0, 0x40, 0, 0, 0];

#[test]
fn binding_requires_complete_usb_bluetooth_class_and_valid_endpoint_directions() {
    let f = Endpoints::parse(&DEVICE, &CONFIG, 1).unwrap();
    assert_eq!((f.events.dci, f.acl_in.dci, f.acl_out.dci), (3, 5, 4));
    for i in [4, 5, 6, 17] {
        let mut d = DEVICE;
        d[i] = 0;
        assert!(Endpoints::parse(&d, &CONFIG, 1).is_none());
    }
    for (index, value) in [
        (13, 2),
        (14, 3),
        (16, 2),
        (20, 1),
        (21, 2),
        (24, 0),
        (27, 2),
        (27, 0x81),
        (34, 0x82),
        (36, 63),
    ] {
        let mut c = CONFIG;
        c[index] = value;
        assert!(Endpoints::parse(&DEVICE, &c, 1).is_none(), "{index}");
    }
    for end in 0..CONFIG.len() {
        assert!(Endpoints::parse(&DEVICE, &CONFIG[..end], 1).is_none());
    }
    for speed in [0, 2, 3, 4, 5] {
        assert!(Endpoints::parse(&DEVICE, &CONFIG, speed).is_none());
    }
    let mut high = CONFIG;
    high[29..31].copy_from_slice(&[0, 2]);
    high[36..38].copy_from_slice(&[0, 2]);
    assert!(Endpoints::parse(&DEVICE, &high, 3).is_some());
}

fn authorized() -> Inspection {
    let mut p = Inspection::default();
    assert_eq!(p.next_command(100), None);
    assert!(!p.needs_interrupt());
    assert!(p.authorize());
    assert!(!p.authorize());
    assert_eq!(p.next_command(500), Some(Read::Version));
    assert_eq!(p.next_command(501), None);
    p
}

#[test]
fn waits_for_ep0_and_fragmented_event_in_any_order() {
    assert_eq!(Read::Version.setup(), [0x20, 0, 0, 0, 0, 0, 3, 0]);
    assert_eq!(Read::Version.command(), [1, 16, 0]);
    assert_eq!(Read::Features.command(), [3, 16, 0]);
    for max in [1, 4, 8, 10, 14, 16, 32, 64] {
        let mut p = authorized();
        for part in VERSION.chunks(max) {
            assert!(p.needs_interrupt());
            p.interrupt(part, max as u16);
        }
        assert!(!p.needs_interrupt());
        assert_eq!(p.next_command(600), None);
        p.control_complete();
        assert_eq!(p.next_command(700), Some(Read::Features));
        p.control_complete();
        assert_eq!(p.state(), State::Reading);
        for part in FEATURES.chunks(max) {
            p.interrupt(part, max as u16);
        }
        assert_eq!(
            p.state(),
            State::Complete {
                version: Version {
                    hci: 12,
                    revision: 0x1234,
                    manufacturer: 0x77,
                    subversion: 0xabcd,
                },
                le: true
            }
        );
        assert_eq!(p.next_command(9999), None);
        assert!(!p.authorize());
    }
}

#[test]
fn wrong_opcode_short_success_and_excess_bytes_are_not_a_version() {
    for wrong in [
        &FEATURES[..],
        &VERSION[..11],
        &[14, 4, 1, 1, 16, 0],
        &VERSION
            .iter()
            .copied()
            .chain([0])
            .collect::<alloc::vec::Vec<_>>(),
        &[14, 12, 0, 1, 16, 0],
    ] {
        let mut p = authorized();
        p.control_complete();
        p.interrupt(wrong, 64);
        assert_eq!(p.state(), State::Failed(Failure::Event));
        assert!(!p.needs_interrupt());
    }
    let mut p = authorized();
    p.interrupt(&[14, 4, 1, 1, 16, 12], 16);
    assert_eq!(p.state(), State::Failed(Failure::Controller(12)));
}

#[test]
fn timeout_or_transfer_failure_never_reuses_stale_buffers_or_grants() {
    for failed in [true, false] {
        let mut p = authorized();
        p.interrupt(&VERSION[..8], 8);
        if failed {
            p.transfer_error();
        }
        assert_eq!(p.next_command(3000), None);
        p.control_complete();
        p.interrupt(&VERSION[8..], 8);
        assert_eq!(
            p.state(),
            State::Failed(if failed {
                Failure::Transfer
            } else {
                Failure::Timeout
            })
        );
        assert!(!p.authorize());
        assert_eq!(p.next_command(4000), None);
        assert!(!p.needs_interrupt());
    }
}
