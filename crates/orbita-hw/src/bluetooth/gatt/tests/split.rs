use super::*;

// Mouse with buttons on ID 7 and signed X, Y and wheel on ID 3.
// The two characteristics are discovered in reverse order.
const SPLIT: &[u8] = &[
    5, 1, 9, 2, 0xa1, 1, 0x85, 7, 5, 9, 0x19, 1, 0x29, 3, 0x15, 0, 0x25, 1, 0x75, 1, 0x95, 3, 0x81,
    2, 0x85, 3, 5, 1, 0x15, 0x81, 0x25, 0x7f, 0x75, 8, 0x95, 3, 9, 0x30, 9, 0x31, 9, 0x38, 0x81, 6,
    0xc0,
];

fn second_reference(data: &[u8]) -> HidMouse {
    let mut c = reports(data);
    c.receive(&[5, 1, 10, 0, 2, 0x29, 11, 0, 8, 0x29]).unwrap();
    assert_eq!(c.request().unwrap(), [10, 11, 0]);
    c.receive(&[11, 3, 1]).unwrap();
    assert_eq!(c.request().unwrap(), [4, 14, 0, 15, 0]);
    c.receive(&[5, 1, 14, 0, 8, 0x29, 15, 0, 2, 0x29]).unwrap();
    assert_eq!(c.request().unwrap(), [10, 14, 0]);
    c
}

fn enabling(data: &[u8]) -> HidMouse {
    let mut c = second_reference(data);
    c.receive(&[11, 7, 1]).unwrap();
    assert_eq!(c.request().unwrap(), [18, 15, 0, 1, 0]);
    c.receive(&[19]).unwrap();
    assert_eq!(c.request().unwrap(), [18, 10, 0, 1, 0]);
    assert!(!c.ready());
    c
}

#[test]
fn each_value_uses_its_reference_and_exact_wire_size() {
    let mut c = enabling(SPLIT);
    assert_eq!(c.receive(&[27, 13, 0, 7]), Ok(None));
    assert_eq!(c.request().unwrap(), [18, 10, 0, 1, 0]);
    c.receive(&[19]).unwrap();
    assert!(c.ready());
    assert_eq!(c.receive(&[27, 9, 0, 0, 0, 0]), Ok(Some(Motion::default())));
    for buttons in 0..=7 {
        assert_eq!(
            c.receive(&[27, 13, 0, buttons]).unwrap().unwrap().buttons,
            buttons
        );
        for bad in [
            &[27, 13, 0][..],
            &[27, 13, 0, 7, 0],
            &[27, 13, 1, 0],
            &[27, 9, 0, 0],
            &[27, 9, 0, 3, 1, 2, 3],
            &[27, 10, 0, 0],
        ] {
            assert_eq!(c.receive(bad), Ok(None));
        }
        assert_eq!(
            c.receive(&[27, 9, 0, 0x81, 0x7f, 0xff]),
            Ok(Some(Motion {
                buttons,
                dx: -127,
                dy: 127,
                wheel: -1
            }))
        );
    }
    assert_eq!(c.receive(&[27, 13, 0, 0]), Ok(Some(Motion::default())));
}

#[test]
fn incomplete_or_duplicate_reference_sets_never_start_writes() {
    for (id, kind) in [(3, 1), (7, 2), (7, 3), (0, 1), (8, 1)] {
        let mut c = second_reference(SPLIT);
        assert_eq!(c.receive(&[11, id, kind]), Err(Error::Subscription));
        assert!(c.request().is_none());
        assert!(!c.ready());
    }
    let mut c = reports(SPLIT);
    c.receive(&[5, 1, 10, 0, 2, 0x29, 11, 0, 8, 0x29]).unwrap();
    c.receive(&[11, 3, 1]).unwrap();
    assert_eq!(c.receive(&[5, 1, 15, 0, 8, 0x29]), Err(Error::Subscription));
    assert!(c.request().is_none());
}

#[test]
fn a_partial_subscription_cannot_survive_denial_or_unsolicited_input() {
    for code in [5, 8, 12, 15] {
        let mut c = enabling(SPLIT);
        assert_eq!(c.receive(&[27, 13, 0, 1]), Ok(None));
        assert_eq!(
            c.receive(&[1, 18, 10, 0, code]),
            Err(Error::Attribute(code))
        );
        assert_eq!(c.receive(&[19]), Err(Error::Message));
        assert_eq!(c.receive(&[27, 13, 0, 1]), Err(Error::Message));
        assert!(c.request().is_none());
        assert!(!c.ready());
    }
    for handle in [9, 10, 14, 15] {
        let mut c = enabling(SPLIT);
        assert_eq!(c.receive(&[27, handle, 0, 1]), Err(Error::Message));
        assert!(!c.ready());
    }
}

fn extended(extra: &[u8]) -> Vec<u8> {
    [&SPLIT[..SPLIT.len() - 1], extra, &[0xc0]].concat()
}

#[test]
fn overlapping_controls_multiple_mice_and_truncated_layout_sets_are_rejected() {
    for data in [
        extended(&[0x85, 4, 0x95, 1, 9, 0x38, 0x81, 6]), // wheel repeated
        extended(&[0x85, 4, 5, 9, 0x95, 1, 9, 1, 0x81, 2]), // button repeated
        extended(&[0x85, 4, 0x95, 2, 9, 0x30, 9, 0x31, 0x81, 6]), // extra axes
        extended(&[
            0xc0, 5, 1, 9, 2, 0xa1, 1, 0x85, 4, 5, 9, 0x95, 1, 9, 4, 0x81, 2,
        ]),
        extended(&[0x85, 7, 0x95, 20, 0x81, 3]), // oversize constant tail on buttons
    ] {
        assert!(MouseReports::parse(&data, 21).is_some());
        let mut c = map();
        assert_eq!(read_map(&mut c, &data), Err(Error::Layout));
        assert!(c.request().is_none());
    }
}

#[test]
fn maximum_notification_length_excludes_the_id() {
    let data = extended(&[0x95, 17, 0x81, 3]);
    let mut c = enabling(&data);
    c.receive(&[19]).unwrap();
    let mut report = [0; MTU];
    report[..6].copy_from_slice(&[27, 9, 0, 0xff, 1, 2]);
    assert_eq!(c.receive(&report[..MTU - 1]), Ok(None));
    assert_eq!(
        c.receive(&report),
        Ok(Some(Motion {
            buttons: 0,
            dx: -1,
            dy: 1,
            wheel: 2
        }))
    );
}
