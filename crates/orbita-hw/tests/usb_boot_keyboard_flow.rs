//! Host integration of the descriptor, EP0 and Boot Protocol contracts.
//!
//! All responses are fixed, ordinary fixture bytes. No transport or device
//! is opened, configured, or polled.

use core::num::NonZeroU8;
use orbita_hw::usb_control::{
    ConfigurationRead, ControlAttachments, ControlReplyError, ControlSequence, ControlStatus,
    DataStage, DeviceRead, DeviceReadError,
    SetupPacket, Usb2Speed,
};
use orbita_hw::usb_hid::{BootKeyboard, Transition};

const DEVICE: [u8; 18] = [18, 1, 0, 2, 0, 0, 0, 64, 0, 0, 0, 0, 1, 0, 0, 0, 0, 2];
const MOUSE: [u8; 25] = [
    9, 2, 25, 0, 1, 2, 0, 128, 50,
    9, 4, 0, 0, 1, 3, 1, 2, 0,
    7, 5, 129, 3, 8, 0, 10,
];
const KEYBOARD: [u8; 34] = [
    9, 2, 34, 0, 2, 7, 0, 128, 50,
    9, 4, 0, 0, 0, 255, 0, 0, 0,
    9, 4, 1, 0, 1, 3, 1, 1, 0,
    7, 5, 131, 3, 8, 0, 10,
];

fn complete<'a>(sequence: &mut ControlSequence, setup: SetupPacket, reply: &'a [u8]) -> &'a [u8] {
    let (identity, mut pending) = sequence.begin(setup).unwrap();
    pending.complete(identity, ControlStatus::Success, reply).unwrap()
}

#[test]
fn first_keyboard_configuration_drives_setup_and_report_lifecycle() {
    let mut sequence = ControlAttachments::new().attach().unwrap();
    let initial = complete(&mut sequence, SetupPacket::read_device_prefix(), &DEVICE[..8]);
    let device = DeviceRead::from_prefix_reply(initial).unwrap();
    assert_eq!(device.usb2_ep0_max_packet(Usb2Speed::Full), NonZeroU8::new(64));
    let whole = complete(&mut sequence, device.request(), &DEVICE);
    let configs = device.finish(whole).unwrap();

    let mut selected = None;
    for (ordinal, bytes) in [(0, &MOUSE[..]), (1, &KEYBOARD[..])] {
        let header = complete(&mut sequence, configs.header_request(ordinal).unwrap(), &bytes[..9]);
        let reading = ConfigurationRead::from_header_reply(ordinal, header).unwrap();
        let full = complete(&mut sequence, reading.request(), bytes);
        let choice = reading.finish(full).unwrap();
        if ordinal == 0 {
            assert!(choice.is_none());
        } else {
            selected = choice;
        }
    }
    assert!(configs.header_request(2).is_none());
    let keyboard = selected.unwrap();
    assert_eq!(keyboard.configuration_value, 7);
    assert_eq!(keyboard.interface_number, 1);
    assert_eq!(keyboard.endpoint_address, 0x83);
    let configure = SetupPacket::set_configuration(NonZeroU8::new(keyboard.configuration_value).unwrap());
    let protocol = SetupPacket::set_boot_protocol(keyboard.interface_number);
    assert_eq!(configure.to_bytes(), [0, 9, 7, 0, 0, 0, 0, 0]);
    assert_eq!(protocol.to_bytes(), [0x21, 11, 0, 0, 1, 0, 0, 0]);
    for setup in [configure, protocol] {
        assert_eq!(setup.data_stage(), DataStage::None);
        assert!(complete(&mut sequence, setup, &[]).is_empty());
    }

    let mut decoder = BootKeyboard::default();
    let report = [0, 0, 4, 0, 0, 0, 0, 0];
    let first = decoder.update(&report).unwrap();
    let [Transition::KeyPressed(key)] = first.transitions() else {
        panic!("the first valid report must produce one press");
    };
    assert!(decoder.update(&report).unwrap().transitions().is_empty());
    assert_eq!(decoder.reset().as_slice(), &[Transition::KeyReleased(*key)]);
}

