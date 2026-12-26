//! One presentation target per monitor. Most updates are simple row
//! copies. A scaled or mirrored output uses precomputed pixel centers and
//! bilinear interpolation, including across parallel raster band seams.
use super::*;

#[derive(Debug, Clone, Copy)]
struct Sample {
    lo: usize,
    hi: usize,
    weight: u32,
}
fn taps(src: usize, origin: usize, dst: usize) -> Vec<Sample> {
    (0..dst)
        .map(|p| {
            let value = (((p * 2 + 1) * src * 128 / dst).saturating_sub(128)).min((src - 1) * 256);
            let lo = value / 256;
            let weight = (value & 255) as u32;
            Sample {
                lo: origin + lo,
                hi: origin + lo + usize::from(weight != 0),
                weight,
            }
        })
        .collect()
}

#[inline(always)]
fn mix(a: u32, b: u32, w: u32) -> u32 {
    if w == 0 {
        return a;
    }
    let blend = |x: u32, y: u32| {
        (((x & 0xff00ff) * (256 - w) + (y & 0xff00ff) * w + 0x800080) >> 8) & 0xff00ff
    };
    blend(a, b) | (blend(a >> 8, b >> 8) << 8)
}

/// Copy plan for one validated screen and source rectangle.
pub struct Blit {
    src: Rect,
    width: usize,
    height: usize,
    rotation: u16,
    left: usize,
    top: usize,
    x: Vec<Sample>,
    y: Vec<Sample>,
    direct: bool,
}

impl Blit {
    /// Precompute positions and letterboxing only when a mode changes.
    pub fn new(screen: Screen, src: Rect) -> Option<Self> {
        if screen.role == Role::Off
            || !safe_mode(screen.mode)
            || src.width == 0
            || src.height == 0
            || src.right() > 16384
            || src.bottom() > 16384
            || !matches!(screen.rotation, 0 | 90 | 180 | 270)
        {
            return None;
        }
        let (w, h) = oriented(screen.mode, screen.rotation);
        let (w, h) = (w as usize, h as usize);
        let mut vw = w;
        let mut vh = h;
        if screen.role == Role::Mirror {
            // Fit in the panel's physical shape first, then map the bars
            // back into framebuffer pixels. A 16:9 signal feeding a 32:9
            // panel must still have bars when mirroring a 16:9 desktop.
            let (pw, ph) = oriented(screen.aspect.logical(screen.mode), screen.rotation);
            let x = u64::from(pw) * src.height as u64;
            let y = u64::from(ph) * src.width as u64;
            if x > y {
                vw = (w as u64 * y / x).max(1) as usize;
            } else {
                vh = (h as u64 * x / y).max(1) as usize;
            }
        }
        let direct =
            screen.rotation == 0 && src.width == w && src.height == h && vw == w && vh == h;
        let (x, y) = if direct {
            (Vec::new(), Vec::new())
        } else {
            (taps(src.width, src.x, vw), taps(src.height, src.y, vh))
        };
        Some(Self {
            src,
            width: screen.mode.width as usize,
            height: screen.mode.height as usize,
            rotation: screen.rotation,
            left: (w - vw) / 2,
            top: (h - vh) / 2,
            x,
            y,
            direct,
        })
    }

    /// Required destination buffer length, in pixels.
    pub fn pixels(&self) -> usize {
        self.width * self.height
    }

    /// Inverse of the blit for a tablet attached to this output. Aspect
    /// ratio bars never target controls along the edge of the mirror.
    pub fn pointer(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        let col = ((x * self.width as f32) as usize).min(self.width - 1);
        let row = ((y * self.height as f32) as usize).min(self.height - 1);
        if self.direct {
            return Some((self.src.x + col, self.src.y + row));
        }
        let (u, v) = match self.rotation {
            90 => (row, self.width - 1 - col),
            180 => (self.width - 1 - col, self.height - 1 - row),
            270 => (self.height - 1 - row, col),
            _ => (col, row),
        };
        let nearest = |s: &Sample| if s.weight >= 128 { s.hi } else { s.lo };
        Some((
            nearest(self.x.get(u.checked_sub(self.left)?)?),
            nearest(self.y.get(v.checked_sub(self.top)?)?),
        ))
    }

    fn rotated(&self, x: usize, y: usize, w: usize, h: usize) -> Rect {
        let (x, y) = (x + self.left, y + self.top);
        match self.rotation {
            90 => Rect::new(self.width - y - h, x, h, w),
            180 => Rect::new(self.width - x - w, self.height - y - h, w, h),
            270 => Rect::new(y, self.height - x - w, h, w),
            _ => Rect::new(x, y, w, h),
        }
    }

