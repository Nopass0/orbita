//! Transport-independent HID-over-GATT input client. A caller must provide
//! an already authorized ATT bearer, MTU 23, and handle pairing/security.
//! No radio, address selection, HCI transport or key storage lives here.
use crate::usb_hid::mouse::{Motion, MouseReports};
use alloc::vec::Vec;

const MTU: usize = 23;
const MAP_LIMIT: usize = 512;
const CHAR_LIMIT: usize = 32;
const HID_SERVICE: u16 = 0x1812;
const REPORT_MAP: u16 = 0x2a4b;
const REPORT: u16 = 0x2a4d;
const REFERENCE: u16 = 0x2908;
const CCCD: u16 = 0x2902;

fn word(bytes: &[u8]) -> u16 {
    u16::from_le_bytes([bytes[0], bytes[1]])
}

fn request(op: u8, words: &[u16]) -> Vec<u8> {
    let mut packet = Vec::with_capacity(1 + 2 * words.len());
    packet.push(op);
    for w in words {
        packet.extend_from_slice(&w.to_le_bytes());
    }
    packet
}

/// ATT negotiation outcome or rejection. Errors never contain HID payloads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// Unexpected or malformed ATT response or invalid handle sequence.
    Message,
    /// The server reported an ATT error for the pending request.
    Attribute(u8),
    /// Missing, ambiguous or unsupported HID mouse description.
    Layout,
    /// The peer exceeded bounded service, map or characteristic limits.
    Limit,
    /// The selected input has no valid notification subscription.
    Subscription,
}

type Result<T> = core::result::Result<T, Error>;

#[derive(Clone, Copy)]
enum Phase {
    Service,
    Characteristics(u16),
    Map,
    References(u16, u16),
    ReadReference,
    Subscribe(usize),
    Ready,
    Closed,
}

#[derive(Clone, Copy)]
struct Characteristic {
    declaration: u16,
    value: u16,
    properties: u8,
    uuid: u16,
}

struct Input {
    id: u8,
    bytes: usize,
    value: u16,
    cccd: u16,
}

/// Discover one HID service and subscribe to all inputs of one relative
/// mouse. Keyboard and vendor reports are never emitted.
/// Only one request may be outstanding. Drop this client on disconnection.
pub struct HidMouse {
    phase: Phase,
    end: u16,
    chars: Vec<Characteristic>,
    report_map: u16,
    map: Vec<u8>,
    layout: Option<MouseReports>,
    inputs: Vec<Input>,
    index: usize,
    reference: u16,
    cccd: u16,
    descriptors: u16,
    buttons: u8,
}

impl Default for HidMouse {
    fn default() -> Self {
        Self {
            phase: Phase::Service,
            end: 0,
            chars: Vec::new(),
            report_map: 0,
            map: Vec::new(),
            layout: None,
            inputs: Vec::new(),
            index: 0,
            reference: 0,
            cccd: 0,
            descriptors: 0,
            buttons: 0,
        }
    }
}

impl HidMouse {
    /// Return the pending ATT request. Transmit once and wait for its
    /// response before advancing, even when data arrives in fragments.
    pub fn request(&self) -> Option<Vec<u8>> {
        Some(match self.phase {
            Phase::Service => request(0x06, &[1, 0xffff, 0x2800, HID_SERVICE]),
            Phase::Characteristics(start) => request(0x08, &[start, self.end, 0x2803]),
            Phase::Map if self.map.is_empty() => request(0x0a, &[self.report_map]),
            Phase::Map => request(0x0c, &[self.report_map, self.map.len() as u16]),
            Phase::References(start, end) => request(0x04, &[start, end]),
            Phase::ReadReference => request(0x0a, &[self.reference]),
            Phase::Subscribe(n) => request(0x12, &[self.inputs[n].cccd, 1]),
            Phase::Ready | Phase::Closed => return None,
        })
    }

    /// True only after the server acknowledged every required CCCD write.
    pub fn ready(&self) -> bool {
        matches!(self.phase, Phase::Ready)
    }

    /// Number of acknowledged CCCDs while more writes are still needed.
    pub(super) fn partial_subscriptions(&self) -> usize {
        match self.phase {
            Phase::Subscribe(n) => n,
            _ => 0,
        }
    }

