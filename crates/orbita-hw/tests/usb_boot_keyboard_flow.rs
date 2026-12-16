//! Host integration of the descriptor, EP0 and Boot Protocol contracts.
//!
//! All responses are fixed, ordinary fixture bytes. No transport or device
//! is opened, configured, or polled.

use core::num::NonZeroU8;
use orbita_hw::usb_control::{
    ConfigurationRead, ControlAttachments, ControlReplyError, ControlSequence, ControlStatus,
    DataStage, DeviceRead,
    SetupPacket,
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
