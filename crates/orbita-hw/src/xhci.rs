//! Pure xHCI transfer-ring geometry, USB endpoint selection and HID conversion.
//! All counts below come from bounded configuration or interrupt packets.
use crate::usb_hid::Transition;
use alloc::vec::Vec;

pub mod bulk;
pub mod dma32;
pub mod route;

#[cfg(test)]
mod tests;

/// Action for one xHCI root port at the next periodic poll. Any existing
/// children and their parent slot must be disabled before a new attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortAction {
    /// Keep a working device and all its endpoints.
    Keep,
    /// Retire old slots, if any, and start one enumeration attempt.
    Enumerate,
    /// Retire old slots and wait for another physical connection.
    Idle,
}

/// Bound retries separately for each physical connection. An enabled root
/// device may request a retry only if it handles input exclusively. A disk
/// never inherits write authority from an earlier slot on the same port.
#[derive(Clone, Copy, Default)]
pub struct RootPort {
    attempts: u8,
}

impl RootPort {
    const MAX_ATTEMPTS: u8 = 3;

    /// Observe one PORTSC sample. A latched connect status change invalidates
    /// the previous slot even when a replacement has already been plugged in.
    pub fn observe(&mut self, status: u32, attached: bool, input_halted: bool) -> PortAction {
        let connected = status & 1 != 0;
        let enabled = status & 2 != 0;
        let changed = status & (1 << 17) != 0;
        if !connected || changed {
            self.attempts = 0;
        }
        if !connected {
            return PortAction::Idle;
        }
        let exhausted = self.attempts >= Self::MAX_ATTEMPTS;
        if !changed && attached && enabled && (!input_halted || exhausted) {
            return PortAction::Keep;
        }
        if exhausted {
            return PortAction::Idle;
        }
        self.attempts += 1;
        PortAction::Enumerate
    }

    /// An unsupported device or a slot that failed to retire must not be
    /// probed on every scan. Await an actual disconnection or replacement.
    pub fn stop(&mut self) {
        self.attempts = Self::MAX_ATTEMPTS;
    }
}

/// USB function drivers supported on directly attached devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Driver {
    /// HID subclass 1, protocol 1.
    Keyboard,
    /// HID subclass 1, protocol 2.
    Mouse,
    /// Non-boot HID input candidate. Only usable after a mouse report
    /// descriptor was read and validated for this same interface.
    Hid,
    /// SCSI transparent command set, Bulk-Only Transport.
    Storage,
    /// USB 2.0 hub using its default (single-TT) alternate setting.
    Hub,
}

/// Information needed to configure a USB 2.0 hub in the xHCI slot context.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HubInfo {
    /// One route-string nibble addresses ports 1–15.
    pub ports: u8,
    /// Required power stabilization time, in milliseconds.
    pub power_ms: u16,
    /// Encoded transaction translator delay for high-speed hubs.
    pub think_time: u8,
}

impl HubInfo {
    /// Parse the fixed prefix of a class-specific hub descriptor. The
    /// interrupt endpoint must carry a hub bit plus one bit per port.
    pub fn parse(data: &[u8], packet: u16) -> Option<Self> {
        let &[len, 0x29, ports @ 1..=15, flags, _, power, _, ..] = data else {
            return None;
        };
        let mask = ports / 8 + 1;
        // Some hubs (including QEMU) omit bit zero in the unused power
        // control bitmap. The interrupt bitmap always includes the hub.
        if len < 7 + mask + ports.div_ceil(8) || packet < u16::from(mask) {
            return None;
        }
        Some(Self {
            ports,
            power_ms: u16::from(power) * 2,
            think_time: (flags >> 5) & 3,
        })
    }
}

/// A hub's USB 2.0 port status (including the latched change bits).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HubStatus(pub u32);

impl HubStatus {
    /// A connected port with no active overcurrent.
    pub fn connected(self) -> bool {
        self.0 & 9 == 1
    }

    /// Speed ID after a successful reset. Reject inconsistent flags.
    pub fn speed(self) -> Option<u8> {
        if !self.connected() || self.0 & 0x16 != 2 {
            return None;
        }
        match (self.0 >> 9) & 3 {
            0 => Some(1),
            1 => Some(2),
            2 => Some(3),
            _ => None,
        }
    }

    /// A reconnect can have the same speed as the previous attachment.
    pub fn same_device(self) -> bool {
        self.0 & (1 << 16) == 0 && self.speed().is_some()
    }
}

/// Selected alternate setting zero endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Endpoint {
    /// xHCI device context index, already encoding direction.
    pub dci: u8,
    /// Maximum bytes in one USB packet.
    pub packet: u16,
    /// bInterval, in USB descriptor units.
    pub interval: u8,
}

