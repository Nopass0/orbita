use super::super::MouseReports;
use super::VolumeKey::*;

const SELECTORS: &[u8] = &[
    5, 12, 9, 1, 0xa1, 1, 0x85, 3, 0x15, 0, 0x26, 0xff, 3, 0x19, 0, 0x2a, 0xff, 3, 0x75, 16, 0x95,
    1, 0x81, 0, 0xc0,
];
const BUTTONS: &[u8] = &[
    5, 12, 9, 1, 0xa1, 1, 0x15, 0, 0x25, 1, 0x75, 1, 0x95, 4, 9, 0xe9, 9, 0xcd, 9, 0xea, 9, 0xe2,
    0x81, 2, 0x95, 4, 0x81, 3, 0xc0,
];

#[test]
fn restricted_selectors_are_edge_triggered_and_ignore_short_or_stale_reports() {
    let reports = MouseReports::parse_input(SELECTORS, 8).unwrap();
    let mut keys = reports.volume_keys().unwrap();
    assert_eq!(keys.id(), 3);
    assert_eq!(keys.update(&[3, 0xe2, 0]), Some(Mute));
    for wrong in [
        &[3, 0xe2][..],
        &[4, 0, 0],
        &[3, 0, 4],
        &[3, 0, 0, 9],
        &[3; 9],
    ] {
        assert_eq!(keys.update(wrong), None);
        assert_eq!(keys.update(&[3, 0xe2, 0]), None);
    }
    assert_eq!(keys.update(&[3, 0, 0]), None);
    assert_eq!(keys.update(&[3, 0xe2, 0]), Some(Mute));
    assert_eq!(keys.update(&[3, 0xe9, 0, 0]), Some(Louder));
    assert_eq!(keys.update(&[3, 0xea, 0]), Some(Quieter));
    assert_eq!(keys.update(&[3, 0xcd, 0]), None);
    assert!(reports.keyboard_id().is_none() && reports.pointer_format().is_none());
    assert!(MouseReports::parse(SELECTORS, 8).is_none());
}

#[test]
fn variable_fields_map_declared_usages_not_button_positions() {
    let mut keys = MouseReports::parse_input(BUTTONS, 1)
        .unwrap()
        .volume_keys()
        .unwrap();
    assert_eq!(keys.id(), 0);
    assert_eq!(keys.update(&[1]), Some(Louder));
    assert_eq!(keys.update(&[2]), None);
    assert_eq!(keys.update(&[4]), Some(Quieter));
    assert_eq!(keys.update(&[8]), Some(Mute));
    assert_eq!(keys.update(&[5]), None);
    assert_eq!(keys.update(&[4]), None);
    assert_eq!(keys.update(&[0]), None);
    assert_eq!(keys.update(&[4]), Some(Quieter));
}

#[test]
fn invalid_control_layout_cannot_supply_a_volume_action() {
    assert!(MouseReports::parse_input(SELECTORS, 2).is_none());
    for (base, at, value) in [
        (SELECTORS, 1, 1),
        (SELECTORS, 3, 4),
        (SELECTORS, 5, 0),
        (SELECTORS, 9, 1),
        (SELECTORS, 14, 1),
        (SELECTORS, 16, 0xfe),
        (SELECTORS, 19, 8),
        (SELECTORS, 21, 5),
        (SELECTORS, 23, 4),
        (BUTTONS, 17, 0xe2),
        (BUTTONS, 13, 5),
        (BUTTONS, 23, 6),
    ] {
        let mut layout = base.to_vec();
        layout[at] = value;
        assert!(
            MouseReports::parse_input(&layout, 64).is_none(),
            "{at} {value}"
        );
    }
}

#[test]
fn packed_selector_with_two_values_uses_both_bytes_and_rejects_conflicts() {
    let mut desc = SELECTORS.to_vec();
    desc[19] = 10;
    desc[21] = 2;
    let mut keys = MouseReports::parse_input(&desc, 4)
        .unwrap()
        .volume_keys()
        .unwrap();
    assert_eq!(keys.update(&[3, 0, 0xa4, 3]), Some(Louder));
    assert_eq!(keys.update(&[3, 0, 0, 0]), None);
    assert_eq!(keys.update(&[3, 0xe2, 0xa4, 3]), None);
    assert_eq!(keys.update(&[3, 0, 0, 0]), None);
    assert_eq!(keys.update(&[3, 0xe2, 0x34, 3]), Some(Mute));
}

#[test]
fn independent_keyboard_report_survives_unusable_consumer_controls() {
    let mut descriptor = alloc::vec![
        5, 1, 9, 6, 0xa1, 1, 0x85, 2, 5, 7, 0x19, 0xe0, 0x29, 0xe7, 0x15, 0, 0x25, 1, 0x75, 1,
        0x95, 8, 0x81, 2, 0x19, 4, 0x29, 0x73, 0x95, 112, 0x81, 2, 0xc0,
    ];
    descriptor.extend_from_slice(SELECTORS);
    let both = MouseReports::parse_input(&descriptor, 16).unwrap();
    assert_eq!(both.keyboard_id(), Some(2));
    assert_eq!(both.volume_keys().unwrap().id(), 3);
    descriptor.extend_from_slice(SELECTORS);
    let keys = MouseReports::parse_input(&descriptor, 16).unwrap();
    assert_eq!(keys.keyboard_id(), Some(2));
    assert!(keys.volume_keys().is_none());
}
