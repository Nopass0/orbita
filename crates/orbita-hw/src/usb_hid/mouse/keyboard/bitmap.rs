//! Bounded HID bitmap keyboard. Allocate the transition buffer once when
//! binding the endpoint. Keyboard usages can be packed at any bit offset.
use super::{Globals, KEYS, Local};
use crate::usb_hid::{KeyboardUsage, Modifier, Transition};
use alloc::vec::Vec;

const MAX_USAGE: usize = 224; // the modifiers start at E0
const BYTES: usize = MAX_USAGE / 8;

#[derive(Clone, Copy)]
pub(super) struct Range {
    pub(super) total: u16,
    first: u8,
    last: u8,
    offset: u8,
}

impl Range {
    pub(super) fn parse(g: Globals, local: &Local, before: u16, flags: u32) -> Option<Self> {
        let first = u8::try_from(local.first?.checked_sub(KEYS)?).ok()?;
        let last = u8::try_from(local.last?.checked_sub(KEYS)?).ok()?;
        if flags != 2
            || g.bits != 1
            || g.min != Some(0)
            || g.max != Some(1)
            || !matches!(before, 8 | 16)
            || !local.usages.is_empty()
            || first > 4
            || !(0x65..0xe0).contains(&last)
            || g.count != u16::from(last - first) + 1
        {
            return None;
        }
        Some(Self {
            first,
            last,
            offset: before as u8,
            total: before + g.count,
        })
    }

    pub(super) fn pad(mut self, g: Globals, flags: u32) -> Option<Self> {
        // An optional, final constant rounds the last usage to a whole
        // byte. Reject additional arrays or another semantic field.
        let remaining = 8 - self.total % 8;
        if remaining == 8 || flags & 1 == 0 || g.bits.checked_mul(g.count) != Some(remaining) {
            return None;
        }
        self.total += remaining;
        Some(self)
    }
}

/// One independently validated report state per interface. Unknown IDs,
/// malformed payloads and invalid usages preserve the previous snapshot.
pub struct Bitmap {
    id: u8,
    range: Range,
    packet: usize,
    modifiers: u8,
    held: [u8; BYTES],
    changes: Vec<Transition>,
}

impl Bitmap {
    pub(super) fn new(id: u8, range: Range, packet: usize) -> Self {
        Self {
            id,
            range,
            packet,
            modifiers: 0,
            held: [0; BYTES],
            changes: Vec::with_capacity(MAX_USAGE + 8),
        }
    }

    /// Decode one complete keyboard report. A valid unchanged report has
    /// no transitions, while another Report ID returns `None`.
    pub fn update(&mut self, bytes: &[u8]) -> Option<&[Transition]> {
        if bytes.len() > self.packet || self.id != 0 && bytes.first() != Some(&self.id) {
            return None;
        }
        let data = &bytes[usize::from(self.id != 0)..];
        let size = usize::from(self.range.total).div_ceil(8);
        let (body, tail) = data.split_at_checked(size)?;
        if tail.iter().any(|&b| b != 0) || self.range.offset == 16 && body[1] != 0 {
            return None;
        }
        let mut next = [0u8; BYTES];
        let bitmap = &body[usize::from(self.range.offset) / 8..];
        for (i, &byte) in bitmap.iter().enumerate() {
            let mut bits = byte;
            while bits != 0 {
                let bit = bits.trailing_zeros() as usize;
                let id = usize::from(self.range.first) + 8 * i + bit;
                if id > usize::from(self.range.last) {
                    return None;
                }
                let key = KeyboardUsage::from_id(id as u8)?;
                let id = usize::from(key.id());
                next[id / 8] |= 1 << (id % 8);
                bits &= bits - 1;
            }
        }
        Some(self.apply(body[0], next))
    }

    /// Release ordinary keys before modifier changes on disconnect.
    pub fn reset(&mut self) -> &[Transition] {
        self.apply(0, [0; BYTES])
    }

    fn apply(&mut self, modifiers: u8, next: [u8; BYTES]) -> &[Transition] {
        self.changes.clear();
        let old = core::mem::replace(&mut self.held, next);
        for press in [false, true] {
            if press {
                for m in Modifier::ORDER {
                    if (self.modifiers ^ modifiers) & m.mask() != 0 {
                        self.changes.push(if modifiers & m.mask() == 0 {
                            Transition::ModifierReleased(m)
                        } else {
                            Transition::ModifierPressed(m)
                        });
                    }
                }
                self.modifiers = modifiers;
            }
            for (n, (was, is)) in old.iter().zip(next).enumerate() {
                let mut changed = if press { is & !was } else { was & !is };
                while changed != 0 {
                    let index = n * 8 + changed.trailing_zeros() as usize;
                    if let Some(key) = KeyboardUsage::from_id(index as u8) {
                        self.changes.push(if press {
                            Transition::KeyPressed(key)
                        } else {
                            Transition::KeyReleased(key)
                        });
                    }
                    changed &= changed - 1;
                }
            }
        }
        &self.changes
    }
}

#[cfg(test)]
mod tests;
