//! Recognize a split browser startup without retaining any source or DOM.
//! The SDK client shares OBV1, but its byte 9 selects web/strict mode and
//! its DONE contains a string. Only the browser installs an empty mode 3.
use super::super::{
    V8_API_CLUES, V8_API_MISSES, V8_API_RECEIVER, V8_EXCEPTION_KINDS, V8_REFERENCE_GLOBALS,
    V8_LATE_KINDS, V8_LATE_THROW, V8_STARTUP_TIMING,
};

#[cfg(feature = "web-timing")]
mod trace;
#[cfg(feature = "web-timing")]
pub use trace::WireTrace;

const BATCH: u8 = 1;
const DONE: u8 = 0;
const PAUSE: u8 = 22;
const ANSWER: u8 = 128;

pub(super) struct Fragment {
    sequence: u32,
    last: bool,
    options: u8,
    prototype_options: u8,
    scripts: u32,
    #[cfg(feature = "web-timing")]
    largest: u32,
    service: Option<u8>,
}

fn header(packet: &[u8], sequence: u32) -> Option<u8> {
    let head = packet.get(..9)?;
    (&head[..4] == b"OBV1" && head[4..8] == sequence.to_le_bytes()).then_some(head[8])
}

impl Fragment {
    pub(super) fn first(packet: &[u8]) -> Option<Self> {
        if *packet.get(9)? & 1 != 0 {
            return None;
        }
        Self::batch(packet, 1)
    }

    // Read only command headers. The worker validates the commands and
    // the browser still checks all replies, including the final DOM.
    fn batch(packet: &[u8], sequence: u32) -> Option<Self> {
        if header(packet, sequence)? != BATCH {
            return None;
        }
        let flags = *packet.get(9)?;
        let last = flags & 1 != 0;
        let inspected = flags & 0x80 != 0;
        let encoded = u16::from_le_bytes(packet.get(10..12)?.try_into().ok()?);
        // The three high bits select nested prototype diagnostics. Bit 12
        // opts into late counters. Bit 11 refines the first late Other.
        let prototype_options = packet[11] & (0xe0 | V8_LATE_KINDS | V8_LATE_THROW);
        let count = encoded & !(u16::from(prototype_options) << 8);
        if flags & !(0x81 | V8_EXCEPTION_KINDS | V8_STARTUP_TIMING | V8_REFERENCE_GLOBALS
                     | V8_API_CLUES | V8_API_RECEIVER | V8_API_MISSES) != 0
            || !matches!(prototype_options & 0xe0, 0 | 0x80 | 0xc0 | 0xe0)
            || (prototype_options & 0xe0 != 0 && flags & V8_API_MISSES == 0)
            || (prototype_options & V8_LATE_KINDS != 0 && flags & V8_API_CLUES == 0)
            || (prototype_options & V8_LATE_THROW != 0 && prototype_options & V8_LATE_KINDS == 0)
            || (flags & V8_API_MISSES != 0 && flags & V8_API_RECEIVER == 0)
            || (flags & V8_API_RECEIVER != 0 && flags & V8_API_CLUES == 0)
            || (flags & V8_API_CLUES != 0 && flags & V8_REFERENCE_GLOBALS == 0)
            || (flags & V8_REFERENCE_GLOBALS != 0 && flags & V8_EXCEPTION_KINDS == 0)
            || count > 1024 || (count == 0 && !last)
        {
            return None;
        }
        let mut steps = &packet[12..];
        if inspected {
            let [mode, points] = *steps.first_chunk::<2>()?;
            if points > 16 || !(matches!(mode, 1 | 3) || (mode == 0 && points == 0)) {
                return None;
            }
            steps = steps.get(2 + 6 * usize::from(points)..)?;
        }
        let mut scripts = 0;
        #[cfg(feature = "web-timing")]
        let mut largest = 0;
        for i in 0..count {
            let (step, rest) = steps.split_at_checked(if inspected { 7 } else { 5 })?;
            let size = u32::from_le_bytes(step[1..5].try_into().ok()?) as usize;
            let author = matches!(step[0], 0 | 2 | 6);
            if (sequence == 1 && i == 0) != (step[0] == 3)
                || (step[0] == 3 && size != 0)
                || (!author && !matches!(step[0], 3..=5))
                || (inspected && !author && step[5..] != [0, 0])
            {
                return None;
            }
            scripts += u32::from(author);
            #[cfg(feature = "web-timing")]
            if author {
                largest = largest.max(size as u32);
            }
            steps = rest.get(size..)?;
        }
        steps.is_empty().then_some(Self {
            sequence,
            last,
            options: flags & !1,
            prototype_options,
            scripts,
            #[cfg(feature = "web-timing")]
            largest,
            service: None,
        })
    }

    pub(super) fn advance(&mut self, packet: &[u8]) -> bool {
        // A service answer resumes the same frame, even after a pause.
        if let Some(kind) = self.service.take() {
            return header(packet, self.sequence) == Some(kind | ANSWER)
                && matches!(packet.get(9), Some(0 | 1));
        }
        let Some(next) = self.sequence.checked_add(1).and_then(|n| Self::batch(packet, n)) else {
            return false;
        };
        if next.options != self.options || next.prototype_options != self.prototype_options {
            return false;
        }
        *self = next;
        true
    }

    // Some(true) keeps the original startup deadline. None is a protocol
    // error and closes the channel before the malformed reply is queued.
    pub(super) fn reply(&mut self, packet: &[u8]) -> Option<bool> {
        match header(packet, self.sequence)? {
            DONE => {
                let errors = u32::from_le_bytes(packet.get(9..13)?.try_into().ok()?);
                (errors <= self.scripts && (packet.len() > 13) == self.last).then_some(!self.last)
            }
            2 | 3 => Some(false), // terminal worker failure
            kind @ 16..=PAUSE if kind != PAUSE || self.options & 0x80 != 0 => {
                self.service = Some(kind);
                Some(true)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
