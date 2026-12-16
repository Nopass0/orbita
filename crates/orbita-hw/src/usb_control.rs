//! Wire-format endpoint-zero requests for a USB Boot Keyboard.
//!
//! This owns only setup bytes. It does not enumerate, submit transfers,
//! select controller slots, program DMA or deliver input.

use core::num::{NonZeroU8, NonZeroU32, NonZeroU64};

use crate::usb_config::{
    BootKeyboardInterface, CONFIG_HEADER_LEN, ConfigError, ConfigurationHeader,
    configuration_header, select_boot_keyboard,
};

/// The data stage expected by one of the supported control requests.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DataStage {
    /// No data stage; the transfer still needs its status stage.
    None,
    /// Device-to-host data, up to the requested byte count.
    In(u16),
}

/// Exactly eight USB setup bytes, with all 16-bit fields little-endian.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SetupPacket([u8; 8]);

impl SetupPacket {
    /// Encodes `kind: u8`, `request: u8`, `value: u16`, `index: u16`
    /// and `length: u16` into the checked module's fixed packet layout.
    const fn new(kind: u8, request: u8, value: u16, index: u16, length: u16) -> Self {
        let value = value.to_le_bytes();
        let index = index.to_le_bytes();
        let length = length.to_le_bytes();
        Self([kind, request, value[0], value[1], index[0], index[1], length[0], length[1]])
    }

    /// Returns a request for the first eight bytes of the device descriptor.
    /// These include the endpoint-zero packet-size field; interpreting it
    /// is the transport's responsibility and depends on speed.
    pub const fn read_device_prefix() -> Self {
        Self::new(0x80, 6, 0x0100, 0, 8)
    }

    /// Returns a request for the full 18-byte USB device descriptor.
    pub const fn read_device() -> Self {
        Self::new(0x80, 6, 0x0100, 0, 18)
    }

    /// Returns a request for the leading nine bytes of descriptor `index: u8`.
    /// The caller obtains valid indices from the device descriptor.
    pub const fn read_configuration_header(index: u8) -> Self {
        Self::new(0x80, 6, 0x0200 | index as u16, 0, CONFIG_HEADER_LEN as u16)
    }

    /// Returns a bounded second read for descriptor `index: u8`, sized by
    /// `header: ConfigurationHeader` from the first response at that same index.
    /// The transport still must validate the complete reply before using it.
    ///
    /// ```
    /// use orbita_hw::{usb_config::configuration_header, usb_control::{DataStage, SetupPacket}};
    /// let header = configuration_header(&[9, 2, 0x21, 0, 1, 3, 0, 128, 50]).unwrap();
    /// let request = SetupPacket::read_configuration(0, header);
    /// assert_eq!(request.data_stage(), DataStage::In(33));
    /// ```
    pub const fn read_configuration(index: u8, header: ConfigurationHeader) -> Self {
        Self::new(0x80, 6, 0x0200 | index as u16, 0, header.total_length())
    }

    /// Returns a standard no-data request to select `value: NonZeroU8`.
    /// Pass the descriptor's configuration value, not its ordinal.
    pub const fn set_configuration(value: NonZeroU8) -> Self {
        Self::new(0x00, 9, value.get() as u16, 0, 0)
    }

    /// Returns the HID class request to enable Boot Protocol on `interface: u8`.
    /// Use only after selecting a validated HID Boot keyboard interface.
    pub const fn set_boot_protocol(interface: u8) -> Self {
        Self::new(0x21, 0x0b, 0, interface as u16, 0)
    }

    /// Returns exactly eight setup bytes for the transport's setup stage.
    pub const fn to_bytes(self) -> [u8; 8] {
        self.0
    }

    /// Returns the data stage for this request, excluding the status stage.
    pub const fn data_stage(self) -> DataStage {
        match u16::from_le_bytes([self.0[6], self.0[7]]) {
            0 => DataStage::None,
            length => DataStage::In(length),
        }
    }
}

/// Software identity for one outstanding control operation. The future
/// transport must keep it with the submitted operation. It comes from an
/// attachment's [ControlSequence]. This is not a wire field,
/// controller slot, USB address, cancellation, or proof of completion.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ControlIdentity {
    attachment: NonZeroU64,
    sequence: NonZeroU32,
}

