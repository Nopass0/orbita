//! Bounds checks on firmware-supplied modes and on screen updates.

/// Physical portrait framebuffer geometry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Panel {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

/// Inclusive origin, exclusive extent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Bounds {
    /// First column.
    pub x: u32,
    /// First row.
    pub y: u32,
    /// Width of scanline span.
    pub w: u32,
    /// Number of rows.
    pub h: u32,
}

fn ceil(value: f32) -> u32 {
    let base = value as u32;
    base.saturating_add(u32::from(value > base as f32))
}

impl Panel {
    /// Cap memory before allocating the pixel and layer buffers. Keep
    /// logical width within the phone layout's supported sizes.
    pub fn new(width: u32, height: u32) -> Option<Self> {
        ((320..=1080).contains(&width)
            && (640..=2400).contains(&height)
            && height >= width * 3 / 2
            && height <= width * 5 / 2)
            .then_some(Self { width, height })
    }

    /// The guest has no fractional display scaling under 480 logical pixels.
    pub fn scale(self) -> f32 {
        self.width.max(480) as f32 / 480.
    }

    /// Merge the renderer's snapped damage. One DMA transfer even if there are
    /// dozens of dirty tiles, none when all the rectangles are empty.
    pub fn damage(self, regions: impl IntoIterator<Item = [f32; 4]>) -> Option<Bounds> {
        let (mut x, mut y, mut x1, mut y1) = (self.width, self.height, 0, 0);
        for [left, top, right, bottom] in regions {
            if ![left, top, right, bottom].iter().all(|v| v.is_finite())
                || left >= right
                || top >= bottom
            {
                continue;
            }
            let l = left as u32;
            let t = top as u32;
            let r = ceil(right).min(self.width);
            let b = ceil(bottom).min(self.height);
            if r > l && b > t {
                x = x.min(l);
                y = y.min(t);
                x1 = x1.max(r);
                y1 = y1.max(b);
            }
        }
        (x1 > x && y1 > y).then(|| Bounds {
            x,
            y,
            w: x1 - x,
            h: y1 - y,
        })
    }

    /// Byte offset at the top left of a clipped transfer.
    pub fn offset(self, src: Bounds) -> Option<u64> {
        if src.w == 0
            || src.h == 0
            || src.x.checked_add(src.w)? > self.width
            || src.y.checked_add(src.h)? > self.height
        {
            return None;
        }
        (u64::from(src.y) * u64::from(self.width) + u64::from(src.x)).checked_mul(4)
    }
}

/// Range of one VirtIO ABS axis.
#[derive(Clone, Copy, Debug)]
pub struct Axis {
    min: u32,
    span: u32,
}

impl Axis {
    /// Reject invalid or reversed ranges instead of dividing by zero.
    pub fn new(min: u32, max: u32) -> Option<Self> {
        Some(Self {
            min,
            span: max.checked_sub(min).filter(|v| *v > 0)?,
        })
    }

    /// Clamp even out-of-range reports to the last visible pixel.
    pub fn pixel(self, value: u32, size: u32) -> f32 {
        let delta = value.saturating_sub(self.min).min(self.span);
        let scaled = u64::from(delta) * u64::from(size);
        (scaled / u64::from(self.span)).min(u64::from(size.saturating_sub(1))) as f32
    }
}

/// Translate evdev key numbers to extended-prefix flag and PS/2 set-1
/// make/break code. No aliasing media keys onto printable positions.
pub fn scan(code: u16, down: bool) -> Option<(bool, u8)> {
    let (ext, pos) = match code {
        1..=83 | 86..=88 => (false, code as u8),
        96 => (true, 0x1c),
        97 => (true, 0x1d),
        100 => (true, 0x38),
        102..=111 => (
            true,
            [71, 72, 73, 75, 77, 79, 80, 81, 82, 83][(code - 102) as usize],
        ),
        125 | 126 => (true, (code - 125) as u8 + 0x5b),
        _ => return None,
    };
    Some((ext, if down { pos } else { pos | 0x80 }))
}

/// Coalesces consecutive position samples from a single poll. Stop before a
/// button-up if the frame would otherwise lose the last point of a drag.
#[derive(Default, Debug)]
pub struct MotionBatch {
    moved: bool,
}

impl MotionBatch {
    /// A keyboard report and every button transition own a frame of their
    /// own. A stationary SYN report does not force a redraw.
    pub fn present(&mut self, moved: bool, edge: bool) -> bool {
        self.moved |= moved;
        edge
    }
    /// Preserve one held frame at the latest position before the release.
    pub fn defer_button(&self, held: bool, kind: u16, code: u16) -> bool {
        self.moved && held && kind == 1 && matches!(code, 0x110..=0x112 | 0x14a)
    }
    /// Whether a frame is due after draining the queue.
    pub fn pending(&self) -> bool {
        self.moved
    }
}

#[cfg(test)]
mod batching {
    use super::*;
    #[test]
    fn motion_bursts_are_bounded_by_edges_and_duplicates_are_free() {
        let mut batch = MotionBatch::default();
        assert!(!batch.present(false, false));
        assert!(!batch.pending());
        for _ in 0..42 {
            assert!(!batch.present(true, false));
            assert!(!batch.defer_button(true, 3, 0));
        }
        assert!(batch.pending());
        assert!(!batch.defer_button(false, 1, 0x110));
        assert!(batch.defer_button(true, 1, 0x110));
        assert!(batch.defer_button(true, 1, 0x14a));
        let mut next = MotionBatch::default();
        assert!(!next.defer_button(true, 1, 0x110));
        assert!(next.present(false, true));
    }
}
