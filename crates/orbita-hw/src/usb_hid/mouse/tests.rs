use super::*;
mod combo;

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

// A separate button report and signed packed Y/X after an opaque vendor
// word. The word belongs to this same Mouse collection and report ID.
fn packed_with_vendor_word() -> Vec<u8> {
    alloc::vec![
        5, 1, 9, 2, 0xa1, 1, 0x85, 11, 9, 1, 0xa1, 0, 6, 0x00, 0xff, 9, 0x10, 0x75, 32, 0x95, 1,
        0x81, 2, 5, 1, 9, 0x31, 9, 0x30, 0x16, 0, 0xf8, 0x26, 0xff, 7, 0x75, 12, 0x95, 2, 0x81, 6,
        0x85, 12, 5, 9, 0x19, 1, 0x29, 5, 0x15, 0, 0x25, 1, 0x75, 1, 0x95, 5, 0x81, 2, 0x75, 3,
        0x95, 1, 0x81, 3, 0xc0, 0xc0,
    ]
}

#[test]
fn opaque_vendor_input_keeps_axis_offsets_and_separate_button_state() {
    let desc = packed_with_vendor_word();
    let mouse = MouseReports::parse(&desc, 8).unwrap();
    assert_eq!(
        mouse.pointer_format(),
        Some(PointerFormat {
            id: 11,
            bytes: 8,
            x_bits: 12,
            y_bits: 12
        })
    );
    let pressed = mouse.decode(&[12, 1], 0).unwrap();
    assert_eq!(pressed.buttons, 1);
    for vendor in [0, 1, 0x7f, 0xff] {
        let packet = [11, vendor, vendor, vendor, vendor, 0x00, 0xf8, 0x7f];
        assert_eq!(
            mouse.decode(&packet, pressed.buttons),
            Some(Motion {
                dx: 2047,
                dy: -2048,
                buttons: 1,
                wheel: 0
            })
        );
        for len in 0..packet.len() {
            assert!(mouse.decode(&packet[..len], pressed.buttons).is_none());
        }
    }
    assert_eq!(
        mouse.decode(&[12, 0], pressed.buttons),
        Some(Motion::default())
    );
    assert!(mouse.decode(&[11; 9], 0).is_none());
}

#[test]
fn vendor_skipping_cannot_widen_an_axis_or_exceed_an_interrupt_packet() {
    let base = packed_with_vendor_word();
    assert!(MouseReports::parse(&base, 7).is_none());
    for (item, replacement) in [
        (&[0x75, 12][..], &[0x75, 32][..]),         // 32-bit axes
        (&[0x75, 1][..], &[0x75, 32][..]),          // 32-bit buttons
        (&[6, 0, 0xff][..], &[5, 1][..]),           // unknown wide desktop usage
        (&[0x75, 32][..], &[0x76, 0xff, 0xff][..]), // excessive vendor field
        (&[0x95, 1][..], &[0x96, 0xff, 0xff][..]),  // count times size overflow
    ] {
        let mut d = base.clone();
        let at = d.windows(item.len()).position(|w| w == item).unwrap();
        d.splice(at..at + item.len(), replacement.iter().copied());
        assert!(MouseReports::parse(&d, 64).is_none());
    }
}