#[test]
fn reconnect_keeps_an_old_completion_out_of_the_new_configuration_read() {
    let mut attachments = ControlAttachments::new();
    let mut previous = attachments.attach().unwrap();
    let mut current = attachments.attach().unwrap();
    let packet = SetupPacket::read_configuration_header(1);
    let (old_header, _) = previous.begin(packet).unwrap();
    let (header, mut pending) = current.begin(packet).unwrap();
    assert_eq!(
        pending.complete(old_header, ControlStatus::Success, &KEYBOARD[..9]),
        Err(ControlReplyError::Identity),
    );
    let accepted = pending.complete(header, ControlStatus::Success, &KEYBOARD[..9]).unwrap();
    let reading = ConfigurationRead::from_header_reply(1, accepted).unwrap();

    let (old_full, _) = previous.begin(reading.request()).unwrap();
    let (full, mut pending) = current.begin(reading.request()).unwrap();
    assert_eq!(
        pending.complete(old_full, ControlStatus::Success, &KEYBOARD),
        Err(ControlReplyError::Identity),
    );
    let bytes = pending.complete(full, ControlStatus::Success, &KEYBOARD).unwrap();
    let target = reading.finish(bytes).unwrap().unwrap();
    assert_eq!(target.configuration_value, 7);
    assert_eq!(target.interface_number, 1);
    assert_eq!(
        pending.complete(full, ControlStatus::Success, &KEYBOARD),
        Err(ControlReplyError::AlreadyCompleted),
    );
}

#[test]
fn two_live_attachments_can_finish_configuration_reads_in_reverse_order() {
    let mut attachments = ControlAttachments::new();
    let mut keyboard = attachments.attach().unwrap();
    let mut mouse = attachments.attach().unwrap();
    let setup = SetupPacket::read_configuration_header(0);
    let (key_header_id, mut key_header) = keyboard.begin(setup).unwrap();
    let (mouse_header_id, mut mouse_header) = mouse.begin(setup).unwrap();

    let m = mouse_header.complete(mouse_header_id, ControlStatus::Success, &MOUSE[..9]).unwrap();
    let k = key_header.complete(key_header_id, ControlStatus::Success, &KEYBOARD[..9]).unwrap();
    let mouse_read = ConfigurationRead::from_header_reply(0, m).unwrap();
    let key_read = ConfigurationRead::from_header_reply(0, k).unwrap();

    let (key_id, mut key_wait) = keyboard.begin(key_read.request()).unwrap();
    let (mouse_id, mut mouse_wait) = mouse.begin(mouse_read.request()).unwrap();
    let m = mouse_wait.complete(mouse_id, ControlStatus::Success, &MOUSE).unwrap();
    assert_eq!(mouse_read.finish(m), Ok(None));
    let k = key_wait.complete(key_id, ControlStatus::Success, &KEYBOARD).unwrap();
    let selected = key_read.finish(k).unwrap().unwrap();
    assert_eq!((selected.configuration_value, selected.endpoint_address), (7, 0x83));
    assert_eq!(key_wait.complete(key_id, ControlStatus::Success, &KEYBOARD),
        Err(ControlReplyError::AlreadyCompleted));
    assert_eq!(mouse_wait.complete(mouse_id, ControlStatus::Success, &MOUSE),
        Err(ControlReplyError::AlreadyCompleted));
}

