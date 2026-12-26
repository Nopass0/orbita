use crate::usb_hid::{
    KeyboardUsage, Modifier, Transition,
    mouse::MouseReports,
    receiver::{Receiver, Report},
};
use alloc::vec::Vec;

// One modifier byte, then a bitmap covering usages 04..73. A second
// vendor ID does not belong to the keyboard layout.
const KEYS: &[u8] = &[
    5, 1, 9, 6, 0xa1, 1, 0x85, 9, 5, 7, 0x19, 0xe0, 0x29, 0xe7, 0x15, 0, 0x25, 1, 0x75, 1, 0x95, 8,
    0x81, 2, 0x19, 4, 0x29, 0x73, 0x95, 112, 0x81, 2, 0xc0,
];
const ARRAY: &[u8] = &[
    5, 1, 9, 6, 0xa1, 1, 5, 7, 0x19, 0xe0, 0x29, 0xe7, 0x15, 0, 0x25, 1, 0x75, 1, 0x95, 8, 0x81, 2,
    0x75, 8, 0x95, 1, 0x81, 3, 0x19, 0, 0x29, 0x65, 0x15, 0, 0x25, 0x65, 0x75, 8, 0x95, 6, 0x81, 0,
    0xc0,
];

fn key(id: u8) -> KeyboardUsage {
    KeyboardUsage::from_id(id).unwrap()
}

#[test]
fn array_input_requires_the_declared_shape_and_never_activates_a_pointer() {
    assert!(MouseReports::parse(ARRAY, 8).is_none());
    let layout = MouseReports::parse_input(ARRAY, 8).unwrap();
    assert_eq!(layout.keyboard_id(), Some(0));
    assert!(layout.pointer_format().is_none());
    assert!(layout.keyboard_bitmap().is_none());
    let mut receiver = Receiver::default();
    let data = [2, 0, 4, 0, 0, 0, 0, 0];
    for short in 0..8 {
        assert!(receiver.decode(&layout, &data[..short]).is_none());
    }
    let Some(Report::Keyboard(report)) = receiver.decode(&layout, &data) else {
        panic!()
    };
    assert_eq!(
        report.transitions(),
        &[
            Transition::ModifierPressed(Modifier::LeftShift),
            Transition::KeyPressed(key(4))
        ]
    );
    assert_eq!(
        receiver.reset().as_slice(),
        &[
            Transition::KeyReleased(key(4)),
            Transition::ModifierReleased(Modifier::LeftShift)
        ]
    );
    let numbered = [&ARRAY[..6], &[0x85, 7], &ARRAY[6..]].concat();
    assert!(MouseReports::parse_input(&numbered, 8).is_none());
    let layout = MouseReports::parse_input(&numbered, 9).unwrap();
    assert_eq!(layout.keyboard_id(), Some(7));
    assert!(
        layout
            .keyboard_payload(&[6, 0, 0, 4, 0, 0, 0, 0, 0])
            .is_none()
    );
    assert!(
        layout
            .keyboard_payload(&[7, 0, 0, 4, 0, 0, 0, 0, 0])
            .is_some()
    );
}

#[test]
fn bitmap_sends_more_than_six_keys_and_releases_before_modifier_change() {
    let layout = MouseReports::parse_input(KEYS, 16).unwrap();
    assert_eq!(layout.keyboard_id(), Some(9));
    assert!(layout.pointer_format().is_none());
    assert!(layout.keyboard_payload(&[9; 16]).is_none());
    let mut bitmap = layout.keyboard_bitmap().unwrap();
    let mut bytes = [0; 16];
    bytes[0] = 9;
    bytes[1] = 2;
    bytes[2] = 0xff;
    bytes[15] = 0x80;
    let mut down = Vec::new();
    down.push(Transition::ModifierPressed(Modifier::LeftShift));
    for id in 4..12 {
        down.push(Transition::KeyPressed(key(id)));
    }
    down.push(Transition::KeyPressed(key(0x73)));
    assert_eq!(bitmap.update(&bytes).unwrap(), &down);
    assert_eq!(bitmap.update(&bytes).unwrap(), &[]);
    for n in 0..bytes.len() {
        assert!(bitmap.update(&bytes[..n]).is_none());
    }
    bytes[0] = 8;
    assert!(bitmap.update(&bytes).is_none());
    bytes[0] = 9;
    bytes[1] = 1;
    bytes[2] = 1;
    bytes[3] = 1;
    bytes[15] = 0;
    let mut changed: Vec<_> = (5..12).map(|id| Transition::KeyReleased(key(id))).collect();
    changed.extend([
        Transition::KeyReleased(key(0x73)),
        Transition::ModifierPressed(Modifier::LeftControl),
        Transition::ModifierReleased(Modifier::LeftShift),
        Transition::KeyPressed(key(12)),
    ]);
    assert_eq!(bitmap.update(&bytes).unwrap(), &changed);
    assert_eq!(
        bitmap.reset(),
        &[
            Transition::KeyReleased(key(4)),
            Transition::KeyReleased(key(12)),
            Transition::ModifierReleased(Modifier::LeftControl)
        ]
    );
    assert_eq!(bitmap.reset(), &[]);
}

