//! One Digitizers / Pen application containing a single Stylus collection.
//! The pen owns one complete input report. A different Report ID on the same
//! USB endpoint can still carry a keyboard, volume keys or a relative mouse.
use super::{Field, Globals, Local, PointerFormat, X, Y};

pub(super) const PEN: u32 = 0x000d_0002;
const STYLUS: u32 = 0x000d_0020;
const PRESSURE: u32 = 0x000d_0030;
// Tip, barrel and secondary barrel correspond to desktop buttons 1, 2 and 3.
const SWITCHES: [u32; 6] = [
    0x000d_0042,
    0x000d_0044,
    0x000d_005a,
    0x000d_0032,
    0x000d_003c,
    0x000d_0045,
];

/// Absolute pen coordinates, normalized independently to 0 through 65535.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PenPosition {
    /// Horizontal position, increasing to the right.
    pub x: u16,
    /// Vertical position, increasing downwards.
    pub y: u16,
}

impl PenPosition {
    /// Round to the nearest physical pixel, including both edges of the canvas.
    pub fn pixels(self, width: u32, height: u32) -> (u32, u32) {
        let project = |value: u16, size: u32| {
            ((u64::from(value) * u64::from(size.saturating_sub(1)) + 32767) / 65535) as u32
        };
        (project(self.x, width), project(self.y, height))
    }
}

/// One complete pen report. Leaving proximity releases all pen buttons without
/// repositioning the pointer, even when the device fills its axes with garbage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PenSample {
    /// None while the pen is out of range.
    pub position: Option<PenPosition>,
    /// Desktop button bits for tip and side switches. An eraser cannot click.
    pub buttons: u8,
    /// Valid tip pressure normalized to 0 through 65535, independent of clicks.
    pub pressure: Option<u16>,
}

#[derive(Clone, Copy)]
struct Axis {
    field: Field,
    min: u32,
    max: u32,
}

impl Axis {
    fn read(self, data: &[u8]) -> Option<u16> {
        let raw = self.field.get(data)?;
        if !(self.min..=self.max).contains(&raw) {
            return None;
        }
        let span = self.max - self.min;
        Some((((raw - self.min) * 65535 + span / 2) / span) as u16)
    }
}

#[derive(Default)]
pub(super) struct Format {
    id: u8,
    total: u16,
    switches: [Option<Field>; 6],
    axes: [Option<Axis>; 3],
}

#[derive(Default)]
pub(super) enum Candidate {
    #[default]
    Empty,
    Application,
    Stylus(Format),
    Invalid,
}

impl Candidate {
    pub(super) fn collection(
        &mut self,
        depth: usize,
        kind: u32,
        parent: Option<u32>,
        local: &Local,
    ) {
        let single = local.usages.len() == 1 && local.first.is_none() && local.last.is_none();
        if kind == 1 && local.usage(0) == Some(PEN) {
            *self = if single && depth == 0 && matches!(self, Self::Empty) {
                Self::Application
            } else {
                Self::Invalid
            };
        } else if parent == Some(PEN) {
            *self = if single
                && local.usages[0] == STYLUS
                && depth == 1
                && matches!(kind, 0 | 2)
                && matches!(self, Self::Application)
            {
                Self::Stylus(Format::default())
            } else {
                Self::Invalid
            };
        }
    }

    pub(super) fn input(
        &mut self,
        depth: usize,
        g: Globals,
        local: &Local,
        before: u16,
        flags: u32,
    ) {
        if depth == 2
            && let Self::Stylus(fmt) = self
            && fmt.add(g, local, before, flags).is_some()
        {
            return;
        }
        *self = Self::Invalid;
    }

    pub(super) fn complete(self, offsets: &[u16; 256], packet: usize) -> Option<Format> {
        let Self::Stylus(fmt) = self else { return None };
        fmt.switches[0]?; // Tip Switch
        fmt.switches[3]?; // In Range
        if offsets[usize::from(fmt.id)] != fmt.total || fmt.info()?.bytes > packet {
            return None;
        }
        Some(fmt)
    }
}

impl Format {
    fn add(&mut self, g: Globals, local: &Local, before: u16, flags: u32) -> Option<()> {
        if before != self.total || before != 0 && self.id != g.id {
            return None;
        }
        self.id = g.id;
        self.total = before.checked_add(g.bits.checked_mul(g.count)?)?;
        if self.total > 8192 {
            return None;
        }
        if flags & 1 != 0 {
            return Some(()); // Constant padding.
        }
        // Each variable has one unambiguous usage, including packed fields.
        if flags != 2
            || g.bits > 16
            || local.usages.len() != usize::from(g.count)
            || local.first.is_some()
            || local.last.is_some()
        {
            return None;
        }
        for (i, &usage) in local.usages.iter().enumerate() {
            let field = Field {
                start: before + i as u16 * g.bits,
                bits: g.bits as u8,
            };
            if let Some(index) = SWITCHES.iter().position(|&u| u == usage) {
                if g.bits != 1
                    || g.min != Some(0)
                    || g.max != Some(1)
                    || self.switches[index].replace(field).is_some()
                {
                    return None;
                }
            } else if let Some(index) = [X, Y, PRESSURE].iter().position(|&u| u == usage) {
                let (min, max) = (g.min?, g.max?);
                if g.negative
                    || g.bits < 2
                    || min >= max
                    || max >= 1 << g.bits
                    || self.axes[index].replace(Axis { field, min, max }).is_some()
                {
                    return None;
                }
            } else if !(0x000d_003d..=0x000d_0041).contains(&usage) {
                // X/Y tilt, azimuth, altitude and twist occupy report bits only.
                return None;
            }
        }
        Some(())
    }

    pub(super) fn info(&self) -> Option<PointerFormat> {
        Some(PointerFormat {
            id: self.id,
            bytes: usize::from(self.total).div_ceil(8) + usize::from(self.id != 0),
            x_bits: self.axes[0]?.field.bits,
            y_bits: self.axes[1]?.field.bits,
        })
    }

    pub(super) fn decode(&self, data: &[u8], packet: usize) -> Option<PenSample> {
        if data.len() > packet || self.id != 0 && data.first() != Some(&self.id) {
            return None;
        }
        let data = &data[usize::from(self.id != 0)..];
        let (body, tail) = data.split_at_checked(usize::from(self.total).div_ceil(8))?;
        if tail.iter().any(|&byte| byte != 0) {
            return None;
        }
        let pressed = |i: usize| self.switches[i].is_some_and(|field| field.get(body) == Some(1));
        if !pressed(3) {
            return Some(PenSample::default());
        }
        let buttons = if pressed(4) || pressed(5) {
            0 // Invert or Eraser. The desktop has no eraser action.
        } else {
            u8::from(pressed(0)) | (u8::from(pressed(1)) << 1) | (u8::from(pressed(2)) << 2)
        };
        Some(PenSample {
            position: Some(PenPosition {
                x: self.axes[0]?.read(body)?,
                y: self.axes[1]?.read(body)?,
            }),
            buttons,
            pressure: self.axes[2].and_then(|axis| axis.read(body)),
        })
    }
}

#[cfg(test)]
mod tests;
