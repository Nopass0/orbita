//! Compile USB HID 1.11 short items into bounded input decoders.
//! Relative mice and absolute Digitizers / Pen applications are separate.
//! Offsets are measured per input Report ID, including padding and other
//! collections that share the same ID. No allocation happens on a report.
mod consumer;
mod keyboard;
mod pen;
pub use consumer::{VolumeKey, VolumeKeys};
pub use keyboard::Bitmap;
pub use pen::{PenPosition, PenSample};

use alloc::vec::Vec;

const MAX_DESCRIPTOR: usize = 4096;
const MAX_REPORTS: usize = 16;
const MOUSE: u32 = 0x0001_0002;
const KEYBOARD: u32 = 0x0001_0006;
const X: u32 = 0x0001_0030;
const Y: u32 = 0x0001_0031;
const WHEEL: u32 = 0x0001_0038;
const BUTTON: u32 = 0x0009_0001;

/// A successful parse supplies one or more individually validated layouts.
pub struct MouseReports {
    layouts: Vec<Layout>,
    numbered: bool,
    complete_mouse: bool,
    packet: usize,
    keyboard: Option<keyboard::Format>,
    volume: Option<consumer::Format>,
    pen: Option<pen::Format>,
}

/// First complete pointer layout, for hardware diagnostics. A Report ID
/// of zero means there is no ID prefix. Bytes include the prefix if used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PointerFormat {
    pub id: u8,
    pub bytes: usize,
    pub x_bits: u8,
    pub y_bits: u8,
}

/// Relative changes with the previous state of unreported buttons preserved.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Motion {
    pub buttons: u8,
    pub dx: i16,
    pub dy: i16,
    pub wheel: i16,
}

#[derive(Clone, Copy)]
struct Field {
    start: u16,
    bits: u8,
}

impl Field {
    // At most three little-endian bytes for a 16-bit, unaligned axis.
    fn get(self, data: &[u8]) -> Option<u32> {
        let start = usize::from(self.start);
        let end = start + usize::from(self.bits);
        let bytes = data.get(start / 8..end.div_ceil(8))?;
        let mut word = 0;
        for (i, &byte) in bytes.iter().enumerate() {
            word |= u32::from(byte) << (i * 8);
        }
        Some((word >> (start % 8)) & ((1 << self.bits) - 1))
    }

    fn signed(self, data: &[u8]) -> Option<i16> {
        let shift = 16 - self.bits;
        Some(((self.get(data)? as i16) << shift) >> shift)
    }
}

#[derive(Default)]
struct Layout {
    id: u8,
    len: usize,
    buttons: [Option<Field>; 3],
    axes: [Option<Field>; 3],
}

#[derive(Clone, Copy, Default)]
struct Globals {
    page: u32,
    bits: u16,
    count: u16,
    id: u8,
    negative: bool,
    min: Option<u32>,
    max: Option<u32>,
}

#[derive(Default)]
struct Local {
    usages: Vec<u32>,
    first: Option<u32>,
    last: Option<u32>,
}

impl Local {
    fn usage(&self, index: u16) -> Option<u32> {
        if let Some(&usage) = self.usages.get(usize::from(index)) {
            return Some(usage);
        }
        if let (Some(first), Some(last)) = (self.first, self.last) {
            let usage = first.checked_add(u32::from(index))?;
            return (usage <= last && usage >> 16 == first >> 16).then_some(usage);
        }
        None
    }

    fn clear(&mut self) {
        self.usages.clear();
        self.first = None;
        self.last = None;
    }
}

impl MouseReports {
    /// Require a relative mouse layout, including for the BLE mouse profile.
    /// The transport supplies wMaxPacketSize excluding high-bandwidth flags.
    pub fn parse(descriptor: &[u8], packet: u16) -> Option<Self> {
        Self::parse_input(descriptor, packet).filter(|r| r.pointer_format().is_some())
    }

    /// Configure a volume latch for a verified Consumer Control report.
    pub fn volume_keys(&self) -> Option<VolumeKeys> {
        self.volume.map(|format| format.bind(self.packet))
    }

