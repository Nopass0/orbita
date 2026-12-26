use super::*;
use crate::usb_hid::{BootKeyboard, Modifier};
use alloc::vec;

fn config(n: u8, functions: &[u8]) -> Vec<u8> {
    let mut bytes = vec![9, 2, (9 + functions.len()) as u8, 0, n, 1, 0, 128, 50];
    bytes.extend_from_slice(functions);
    bytes
}

#[test]
fn temporary_root_port_errors_retry_only_on_later_scans() {
    let mut p = RootPort::default();
    assert_eq!(p.observe(0, false, false), PortAction::Idle);
    // An ordinary USB 2 connection can remain disabled until reset.
    for _ in 0..3 {
        assert_eq!(p.observe(1, false, false), PortAction::Enumerate);
    }
    for _ in 0..4 {
        assert_eq!(p.observe(3, false, false), PortAction::Idle);
    }
    assert_eq!(p.observe(0, false, false), PortAction::Idle);
    assert_eq!(p.observe(3, false, false), PortAction::Enumerate);
    assert_eq!(p.observe(3, true, false), PortAction::Keep);
}

#[test]
fn new_connection_retires_the_slot_even_if_disconnect_was_missed() {
    let mut p = RootPort::default();
    let replace = 1 << 17 | 3;
    assert_eq!(p.observe(3, false, false), PortAction::Enumerate);
    assert_eq!(p.observe(3, true, false), PortAction::Keep);
    assert_eq!(p.observe(replace, true, false), PortAction::Enumerate);
    p.stop();
    assert_eq!(p.observe(3, false, false), PortAction::Idle);
    assert_eq!(p.observe(replace, false, false), PortAction::Enumerate);
    assert_eq!(p.observe(1, true, false), PortAction::Enumerate);
    assert_eq!(p.observe(0, true, false), PortAction::Idle);
}

#[test]
fn input_endpoint_recovery_is_bounded_even_if_each_slot_stalls() {
    let mut p = RootPort::default();
    assert_eq!(p.observe(3, false, false), PortAction::Enumerate);
    for _ in 0..2 {
        assert_eq!(p.observe(3, true, false), PortAction::Keep);
        assert_eq!(p.observe(3, true, true), PortAction::Enumerate);
    }
    // Keep other functioning HID interfaces once the retry limit is reached.
    assert_eq!(p.observe(3, true, true), PortAction::Keep);
    assert_eq!(p.observe(1, true, false), PortAction::Idle);
}

#[test]
fn composite_boot_hid_and_bulk_keep_their_own_endpoints() {
    let bytes = config(
        3,
        &[
            9, 4, 0, 0, 1, 3, 1, 1, 0, 9, 0x21, 0, 1, 0, 1, 0x22, 32, 0, 7, 5, 0x81, 3, 8, 0, 10,
            9, 4, 1, 0, 1, 3, 1, 2, 0, 7, 5, 0x82, 3, 4, 0, 1, 9, 4, 2, 0, 2, 8, 6, 0x50, 0, 7, 5,
            0x83, 2, 0, 4, 0, 7, 5, 0x03, 2, 0, 4, 0,
        ],
    );
    let f = interfaces(&bytes).unwrap();
    assert_eq!(f.len(), 3);
    assert_eq!(f[0].driver, Driver::Keyboard);
    assert_eq!(f[1].driver, Driver::Mouse);
    assert_eq!(f[2].driver, Driver::Storage);
    assert_eq!(f[2].input.dci, 7);
    assert_eq!(f[2].output.unwrap().dci, 6);
    assert_eq!(f[2].input.packet, 1024);
    assert_eq!(unique_storage_interface(&f), Some(2));
    assert_eq!(unique_storage_interface(&f[..2]), None);
    let second = Interface { number: 3, ..f[2] };
    assert_eq!(unique_storage_interface(&[f[2], second]), None);
    for n in 0..bytes.len() {
        assert!(interfaces(&bytes[..n]).is_none());
    }
}

