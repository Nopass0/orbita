//! Bounded software selection of USB HID Boot Keyboard interfaces.
//!
//! Reads descriptors only. Does not enumerate a device or program hardware.

use core::num::NonZeroU8;

pub(crate) const CONFIG_HEADER_LEN: usize = 9;

/// Policy limit for a complete configuration snapshot, in bytes.
pub const MAX_CONFIG_BYTES: usize = 4096;

/// Standard descriptor values a transport needs to configure a boot keyboard.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BootKeyboardInterface {
    /// Configuration value, not the ordinal.
    pub configuration_value: u8,
    /// Interface number; only alternate setting zero is considered.
    pub interface_number: u8,
    /// Interrupt IN endpoint address including the direction bit.
    pub endpoint_address: u8,
    /// Maximum packet size in bytes, excluding transaction multipliers.
    pub max_packet_size: u16,
    /// Raw polling interval; units are determined by bus speed.
    pub interval: u8,
}

/// Structural error in the configuration descriptor snapshot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConfigError {
    /// Missing or invalid leading configuration descriptor.
    Header,
    /// Declared total length disagrees with the buffer or exceeds the limit.
    TotalLength,
    /// A descriptor is too short or overruns the buffer.
    DescriptorLength,
    /// An endpoint has no interface or the declared endpoint count is wrong.
    EndpointCount,
    /// The alternate-zero interfaces do not match the declared index set.
    InterfaceCount,
}

/// Validated leading descriptor for a bounded configuration read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ConfigurationHeader {
    total: u16,
    interfaces: u8,
    value: NonZeroU8,
}

impl ConfigurationHeader {
    /// Returns the total byte count for the second control request.
    pub const fn total_length(self) -> u16 { self.total }

    /// Returns the nonzero value used by `SET_CONFIGURATION`, not its index.
    pub const fn configuration_value(self) -> NonZeroU8 { self.value }
}

/// Validates `bytes: &[u8]` as a complete nine-byte header or the prefix of
/// a larger response. Returns the bounded total length and selection value.
/// Returns [`ConfigError::Header`] for a missing or invalid header,
/// [`ConfigError::TotalLength`] for a total outside 9–4096 bytes, or
/// [`ConfigError::InterfaceCount`] for an empty interface set.
/// This does not validate or require the remainder of the descriptor list.
///
/// ```
/// use orbita_hw::usb_config::configuration_header;
/// let header = configuration_header(&[9, 2, 0x21, 0, 1, 3, 0, 128, 50]).unwrap();
/// assert_eq!(header.total_length(), 33);
/// assert_eq!(header.configuration_value().get(), 3);
/// ```
pub fn configuration_header(bytes: &[u8]) -> Result<ConfigurationHeader, ConfigError> {
    if bytes.len() < CONFIG_HEADER_LEN || usize::from(bytes[0]) != CONFIG_HEADER_LEN || bytes[1] != 2 {
        return Err(ConfigError::Header);
    }
    let value = NonZeroU8::new(bytes[5]).ok_or(ConfigError::Header)?;
    let total = u16::from_le_bytes([bytes[2], bytes[3]]);
    if !(CONFIG_HEADER_LEN..=MAX_CONFIG_BYTES).contains(&usize::from(total)) {
        return Err(ConfigError::TotalLength);
    }
    let interfaces = bytes[4];
    if interfaces == 0 {
        return Err(ConfigError::InterfaceCount);
    }
    Ok(ConfigurationHeader { total, interfaces, value })
}

struct Interface {
    number: u8,
    keyboard: bool,
    declared: u8,
    visited: u8,
    input: Option<(u8, u16, u8)>,
}

impl Interface {
    /// Validates the declared endpoint count, then applies the configuration
    /// value to the chosen endpoint. Returns None if no endpoint was usable.
    fn finish(self, value: u8) -> Result<Option<BootKeyboardInterface>, ConfigError> {
        if self.visited != self.declared {
            return Err(ConfigError::EndpointCount);
        }
        Ok(self.input.map(|(endpoint_address, max_packet_size, interval)| BootKeyboardInterface {
            configuration_value: value,
            interface_number: self.number,
            endpoint_address,
            max_packet_size,
            interval,
        }))
    }
}