impl ControlIdentity {
    const fn new(attachment: NonZeroU64, sequence: NonZeroU32) -> Self {
        Self { attachment, sequence }
    }
}

/// Monotonic allocator for attachments managed by one USB host service.
///
/// Keep one instance across its controllers and reconnects, not one per slot.
/// Do not reset it while earlier submissions can still be observed. This
/// allocator does not prove physical connection or authorize controller I/O.
#[derive(Debug)]
pub struct ControlAttachments {
    next: Option<NonZeroU64>,
}

impl ControlAttachments {
    /// Create the allocator before this host service starts accepting devices.
    pub const fn new() -> Self {
        Self { next: Some(NonZeroU64::MIN) }
    }

    /// Open a software sequence for one newly attached device.
    ///
    /// Each call consumes an epoch even if the sequence is never used. Once
    /// exhausted, returns `None` permanently instead of reusing an epoch.
    ///
    /// ```
    /// use orbita_hw::usb_control::{ControlAttachments, SetupPacket};
    /// let mut attachments = ControlAttachments::new();
    /// let mut first = attachments.attach().unwrap();
    /// let mut second = attachments.attach().unwrap();
    /// let request = SetupPacket::read_device_prefix();
    /// let (a, _) = first.begin(request).unwrap();
    /// let (b, _) = second.begin(request).unwrap();
    /// assert_ne!(a, b);
    /// ```
    pub fn attach(&mut self) -> Option<ControlSequence> {
        let epoch = self.next?;
        self.next = epoch.checked_add(1);
        Some(ControlSequence::new(epoch))
    }
}

impl Default for ControlAttachments {
    fn default() -> Self { Self::new() }
}

/// Single software counter for requests during one attachment.
#[derive(Debug)]
pub struct ControlSequence {
    attachment: NonZeroU64,
    next: Option<NonZeroU32>,
}

impl ControlSequence {
    /// Start at sequence 1. The future host must create exactly one counter
    /// for each fresh attachment epoch and never reuse an old epoch. If one
    /// service owns allocation, prefer [ControlAttachments::attach].
    pub const fn new(attachment: NonZeroU64) -> Self {
        Self { attachment, next: Some(NonZeroU32::MIN) }
    }

    /// Reserve one sequence and return an opaque identity and its pending guard.
    ///
    /// The caller keeps the identity with the actual submission. A failed or
    /// abandoned reservation is not returned to the counter. After the maximum
    /// sequence is reserved, later requests return `None` without wrapping.
    /// This function does not submit to a controller or change its state.
    pub fn begin(&mut self, setup: SetupPacket) -> Option<(ControlIdentity, PendingControl)> {
        let sequence = self.next?;
        self.next = sequence.checked_add(1);
        let identity = ControlIdentity::new(self.attachment, sequence);
        Some((identity, PendingControl::new(identity, setup)))
    }
}

/// Request and software identity awaiting at most one matching terminal result.
#[derive(Debug)]
pub struct PendingControl {
    identity: ControlIdentity,
    setup: Option<SetupPacket>,
}

/// Transport result reported by the future host integration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ControlStatus {
    /// The host verified successful completion of the status stage.
    Success,
    /// The host reported a terminal transport failure.
    Failed,
}

/// Why a completion did not supply accepted data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ControlReplyError {
    /// The observation belongs to another attachment or request.
    Identity,
    /// A matching terminal result was already handled.
    AlreadyCompleted,
    /// The host reported a terminal transport failure.
    Status,
    /// The observation carried bytes beyond the request's expected data stage.
    DataLength,
}

impl PendingControl {
    const fn new(identity: ControlIdentity, setup: SetupPacket) -> Self {
        Self { identity, setup: Some(setup) }
    }