    /// Compile the USB interface report descriptor after SET_CONFIGURATION.
    /// Relative-only consumers must continue to use `parse`.
    pub fn parse_input(descriptor: &[u8], packet: u16) -> Option<Self> {
        if !(1..=1024).contains(&packet) || !(1..=MAX_DESCRIPTOR).contains(&descriptor.len()) {
            return None;
        }
        let mut result = Self {
            layouts: Vec::new(),
            numbered: false,
            complete_mouse: false,
            packet: usize::from(packet),
            keyboard: None,
            volume: None,
            pen: None,
        };
        let mut rest = descriptor;
        let mut offsets = [0u16; 256];
        let mut collections = [None; 16];
        let mut mouse_apps = 0;
        let mut keyboard = keyboard::Candidate::default();
        let mut volume = consumer::Candidate::default();
        let mut pen = pen::Candidate::default();
        let mut depth: usize = 0;
        let mut global = Globals::default();
        let mut stack = Vec::new();
        let mut local = Local::default();
        while let Some((&prefix, tail)) = rest.split_first() {
            let n = [0, 1, 2, 4][usize::from(prefix & 3)];
            let (bytes, next) = tail.split_at_checked(n)?;
            rest = next;
            let mut word = [0; 4];
            word[..n].copy_from_slice(bytes);
            let value = u32::from_le_bytes(word);
            match prefix & 0xfc {
                0x00 | 0xfc => return None, // reserved, transfer padding or a long item
                0x04 => global.page = u32::from(u16::try_from(value).ok()?),
                0x14 => {
                    global.negative = bytes.last().is_some_and(|b| b & 0x80 != 0);
                    global.min = (n != 0).then_some(value);
                }
                0x24 => global.max = (n != 0).then_some(value),
                0x74 => global.bits = value.try_into().ok()?,
                0x84 => {
                    if !(1..=255).contains(&value) || offsets[0] != 0 {
                        return None;
                    }
                    global.id = value as u8;
                    result.numbered = true;
                }
                0x94 => global.count = value.try_into().ok()?,
                0xa4 if stack.len() < 8 => stack.push(global),
                0xa4 => return None,
                0xb4 => global = stack.pop()?,
                key @ (0x08 | 0x18 | 0x28) => {
                    let code = if n == 4 {
                        value
                    } else {
                        global.page << 16 | value
                    };
                    match key {
                        0x08 => local.usages.push(code),
                        0x18 => local.first = Some(code),
                        _ => local.last = Some(code),
                    }
                }
                0xa8 => return None, // alternative delimiter sets are ambiguous
                0xa0 => {
                    let parent = depth.checked_sub(1).and_then(|i| collections[i]);
                    pen.collection(depth, value, parent, &local);
                    *collections.get_mut(depth)? = if value == 1 {
                        let usage = local.usage(0);
                        if usage == Some(MOUSE) {
                            mouse_apps += 1;
                        } else if usage == Some(KEYBOARD) {
                            keyboard.begin(depth, &local);
                        } else if usage == Some(consumer::APPLICATION) {
                            volume.begin(depth, &local);
                        }
                        usage
                    } else {
                        parent
                    };
                    depth += 1;
                }
                0xc0 => depth = depth.checked_sub(1)?,
                0x80 => {
                    if global.bits == 0 || global.count == 0 || result.numbered && global.id == 0 {
                        return None;
                    }
                    let offset = &mut offsets[usize::from(global.id)];
                    let before = *offset;
                    *offset = before.checked_add(global.bits.checked_mul(global.count)?)?;
                    // Constant and array fields occupy bits but cannot move a mouse.
                    let app = depth.checked_sub(1).and_then(|i| collections[i]);
                    if app == Some(KEYBOARD) {
                        keyboard.input(global, &local, before, value);
                    } else if app == Some(consumer::APPLICATION) {
                        volume.input(global, &local, before, value);
                    } else if app == Some(pen::PEN) {
                        pen.input(depth, global, &local, before, value);
                    }
                    if app == Some(MOUSE) && value & 3 == 2 {
                        let payload = packet - u16::from(result.numbered);
                        if *offset > payload * 8 {
                            return None;
                        }
                        result.fields(global, &local, before, value & 4 != 0)?;
                    }
                }
                _ => {}
            }
            if prefix & 12 == 0 {
                local.clear();
            }
        }
        if depth != 0 || !stack.is_empty() || !rest.is_empty() {
            return None;
        }
        result.keyboard = keyboard.complete(&offsets, result.packet);
        result.volume = volume.complete(&offsets, result.packet);
        result.pen = pen.complete(&offsets, result.packet);
        for layout in &mut result.layouts {
            layout.len = usize::from(offsets[usize::from(layout.id)]).div_ceil(8);
        }
        let layout_count = result.layouts.len();
        result
            .layouts
            .retain(|layout| layout.len + usize::from(result.numbered) <= result.packet);
        result.complete_mouse = mouse_apps == 1 && layout_count == result.layouts.len();
        if result.pointer_format().is_none() {
            if result.keyboard.is_none() && result.volume.is_none() && result.pen.is_none() {
                return None;
            }
            // Never apply stray relative button/axis reports on a pipe
            // that only supplies a pen, keyboard or volume controls.
            result.layouts.clear();
        }
        Some(result)
    }

