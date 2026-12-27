//! A window update is computed from two immutable, owned surfaces. It
//! contains no pointer or client-supplied damage. A compositor may skip
//! intermediate generations, in which case it must redraw the whole card.
use super::{PreviewDraw, bitmap::BitmapWallpaper};
use crate::geom::Rect;

/// An optional one-generation repaint hint for a native window. Only the
/// software renderer consumes it. Other backends may repaint normally.
#[derive(Clone, Copy, Debug)]
pub struct WindowChange {
    pub(super) slot: Option<(usize, u64)>,
    pub(super) previous: usize,
    pub(super) current: usize,
    size: (usize, usize),
    // Half-open source pixels, including all changes after alpha compositing.
    pixels: [usize; 4],
}

impl WindowChange {
    pub(crate) fn between(
        previous: usize,
        old: &BitmapWallpaper,
        current: usize,
        new: &BitmapWallpaper,
    ) -> Option<Self> {
        let size @ (w, h) = new.dimensions();
        if previous == current || w == 0 || h == 0 || w.checked_mul(h)? > 2 << 20 {
            return None;
        }
        let before = old.native_surface(w as u32, h as u32)?;
        let after = new.native_surface(w as u32, h as u32)?;
        if before.len() != w * h || after.len() != before.len() {
            return None;
        }
        let mut left = w;
        let mut right = 0;
        let mut top = h;
        let mut bottom = 0;
        for (y, (a, b)) in before
            .chunks_exact(w)
            .zip(after.chunks_exact(w))
            .enumerate()
        {
            // Equal scanlines use the slice equality fast path. Scan only
            // outside the already known horizontal span on changed rows.
            if a == b {
                continue;
            }
            top = top.min(y);
            bottom = y + 1;
            if a[..left] != b[..left] {
                left = a[..left].iter().zip(b).position(|(x, y)| x != y)?;
            }
            if a[right..] != b[right..] {
                right += 1 + a[right..]
                    .iter()
                    .zip(&b[right..])
                    .rposition(|(x, y)| x != y)?;
            }
            // An almost full scene change does not merit a finer bound.
            if left == 0 && right == w && top == 0 && bottom * 4 >= h * 3 {
                return None;
            }
        }
        Some(Self {
            slot: None,
            previous,
            current,
            size,
            pixels: [left, top, right, bottom],
        })
    }

    pub(super) fn project(self, photo: &PreviewDraw) -> Option<Rect> {
        let [x, y, w, h] = photo.card;
        if self.slot != Some((photo.position, photo.stream?))
            || photo.identity != self.current
            || photo.image.dimensions() != self.size
            || !(1..=8192).contains(&w)
            || !(1..=8192).contains(&h)
            || x.unsigned_abs() > 32768
            || y.unsigned_abs() > 32768
        {
            return None;
        }
        let [l, t, r, b] = self.pixels;
        if l >= r || t >= b {
            return Some(Rect::ZERO);
        }
        let (sw, sh) = self.size;
        let scale = (w as f32 / sw as f32).max(h as f32 / sh as f32);
        let (x0, x1) = extent(l, r, w as usize, sw, scale);
        let (y0, y1) = extent(t, b, h as usize, sh, scale);
        Some(Rect::new(
            (x + x0 as i32) as f32,
            (y + y0 as i32) as f32,
            (x1 - x0) as f32,
            (y1 - y0) as f32,
        ))
    }
}

// Use the very same source taps as the cover scaler, including fractional
// enlargement and centre cropping. Both tap coordinates are monotone.
fn extent(lo: usize, hi: usize, dest: usize, src: usize, scale: f32) -> (usize, usize) {
    if scale == 1. && dest == src {
        return (lo, hi);
    }
    let bound = |upper: bool| {
        let (mut start, mut end) = (0, dest);
        while start < end {
            let at = (start + end) / 2;
            let (left, right, _) = super::bitmap::sample_axis(at, dest, src, scale);
            if if upper { left < hi } else { right < lo } {
                start = at + 1;
            } else {
                end = at;
            }
        }
        start
    };
    (bound(false), bound(true))
}

#[cfg(test)]
mod tests;