#[test]
fn retry_after_transport_failure_keeps_other_attachment_independent() {
    let mut attachments = ControlAttachments::new();
    let mut keyboard = attachments.attach().unwrap();
    let mut mouse = attachments.attach().unwrap();
    let packet = SetupPacket::read_configuration_header(0);
    let key_header = complete(&mut keyboard, packet, &KEYBOARD[..9]);
    let mouse_header = complete(&mut mouse, packet, &MOUSE[..9]);
    let key_read = ConfigurationRead::from_header_reply(0, key_header).unwrap();
    let mouse_read = ConfigurationRead::from_header_reply(0, mouse_header).unwrap();

    let (first, mut attempt) = keyboard.begin(key_read.request()).unwrap();
    let (mouse_id, mut mouse_pending) = mouse.begin(mouse_read.request()).unwrap();
    assert_eq!(attempt.complete(first, ControlStatus::Failed, &[]), Err(ControlReplyError::Status));
    assert_eq!(
        attempt.complete(first, ControlStatus::Success, &KEYBOARD),
        Err(ControlReplyError::AlreadyCompleted),
    );

    let (retry, mut ready) = keyboard.begin(key_read.request()).unwrap();
    assert_ne!(first, retry);
    let mouse_bytes = mouse_pending.complete(mouse_id, ControlStatus::Success, &MOUSE).unwrap();
    assert_eq!(mouse_read.finish(mouse_bytes), Ok(None));
    let key_bytes = ready.complete(retry, ControlStatus::Success, &KEYBOARD).unwrap();
    let selected = key_read.finish(key_bytes).unwrap().unwrap();
    assert_eq!((selected.configuration_value, selected.interface_number, selected.endpoint_address), (7, 1, 0x83));
}

#[test]
fn two_boot_keyboards_remain_independent_after_one_disconnects() {
    let mut attachments = ControlAttachments::new();
    let mut left = attachments.attach().unwrap();
    let mut right = attachments.attach().unwrap();
    let mut second = KEYBOARD;
    second[5] = 9;
    second[29] = 0x84;
    let mut decoders = [BootKeyboard::default(), BootKeyboard::default()];

    for (sequence, descriptor, expected) in [
        (&mut left, &KEYBOARD, (7, 0x83)),
        (&mut right, &second, (9, 0x84)),
    ] {
        let setup = SetupPacket::read_configuration_header(0);
        let header = complete(sequence, setup, &descriptor[..9]);
        let read = ConfigurationRead::from_header_reply(0, header).unwrap();
        let selected = read.finish(complete(sequence, read.request(), descriptor)).unwrap().unwrap();
        assert_eq!((selected.configuration_value, selected.endpoint_address), expected);
        let value = NonZeroU8::new(selected.configuration_value).unwrap();
        assert!(complete(sequence, SetupPacket::set_configuration(value), &[]).is_empty());
        assert!(complete(sequence, SetupPacket::set_boot_protocol(selected.interface_number), &[]).is_empty());
    }

    let reports = [[0, 0, 4, 0, 0, 0, 0, 0], [0, 0, 5, 0, 0, 0, 0, 0]];
    let [a, b] = core::array::from_fn(|i| {
        let report = decoders[i].update(&reports[i]).unwrap();
        let [Transition::KeyPressed(key)] = report.transitions() else {
            panic!("expected a single key press");
        };
        *key
    });
    assert_ne!(a, b);
    assert_eq!(decoders[0].reset().as_slice(), &[Transition::KeyReleased(a)]);
    assert!(decoders[1].update(&reports[1]).unwrap().transitions().is_empty());
    assert_eq!(decoders[1].update(&[0; 8]).unwrap().transitions(), &[Transition::KeyReleased(b)]);
}

