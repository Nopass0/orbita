use super::{MouseReports, packed_with_vendor_word};
use crate::usb_hid::{
    KeyboardUsage, Modifier, Transition,
    receiver::{Receiver, Report},
};
use alloc::vec::Vec;

// ID 13 on the same interrupt endpoint as pointer IDs 11 and 12.
const KEYS: &[u8] = &[
    5, 1, 9, 6, 0xa1, 1, 0x85, 13, 5, 7, 0x19, 0xe0, 0x29, 0xe7, 0x15, 0, 0x25, 1, 0x75, 1, 0x95,
    8, 0x81, 2, 0x75, 8, 0x95, 1, 0x81, 3, 0x19, 0, 0x29, 0x65, 0x15, 0, 0x25, 0x65, 0x75, 8, 0x95,
    6, 0x81, 0, 0xc0,
];

fn combo(keys: &[u8]) -> Vec<u8> {
    let mut data = packed_with_vendor_word();
    data.extend_from_slice(keys);
    data
}

#[test]
fn one_pipe_keeps_independent_buttons_and_keys_and_releases_both_on_replacement() {
    let layout = MouseReports::parse(&combo(KEYS), 64).unwrap();
    assert_eq!(layout.keyboard_id(), Some(13));
    let mut pipe = Receiver::default();
    let key = KeyboardUsage::from_id(4).unwrap();
    let shift = Modifier::LeftShift;
    let down = [13, 2, 0, 4, 0, 0, 0, 0, 0];
    let buttons = [12, 1];
    let movement = [11, 0xff, 0x11, 0x7f, 0xa5, 0, 0, 10];
    for keyboard_first in [false, true] {
        let reports: [&[u8]; 2] = if keyboard_first {
            [&down, &buttons]
        } else {
            [&buttons, &down]
        };
        for bytes in reports {
            match pipe.decode(&layout, bytes).unwrap() {
                Report::Keyboard(report) => assert_eq!(
                    report.transitions(),
                    &[
                        Transition::ModifierPressed(shift),
                        Transition::KeyPressed(key)
                    ]
                ),
                Report::Pointer(motion) => assert_eq!(motion.buttons, 1),
                Report::Pen(_) => panic!("unexpected pen on a mouse and keyboard receiver"),
            }
        }
        assert!(pipe.decode(&layout, &[1; 9]).is_none());
        assert!(pipe.decode(&layout, &[13; 8]).is_none());
        let Some(Report::Pointer(motion)) = pipe.decode(&layout, &movement) else {
            panic!()
        };
        assert_eq!((motion.buttons, motion.dx), (1, 160));
        assert_eq!(pipe.buttons(), 1);
        assert_eq!(
            pipe.reset().as_slice(),
            &[
                Transition::KeyReleased(key),
                Transition::ModifierReleased(shift)
            ]
        );
        assert_eq!(pipe.buttons(), 0);
        assert!(pipe.reset().as_slice().is_empty());
        let Some(Report::Pointer(motion)) = pipe.decode(&layout, &movement) else {
            panic!()
        };
        assert_eq!(motion.buttons, 0);
    }
}

#[test]
fn keyboard_validation_ignores_oversize_packets_unknown_ids_and_nonzero_padding() {
    let layout = MouseReports::parse(&combo(KEYS), 64).unwrap();
    assert_eq!(
        MouseReports::parse(&combo(KEYS), 8).unwrap().keyboard_id(),
        None
    );
    let mut sample = [0; 65];
    sample[0] = 13;
    sample[1] = 1;
    sample[3] = 4;
    for size in 0..=65 {
        assert_eq!(
            layout.keyboard_payload(&sample[..size]).is_some(),
            (9..=64).contains(&size)
        );
    }
    for (offset, bad) in [(0, 1), (0, 11), (0, 12), (2, 1), (3, 0x66), (9, 1), (63, 5)] {
        let mut packet = sample;
        packet[offset] = bad;
        assert!(layout.keyboard_payload(&packet[..64]).is_none());
    }
}

#[test]
fn unsupported_keyboard_shapes_cannot_confuse_numbered_pointer_and_buttons() {
    for (i, value) in [
        (1, 0xff),
        (3, 2),
        (7, 11),
        (7, 12),
        (9, 9),
        (11, 0xe1),
        (13, 0xe6),
        (15, 1),
        (17, 2),
        (19, 2),
        (21, 7),
        (23, 6),
        (29, 2),
        (31, 1),
        (33, 0x66),
        (35, 1),
        (37, 0xff),
        (39, 7),
        (41, 5),
        (43, 2),
    ] {
        let mut invalid = KEYS.to_vec();
        invalid[i] = value;
        let layout = MouseReports::parse(&combo(&invalid), 64).unwrap();
        assert_eq!(layout.keyboard_id(), None, "field {i}={value}");
        assert_eq!(layout.pointer_format().unwrap().id, 11);
    }
    // An already used ID, a second keyboard application or trailing inputs
    // sharing that ID must never be available as an eight-byte key report.
    let mut extra = KEYS.to_vec();
    extra[7] = 14;
    for bytes in [&extra[..], &[0x85, 13, 0x75, 8, 0x95, 1, 0x81, 3]] {
        let mut descriptor = combo(KEYS);
        descriptor.extend_from_slice(bytes);
        assert_eq!(
            MouseReports::parse(&descriptor, 64).unwrap().keyboard_id(),
            None
        );
    }
}
