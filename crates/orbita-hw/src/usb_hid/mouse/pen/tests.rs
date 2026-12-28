use super::{PenPosition, PenSample, PointerFormat};
use crate::usb_hid::{
    mouse::MouseReports,
    receiver::{Receiver, Report},
};

// Same ID 14 as scripts/usb_hid_receiver.py. The tilted stylus has different
// X and Y ranges and six switches in descriptor order, followed by padding.
const DESCRIPTOR: &[u8] = &[
    5, 0x0d, 9, 2, 0xa1, 1, 0x85, 14, 9, 0x20, 0xa1, 0, 9, 0x42, 9, 0x44, 9, 0x3c, 9, 0x45, 9,
    0x32, 9, 0x5a, 0x15, 0, 0x25, 1, 0x75, 1, 0x95, 6, 0x81, 2, 0x75, 2, 0x95, 1, 0x81, 3, 5, 1, 9,
    0x30, 0x26, 0xf8, 0x3b, 0x75, 16, 0x81, 2, 9, 0x31, 0x26, 0x70, 0x43, 0x81, 2, 5, 0x0d, 9,
    0x3d, 9, 0x3e, 0x15, 0xa6, 0x25, 90, 0x75, 8, 0x95, 2, 0x81, 2, 9, 0x30, 0x15, 0, 0x26, 0xff,
    15, 0x75, 16, 0x95, 1, 0x81, 2, 0xc0, 0xc0,
];

fn packet(flags: u8, x: u16, y: u16, pressure: u16) -> [u8; 10] {
    let mut bytes = [14, flags, 0, 0, 0, 0, 90, 0xa6, 0, 0];
    bytes[2..4].copy_from_slice(&x.to_le_bytes());
    bytes[4..6].copy_from_slice(&y.to_le_bytes());
    bytes[8..10].copy_from_slice(&pressure.to_le_bytes());
    bytes
}

#[test]
fn absolute_pen_projects_all_four_corners_and_does_not_bind_as_a_ble_mouse() {
    let layout = MouseReports::parse_input(DESCRIPTOR, 10).unwrap();
    assert!(layout.has_pointer());
    assert!(layout.pointer_format().is_none());
    assert!(MouseReports::parse(DESCRIPTOR, 64).is_none());
    assert_eq!(
        layout.pen_format(),
        Some(PointerFormat {
            id: 14,
            bytes: 10,
            x_bits: 16,
            y_bits: 16
        })
    );
    for x in [0, 960, 1120, 1919] {
        for y in [0, 293, 1079] {
            let bytes = packet(16, 8 * x, 16 * y, 0);
            assert!(layout.decode(&bytes, 7).is_none());
            let pos = layout.pen_sample(&bytes).unwrap().position.unwrap();
            assert_eq!(pos.pixels(1920, 1080), (u32::from(x), u32::from(y)));
            assert_eq!(pos.pixels(0, 1), (0, 0));
        }
    }
    assert_eq!(
        PenPosition { x: 65535, y: 65535 }.pixels(u32::MAX, 2160),
        (u32::MAX - 1, 2159)
    );
}

#[test]
fn only_switches_click_and_inverted_or_erasing_tools_cannot_click() {
    let layout = MouseReports::parse_input(DESCRIPTOR, 64).unwrap();
    for (flags, buttons) in [
        (16, 0),
        (17, 1),
        (18, 2),
        (48, 4),
        (51, 7),
        (55, 0),
        (59, 0),
    ] {
        for (raw, pressure) in [
            (0, Some(0)),
            (2048, Some(32776)),
            (4095, Some(65535)),
            (4096, None),
        ] {
            let mut bytes = packet(flags, 511, 321, raw);
            let sample = layout.pen_sample(&bytes).unwrap();
            assert_eq!((sample.buttons, sample.pressure), (buttons, pressure));
            bytes[6..8].copy_from_slice(&[0xa6, 90]);
            assert_eq!(layout.pen_sample(&bytes), Some(sample));
        }
    }
}

#[test]
fn malformed_packets_do_not_release_but_proximity_loss_ignores_stale_axes_and_tip() {
    let layout = MouseReports::parse_input(DESCRIPTOR, 12).unwrap();
    let mut receiver = Receiver::default();
    let press = packet(17, 2048, 1024, 512);
    assert!(matches!(
        receiver.decode(&layout, &press),
        Some(Report::Pen(_))
    ));
    for n in 0..press.len() {
        assert!(receiver.decode(&layout, &press[..n]).is_none());
    }
    let release = packet(16, 2048, 1024, 0);
    let mut foreign = release;
    foreign[0] = 13;
    for bad in [foreign, packet(16, 15353, 0, 0), packet(16, 0, 17265, 0)] {
        assert!(receiver.decode(&layout, &bad).is_none());
    }
    let mut padded = release.to_vec();
    padded.extend_from_slice(&[0, 0, 0]);
    assert!(receiver.decode(&layout, &padded).is_none());
    padded.pop();
    padded[11] = 1;
    assert!(receiver.decode(&layout, &padded).is_none());
    assert_eq!(receiver.buttons(), 1);
    padded[11] = 0;
    assert!(receiver.decode(&layout, &padded).is_some());
    assert_eq!(receiver.buttons(), 0);
    receiver.decode(&layout, &press).unwrap();
    let Some(Report::Pen(out)) = receiver.decode(&layout, &packet(35, 65535, 65535, 65535)) else {
        panic!()
    };
    assert_eq!(out, PenSample::default());
    assert_eq!(receiver.buttons(), 0);
}

