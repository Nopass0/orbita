//! Conservative read-only USB HID fallback policy. A boot mouse must prove
//! the selected protocol. For report mode only the Mouse application in the
//! actual interface descriptor may supply motion. No inference from VID:PID.
use super::devices::Interface;
use orbita_hw::usb_hid::mouse::{Motion, MouseReports};

/// USB interrupt IN, without high-bandwidth transactions or reserved bits.
pub fn packet(address: u8, attributes: u8, size: u16) -> Option<usize> {
    ((0x81..=0x8f).contains(&address) && attributes == 3 && (1..=1024).contains(&size))
        .then_some(usize::from(size))
}

/// Length of the first (and mandatory) HID report descriptor.
pub fn report_size(hid: &[u8]) -> Option<usize> {
    let &[length, 0x21, _, _, _, count, 0x22, lo, hi, ..] = hid else {
        return None;
    };
    let length = usize::from(length);
    let size = usize::from(u16::from_le_bytes([lo, hi]));
    (length == 6 + 3 * usize::from(count) && count > 0 && (1..=4096).contains(&size))
        .then_some(size)
}

/// A device can expose its HID descriptor only inside the configuration.
/// Never reuse a sizing descriptor from a sibling or alternate interface.
pub fn configuration_size(bytes: &[u8], number: u8, alternate: u8) -> Option<usize> {
    let &[9, 2, lo, hi, ..] = bytes else {
        return None;
    };
    if bytes.len() != usize::from(u16::from_le_bytes([lo, hi])) {
        return None;
    }
    let mut rest = bytes;
    let mut active = false;
    let mut found = None;
    while let Some(&len) = rest.first() {
        if len < 2 {
            return None;
        }
        let (item, next) = rest.split_at_checked(usize::from(len))?;
        match item[1] {
            4 => {
                active =
                    item.len() >= 9 && item[2] == number && item[3] == alternate && item[5] == 3;
            }
            0x21 if active && found.is_none() => found = Some(report_size(item)?),
            0x21 if active => return None,
            _ => {}
        }
        rest = next;
    }
    found
}

/// Cached parser. Boot reports use the three standard bytes. Extra bytes
/// sometimes contain manufacturer data and must not be used for scrolling.
pub struct Decoder {
    reports: Option<MouseReports>,
    buttons: u8,
    packet: usize,
}

impl Decoder {
    /// GET_PROTOCOL is required only for boot-capable interfaces. Non-boot
    /// interfaces cannot lawfully be switched into the three-byte format.
    pub fn new(
        interface: Interface,
        protocol: Option<u8>,
        descriptor: &[u8],
        packet: usize,
    ) -> Option<Self> {
        if !(1..=1024).contains(&packet) || !interface.candidate() {
            return None;
        }
        let reports = match (interface.boot_mouse(), protocol) {
            (true, Some(0)) if packet >= 3 => None,
            (true, Some(1)) | (false, None) => {
                let r = MouseReports::parse(descriptor, packet as u16)?;
                r.pointer_format()?;
                Some(r)
            }
            _ => return None,
        };
        Some(Self {
            reports,
            buttons: 0,
            packet,
        })
    }

    /// Decode one successfully received report. A malformed or unrelated
    /// packet never releases a button held by an earlier mouse report.
    pub fn motion(&mut self, data: &[u8]) -> Option<Motion> {
        if data.len() > self.packet {
            return None;
        }
        let motion = if let Some(reports) = &self.reports {
            reports.decode(data, self.buttons)?
        } else {
            let &[buttons, x, y, ..] = data else {
                return None;
            };
            Motion {
                buttons: buttons & 7,
                dx: i16::from(x as i8),
                dy: i16::from(y as i8),
                wheel: 0,
            }
        };
        self.buttons = motion.buttons;
        Some(motion)
    }
}

/// One asynchronous-looking poll is in fact a synchronous firmware call.
/// Enforce a positive gap between requests even if animation is overdue.
#[derive(Default)]
pub struct Schedule {
    next: u64,
    retired: bool,
    faults: u8,
    slow: u8,
}

/// Result of a single interrupt transfer.
#[derive(Clone, Copy)]
pub enum Outcome {
    /// One usable report.
    Received,
    /// NAK, timeout, or an unrelated report ID.
    Idle,
    /// A failed transfer, e.g. removal of the receiver.
    Error,
}

impl Schedule {
    /// True when an interrupt transfer is allowed.
    pub fn ready(&self, now: u64) -> bool {
        !self.retired && now >= self.next
    }

    /// Return false when the endpoint must be left alone until rescan.
    pub fn finish(&mut self, start: u64, end: u64, outcome: Outcome) -> bool {
        let delay = match outcome {
            Outcome::Received => 1_500,
            Outcome::Idle => 6_000,
            Outcome::Error => 120_000,
        };
        if matches!(outcome, Outcome::Error) {
            self.faults = self.faults.saturating_add(1);
        } else {
            self.faults = 0;
        }
        let elapsed = end.saturating_sub(start);
        // One long sample may be a preempted VM, an SMI, or the first
        // command after resume. Back off immediately, but do not discard
        // a working mouse after one scheduler pause.
        self.slow = if elapsed >= 25_000 {
            self.slow.saturating_add(1)
        } else {
            0
        };
        self.retired |= self.faults >= 3 || self.slow >= 3 || elapsed >= 1_000_000 || end < start;
        self.next = end.saturating_add(if elapsed > 5_000 { 120_000 } else { delay });
        !self.retired
    }
}

#[cfg(test)]
mod tests;