/// Usable endpoints belonging to one single interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interface {
    /// USB interface number for class requests.
    pub number: u8,
    /// Exact HID report descriptor size from this alternate setting.
    pub report_len: Option<u16>,
    /// Function bound to this interface.
    pub driver: Driver,
    /// Interrupt IN or bulk IN endpoint.
    pub input: Endpoint,
    /// Bulk OUT on a storage interface.
    pub output: Option<Endpoint>,
}

/// Return the BOT interface usable for a unique boot-device binding.
///
/// A multi-function disk may still appear in the USB enumeration. Selecting
/// its first mass storage function as a persistence target is ambiguous.
pub fn unique_storage_interface(functions: &[Interface]) -> Option<u8> {
    let mut disks = functions.iter().filter(|f| f.driver == Driver::Storage);
    let number = disks.next()?.number;
    disks.next().is_none().then_some(number)
}

/// Parse the entire configuration including optional class descriptors. Never
/// combine endpoints from different alternate settings or different interfaces.
pub fn interfaces(data: &[u8]) -> Option<Vec<Interface>> {
    let header = crate::usb_config::configuration_header(data).ok()?;
    if data.len() != usize::from(header.total_length()) {
        return None;
    }
    let mut functions = Vec::new();
    let mut pos = 9;
    let mut seen = 0u32;
    let mut numbers = [false; 256];
    let mut count = 0;
    while pos < data.len() {
        let descriptor = descriptor(data, &mut pos)?;
        if descriptor[1] != 4 {
            if matches!(descriptor[1], 2 | 5) {
                return None;
            }
            continue;
        }
        if descriptor.len() < 9 {
            return None;
        }
        let number = descriptor[2];
        let default = descriptor[3] == 0;
        if default {
            if numbers[number as usize] {
                return None;
            }
            numbers[number as usize] = true;
            count += 1;
        }
        let driver = match &descriptor[5..8] {
            [3, 1, 1] => Some(Driver::Keyboard),
            [3, 1, 2] => Some(Driver::Mouse),
            [3, 0, _] | [3, 1, 0] => Some(Driver::Hid),
            [8, 6, 0x50] => Some(Driver::Storage),
            [9, 0, 0 | 1] => Some(Driver::Hub),
            _ => None,
        };
        let mut report_len = None;
        let mut hid_seen = false;
        let mut input = None;
        let mut output = None;
        let mut endpoints = 0;
        while pos < data.len() && *data.get(pos + 1)? != 4 {
            let d = self::descriptor(data, &mut pos)?;
            if d[1] == 2 {
                return None;
            }
            if default && d[1] == 0x21 && descriptor[5] == 3 {
                // Never borrow a descriptor from the next interface or
                // trust ambiguous lengths. A boot mouse can still use boot.
                report_len = if hid_seen { None } else { hid_report_length(d) };
                hid_seen = true;
            }
            if d[1] != 5 {
                continue;
            }
            if d.len() < 7 {
                return None;
            }
            endpoints += 1;
            if !default {
                continue;
            }
            let addr = d[2];
            if addr & 0x70 != 0 || addr & 15 == 0 {
                return None;
            }
            let dci = (addr & 15) * 2 + (addr >> 7);
            if seen & (1 << dci) != 0 {
                return None;
            }
            seen |= 1 << dci;
            let packet = u16::from_le_bytes([d[4], d[5]]);
            if !(1..=1024).contains(&packet) {
                continue;
            }
            let ep = Endpoint {
                dci,
                packet,
                interval: d[6],
            };
            match (driver, d[3] & 3, addr >> 7) {
                (Some(Driver::Storage), 2, 1) if input.is_none() => input = Some(ep),
                (Some(Driver::Storage), 2, 0) if output.is_none() => output = Some(ep),
                (Some(Driver::Keyboard | Driver::Mouse | Driver::Hid | Driver::Hub), 3, 1)
                    if d[6] > 0 && input.is_none() =>
                {
                    input = Some(ep)
                }
                _ => {}
            }
        }
        if endpoints != usize::from(descriptor[4]) {
            return None;
        }
        if let (Some(driver), Some(input)) = (driver, input) {
            if match driver {
                Driver::Keyboard => input.packet >= 8,
                Driver::Mouse => input.packet >= 3,
                Driver::Hid => report_len.is_some(),
                Driver::Storage => output.is_some(),
                Driver::Hub => true,
            } {
                functions.push(Interface {
                    number,
                    report_len,
                    driver,
                    input,
                    output,
                });
            }
        }
    }
    (count == usize::from(data[4])).then_some(functions)
}