#[test]
fn composite_mouse_first_targets_keyboard_for_boot_protocol() {
    // One configuration, two HID interfaces with different endpoint/timing
    // values. The interface descriptor order is mouse, then keyboard.
    const COMPOSITE: [u8; 59] = [
        9, 2, 59, 0, 2, 6, 0, 128, 50,
        9, 4, 0, 0, 1, 3, 1, 2, 0,
        9, 0x21, 0x11, 0x01, 0, 1, 0x22, 50, 0,
        7, 5, 0x81, 3, 4, 0, 8,
        9, 4, 1, 0, 1, 3, 1, 1, 0,
        9, 0x21, 0x11, 0x01, 0, 1, 0x22, 63, 0,
        7, 5, 0x84, 3, 8, 0, 10,
    ];
    let mut attachment = ControlAttachments::new().attach().unwrap();
    let header_request = SetupPacket::read_configuration_header(0);
    assert_eq!(header_request.to_bytes(), [0x80, 6, 0, 2, 0, 0, 9, 0]);
    let header = complete(&mut attachment, header_request, &COMPOSITE[..9]);
    let read = ConfigurationRead::from_header_reply(0, header).unwrap();
    assert_eq!(read.request().to_bytes(), [0x80, 6, 0, 2, 0, 0, 59, 0]);
    let complete_configuration = complete(&mut attachment, read.request(), &COMPOSITE);
    let selected = read.finish(complete_configuration).unwrap().unwrap();
    assert_eq!(selected.configuration_value, 6);
    assert_eq!(selected.interface_number, 1);
    assert_eq!(selected.endpoint_address, 0x84);
    assert_eq!(selected.max_packet_size, 8);
    assert_eq!(selected.interval, 10);

    let value = NonZeroU8::new(selected.configuration_value).unwrap();
    let set_configuration = SetupPacket::set_configuration(value);
    let set_protocol = SetupPacket::set_boot_protocol(selected.interface_number);
    assert_eq!(set_configuration.to_bytes(), [0, 9, 6, 0, 0, 0, 0, 0]);
    assert_eq!(set_protocol.to_bytes(), [0x21, 11, 0, 0, 1, 0, 0, 0]);
    for setup in [set_configuration, set_protocol] {
        assert!(complete(&mut attachment, setup, &[]).is_empty());
    }
}

#[test]
fn endpoint_zero_size_stays_with_its_attachment_across_descriptor_reads() {
    let mut attachments = ControlAttachments::new();
    let mut low = attachments.attach().unwrap();
    let mut high = attachments.attach().unwrap();
    let mut low_device = DEVICE;
    low_device[7] = 8;

    let request = SetupPacket::read_device_prefix();
    let (low_prefix, mut low_wait) = low.begin(request).unwrap();
    let (high_prefix, mut high_wait) = high.begin(request).unwrap();
    assert_eq!(
        high_wait.complete(low_prefix, ControlStatus::Success, &low_device[..8]),
        Err(ControlReplyError::Identity),
    );
    let high_read = DeviceRead::from_prefix_reply(
        high_wait.complete(high_prefix, ControlStatus::Success, &DEVICE[..8]).unwrap(),
    ).unwrap();
    let low_read = DeviceRead::from_prefix_reply(
        low_wait.complete(low_prefix, ControlStatus::Success, &low_device[..8]).unwrap(),
    ).unwrap();

    assert_eq!(high_read.usb2_ep0_max_packet(Usb2Speed::High), NonZeroU8::new(64));
    assert_eq!(low_read.usb2_ep0_max_packet(Usb2Speed::Low), NonZeroU8::new(8));
    assert_eq!(high_read.usb2_ep0_max_packet(Usb2Speed::Low), None);
    assert_eq!(low_read.usb2_ep0_max_packet(Usb2Speed::High), None);

    let (low_full, mut low_wait) = low.begin(low_read.request()).unwrap();
    let (high_full, mut high_wait) = high.begin(high_read.request()).unwrap();
    assert_eq!(
        low_wait.complete(high_full, ControlStatus::Success, &DEVICE),
        Err(ControlReplyError::Identity),
    );
    let high_reply = high_wait.complete(high_full, ControlStatus::Success, &DEVICE).unwrap();
    assert!(high_read.finish(high_reply).unwrap().header_request(0).is_some());
    let low_reply = low_wait.complete(low_full, ControlStatus::Success, &low_device).unwrap();
    assert!(low_read.finish(low_reply).unwrap().header_request(0).is_some());
}

