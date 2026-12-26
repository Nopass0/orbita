use super::*;

// Synthetic composite receiver. Vendor input ID 1, button + motion ID 7,
// horizontal consumer traffic and padding after a signed wheel.
fn receiver() -> Vec<u8> {
    alloc::vec![
        0x06, 0x00, 0xff, 0x09, 0x01, 0xa1, 1, 0x85, 1, 0x75, 8, 0x95, 16, 0x81, 2, 0xc0, 0x05, 1,
        0x09, 2, 0xa1, 1, 0x85, 7, 0x09, 1, 0xa1, 0, 0x05, 9, 0x19, 1, 0x29, 5, 0x15, 0, 0x25, 1,
        0x75, 1, 0x95, 5, 0x81, 2, 0x75, 3, 0x95, 1, 0x81, 3, 0x75, 8, 0x95, 1, 0x81, 3, 0x05, 1,
        0x09, 0x30, 0x09, 0x31, 0x16, 1, 0x80, 0x26, 0xff, 0x7f, 0x75, 16, 0x95, 2, 0x81, 6, 0x09,
        0x38, 0x15, 0x81, 0x25, 0x7f, 0x75, 8, 0x95, 1, 0x81, 6, 0x05, 0x0c, 0x0a, 0x38, 0x02,
        0x81, 6, 0xc0, 0xc0,
    ]
}

#[test]
fn receiver_ignores_other_ids_and_decodes_long_signed_motion() {
    let desc = receiver();
    let mouse = MouseReports::parse(&desc, 64).unwrap();
    assert!(mouse.numbered());
    assert_eq!(mouse.count(), 1);
    assert_eq!(
        mouse.pointer_format(),
        Some(PointerFormat {
            id: 7,
            bytes: 9,
            x_bits: 16,
            y_bits: 16,
        })
    );
    let report = [7, 0xfa, 0x11, 0x00, 0x01, 0xfe, 0xff, 0x81, 0x7f];
    assert_eq!(
        mouse.decode(&report, 7),
        Some(Motion {
            buttons: 2,
            dx: 256,
            dy: -2,
            wheel: -127,
        })
    );
    for n in 0..report.len() {
        assert!(mouse.decode(&report[..n], 7).is_none());
    }
    for id in [0, 1, 2, 6, 8, 255] {
        let mut other = report;
        other[0] = id;
        assert!(mouse.decode(&other, 3).is_none());
    }
    assert!(mouse.decode(&[7; 65], 0).is_none());
    assert!(MouseReports::parse(&desc, 8).is_none());
    for n in 0..desc.len() {
        assert!(
            MouseReports::parse(&desc[..n], 64).is_none(),
            "truncation at {n}"
        );
    }
}

#[test]
fn packed_twelve_bit_axes_and_metadata_from_other_collections() {
    let d = [
        5, 1, 9, 6, 0xa1, 1, 0x75, 8, 0x95, 4, 0x81, 2, 0xc0, // keyboard shares the report
        5, 1, 9, 2, 0xa1, 1, 0x75, 12, 0x95, 2, 0x16, 0, 0xf8, 0xa4, 0x05, 9, 0x75, 1, 0x95, 8,
        0x91, 2, 0xb4, // output doesn't change the input offset
        9, 0x31, 9, 0x30, 0x81, 6, 0xc0,
    ];
    let mouse = MouseReports::parse(&d, 7).unwrap();
    assert!(!mouse.numbered());
    assert_eq!(
        mouse.decode(&[0xff, 0xff, 0x1c, 2, 0x00, 0xf8, 0x7f], 5),
        Some(Motion {
            buttons: 5,
            dx: 2047,
            dy: -2048,
            wheel: 0
        })
    );
}

#[test]
fn wheel_only_report_preserves_buttons_and_unrelated_data_is_not_a_click() {
    let d = [
        5, 1, 9, 2, 0xa1, 1, 0x85, 3, 0x75, 8, 0x95, 2, 0x15, 0x81, 9, 0x30, 9, 0x31, 0x81, 6,
        0x85, 4, 0x95, 1, 9, 0x38, 0x81, 6, 0xc0,
    ];
    let mouse = MouseReports::parse(&d, 8).unwrap();
    assert_eq!(mouse.count(), 2);
    assert_eq!(
        mouse.decode(&[4, 0xff], 3),
        Some(Motion {
            buttons: 3,
            wheel: -1,
            ..Motion::default()
        })
    );
    assert_eq!(
        mouse.decode(&[3, 0x81, 0x7f], 3),
        Some(Motion {
            buttons: 3,
            dx: -127,
            dy: 127,
            wheel: 0
        })
    );
}

#[test]
fn plain_mouse_boot_shape_is_also_a_valid_report_protocol() {
    let d = [
        5, 1, 9, 2, 0xa1, 1, 9, 1, 0xa1, 0, 5, 9, 0x19, 1, 0x29, 3, 0x15, 0, 0x25, 1, 0x95, 3,
        0x75, 1, 0x81, 2, 0x95, 1, 0x75, 5, 0x81, 1, 5, 1, 9, 0x30, 9, 0x31, 9, 0x38, 0x15, 0x81,
        0x25, 0x7f, 0x75, 8, 0x95, 3, 0x81, 6, 0xc0, 0xc0,
    ];
    let mouse = MouseReports::parse(&d, 4).unwrap();
    assert_eq!(
        mouse.decode(&[1, 0xff, 1, 0], 4),
        Some(Motion {
            buttons: 1,
            dx: -1,
            dy: 1,
            wheel: 0
        })
    );
    assert_eq!(mouse.decode(&[0, 0, 0, 0], 7), Some(Motion::default()));
}

#[test]
fn vendor_absolute_and_ambiguous_reports_never_drive_the_desktop() {
    let base = [
        5, 1, 9, 2, 0xa1, 1, 0x85, 1, 0x75, 8, 0x95, 2, 0x15, 0x81, 9, 0x30, 9, 0x31, 0x81, 6, 0xc0,
    ];
    for (offset, bad) in [
        (1, 0xff),
        (3, 6),
        (7, 0),
        (9, 0),
        (9, 17),
        (11, 0),
        (13, 0),
        (17, 0x30),
        (19, 2),
        (19, 7),
    ] {
        let mut d = base;
        d[offset] = bad;
        assert!(
            MouseReports::parse(&d, 64).is_none(),
            "field {offset}={bad}"
        );
    }
    for packet in [0, 2, 1025] {
        assert!(MouseReports::parse(&base, packet).is_none());
    }
    for suffix in [
        &[0xc0][..],
        &[0xa4],
        &[0xb4],
        &[0xfe],
        &[0x96, 0xff],
        &[0xa0; 17],
    ] {
        let mut d = base.to_vec();
        d.extend_from_slice(suffix);
        assert!(MouseReports::parse(&d, 64).is_none());
    }
    assert!(MouseReports::parse(&[0; 4097], 64).is_none());
}