    /// Handles one matching terminal result. An unrelated observation leaves
    /// the request pending. Matching failure or excess data also consumes it;
    /// a retry must use a fresh identity.
    ///
    /// Short successful IN data is accepted here; its parser decides whether
    /// it suffices. The caller owns the status and bytes; this is not a
    /// hardware acknowledgment or transfer submission.
    ///
    /// ```
    /// use core::num::NonZeroU64;
    /// use orbita_hw::usb_control::{ControlReplyError, ControlSequence, ControlStatus, SetupPacket};
    /// let mut control = ControlSequence::new(NonZeroU64::MIN);
    /// let (identity, mut pending) = control.begin(SetupPacket::read_device_prefix()).unwrap();
    /// assert_eq!(pending.complete(identity, ControlStatus::Success, &[1; 8]).unwrap(), &[1; 8]);
    /// assert_eq!(pending.complete(identity, ControlStatus::Success, &[1; 8]),
    ///            Err(ControlReplyError::AlreadyCompleted));
    /// ```
    pub fn complete<'a>(
        &mut self,
        observed: ControlIdentity,
        status: ControlStatus,
        bytes: &'a [u8],
    ) -> Result<&'a [u8], ControlReplyError> {
        if observed != self.identity {
            return Err(ControlReplyError::Identity);
        }
        let setup = self.setup.take().ok_or(ControlReplyError::AlreadyCompleted)?;
        if status != ControlStatus::Success {
            return Err(ControlReplyError::Status);
        }
        let maximum = match setup.data_stage() {
            DataStage::None => 0,
            DataStage::In(length) => usize::from(length),
        };
        if bytes.len() > maximum {
            return Err(ControlReplyError::DataLength);
        }
        Ok(bytes)
    }
}

const DEVICE_PREFIX_LEN: usize = 8;
const DEVICE_DESCRIPTOR_LEN: usize = 18;

/// First reply in a two-stage device-descriptor read. It owns only the bytes,
/// not a device handle. The transport must correlate replies to one attachment.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DeviceRead([u8; DEVICE_PREFIX_LEN]);

/// USB 2.0 signalling speed reported by the port/transport, not by the
/// device's USB specification version field.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Usb2Speed {
    /// Low-speed signalling.
    Low,
    /// Full-speed signalling.
    Full,
    /// High-speed signalling.
    High,
}

/// Why a device descriptor sequence was rejected.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeviceReadError {
    /// The reply was not the exact requested byte count.
    ReplyLength,
    /// The initial header did not describe an 18-byte device descriptor.
    Header,
    /// The complete reply did not repeat the original prefix.
    PrefixMismatch,
    /// No configuration descriptor is advertised.
    NoConfigurations,
}

/// Only the validated count needed to select an in-range descriptor ordinal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DeviceConfigurations(NonZeroU8);

impl DeviceRead {
    /// Accepts exactly the eight bytes returned for `read_device_prefix`.
    pub fn from_prefix_reply(reply: &[u8]) -> Result<Self, DeviceReadError> {
        let prefix: [u8; DEVICE_PREFIX_LEN] =
            reply.try_into().map_err(|_| DeviceReadError::ReplyLength)?;
        if prefix[0] != DEVICE_DESCRIPTOR_LEN as u8 || prefix[1] != 1 {
            return Err(DeviceReadError::Header);
        }
        Ok(Self(prefix))
    }

    /// Returns the raw EP0 packet-size field without assuming a bus speed.
    pub const fn raw_ep0_packet_size(self) -> u8 { self.0[7] }

    /// Validates the endpoint-zero maximum packet size in bytes for the
    /// observed USB 2.0 speed (USB 2.0 §5.5.3 and table 9-8).
    ///
    /// Returns `None` for a size inconsistent with that speed. This neither
    /// guesses the speed nor handles the SuperSpeed exponent encoding.
    /// The caller must check this before using the size in a transport.
    pub const fn usb2_ep0_max_packet(self, speed: Usb2Speed) -> Option<NonZeroU8> {
        let size = self.raw_ep0_packet_size();
        let valid = match speed {
            Usb2Speed::Low => size == 8,
            Usb2Speed::Full => matches!(size, 8 | 16 | 32 | 64),
            Usb2Speed::High => size == 64,
        };
        if valid { NonZeroU8::new(size) } else { None }
    }

    /// Returns the standard second request for the full device descriptor.
    pub const fn request(self) -> SetupPacket { SetupPacket::read_device() }