    fn fields(&mut self, g: Globals, local: &Local, before: u16, relative: bool) -> Option<()> {
        // Some receivers prepend a vendor word to packed axes. Its bits
        // occupy space, but never constitute a button or an axis. Only
        // skip wide values with explicit vendor-defined usages. The input
        // size and Report ID prefix were checked before iterating here.
        if g.bits > 16 {
            return (0..g.count)
                .all(|i| local.usage(i).is_some_and(|u| u >> 16 >= 0xff00))
                .then_some(());
        }
        for i in 0..g.count {
            let Some(usage) = local.usage(i) else {
                continue;
            };
            let index = match usage {
                X | Y | WHEEL if relative && g.negative && g.bits >= 2 => match usage {
                    X => 0,
                    Y => 1,
                    _ => 2,
                },
                BUTTON..=0x0009_0003 if !relative => (usage - BUTTON) as usize + 3,
                _ => continue,
            };
            let slot = match self.layouts.iter().position(|l| l.id == g.id) {
                Some(i) => i,
                None if self.layouts.len() < MAX_REPORTS => {
                    self.layouts.push(Layout {
                        id: g.id,
                        ..Layout::default()
                    });
                    self.layouts.len() - 1
                }
                None => return None,
            };
            let layout = &mut self.layouts[slot];
            let field = if index < 3 {
                &mut layout.axes[index]
            } else {
                &mut layout.buttons[index - 3]
            };
            if field.is_some() {
                return None;
            }
            *field = Some(Field {
                start: before + i * g.bits,
                bits: g.bits as u8,
            });
        }
        Some(())
    }

    /// Whether this endpoint can drive the USB desktop cursor.
    pub fn has_pointer(&self) -> bool {
        self.pen.is_some() || self.pointer_format().is_some()
    }

    /// Metadata for the single validated USB pen, excluding user samples.
    pub fn pen_format(&self) -> Option<PointerFormat> {
        self.pen.as_ref()?.info()
    }

    /// Decode only a complete USB pen report, without changing button state.
    pub fn pen_sample(&self, data: &[u8]) -> Option<PenSample> {
        self.pen.as_ref()?.decode(data, self.packet)
    }

    /// Keyboard Report ID. Zero denotes a report without an ID prefix.
    pub fn keyboard_id(&self) -> Option<u8> {
        self.keyboard.map(|k| k.id)
    }

    /// Preallocate per-endpoint state only for a supported key bitmap.
    /// The existing receiver handles a six-key array report directly.
    pub fn keyboard_bitmap(&self) -> Option<Bitmap> {
        self.keyboard?.bitmap(self.packet)
    }

    /// Extract a validated 8-byte keyboard payload for BootKeyboard::update.
    /// No state changes for pointer packets, unrelated IDs or short data.
    pub(super) fn keyboard_payload<'a>(&self, data: &'a [u8]) -> Option<&'a [u8; 8]> {
        self.keyboard?.payload(data, self.packet)
    }

    /// An unrelated keyboard, media or vendor report never changes buttons.
    pub fn decode(&self, data: &[u8], previous: u8) -> Option<Motion> {
        if data.len() > self.packet {
            return None;
        }
        let (id, data) = if self.numbered {
            let (&id, payload) = data.split_first()?;
            (id, payload)
        } else {
            (0, data)
        };
        let layout = self.layouts.iter().find(|l| l.id == id)?;
        let data = data.get(..layout.len)?;
        let mut buttons = previous & 7;
        for (i, field) in layout.buttons.iter().enumerate() {
            if let Some(field) = field {
                buttons = (buttons & !(1 << i)) | ((field.get(data)? != 0) as u8) << i;
            }
        }
        let mut axes = [0; 3];
        for (value, field) in axes.iter_mut().zip(layout.axes) {
            if let Some(field) = field {
                *value = field.signed(data)?;
            }
        }
        Some(Motion {
            buttons,
            dx: axes[0],
            dy: axes[1],
            wheel: axes[2],
        })
    }

    /// Relative mouse metadata only. Never log the user's pointer samples.
    pub fn pointer_format(&self) -> Option<PointerFormat> {
        self.layouts.iter().find_map(|layout| {
            Some(PointerFormat {
                id: layout.id,
                bytes: layout.len + usize::from(self.numbered),
                x_bits: layout.axes[0]?.bits,
                y_bits: layout.axes[1]?.bits,
            })
        })
    }

    /// Number of relative mouse layouts, including separate button IDs.
    pub fn count(&self) -> usize {
        self.layouts.len()
    }

    /// Report IDs and payload lengths without the USB ID prefix. For a
    /// single GATT pointer require all layouts of one mouse application and
    /// a unique source for each button, axis and wheel across report IDs.
    pub(crate) fn mouse_inputs(&self) -> Option<impl Iterator<Item = (u8, usize)> + '_> {
        if !self.complete_mouse || self.layouts.is_empty() {
            return None;
        }
        let mut seen = [false; 6];
        for layout in &self.layouts {
            for (used, field) in seen
                .iter_mut()
                .zip(layout.axes.iter().chain(&layout.buttons))
            {
                if field.is_some() && core::mem::replace(used, true) {
                    return None;
                }
            }
        }
        Some(self.layouts.iter().map(|l| (l.id, l.len)))
    }

    pub fn numbered(&self) -> bool {
        self.numbered
    }
}

#[cfg(test)]
mod tests;