#[test]
fn bitmap_rejects_ambiguous_or_undersized_descriptors() {
    assert!(MouseReports::parse_input(KEYS, 15).is_none());
    for (i, bad) in [
        (9, 9),
        (15, 1),
        (17, 2),
        (25, 5),
        (27, 0xe7),
        (29, 111),
        (31, 6),
    ] {
        let mut changed = KEYS.to_vec();
        changed[i] = bad;
        assert!(MouseReports::parse_input(&changed, 64).is_none(), "{i}");
    }
    for n in 0..KEYS.len() {
        assert!(MouseReports::parse_input(&KEYS[..n], 64).is_none());
    }
    let duplicate = [KEYS, KEYS].concat();
    assert!(MouseReports::parse_input(&duplicate, 64).is_none());
}

#[test]
fn accepts_unaligned_key_ranges_but_ignores_padding_and_unassigned_usages() {
    // No Report ID, a reserved byte and 102 bits (usages 0..65).
    let d = [
        &KEYS[..6],
        &KEYS[8..24],
        &[
            0x75, 8, 0x95, 1, 0x81, 3, 0x75, 1, 0x19, 0, 0x29, 0x65, 0x95, 102, 0x81, 2, 0x95, 2,
            0x81, 3, 0xc0,
        ],
    ]
    .concat();
    let layout = MouseReports::parse_input(&d, 32).unwrap();
    assert_eq!(layout.keyboard_id(), Some(0));
    let mut state = layout.keyboard_bitmap().unwrap();
    let mut report = [0; 32];
    report[2] = 16;
    report[14] = 0x20;
    assert_eq!(
        state.update(&report).unwrap(),
        &[
            Transition::KeyPressed(key(4)),
            Transition::KeyPressed(key(101))
        ]
    );
    for (index, bad) in [(1, 1), (2, 1), (2, 2), (14, 0x40), (15, 1)] {
        let mut invalid = report;
        invalid[index] = bad;
        assert!(state.update(&invalid).is_none());
    }
    assert!(state.update(&report[..15]).unwrap().is_empty());
    assert_eq!(state.reset().len(), 2);
}

#[test]
fn bitmap_and_pointer_never_steal_each_others_numbered_reports() {
    let d = [
        KEYS,
        &[
            5, 1, 9, 2, 0xa1, 1, 0x85, 3, 0x75, 8, 0x95, 2, 0x15, 0x81, 9, 0x30, 9, 0x31, 0x81, 6,
            0xc0,
        ],
    ]
    .concat();
    let layout = MouseReports::parse(&d, 32).unwrap();
    let mut bitmap = layout.keyboard_bitmap().unwrap();
    let mut keys = [0; 16];
    keys[0] = 9;
    keys[1] = 2;
    assert_eq!(
        bitmap.update(&keys).unwrap(),
        &[Transition::ModifierPressed(Modifier::LeftShift)]
    );
    assert!(bitmap.update(&[3, 125, 249]).is_none());
    assert_eq!(layout.decode(&[3, 125, 249], 1).unwrap().dx, 125);
    assert!(layout.decode(&keys, 1).is_none());
    assert_eq!(
        bitmap.reset(),
        &[Transition::ModifierReleased(Modifier::LeftShift)]
    );
}
