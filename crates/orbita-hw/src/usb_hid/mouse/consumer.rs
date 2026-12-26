//! USB HID Consumer Control (0x0c). Only the master volume keys are
//! routed to the shell. No scan codes are synthesized from this page.
use super::{Field, Globals, Local};

const PAGE: u32 = 0x000c_0000;
pub(super) const APPLICATION: u32 = PAGE + 1;
const USAGES: [u32; 3] = [PAGE + 0xe2, PAGE + 0xe9, PAGE + 0xea];

/// Discrete key-down actions, independent of a keyboard layout.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VolumeKey {
    Mute,
    Louder,
    Quieter,
}

#[derive(Clone, Copy)]
enum Kind {
    Unset,
    Selectors { bits: u8, count: u8, max: u16 },
    Buttons([Option<u8>; 3]),
}

#[derive(Clone, Copy)]
pub(super) struct Format {
    id: u8,
    total: u16,
    kind: Kind,
}

#[derive(Default)]
pub(super) enum Candidate {
    #[default]
    Empty,
    Open(Format),
    Invalid,
}

impl Candidate {
    pub(super) fn begin(&mut self, depth: usize, local: &Local) {
        if !matches!(self, Self::Empty)
            || depth != 0
            || local.usages != [APPLICATION]
            || local.first.is_some()
            || local.last.is_some()
        {
            *self = Self::Invalid;
        }
    }

    pub(super) fn input(&mut self, g: Globals, local: &Local, before: u16, flags: u32) {
        let mut fmt = match core::mem::replace(self, Self::Invalid) {
            Self::Empty if before == 0 => Format {
                id: g.id,
                total: 0,
                kind: Kind::Unset,
            },
            Self::Open(f) if f.id == g.id && before == f.total => f,
            _ => return,
        };
        let Some(size) = g
            .bits
            .checked_mul(g.count)
            .and_then(|n| before.checked_add(n))
        else {
            return;
        };
        if size > 64 {
            return;
        }
        fmt.total = size;
        // Padding has a fixed offset but never causes an action.
        if flags & 1 != 0 {
            *self = Self::Open(fmt);
            return;
        }
        if g.min != Some(0) || g.negative {
            return;
        }
        if flags == 0 && before == 0 && (8..=16).contains(&g.bits) && g.count <= 4 {
            let Some(max) = g.max.filter(|&n| (0xe2..(1 << g.bits)).contains(&n)) else {
                return;
            };
            // A selector is a usage only for a one-to-one, zero-based map.
            if local.first != Some(PAGE)
                || local.last != Some(PAGE + max)
                || !local.usages.is_empty()
            {
                return;
            }
            fmt.kind = Kind::Selectors {
                bits: g.bits as u8,
                count: g.count as u8,
                max: max as u16,
            };
        } else if flags == 2 && g.bits == 1 && g.max == Some(1) {
            let mut fields = match fmt.kind {
                Kind::Unset => [None; 3],
                Kind::Buttons(fields) => fields,
                _ => return,
            };
            let range = local.first.zip(local.last);
            if local.usages.is_empty() {
                if !range.is_some_and(|(start, end)| {
                    start.checked_add(u32::from(g.count - 1)) == Some(end)
                }) {
                    return;
                }
            } else if local.usages.len() != usize::from(g.count)
                || local.first.is_some()
                || local.last.is_some()
            {
                return;
            }
            for n in 0..g.count {
                let Some(usage) = local.usage(n).filter(|u| u >> 16 == PAGE >> 16) else {
                    return;
                };
                if let Some(i) = USAGES.iter().position(|&u| usage == u)
                    && fields[i].replace((before + n) as u8).is_some()
                {
                    return;
                }
            }
            fmt.kind = Kind::Buttons(fields);
        } else {
            return;
        }
        *self = Self::Open(fmt);
    }

    pub(super) fn complete(self, offsets: &[u16; 256], packet: usize) -> Option<Format> {
        let Self::Open(fmt) = self else { return None };
        if offsets[usize::from(fmt.id)] != fmt.total
            || usize::from(fmt.total).div_ceil(8) + usize::from(fmt.id != 0) > packet
        {
            return None;
        }
        match fmt.kind {
            Kind::Selectors { .. } => Some(fmt),
            Kind::Buttons(fields) if fields.iter().any(Option::is_some) => Some(fmt),
            _ => None,
        }
    }
}

impl Format {
    pub(super) fn bind(self, packet: usize) -> VolumeKeys {
        VolumeKeys {
            format: self,
            packet,
            held: 0,
        }
    }

    fn pressed(self, body: &[u8]) -> Option<u8> {
        let mut pressed = 0;
        match self.kind {
            Kind::Selectors { bits, count, max } => {
                for index in 0..count {
                    let field = Field {
                        start: u16::from(index) * u16::from(bits),
                        bits,
                    };
                    let value = field.get(body)?;
                    if value > u32::from(max) {
                        return None;
                    }
                    if let Some(i) = USAGES.iter().position(|&u| u == PAGE + value) {
                        pressed |= 1 << i;
                    }
                }
            }
            Kind::Buttons(fields) => {
                for (i, bit) in fields.into_iter().enumerate() {
                    if let Some(bit) = bit {
                        pressed |= ((body[usize::from(bit / 8)] >> (bit % 8)) & 1) << i;
                    }
                }
            }
            Kind::Unset => return None,
        }
        Some(pressed)
    }
}

/// Per-interface latch. An unrelated ID, short packet or invalid selector
/// cannot release a held button and thus retrigger a mute toggle.
pub struct VolumeKeys {
    format: Format,
    packet: usize,
    held: u8,
}

impl VolumeKeys {
    pub fn id(&self) -> u8 {
        self.format.id
    }

    pub fn update(&mut self, bytes: &[u8]) -> Option<VolumeKey> {
        let id = self.id();
        if bytes.len() > self.packet || id != 0 && bytes.first() != Some(&id) {
            return None;
        }
        let data = &bytes[usize::from(id != 0)..];
        let size = usize::from(self.format.total).div_ceil(8);
        let (body, tail) = data.split_at_checked(size)?;
        if tail.iter().any(|&byte| byte != 0) {
            return None;
        }
        let pressed = self.format.pressed(body)?;
        let previous = core::mem::replace(&mut self.held, pressed);
        if pressed & previous != 0 {
            return None;
        }
        match pressed {
            1 => Some(VolumeKey::Mute),
            2 => Some(VolumeKey::Louder),
            4 => Some(VolumeKey::Quieter),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