    /// An already enabled input may notify during the remaining writes.
    /// Discard these packets without advancing a request or its deadline.
    pub(super) fn early_notification(&self, packet: &[u8]) -> bool {
        let [0x1b, lo, hi, ..] = packet else {
            return false;
        };
        packet.len() <= MTU
            && self.inputs[..self.partial_subscriptions()]
                .iter()
                .any(|i| i.value == u16::from_le_bytes([*lo, *hi]))
    }

    /// Accept one complete ATT PDU. A malformed response closes the
    /// transaction. Only fully subscribed inputs can deliver motion.
    pub fn receive(&mut self, packet: &[u8]) -> Result<Option<Motion>> {
        let step = self.accept(packet);
        if step.is_err() {
            self.phase = Phase::Closed;
            self.buttons = 0;
            self.inputs.clear();
        }
        step
    }

    fn accept(&mut self, bytes: &[u8]) -> Result<Option<Motion>> {
        if bytes.is_empty() || bytes.len() > MTU || matches!(self.phase, Phase::Closed) {
            return Err(Error::Message);
        }
        if bytes[0] == 1 {
            let [1, op, lo, hi, status] = *bytes else {
                return Err(Error::Message);
            };
            if self.request().is_none_or(|p| p[0] != op) || status == 0 {
                return Err(Error::Message);
            }
            let handle = u16::from_le_bytes([lo, hi]);
            match self.phase {
                Phase::Characteristics(start) if status == 0x0a && handle == start => {
                    self.finish_chars()?
                }
                Phase::References(start, _) if status == 0x0a && handle == start => {
                    self.finish_refs()?
                }
                Phase::Map if status == 7 && handle == self.report_map && !self.map.is_empty() => {
                    self.finish_map()?
                }
                _ => return Err(Error::Attribute(status)),
            }
            return Ok(None);
        }
        match (self.phase, bytes) {
            (Phase::Service, [7, data @ ..]) if data.len() == 4 => {
                let start = word(data);
                self.end = word(&data[2..]);
                if start == 0 || self.end <= start {
                    return Err(Error::Message);
                }
                self.phase = Phase::Characteristics(start + 1);
            }
            (Phase::Characteristics(start), [9, n @ (7 | 21), data @ ..]) => {
                self.characteristics(start, *n as usize, data)?
            }
            (Phase::Map, [op, data @ ..])
                if *op == if self.map.is_empty() { 0x0b } else { 0x0d } =>
            {
                if self.map.len() + data.len() > MAP_LIMIT {
                    return Err(Error::Limit);
                }
                self.map.extend_from_slice(data);
                if data.len() < MTU - 1 {
                    self.finish_map()?;
                }
            }
            (Phase::References(start, end), [5, kind @ (1 | 2), data @ ..]) => {
                self.descriptors(start, end, if *kind == 1 { 4 } else { 18 }, data)?
            }
            (Phase::ReadReference, [0x0b, id, kind]) => {
                if *kind == 1
                    && let Some(input) = self.inputs.iter_mut().find(|i| i.id == *id)
                {
                    if input.value != 0 {
                        return Err(Error::Subscription);
                    }
                    input.value = self.chars[self.index].value;
                    input.cccd = self.cccd;
                    // Keep the existing single-report exchange. For split
                    // reports check the whole set before the first write.
                    if self.inputs.len() == 1 {
                        self.phase = Phase::Subscribe(0);
                        return Ok(None);
                    }
                }
                self.index += 1;
                self.next_report()?;
            }
            (Phase::Subscribe(n), [0x13]) => {
                self.phase = if n + 1 == self.inputs.len() {
                    Phase::Ready
                } else {
                    Phase::Subscribe(n + 1)
                };
            }
            (Phase::Subscribe(_), _) if self.early_notification(bytes) => {}
            (Phase::Ready, [0x1b, lo, hi, data @ ..]) => {
                let handle = u16::from_le_bytes([*lo, *hi]);
                let Some(input) = self.inputs.iter().find(|i| i.value == handle) else {
                    return Ok(None);
                };
                let layout = self.layout.as_ref().ok_or(Error::Layout)?;
                let prefix = usize::from(layout.numbered());
                // HOGP carries the Report ID via the Report Reference
                // descriptor. It is not a byte in the notification.
                if data.len() != input.bytes {
                    return Ok(None);
                }
                let mut packet = [0; MTU - 2];
                let packet = &mut packet[..prefix + data.len()];
                packet[0] = input.id;
                packet[prefix..].copy_from_slice(data);
                if let Some(motion) = layout.decode(packet, self.buttons) {
                    self.buttons = motion.buttons;
                    return Ok(Some(motion));
                }
            }
            _ => return Err(Error::Message),
        }
        Ok(None)
    }