fn hid_report_length(hid: &[u8]) -> Option<u16> {
    let count = usize::from(*hid.get(5)?);
    if hid.len() != 6 + count * 3 {
        return None;
    }
    let mut descriptors = hid[6..].chunks_exact(3).filter(|d| d[0] == 0x22);
    let entry = descriptors.next()?;
    let size = u16::from_le_bytes([entry[1], entry[2]]);
    ((1..=4096).contains(&size) && descriptors.next().is_none()).then_some(size)
}

fn descriptor<'a>(data: &'a [u8], cursor: &mut usize) -> Option<&'a [u8]> {
    let len = usize::from(*data.get(*cursor)?);
    if len < 2 {
        return None;
    }
    let d = data.get(*cursor..*cursor + len)?;
    *cursor += len;
    Some(d)
}

/// xHCI interval field for FS/LS (frames) or HS/SS (microframe exponent).
pub fn interrupt_interval(speed: u8, interval: u8) -> Option<u8> {
    match (speed, interval) {
        (1 | 2, 1..) => Some(3 + interval.ilog2() as u8),
        (3..=5, 1..=16) => Some(interval - 1),
        _ => None,
    }
}

/// Producer cursor for a 4 KiB ring with a toggling Link TRB at index 255.
#[derive(Clone, Copy)]
pub struct Producer {
    index: usize,
    cycle: bool,
}
impl Default for Producer {
    fn default() -> Self {
        Self {
            index: 0,
            cycle: true,
        }
    }
}
impl Producer {
    /// Offset and dequeue cycle state of the next unpublished TRB.
    /// Use only after a stalled endpoint has been reset to Stopped.
    pub fn dequeue(self) -> (usize, u32) {
        (self.index * 16, u32::from(self.cycle))
    }

    /// Reserve a usable TRB, returning index, current cycle and whether
    /// the following link must be published with the same cycle.
    pub fn reserve(&mut self) -> (usize, u32, bool) {
        let i = self.index;
        let cycle = u32::from(self.cycle);
        self.index += 1;
        let wrap = self.index == 255;
        if wrap {
            self.index = 0;
            self.cycle = !self.cycle;
        }
        (i, cycle, wrap)
    }
}

/// Convert a physical HID key to the existing layout decoder's Set 1 codes.
/// The first byte is 0xe0 for an extended sequence and zero otherwise.
pub fn set1(edge: Transition) -> Option<(u8, u8)> {
    let (id, up) = match edge {
        Transition::KeyPressed(k) => (k.id(), false),
        Transition::KeyReleased(k) => (k.id(), true),
        Transition::ModifierPressed(m) => (0xe0 + m as u8, false),
        Transition::ModifierReleased(m) => (0xe0 + m as u8, true),
    };
    // Bit 7 of the lookup code denotes the E0 prefix.
    let sc = match id {
        4..=29 => [
            0x1e, 0x30, 0x2e, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32, 0x31,
            0x18, 0x19, 0x10, 0x13, 0x1f, 0x14, 0x16, 0x2f, 0x11, 0x2d, 0x15, 0x2c,
        ][usize::from(id - 4)],
        30..=39 => id - 28,
        40..=57 => [
            0x1c, 1, 0x0e, 0x0f, 0x39, 0x0c, 0x0d, 0x1a, 0x1b, 0x2b, 0x2b, 0x27, 0x28, 0x29, 0x33,
            0x34, 0x35, 0x3a,
        ][usize::from(id - 40)],
        58..=67 => id + 1,
        68..=69 => id + 19,
        73..=82 => {
            [0xd2, 0xc7, 0xc9, 0xd3, 0xcf, 0xd1, 0xcd, 0xcb, 0xd0, 0xc8][usize::from(id - 73)]
        }
        84..=88 => [0x35, 0x37, 0x4a, 0x4e, 0x9c][usize::from(id - 84)],
        89..=97 => id - 87,
        98 => 0x0b,
        99 => 0x34,
        0xe0..=0xe7 => [0x1d, 0x2a, 0x38, 0xdb, 0x9d, 0x36, 0xb8, 0xdc][usize::from(id - 0xe0)],
        _ => return None,
    };
    Some((
        if sc & 0x80 != 0 { 0xe0 } else { 0 },
        (sc & 0x7f) | (u8::from(up) << 7),
    ))
}

/// Mouse buttons and signed x/y displacement. Some boot devices append wheel
/// steps as a signed fourth byte, which is absent on a three-byte mouse.
pub fn mouse(bytes: &[u8]) -> Option<(u8, i8, i8, i8)> {
    let [buttons, x, y, ..] = *bytes else {
        return None;
    };
    Some((
        buttons & 7,
        x as i8,
        y as i8,
        bytes.get(3).copied().unwrap_or(0) as i8,
    ))
}