#[test]
fn composite_wireless_hid_bounds_reports_per_interface_and_keeps_the_keyboard() {
    use crate::usb_control::SetupPacket;
    let mut data = config(4, &[
        // Keyboard with interrupt OUT for LEDs.
        9,4,0,0,2,3,1,1,0, 9,0x21,0x11,1,0,1,0x22,63,0,
        7,5,0x81,3,8,0,8, 7,5,0x01,3,1,0,8,
        // Boot mouse with an additional physical descriptor.
        9,4,1,0,1,3,1,2,0, 12,0x21,0x11,1,0,2,0x23,7,0,0x22,101,0,
        7,5,0x82,3,64,0,1,
        // Generic HID. Identity is decided by the fetched report descriptor.
        9,4,2,0,1,3,0,0,0, 9,0x21,0x11,1,0,1,0x22,0x34,0x01,
        7,5,0x83,3,64,0,1,
        // Vendor-specific endpoint must never be considered HID.
        9,4,3,0,1,0xff,1,2,0, 9,0x21,0x11,1,0,1,0x22,44,0, 7,5,0x84,3,64,0,1,
    ]);
    let selected = interfaces(&data).unwrap();
    assert_eq!(selected.len(), 3);
    assert_eq!(selected[0].driver, Driver::Keyboard);
    assert_eq!(selected[0].report_len, Some(63));
    assert_eq!(selected[1].driver, Driver::Mouse);
    assert_eq!(selected[1].input.dci, 5);
    assert_eq!(selected[1].report_len, Some(101));
    assert_eq!(selected[2].driver, Driver::Hid);
    assert_eq!(selected[2].input.dci, 7);
    assert_eq!(selected[2].report_len, Some(308));
    assert_eq!(SetupPacket::read_hid_report(2, 308).unwrap().to_bytes(),
               [0x81,6,0,0x22,2,0,0x34,1]);
    assert!(SetupPacket::read_hid_report(2, 0).is_none());
    assert!(SetupPacket::read_hid_report(2, 4097).is_none());
    let pos = data.windows(3).position(|s| s == [0x22,0x34,0x01]).unwrap();
    data[pos+2] = 0x10;
    assert_eq!(interfaces(&data).unwrap(), selected[..2]);
    let pos = data.windows(3).position(|s| s == [0x23,7,0]).unwrap();
    data[pos] = 0x22;
    let boot = interfaces(&data).unwrap();
    assert_eq!(boot[1].driver, Driver::Mouse);
    assert_eq!(boot[1].report_len, None);
}

#[test]
fn bad_descriptors_reject_reused_addresses_and_split_pairs() {
    let mut b = config(
        1,
        &[
            9, 4, 0, 0, 2, 8, 6, 0x50, 0, 7, 5, 0x81, 2, 64, 0, 0, 7, 5, 0x81, 2, 64, 0, 0,
        ],
    );
    assert!(interfaces(&b).is_none());
    b[18] = 0;
    assert!(interfaces(&b).is_none());
    let split = config(
        2,
        &[
            9, 4, 0, 0, 1, 8, 6, 0x50, 0, 7, 5, 0x81, 2, 64, 0, 0, 9, 4, 1, 0, 1, 8, 6, 0x50, 0, 7,
            5, 1, 2, 64, 0, 0,
        ],
    );
    assert!(interfaces(&split).unwrap().is_empty());
    let alternate = config(
        1,
        &[
            9, 4, 0, 0, 0, 3, 1, 1, 0, 9, 4, 0, 1, 1, 3, 1, 1, 0, 7, 5, 0x81, 3, 8, 0, 1,
        ],
    );
    assert!(interfaces(&alternate).unwrap().is_empty());
}

