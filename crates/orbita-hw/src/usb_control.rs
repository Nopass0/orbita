//! Wire-format endpoint-zero requests for a USB Boot Keyboard.
//!
//! This owns only setup bytes. It does not enumerate, submit transfers,
//! select controller slots, program DMA or deliver input.

use core::num::NonZeroU8;

use crate::usb_config::{CONFIG_HEADER_LEN, ConfigurationHeader};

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usb_config::{ConfigError, configuration_header, select_boot_keyboard};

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
}