    /// Project an updated rectangle into scanout pixel coordinates. Source
    /// coordinates include the virtual desktop origin. The optional next
    /// row is read-only and belongs to the adjacent band. For a whole
    /// framebuffer supply an empty slice and first row zero.
    pub fn copy_band(
        &self,
        src: &[u32],
        stride: usize,
        first: usize,
        next: &[u32],
        dirty: Rect,
        dst: &mut [u32],
    ) -> Option<Rect> {
        if stride < self.src.right() || dst.len() < self.pixels() || src.len() < stride {
            return None;
        }
        let clipped = self.src.intersect(dirty)?;
        let end = first.checked_add(src.len() / stride)?;
        if self.direct {
            let start = clipped.y.max(first);
            let stop = clipped.bottom().min(end);
            if stop <= start {
                return None;
            }
            let out_x = clipped.x - self.src.x;
            for row in start..stop {
                let a = (row - first) * stride + clipped.x;
                let b = (row - self.src.y) * self.width + out_x;
                dst[b..b + clipped.width].copy_from_slice(&src[a..a + clipped.width]);
            }
            return Some(Rect::new(
                out_x,
                start - self.src.y,
                clipped.width,
                stop - start,
            ));
        }
        // A row belongs to the band containing its first sample. Damage
        // includes the footprint of both taps, even across a band boundary.
        let x0 = self.x.partition_point(|s| s.hi < clipped.x);
        let x1 = self.x.partition_point(|s| s.lo < clipped.right());
        let y0 = self.y.partition_point(|s| s.hi < clipped.y || s.lo < first);
        let y1 = self.y.partition_point(|s| s.lo < clipped.bottom().min(end));
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let (inc, dec) = match self.rotation {
            90 => (self.width, 0),
            180 => (0, 1),
            270 => (0, self.width),
            _ => (1, 0),
        };
        for y in y0..y1 {
            let sample = self.y[y];
            let lo = &src[(sample.lo - first) * stride..];
            let hi = if sample.hi == end {
                if next.len() >= stride { next } else { lo }
            } else {
                &src[(sample.hi - first) * stride..]
            };
            let r = self.rotated(x0, y, 1, 1);
            let mut pos = r.y * self.width + r.x;
            for x in &self.x[x0..x1] {
                let top = mix(lo[x.lo], lo[x.hi], x.weight);
                let bottom = mix(hi[x.lo], hi[x.hi], x.weight);
                dst[pos] = mix(top, bottom, sample.weight);
                pos = (pos + inc).wrapping_sub(dec);
            }
        }
        Some(self.rotated(x0, y0, x1 - x0, y1 - y0))
    }
}

/// Independent pending region and presentation deadline for one scanout.
#[derive(Clone, Copy, Debug, Default)]
pub struct Damage {
    region: Option<Rect>,
    deadline: f64,
    previous: Option<f64>,
    minimum_us: Option<u64>,
    frames: u32,
    pixels: u64,
}
impl Damage {
    /// Accumulate skipped frames. A later present must include every change.
    pub fn mark(&mut self, rect: Rect) {
        if rect.width == 0 || rect.height == 0 {
            return;
        }
        self.region = Some(if let Some(old) = self.region {
            let x = old.x.min(rect.x);
            let y = old.y.min(rect.y);
            Rect::new(
                x,
                y,
                old.right().max(rect.right()) - x,
                old.bottom().max(rect.bottom()) - y,
            )
        } else {
            rect
        });
    }

    /// Drain the accumulated damage when this output is ready. Timestamps
    /// are monotonic seconds. No frame is sent just because a deadline passed.
    pub fn due(&mut self, now: f64, limit: u8) -> Option<Rect> {
        if !now.is_finite() || now < self.deadline {
            return None;
        }
        let r = self.region.take()?;
        if let Some(last) = self.previous.replace(now) {
            let gap = ((now - last) * 1_000_000.) as u64;
            self.minimum_us = Some(self.minimum_us.map_or(gap, |us| us.min(gap)));
        }
        self.frames = self.frames.saturating_add(1);
        self.pixels = self
            .pixels
            .saturating_add(r.width.saturating_mul(r.height) as u64);
        self.deadline = now + 1. / f64::from(limit.max(1));
        Some(r)
    }

    /// Return frames, pixels and shortest interval between submissions in
    /// microseconds. Reading counters does not change pending damage or pacing.
    pub fn take_stats(&mut self) -> (u32, u64, Option<u64>) {
        (
            core::mem::take(&mut self.frames),
            core::mem::take(&mut self.pixels),
            self.minimum_us.take(),
        )
    }
}