#[test]
fn a_changed_ep0_prefix_requires_a_new_descriptor_sequence() {
    let mut devices = ControlAttachments::new();
    let mut first = devices.attach().unwrap();
    let mut independent = devices.attach().unwrap();
    let mut an_initial_device = DEVICE;
    an_initial_device[7] = 16;
    let mut a_replacement_device = DEVICE;
    a_replacement_device[7] = 32;
    a_replacement_device[17] = 1;
    let prefix = SetupPacket::read_device_prefix();
    let initial = DeviceRead::from_prefix_reply(complete(
        &mut first, prefix, &an_initial_device[..8],
    )).unwrap();
    let other = DeviceRead::from_prefix_reply(complete(
        &mut independent, prefix, &DEVICE[..8],
    )).unwrap();
    assert_eq!(initial.usb2_ep0_max_packet(Usb2Speed::Full), NonZeroU8::new(16));

    let (old_id, mut old_full) = first.begin(initial.request()).unwrap();
    let (other_id, mut other_full) = independent.begin(other.request()).unwrap();
    let mismatching = old_full.complete(
        old_id, ControlStatus::Success, &a_replacement_device,
    ).unwrap();
    assert_eq!(initial.finish(mismatching), Err(DeviceReadError::PrefixMismatch));
    assert_eq!(old_full.complete(old_id, ControlStatus::Success, &an_initial_device),
        Err(ControlReplyError::AlreadyCompleted));

    // A fresh attachment cannot accept a delayed response from the old
    // sequence. The unrelated attachment can still finish normally.
    let mut replacement = devices.attach().unwrap();
    let confirmed_other = other.finish(
        other_full.complete(other_id, ControlStatus::Success, &DEVICE).unwrap(),
    ).unwrap();
    assert!(confirmed_other.header_request(1).is_some());
    let read = DeviceRead::from_prefix_reply(complete(
        &mut replacement, prefix, &a_replacement_device[..8],
    )).unwrap();
    assert_eq!(read.usb2_ep0_max_packet(Usb2Speed::Full), NonZeroU8::new(32));
    let (id, mut full) = replacement.begin(read.request()).unwrap();
    assert_eq!(
        full.complete(old_id, ControlStatus::Success, &an_initial_device),
        Err(ControlReplyError::Identity),
    );
    let fresh = read.finish(
        full.complete(id, ControlStatus::Success, &a_replacement_device).unwrap(),
    ).unwrap();
    assert!(fresh.header_request(0).is_some());
    assert!(fresh.header_request(1).is_none());
}

#[test]
fn late_configuration_result_cannot_satisfy_the_next_ordinal_on_the_same_attachment() {
    let mut sequence = ControlAttachments::new().attach().unwrap();
    let start = DeviceRead::from_prefix_reply(complete(
        &mut sequence, SetupPacket::read_device_prefix(), &DEVICE[..8],
    )).unwrap();
    let configs = start.finish(complete(&mut sequence, start.request(), &DEVICE)).unwrap();
    let first = ConfigurationRead::from_header_reply(0, complete(
        &mut sequence, configs.header_request(0).unwrap(), &KEYBOARD[..9],
    )).unwrap();
    let (old_id, mut old) = sequence.begin(first.request()).unwrap();
    let target = first.finish(old.complete(old_id, ControlStatus::Success, &KEYBOARD).unwrap())
        .unwrap().unwrap();
    assert_eq!((target.configuration_value, target.endpoint_address), (7, 0x83));

    // The first transfer has ended. A delayed event must not complete the
    // next request; both fixed descriptors deliberately have equal length.
    let mut second = KEYBOARD;
    second[5] = 12;
    second[29] = 0x84;
    let next = ConfigurationRead::from_header_reply(1, complete(
        &mut sequence, configs.header_request(1).unwrap(), &second[..9],
    )).unwrap();
    assert_eq!(next.request().to_bytes(), [0x80, 6, 1, 2, 0, 0, 34, 0]);
    let (next_id, mut pending) = sequence.begin(next.request()).unwrap();
    assert_ne!(old_id, next_id);
    assert_eq!(
        pending.complete(old_id, ControlStatus::Success, &KEYBOARD),
        Err(ControlReplyError::Identity),
    );
    let target = next.finish(pending.complete(next_id, ControlStatus::Success, &second).unwrap())
        .unwrap().unwrap();
    assert_eq!((target.configuration_value, target.endpoint_address), (12, 0x84));
    assert_eq!(
        pending.complete(next_id, ControlStatus::Success, &second),
        Err(ControlReplyError::AlreadyCompleted),
    );
    assert_eq!(
        SetupPacket::set_configuration(NonZeroU8::new(target.configuration_value).unwrap())
            .to_bytes(),
        [0, 9, 12, 0, 0, 0, 0, 0],
    );
}