    /// Requires the complete 18 bytes and the unchanged eight-byte prefix.
    /// Returns only the nonzero number of configurations; no device settings change.
    pub fn finish(self, reply: &[u8]) -> Result<DeviceConfigurations, DeviceReadError> {
        if reply.len() != DEVICE_DESCRIPTOR_LEN {
            return Err(DeviceReadError::ReplyLength);
        }
        if !reply.starts_with(&self.0) {
            return Err(DeviceReadError::PrefixMismatch);
        }
        NonZeroU8::new(reply[17]).map(DeviceConfigurations)
            .ok_or(DeviceReadError::NoConfigurations)
    }
}

impl DeviceConfigurations {
    /// Returns a header request only if the zero-based ordinal is advertised.
    ///
    /// ```
    /// use orbita_hw::usb_control::DeviceRead;
    /// let bytes = [18, 1, 0, 2, 0, 0, 0, 64, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
    /// let device = DeviceRead::from_prefix_reply(&bytes[..8]).unwrap()
    ///     .finish(&bytes).unwrap();
    /// assert!(device.header_request(0).is_some());
    /// assert!(device.header_request(1).is_none());
    /// ```
    pub const fn header_request(self, index: u8) -> Option<SetupPacket> {
        if index < self.0.get() { Some(SetupPacket::read_configuration_header(index)) }
        else { None }
    }
}

/// A two-stage configuration read tied to one descriptor ordinal and prefix.
///
/// This value retains no device handle or response buffer. The caller still
/// pairs each successful reply with its control transfer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ConfigurationRead {
    index: u8,
    prefix: [u8; CONFIG_HEADER_LEN],
    header: ConfigurationHeader,
}

/// Why a two-stage configuration response could not be used.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConfigurationReadError {
    /// The returned byte count differs from the requested count.
    ReplyLength,
    /// The second response does not repeat the complete first header.
    HeaderMismatch,
    /// The USB configuration descriptor did not validate.
    Descriptor(ConfigError),
}

impl ConfigurationRead {
    /// Validates the exact nine-byte reply to the first request at `index`.
    /// Returns a length error if the reply is short or has trailing bytes.
    pub fn from_header_reply(index: u8, reply: &[u8]) -> Result<Self, ConfigurationReadError> {
        let prefix: [u8; CONFIG_HEADER_LEN] = reply
            .try_into()
            .map_err(|_| ConfigurationReadError::ReplyLength)?;
        let header = configuration_header(&prefix).map_err(ConfigurationReadError::Descriptor)?;
        Ok(Self { index, prefix, header })
    }

    /// Returns the second request, retaining the same ordinal and checked length.
    pub const fn request(self) -> SetupPacket {
        SetupPacket::read_configuration(self.index, self.header)
    }