#[test]
fn packed_unnumbered_axes_and_nonzero_logical_minimum() {
    let d = [
        5, 13, 9, 2, 0xa1, 1, 9, 0x20, 0xa1, 2, 9, 0x32, 9, 0x42, 0x15, 0, 0x25, 1, 0x75, 1, 0x95,
        2, 0x81, 2, 5, 1, 9, 0x31, 9, 0x30, 0x15, 12, 0x26, 0xac, 0x0f, 0x75, 12, 0x81, 2, 0xc0,
        0xc0,
    ];
    let layout = MouseReports::parse_input(&d, 4).unwrap();
    assert_eq!(layout.pen_format().unwrap().id, 0);
    let bytes = (3u32 | (12 << 2) | (4012 << 14)).to_le_bytes();
    let sample = layout.pen_sample(&bytes).unwrap();
    assert_eq!(
        sample,
        PenSample {
            position: Some(PenPosition { x: 65535, y: 0 }),
            buttons: 1,
            pressure: None
        }
    );
    assert!(layout.pen_sample(&[1, 0, 0, 0]).is_none());
}

#[test]
fn a_mouse_and_pen_share_one_endpoint_without_releasing_each_others_buttons() {
    let mut d = DESCRIPTOR.to_vec();
    d.extend_from_slice(&[
        5, 1, 9, 2, 0xa1, 1, 0x85, 7, 5, 9, 9, 2, 0x15, 0, 0x25, 1, 0x75, 1, 0x95, 1, 0x81, 2,
        0x75, 7, 0x81, 3, 5, 1, 9, 0x30, 9, 0x31, 0x15, 0x81, 0x25, 0x7f, 0x75, 8, 0x95, 2, 0x81,
        6, 0xc0,
    ]);
    let layout = MouseReports::parse_input(&d, 64).unwrap();
    let mut receiver = Receiver::default();
    let pen = packet(17, 0, 0, 0);
    for _ in 0..2 {
        receiver.decode(&layout, &pen).unwrap();
        assert_eq!(receiver.buttons(), 1);
        receiver.decode(&layout, &[7, 1, 0, 5]).unwrap();
        assert_eq!(receiver.buttons(), 3);
        receiver.decode(&layout, &packet(0, 0, 0, 0)).unwrap();
        assert_eq!(receiver.buttons(), 2);
        receiver.decode(&layout, &pen).unwrap();
        receiver.decode(&layout, &[7, 0, 4, 0]).unwrap();
        assert_eq!(receiver.buttons(), 1);
        receiver.reset();
        assert_eq!(receiver.buttons(), 0);
    }
    // Appending input to the pen's ID disqualifies only the pen.
    d.extend_from_slice(&[0x85, 14, 0x81, 3]);
    let layout = MouseReports::parse_input(&d, 64).unwrap();
    assert!(layout.pen_format().is_none());
    assert_eq!(layout.pointer_format().unwrap().id, 7);
}

#[test]
fn incomplete_ambiguous_or_unsupported_layouts_never_create_a_pen() {
    assert!(MouseReports::parse_input(DESCRIPTOR, 9).is_none());
    for n in 0..DESCRIPTOR.len() {
        assert!(MouseReports::parse_input(&DESCRIPTOR[..n], 64).is_none());
    }
    for (name, at, bad) in [
        ("touch screen", 3, 4),
        ("finger", 9, 0x22),
        ("tip missing", 13, 0x44),
        ("duplicate barrel", 23, 0x44),
        ("in range missing", 21, 0x45),
        ("not a bit", 29, 2),
        ("switch count", 31, 7),
        ("relative switch", 33, 6),
        ("invalid x range", 48, 8),
        ("relative x", 50, 6),
        ("duplicate axis", 52, 0x30),
        ("unsupported extra", 61, 0x51),
    ] {
        let mut d = DESCRIPTOR.to_vec();
        d[at] = bad;
        assert!(MouseReports::parse_input(&d, 64).is_none(), "{name}");
    }
    let mut d = DESCRIPTOR.to_vec();
    d.splice(51..51, [0x85, 15]);
    assert!(MouseReports::parse_input(&d, 64).is_none());
    let mut d = DESCRIPTOR.to_vec();
    d.extend_from_slice(DESCRIPTOR);
    assert!(MouseReports::parse_input(&d, 64).is_none());
}

#[test]
fn tip_pressure_survives_idle_and_bad_data_but_never_release_or_disconnect() {
    let layout = MouseReports::parse_input(DESCRIPTOR, 12).unwrap();
    let mut receiver = Receiver::default();
    for end in [16, 0, 21, 25] {
        receiver
            .decode(&layout, &packet(17, 200, 50, 2048))
            .unwrap();
        assert_eq!(receiver.pen_pressure(), Some(32776));
        assert!(receiver.decode(&layout, &[14, 0]).is_none());
        receiver
            .decode(&layout, &packet(17, 200, 50, 5000))
            .unwrap();
        assert_eq!(receiver.pen_pressure(), Some(32776));
        receiver.decode(&layout, &packet(17, 200, 50, 0)).unwrap();
        assert_eq!(receiver.pen_pressure(), Some(0));
        receiver
            .decode(&layout, &packet(end, 200, 50, 4095))
            .unwrap();
        assert_eq!(receiver.pen_pressure(), None);
    }
    receiver
        .decode(&layout, &packet(17, 200, 50, 4095))
        .unwrap();
    assert_eq!(receiver.pen_pressure(), Some(65535));
    receiver.reset();
    assert_eq!(receiver.pen_pressure(), None);
    assert_eq!(receiver.buttons(), 0);
}
