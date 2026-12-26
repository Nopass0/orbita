use super::*;

#[test]
fn configuration_rejects_other_interfaces_and_incomplete_lengths() {
    let mut config = [
        9, 2, 45, 0, 2, 1, 0, 0x80, 50, 9, 4, 0, 0, 1, 3, 1, 1, 0, 9, 0x21, 0x11, 1, 0, 1, 0x22,
        80, 0, 9, 4, 1, 0, 1, 3, 1, 2, 0, 9, 0x21, 0x11, 1, 0, 1, 0x22, 46, 1,
    ];
    assert_eq!(configuration_size(&config, 1, 0), Some(302));
    assert_eq!(configuration_size(&config, 1, 1), None);
    assert_eq!(configuration_size(&config[..44], 1, 0), None);
    config[44] = 99;
    assert_eq!(configuration_size(&config, 1, 0), None);
    config[44] = 1;
    config[36] = 0;
    assert_eq!(configuration_size(&config, 1, 0), None);
    assert_eq!(packet(0x81, 3, 64), Some(64));
    for args in [
        (0x80, 3, 12),
        (2, 3, 5),
        (0x81, 2, 64),
        (0x82, 3, 2048),
        (0x81, 255, 4),
    ] {
        assert_eq!(packet(args.0, args.1, args.2), None);
    }
}

#[test]
fn receiver_requires_known_boot_protocol_or_explicit_hid_mouse_layout() {
    let interface = |kind| Interface {
        vendor: 0x1532,
        product: 1,
        number: 2,
        kind,
    };
    let boot = interface([3, 1, 2]);
    let standard = interface([3, 0, 0]);
    let d = [
        5, 1, 9, 2, 0xa1, 1, 0x85, 7, 0x75, 16, 0x95, 2, 0x16, 0, 0x80, 9, 0x30, 9, 0x31, 0x81, 6,
        0xc0,
    ];
    assert!(Decoder::new(boot, None, &d, 8).is_none());
    assert!(Decoder::new(boot, Some(0), &[], 2).is_none());
    assert!(Decoder::new(standard, Some(0), &[], 8).is_none());
    for kind in [[3, 1, 1], [8, 6, 80], [255, 1, 2], [3, 0, 1]] {
        assert!(Decoder::new(interface(kind), None, &d, 64).is_none());
    }
    let mut keyboard = d;
    keyboard[3] = 6;
    assert!(Decoder::new(standard, None, &keyboard, 8).is_none());
    let mut short = Decoder::new(boot, Some(0), &[], 4).unwrap();
    assert!(short.motion(&[1, 2]).is_none());
    let m = short.motion(&[9, 0xfc, 2, 255]).unwrap();
    assert_eq!((m.buttons, m.dx, m.dy, m.wheel), (1, -4, 2, 0));
    for mut receiver in [
        Decoder::new(boot, Some(1), &d, 8).unwrap(),
        Decoder::new(standard, None, &d, 8).unwrap(),
    ] {
        assert!(receiver.motion(&[2, 5, 6, 7, 8]).is_none());
        assert!(receiver.motion(&[7, 5, 6, 7]).is_none());
        let m = receiver.motion(&[7, 0xff, 0xff, 2, 1]).unwrap();
        assert_eq!((m.dx, m.dy), (-1, 258));
    }
}

#[test]
fn long_or_failed_firmware_transfers_cannot_start_a_busy_loop() {
    let mut s = Schedule::default();
    assert!(s.ready(0));
    assert!(s.finish(0, 1_000, Outcome::Idle));
    assert!(!s.ready(6_999));
    assert!(s.ready(7_000));
    assert!(s.finish(7_000, 14_000, Outcome::Idle));
    assert!(!s.ready(100_000));
    assert!(s.ready(134_000));
    assert!(s.finish(134_000, 165_000, Outcome::Idle));
    assert!(!s.ready(180_000));
    assert!(s.ready(285_000));
    assert!(s.finish(285_000, 286_000, Outcome::Received));
    assert!(s.finish(295_000, 330_000, Outcome::Idle));
    assert!(s.finish(455_000, 490_000, Outcome::Idle));
    assert!(!s.finish(630_000, 665_000, Outcome::Idle));
    assert!(!s.ready(u64::MAX));
    let mut errors = Schedule::default();
    for i in 0..3 {
        assert_eq!(
            errors.finish(i * 121_000, i * 121_000 + 11, Outcome::Error),
            i < 2
        );
    }
    assert!(!errors.ready(u64::MAX));
}
