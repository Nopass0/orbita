//! Optional keyboard on a mouse receiver's existing interrupt pipe.
//! Only a separate, numbered 6KRO keyboard may share this endpoint.
//! Unknown keyboard layouts do not invalidate a supported pointer.
use super::{Globals, Local};

const KEYS: u32 = 0x0007_0000;

#[derive(Clone, Copy)]
pub(super) struct Format {
    pub(super) id: u8,
    last: u8,
}

impl Format {
    pub(super) fn payload(self, data: &[u8], packet: usize) -> Option<&[u8; 8]> {
        if data.len() > packet || data.first() != Some(&self.id) {
            return None;
        }
        // Accept a fixed USB packet size only with zero tail padding.
        let report: &[u8; 8] = data.get(1..9)?.try_into().ok()?;
        (report[1] == 0
            && report[2..].iter().all(|&id| id <= self.last)
            && data[9..].iter().all(|&byte| byte == 0))
        .then_some(report)
    }
}

#[derive(Default)]
pub(super) enum Candidate {
    #[default]
    Empty,
    Started,
    Modifiers(u8),
    Padding(u8),
    Complete(Format),
    Invalid,
}

impl Candidate {
    pub(super) fn begin(&mut self, depth: usize, local: &Local) {
        *self = if matches!(self, Self::Empty)
            && depth == 0
            && local.usages.len() == 1
            && local.first.is_none()
            && local.last.is_none()
        {
            Self::Started
        } else {
            Self::Invalid
        }
    }

    // Offsets count every Input field, including other collections. An
    // overlapping ID cannot skip a stage or add data before/after the keys.
    pub(super) fn input(&mut self, g: Globals, local: &Local, before: u16, flags: u32) {
        *self = match *self {
            Self::Started
                if g.id != 0
                    && before == 0
                    && flags == 2
                    && g.bits == 1
                    && g.count == 8
                    && g.min == Some(0)
                    && g.max == Some(1)
                    && local.usages.is_empty()
                    && local.first == Some(KEYS + 0xe0)
                    && local.last == Some(KEYS + 0xe7) =>
            {
                Self::Modifiers(g.id)
            }
            Self::Modifiers(id)
                if g.id == id
                    && before == 8
                    && flags & 1 == 1
                    && g.bits.checked_mul(g.count) == Some(8) =>
            {
                Self::Padding(id)
            }
            Self::Padding(id)
                if g.id == id
                    && before == 16
                    && flags == 0
                    && g.bits == 8
                    && g.count == 6
                    && g.min == Some(0)
                    && g.max.is_some_and(|n| (0x65..=0xff).contains(&n))
                    && local.usages.is_empty()
                    && local.first == Some(KEYS)
                    && local.last == g.max.map(|n| KEYS + n) =>
            {
                Self::Complete(Format {
                    id,
                    last: g.max.unwrap_or(0) as u8,
                })
            }
            _ => Self::Invalid,
        };
    }

    pub(super) fn complete(self, offsets: &[u16; 256], packet: usize) -> Option<Format> {
        match self {
            Self::Complete(fmt) if packet >= 9 && offsets[usize::from(fmt.id)] == 64 => Some(fmt),
            _ => None,
        }
    }
}