    /// Checks the exact byte count and all nine header bytes before selection.
    /// Returns `Ok(None)` if a valid configuration has no usable boot keyboard.
    ///
    /// ```
    /// use orbita_hw::usb_control::{ConfigurationRead, DataStage};
    /// let bytes = [9, 2, 25, 0, 1, 3, 0, 128, 50,
    ///              9, 4, 0, 0, 1, 3, 1, 1, 0, 7, 5, 129, 3, 8, 0, 10];
    /// let read = ConfigurationRead::from_header_reply(2, &bytes[..9]).unwrap();
    /// assert_eq!(read.request().data_stage(), DataStage::In(25));
    /// assert_eq!(read.finish(&bytes).unwrap().unwrap().configuration_value, 3);
    /// ```
    pub fn finish(self, reply: &[u8]) -> Result<Option<BootKeyboardInterface>, ConfigurationReadError> {
        if reply.len() != usize::from(self.header.total_length()) {
            return Err(ConfigurationReadError::ReplyLength);
        }
        if !reply.starts_with(&self.prefix) {
            return Err(ConfigurationReadError::HeaderMismatch);
        }
        select_boot_keyboard(reply).map_err(ConfigurationReadError::Descriptor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEVICE: [u8; DEVICE_DESCRIPTOR_LEN] =
        [18, 1, 0, 2, 0, 0, 0, 64, 0, 0, 0, 0, 1, 0, 0, 0, 0, 2];

    #[test]
    fn attachment_counter_never_reuses_an_abandoned_reservation_or_wraps() {
        let mut sequence = ControlSequence::new(NonZeroU64::MIN);
        let request = SetupPacket::read_device_prefix();
        let (abandoned, _) = sequence.begin(request).unwrap();
        let (second, mut waiting) = sequence.begin(request).unwrap();
        assert_eq!(abandoned.sequence.get(), 1);
        assert_eq!(second.sequence.get(), 2);
        assert_eq!(waiting.complete(abandoned, ControlStatus::Failed, &[]),
            Err(ControlReplyError::Identity));
        assert_eq!(waiting.complete(second, ControlStatus::Success, &DEVICE[..8]),
            Ok(&DEVICE[..8]));

        sequence.next = Some(NonZeroU32::MAX);
        let (last, _) = sequence.begin(request).unwrap();
        assert_eq!(last.sequence, NonZeroU32::MAX);
        assert!(sequence.begin(request).is_none());
        assert!(sequence.begin(request).is_none());
    }

    #[test]
    fn newly_attached_counter_keeps_old_operations_distinct() {
        let request = SetupPacket::set_boot_protocol(0);
        let mut old = ControlSequence::new(NonZeroU64::MIN);
        let mut replacement = ControlSequence::new(NonZeroU64::new(2).unwrap());
        let (stale, _) = old.begin(request).unwrap();
        let (current, mut pending) = replacement.begin(request).unwrap();
        assert_eq!(stale.sequence, current.sequence);
        assert_ne!(stale, current);
        assert_eq!(pending.complete(stale, ControlStatus::Success, &[]),
            Err(ControlReplyError::Identity));
        assert_eq!(pending.complete(current, ControlStatus::Success, &[]), Ok([].as_slice()));
    }

    #[test]
    fn only_matching_attachment_and_request_consume_a_terminal_result() {
        let identity = |epoch, sequence| ControlIdentity::new(
            NonZeroU64::new(epoch).unwrap(), NonZeroU32::new(sequence).unwrap(),
        );
        let expected = identity(6, 2);
        let mut pending = PendingControl::new(expected, SetupPacket::read_device_prefix());
        assert_eq!(pending.complete(identity(5, 2), ControlStatus::Success, &DEVICE[..8]),
            Err(ControlReplyError::Identity));
        assert_eq!(pending.complete(identity(6, 1), ControlStatus::Failed, &[]),
            Err(ControlReplyError::Identity));
        let short = pending.complete(expected, ControlStatus::Success, &DEVICE[..7]).unwrap();
        assert_eq!(DeviceRead::from_prefix_reply(short), Err(DeviceReadError::ReplyLength));
        assert_eq!(pending.complete(expected, ControlStatus::Success, &DEVICE[..8]),
            Err(ControlReplyError::AlreadyCompleted));
    }

    #[test]
    fn matching_failure_or_overlong_data_consumes_that_request() {
        let expected = ControlIdentity::new(NonZeroU64::MIN, NonZeroU32::MIN);
        for (status, error) in [
            (ControlStatus::Failed, ControlReplyError::Status),
            (ControlStatus::Success, ControlReplyError::DataLength),
        ] {
            let mut pending = PendingControl::new(expected, SetupPacket::read_device_prefix());
            assert_eq!(pending.complete(expected, status, &DEVICE[..9]), Err(error));
            assert_eq!(pending.complete(expected, ControlStatus::Success, &DEVICE[..8]),
                Err(ControlReplyError::AlreadyCompleted));
        }
    }

    #[test]
    fn a_request_without_data_accepts_only_empty_matching_reply() {
        let first = ControlIdentity::new(NonZeroU64::MIN, NonZeroU32::MIN);
        let retry = ControlIdentity::new(NonZeroU64::MIN, NonZeroU32::new(2).unwrap());
        let request = SetupPacket::set_boot_protocol(0);
        let mut pending = PendingControl::new(first, request);
        assert_eq!(pending.complete(first, ControlStatus::Success, &[0]),
            Err(ControlReplyError::DataLength));
        let mut pending = PendingControl::new(retry, request);
        assert_eq!(pending.complete(first, ControlStatus::Success, &[]),
            Err(ControlReplyError::Identity));
        assert_eq!(pending.complete(retry, ControlStatus::Success, &[]), Ok([].as_slice()));
    }

    #[test]
    fn device_sequence_bounds_configuration_ordinals_before_the_first_header_request() {
        let prefix = DeviceRead::from_prefix_reply(&DEVICE[..8]).unwrap();
        assert_eq!(prefix.raw_ep0_packet_size(), 64);
        assert_eq!(prefix.request().data_stage(), DataStage::In(18));
        let all = prefix.finish(&DEVICE).unwrap();
        for index in [0, 1] {
            assert_eq!(all.header_request(index).unwrap().to_bytes(), [0x80, 6, index, 2, 0, 0, 9, 0]);
        }
        assert_eq!(all.header_request(2), None);
        assert_eq!(all.header_request(u8::MAX), None);
    }

    #[test]
    fn usb2_ep0_validates_all_size_bytes_at_each_speed() {
        for (speed, expected) in [
            (Usb2Speed::Low, &[8][..]),
            (Usb2Speed::Full, &[8, 16, 32, 64][..]),
            (Usb2Speed::High, &[64][..]),
        ] {
            for raw in 0..=u8::MAX {
                let mut reply = DEVICE;
                reply[7] = raw;
                let prefix = DeviceRead::from_prefix_reply(&reply[..8]).unwrap();
                // The descriptor still says bcdUSB=0x0200 at every speed.
                assert_eq!(prefix.raw_ep0_packet_size(), raw);
                let want = expected.contains(&raw).then_some(raw);
                assert_eq!(
                    prefix.usb2_ep0_max_packet(speed).map(NonZeroU8::get), want,
                    "{speed:?} with size byte {raw}",
                );
            }
        }
    }

    #[test]
    fn rejects_changed_device_prefix_and_nonexact_replies_without_producing_configuration_requests() {
        use DeviceReadError::{Header, NoConfigurations, PrefixMismatch, ReplyLength};
        assert_eq!(DeviceRead::from_prefix_reply(&DEVICE[..7]), Err(ReplyLength));
        assert_eq!(DeviceRead::from_prefix_reply(&DEVICE[..9]), Err(ReplyLength));
        let prefix = DeviceRead::from_prefix_reply(&DEVICE[..8]).unwrap();
        let mut other = DEVICE;
        other[1] = 2;
        assert_eq!(DeviceRead::from_prefix_reply(&other[..8]), Err(Header));
        other[1] = 1;
        other[7] = 8;
        assert_eq!(prefix.finish(&other), Err(PrefixMismatch));
        assert_eq!(prefix.finish(&DEVICE[..17]), Err(ReplyLength));
        assert_eq!(prefix.finish(&[0; 19]), Err(ReplyLength));
        other = DEVICE;
        other[17] = 0;
        assert_eq!(prefix.finish(&other), Err(NoConfigurations));
    }

    #[test]
    fn encodes_wire_requests_without_confusing_ordinals_and_values() {
        let header = configuration_header(&[9, 2, 0x34, 0x02, 1, 7, 0, 128, 50]).unwrap();
        assert_eq!(SetupPacket::read_device_prefix().to_bytes(), [0x80, 6, 0, 1, 0, 0, 8, 0]);
        assert_eq!(SetupPacket::read_device().to_bytes(), [0x80, 6, 0, 1, 0, 0, 18, 0]);
        assert_eq!(SetupPacket::read_configuration_header(2).to_bytes(), [0x80, 6, 2, 2, 0, 0, 9, 0]);
        assert_eq!(SetupPacket::read_configuration(2, header).to_bytes(), [0x80, 6, 2, 2, 0, 0, 0x34, 2]);
        let set = SetupPacket::set_configuration(header.configuration_value());
        assert_eq!(set.to_bytes(), [0, 9, 7, 0, 0, 0, 0, 0]);
        assert_eq!(set.data_stage(), DataStage::None);
        assert_eq!(SetupPacket::set_boot_protocol(4).to_bytes(), [0x21, 11, 0, 0, 4, 0, 0, 0]);
        assert_eq!(SetupPacket::set_boot_protocol(4).data_stage(), DataStage::None);
    }

    #[test]
    fn only_valid_bounded_headers_can_size_the_second_read() {
        let valid = [9, 2, 0, 0x10, 1, 7, 0, 128, 50];
        assert_eq!(SetupPacket::read_configuration(0, configuration_header(&valid).unwrap()).data_stage(), DataStage::In(4096));
        assert_eq!(select_boot_keyboard(&valid), Err(ConfigError::TotalLength));
        assert_eq!(configuration_header(&valid[..8]), Err(ConfigError::Header));
        for total in [0u16, 8, 4097, u16::MAX] {
            let mut bytes = valid;
            bytes[2..4].copy_from_slice(&total.to_le_bytes());
            assert_eq!(configuration_header(&bytes), Err(ConfigError::TotalLength));
        }
        let mut zero = valid;
        zero[5] = 0;
        assert_eq!(configuration_header(&zero), Err(ConfigError::Header));
    }

    const KEYBOARD: [u8; 25] = [
        9, 2, 25, 0, 1, 7, 0, 128, 50,
        9, 4, 0, 0, 1, 3, 1, 1, 0, 7, 5, 129, 3, 8, 0, 10,
    ];

    #[test]
    fn keeps_ordinal_and_configuration_value_distinct_between_replies() {
        let read = ConfigurationRead::from_header_reply(2, &KEYBOARD[..9]).unwrap();
        assert_eq!(read.request().to_bytes(), [0x80, 6, 2, 2, 0, 0, 25, 0]);
        let chosen = read.finish(&KEYBOARD).unwrap().unwrap();
        assert_eq!(chosen.configuration_value, 7);
        assert_eq!(chosen.endpoint_address, 0x81);
        let mut non_keyboard = KEYBOARD;
        non_keyboard[16] = 2;
        assert_eq!(read.finish(&non_keyboard), Ok(None));
    }

    #[test]
    fn requires_exact_lengths_and_the_same_complete_header() {
        use ConfigurationReadError::{HeaderMismatch, ReplyLength};
        for reply in [&KEYBOARD[..8], &KEYBOARD[..10]] {
            assert_eq!(ConfigurationRead::from_header_reply(2, reply), Err(ReplyLength));
        }
        let read = ConfigurationRead::from_header_reply(2, &KEYBOARD[..9]).unwrap();
        assert_eq!(read.finish(&KEYBOARD[..24]), Err(ReplyLength));
        let mut long = [0; 26];
        long[..25].copy_from_slice(&KEYBOARD);
        assert_eq!(read.finish(&long), Err(ReplyLength));
        for i in 0..9 {
            let mut other = KEYBOARD;
            other[i] ^= 1;
            assert_eq!(read.finish(&other), Err(HeaderMismatch));
        }
        let mut bad_tail = KEYBOARD;
        bad_tail[18] = 8;
        assert_eq!(read.finish(&bad_tail), Err(ConfigurationReadError::Descriptor(ConfigError::DescriptorLength)));
    }

}


#[cfg(test)]
mod attachment_tests {
    use super::*;

    #[test]
    fn two_slots_and_reconnect_use_distinct_epochs() {
        let mut service = ControlAttachments::new();
        let mut slot_a = service.attach().unwrap();
        let mut slot_b = service.attach().unwrap();
        let request = SetupPacket::read_device_prefix();
        let (a, _) = slot_a.begin(request).unwrap();
        let (b, _) = slot_b.begin(request).unwrap();
        assert_eq!((a.sequence, b.sequence), (NonZeroU32::MIN, NonZeroU32::MIN));
        let mut reconnected = service.attach().unwrap();
        let (c, mut pending) = reconnected.begin(request).unwrap();
        assert_ne!(a, b);
        assert_ne!(b, c);
        assert_ne!(a, c);
        assert_eq!(pending.complete(a, ControlStatus::Success, &[]), Err(ControlReplyError::Identity));
        assert_eq!(pending.complete(c, ControlStatus::Success, &[1, 2]), Ok(&[1, 2][..]));
    }

    #[test]
    fn abandoned_epoch_is_not_returned_and_exhaustion_is_permanent() {
        let mut service = ControlAttachments { next: NonZeroU64::new(u64::MAX - 1) };
        let abandoned = service.attach().unwrap();
        assert_eq!(abandoned.attachment.get(), u64::MAX - 1);
        let mut last = service.attach().unwrap();
        assert_eq!(last.begin(SetupPacket::read_device_prefix()).unwrap().0.attachment.get(), u64::MAX);
        assert!(service.attach().is_none());
        assert!(service.attach().is_none());
    }
}