#[test]
fn link_slot_is_never_overwritten_by_a_transfer() {
    let mut p = Producer::default();
    for n in 0..1024 {
        assert_eq!(p.dequeue(), ((n % 255) * 16, 1 - ((n / 255) % 2) as u32));
        assert_eq!(
            p.reserve(),
            (n % 255, 1 - ((n / 255) % 2) as u32, n % 255 == 254)
        );
    }
}

#[test]
fn interrupt_timing_in_microframe_exponents() {
    assert_eq!(interrupt_interval(1, 10), Some(6));
    assert_eq!(interrupt_interval(2, 1), Some(3));
    assert_eq!(interrupt_interval(3, 1), Some(0));
    assert_eq!(interrupt_interval(4, 16), Some(15));
    assert_eq!(interrupt_interval(4, 17), None);
    assert_eq!(interrupt_interval(2, 0), None);
}

#[test]
fn keyboard_shortcuts_navigation_and_unplug_release_in_set1_order() {
    let mut keyboard = BootKeyboard::default();
    let update = keyboard.update(&[5, 0, 23, 0, 0, 0, 0, 0]).unwrap();
    let bytes: Vec<_> = update
        .transitions()
        .iter()
        .copied()
        .filter_map(set1)
        .collect();
    assert_eq!(bytes, [(0, 0x1d), (0, 0x38), (0, 0x14)]);
    let update = keyboard.update(&[0, 0, 82, 0, 0, 0, 0, 0]).unwrap();
    assert_eq!(
        set1(*update.transitions().last().unwrap()),
        Some((0xe0, 0x48))
    );
    assert_eq!(set1(keyboard.reset().as_slice()[0]), Some((0xe0, 0xc8)));
    assert_eq!(
        set1(Transition::ModifierReleased(Modifier::RightControl)),
        Some((0xe0, 0x9d))
    );
}

#[test]
fn usb2_hub_requires_a_complete_interrupt_bitmap_and_valid_descriptor() {
    let data = config(1, &[9, 4, 0, 0, 1, 9, 0, 0, 0, 7, 5, 0x81, 3, 2, 0, 0xff]);
    assert_eq!(interfaces(&data).unwrap()[0].driver, Driver::Hub);
    let desc = [11, 0x29, 8, 0x41, 0, 5, 0];
    assert!(HubInfo::parse(&[10, 0x29, 8, 0x0a, 0, 1, 0], 2).is_some());
    assert!(HubInfo::parse(&[9, 0x29, 8, 0x0a, 0, 1, 0], 2).is_none());
    let hub = HubInfo::parse(&desc, 2).unwrap();
    assert_eq!((hub.ports, hub.power_ms, hub.think_time), (8, 10, 2));
    assert!(HubInfo::parse(&desc, 1).is_none());
    assert!(HubInfo::parse(&desc[..6], 2).is_none());
    assert!(HubInfo::parse(&[9, 0x2a, 4, 0, 0, 3, 0], 2).is_none());
    assert!(HubInfo::parse(&[13, 0x29, 16, 0, 0, 3, 0], 3).is_none());
}

#[test]
fn usb2_hub_rejects_inactive_or_ambiguous_ports_and_detects_reconnects() {
    for bits in [0, 1, 2, 7, 11, 19, 0x603] {
        assert_eq!(HubStatus(bits).speed(), None);
    }
    for (bits, speed) in [(3, 1), (0x203, 2), (0x403, 3)] {
        assert_eq!(HubStatus(bits).speed(), Some(speed));
        assert!(HubStatus(bits).same_device());
        assert!(!HubStatus(bits | 1 << 16).same_device());
    }
}

#[test]
fn relative_mouse_sign_buttons_and_optional_wheel() {
    assert_eq!(mouse(&[0xf9, 0xfe, 0x7f]), Some((1, -2, 127, 0)));
    assert_eq!(mouse(&[2, 0x80, 0, 255]), Some((2, -128, 0, -1)));
    assert_eq!(mouse(&[0, 0]), None);
}
