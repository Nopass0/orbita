//! A single browser worker's last successful exchange. Observe protocol
//! headers without retaining source, DOM, request payloads or reply strings.
//! This observer never changes the channel's result, deadlines or limits.
use super::{DONE, Fragment};
use core::fmt;

#[derive(Clone, Copy, PartialEq)]
#[repr(u8)]
enum Phase {
    Waiting = 0,
    Batch = 1,
    Callback = 2,
    Resumed = 3,
    Done = 4,
    Invalid = 5,
    Capacity = 6,
    Malformed = 7,
    RequestRejected = 8,
    ReplyRejected = 9,
}

/// Browser only. An SDK request may have the same OBV1 header but uses a
/// different command format and must never participate in this observation.
pub struct WireTrace {
    group: u64,
    frame: Option<Fragment>,
    phase: Phase,
    flushes: u32,
    late_scripts: u32,
    late_largest: u32,
    late_errors: u32,
    last_service: u8,
    rejection: Option<u8>,
    calls: [u16; 7],
}

impl WireTrace {
    /// The resource group is unique across the lifetime of the guest.
    pub fn new(group: u64) -> Self {
        Self {
            group,
            frame: None,
            phase: Phase::Waiting,
            flushes: 0,
            late_scripts: 0,
            late_largest: 0,
            late_errors: 0,
            last_service: 0,
            rejection: None,
            calls: [0; 7],
        }
    }

    /// A complete request was copied into the worker's private mapping.
    pub fn request(&mut self, packet: &[u8]) {
        if self.phase == Phase::Callback {
            self.phase = if self.frame.as_mut().is_some_and(|f| f.advance(packet)) {
                Phase::Resumed
            } else {
                Phase::Malformed
            };
            return;
        }
        if !matches!(self.phase, Phase::Waiting | Phase::Done) {
            self.phase = Phase::Malformed;
            return;
        }
        let previous = self.frame.as_ref().map_or(0, |f| f.sequence);
        // A new batch need not carry the initial timing and exception flags.
        let next = previous
            .checked_add(1)
            .and_then(|seq| Fragment::batch(packet, seq));
        if let Some(frame) = next {
            self.frame = Some(frame);
            self.phase = Phase::Batch;
            self.calls = [0; 7];
            self.last_service = 0;
        } else {
            self.phase = Phase::Malformed;
        }
    }

    /// The channel accepted a worker reply. Record terminal INVALID even
    /// when the process exits before the browser can pick up the message.
    pub fn reply(&mut self, packet: &[u8]) {
        if !matches!(self.phase, Phase::Batch | Phase::Resumed) {
            self.phase = Phase::Malformed;
            return;
        }
        let Some(frame) = self.frame.as_mut() else {
            self.phase = Phase::Malformed;
            return;
        };
        if frame.reply(packet).is_none() {
            self.phase = Phase::Malformed;
            return;
        }
        self.phase = match packet[8] {
            DONE => {
                // Fragment::reply verified both the length and error count.
                let errors = u32::from_le_bytes(packet[9..13].try_into().unwrap());
                if self.flushes != 0 {
                    self.late_scripts = self.late_scripts.saturating_add(frame.scripts);
                    self.late_largest = self.late_largest.max(frame.largest);
                    self.late_errors = self.late_errors.saturating_add(errors);
                }
                self.flushes = self.flushes.saturating_add(u32::from(frame.last));
                Phase::Done
            }
            2 if packet.len() == 9 => Phase::Invalid,
            // Bounded private dispatcher operation, available only after
            // the first batch and only with the late profile negotiated.
            2 if packet.len() == 10 && frame.sequence > 1
                && frame.prototype_options & super::V8_LATE_KINDS != 0
                && matches!(packet[9], 1..=9 | 16..=26) => {
                self.rejection = Some(packet[9]);
                Phase::Invalid
            }
            3 if packet.len() == 9 => Phase::Capacity,
            service @ 16..=22 => {
                let count = &mut self.calls[usize::from(service - 16)];
                *count = count.saturating_add(1);
                self.last_service = service;
                Phase::Callback
            }
            _ => Phase::Malformed,
        };
    }

    /// Request could not be dequeued or copied into worker memory.
    pub fn request_rejected(&mut self) {
        self.phase = Phase::RequestRejected;
    }

    /// Reply could not be read from worker memory or accepted by the channel.
    pub fn reply_rejected(&mut self) {
        self.phase = Phase::ReplyRejected;
    }
}

// Emitted once on worker exit. Keep the order in sync with web_origins.py.
impl fmt::Display for WireTrace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (seq, scripts, largest) = self.frame.as_ref().map_or((0, 0, 0), |frame| {
            (frame.sequence, frame.scripts, frame.largest)
        });
        write!(
            f,
            "{} {} {seq} {} {scripts} {largest} {} {} {} {}",
            self.group,
            self.phase as u8,
            self.flushes,
            self.late_scripts,
            self.late_largest,
            self.late_errors,
            self.last_service
        )?;
        for count in self.calls {
            write!(f, " {count}")?;
        }
        if let (Phase::Invalid, Some(code)) = (self.phase, self.rejection) {
            write!(f, " reject {code}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