/// Selects the first matching HID Boot Keyboard from one complete USB configuration.
///
/// The borrowed byte slice must begin with a configuration descriptor and
/// contain exactly its declared length. Returns Ok(None) when no alternate-zero
/// boot keyboard has a supported interrupt IN endpoint of at least eight bytes.
/// Unknown descriptor types are skipped using their checked length.
///
/// Returns a structural ConfigError for malformed framing, interface indices, or endpoint counts,
/// even when the invalid descriptor follows an otherwise usable candidate.
///
/// ```
/// use orbita_hw::usb_config::select_boot_keyboard;
/// let bytes = [9, 2, 25, 0, 1, 1, 0, 128, 50,
///              9, 4, 0, 0, 1, 3, 1, 1, 0, 7, 5, 129, 3, 8, 0, 10];
/// assert_eq!(select_boot_keyboard(&bytes).unwrap().unwrap().endpoint_address, 0x81);
/// ```
pub fn select_boot_keyboard(bytes: &[u8]) -> Result<Option<BootKeyboardInterface>, ConfigError> {
    let header = configuration_header(bytes)?;
    if usize::from(header.total_length()) != bytes.len() {
        return Err(ConfigError::TotalLength);
    }
    let interface_count = usize::from(header.interfaces);
    let mut seen_zero = [false; 256];
    let mut zero_count = 0usize;
    let value = header.configuration_value().get();
    let mut first = None;
    let mut current: Option<Interface> = None;
    let mut remaining = &bytes[CONFIG_HEADER_LEN..];
    while !remaining.is_empty() {
        let len = usize::from(remaining[0]);
        if len < 2 || len > remaining.len() {
            return Err(ConfigError::DescriptorLength);
        }
        let (d, tail) = remaining.split_at(len);
        remaining = tail;
        match d[1] {
            4 => {
                if len < 9 { return Err(ConfigError::DescriptorLength); }
                if let Some(prev) = current.take() {
                    first = first.or(prev.finish(value)?);
                }
                let index = usize::from(d[2]);
                if index >= interface_count { return Err(ConfigError::InterfaceCount); }
                if d[3] == 0 {
                    if seen_zero[index] { return Err(ConfigError::InterfaceCount); }
                    seen_zero[index] = true;
                    zero_count += 1;
                }
                current = Some(Interface {
                    number: d[2], keyboard: d[3] == 0 && d[5..8] == [3, 1, 1],
                    declared: d[4], visited: 0, input: None,
                });
            }
            5 => {
                if len < 7 { return Err(ConfigError::DescriptorLength); }
                let active = current.as_mut().ok_or(ConfigError::EndpointCount)?;
                if active.visited == active.declared { return Err(ConfigError::EndpointCount); }
                active.visited += 1;
                let address = d[2];
                let packet = u16::from_le_bytes([d[4], d[5]]);
                if active.keyboard && active.input.is_none()
                    && address & 0xf0 == 0x80 && address & 0x0f != 0
                    && d[3] == 3 && (8..=1024).contains(&packet) && d[6] != 0
                {
                    active.input = Some((address, packet, d[6]));
                }
            }
            2 => return Err(ConfigError::Header),
            _ => {}
        }
    }
    if let Some(last) = current {
        first = first.or(last.finish(value)?);
    }
    if zero_count != interface_count { return Err(ConfigError::InterfaceCount); }
    Ok(first)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::{vec, vec::Vec};

    /// Assembles a configuration with a length matching its fixture parts.
    fn config(parts: &[&[u8]]) -> Vec<u8> {
        let interface_count = parts.iter().filter(|p| p.len() >= 9 && p[1] == 4)
            .map(|p| p[2] + 1).max().unwrap_or(1);
        let mut out = vec![9, 2, 0, 0, interface_count, 2, 0, 128, 50];
        for part in parts { out.extend_from_slice(part); }
        let len = (out.len() as u16).to_le_bytes();
        out[2..4].copy_from_slice(&len);
        out
    }
    const KEYBOARD: &[u8] = &[9, 4, 0, 0, 1, 3, 1, 1, 0];
    const MOUSE: &[u8] = &[9, 4, 1, 0, 1, 3, 1, 2, 0];
    const KEY_IN: &[u8] = &[7, 5, 0x84, 3, 16, 0, 9];

    #[test]
    fn selects_keyboard_in_composite_device() {
        let data = config(&[MOUSE, &[7, 5, 0x81, 3, 8, 0, 10], KEYBOARD, &[3, 0x25, 0], KEY_IN]);
        let got = select_boot_keyboard(&data).unwrap().unwrap();
        assert_eq!(got, BootKeyboardInterface { configuration_value: 2, interface_number: 0,
            endpoint_address: 0x84, max_packet_size: 16, interval: 9 });
    }

    #[test]
    fn ignores_alternate_settings_and_unusable_endpoints() {
        let zero_non_hid = &[9, 4, 0, 0, 0, 0xff, 0, 0, 0];
        let alternate = &[9, 4, 0, 1, 1, 3, 1, 1, 0];
        assert_eq!(select_boot_keyboard(&config(&[zero_non_hid, alternate, KEY_IN])), Ok(None));
        for bad in [
            [7, 5, 0x04, 3, 8, 0, 9], [7, 5, 0x80, 3, 8, 0, 9],
            [7, 5, 0x84, 2, 8, 0, 9], [7, 5, 0x84, 3, 7, 0, 9],
            [7, 5, 0x84, 3, 8, 0, 0], [7, 5, 0x84, 3, 8, 8, 9],
        ] {
            assert_eq!(select_boot_keyboard(&config(&[KEYBOARD, &bad])), Ok(None));
        }
    }

    #[test]
    fn rejects_truncation_wrong_counts_and_malformed_suffix() {
        for suffix in [&[0, 0][..], &[7, 5, 1][..], &[3, 4, 1][..]] {
            assert_eq!(select_boot_keyboard(&config(&[KEYBOARD, KEY_IN, suffix])),
                Err(ConfigError::DescriptorLength));
        }
        let mut raw = config(&[KEYBOARD, KEY_IN]);
        raw.pop();
        assert_eq!(select_boot_keyboard(&raw), Err(ConfigError::TotalLength));
        assert_eq!(select_boot_keyboard(&config(&[KEYBOARD])), Err(ConfigError::EndpointCount));
        assert_eq!(select_boot_keyboard(&config(&[KEYBOARD, KEY_IN, KEY_IN])), Err(ConfigError::EndpointCount));
        assert_eq!(select_boot_keyboard(&config(&[KEY_IN])), Err(ConfigError::EndpointCount));
        assert_eq!(select_boot_keyboard(&config(&[KEYBOARD, KEY_IN, KEYBOARD, KEY_IN])),
            Err(ConfigError::InterfaceCount));
        let mut short = config(&[KEYBOARD, KEY_IN]);
        short[4] = 2;
        assert_eq!(select_boot_keyboard(&short), Err(ConfigError::InterfaceCount));
    }
}