    fn characteristics(&mut self, start: u16, width: usize, data: &[u8]) -> Result<()> {
        if data.is_empty() || !data.len().is_multiple_of(width) {
            return Err(Error::Message);
        }
        let mut last = start - 1;
        for ch in data.chunks_exact(width) {
            let declaration = word(ch);
            let value = word(&ch[3..]);
            if declaration <= last || declaration >= value || value > self.end {
                return Err(Error::Message);
            }
            if self.chars.len() == CHAR_LIMIT {
                return Err(Error::Limit);
            }
            self.chars.push(Characteristic {
                declaration,
                value,
                properties: ch[2],
                uuid: if width == 7 { word(&ch[5..]) } else { 0 },
            });
            last = value;
        }
        if last == self.end {
            return self.finish_chars();
        }
        self.phase = Phase::Characteristics(last + 1);
        Ok(())
    }

    fn finish_chars(&mut self) -> Result<()> {
        let mut maps = self
            .chars
            .iter()
            .filter(|c| c.uuid == REPORT_MAP && c.properties & 2 != 0);
        self.report_map = maps.next().ok_or(Error::Layout)?.value;
        if maps.next().is_some() {
            return Err(Error::Layout);
        }
        self.phase = Phase::Map;
        Ok(())
    }

    fn finish_map(&mut self) -> Result<()> {
        let layout = MouseReports::parse(&self.map, (MTU - 2) as u16).ok_or(Error::Layout)?;
        for (id, bytes) in layout.mouse_inputs().ok_or(Error::Layout)? {
            if !(1..=MTU - 3).contains(&bytes) {
                return Err(Error::Layout);
            }
            self.inputs.push(Input {
                id,
                bytes,
                value: 0,
                cccd: 0,
            });
        }
        self.layout = Some(layout);
        self.map = Vec::new();
        self.next_report()
    }

    fn next_report(&mut self) -> Result<()> {
        while let Some(c) = self.chars.get(self.index) {
            let end = self
                .chars
                .get(self.index + 1)
                .map_or(self.end, |n| n.declaration - 1);
            if c.uuid == REPORT && c.properties & 0x10 != 0 && c.value < end {
                self.reference = 0;
                self.cccd = 0;
                self.phase = Phase::References(c.value + 1, end);
                return Ok(());
            }
            self.index += 1;
        }
        if self.inputs.iter().any(|i| i.value == 0) {
            return Err(Error::Subscription);
        }
        self.phase = Phase::Subscribe(0);
        Ok(())
    }

    fn descriptors(&mut self, start: u16, end: u16, width: usize, data: &[u8]) -> Result<()> {
        if data.is_empty() || !data.len().is_multiple_of(width) {
            return Err(Error::Message);
        }
        let mut last = start - 1;
        for d in data.chunks_exact(width) {
            if self.descriptors >= 64 {
                return Err(Error::Limit);
            }
            self.descriptors += 1;
            let handle = word(d);
            if handle <= last || handle > end {
                return Err(Error::Message);
            }
            if width == 4 {
                match word(&d[2..]) {
                    REFERENCE if self.reference == 0 => self.reference = handle,
                    CCCD if self.cccd == 0 => self.cccd = handle,
                    REFERENCE | CCCD => return Err(Error::Subscription),
                    _ => {}
                }
            }
            last = handle;
        }
        if last == end {
            self.finish_refs()
        } else {
            self.phase = Phase::References(last + 1, end);
            Ok(())
        }
    }

    fn finish_refs(&mut self) -> Result<()> {
        if self.reference == 0 || self.cccd == 0 {
            self.index += 1;
            self.next_report()
        } else {
            self.phase = Phase::ReadReference;
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests;
