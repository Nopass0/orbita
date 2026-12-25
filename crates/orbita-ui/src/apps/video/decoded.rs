//! One pixel converter and one allocation budget for all stateful video
//! codecs. A cursor can be transferred between the AP and presentation
//! without releasing its memory charge.
use super::{Error, Picture};
use crate::gfx::bitmap::BitmapWallpaper;
use alloc::{sync::Arc, vec::Vec};
use core::sync::atomic::{AtomicUsize, Ordering};

static NEXT_STREAM: AtomicUsize = AtomicUsize::new(1usize << (usize::BITS - 1));
static RESERVED: AtomicUsize = AtomicUsize::new(0);
const BUDGET: usize = 96 * 1024 * 1024;

pub(super) fn identity() -> usize {
    NEXT_STREAM.fetch_add(super::avi::MAX_FRAMES, Ordering::Relaxed)
}

pub(super) struct Reservation(usize);
impl Reservation {
    pub(super) fn new(size: usize) -> Result<Self, Error> {
        RESERVED
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |old| {
                old.checked_add(size).filter(|&v| v <= BUDGET)
            })
            .map_err(|_| Error::Limit)?;
        Ok(Self(size))
    }
}
impl Drop for Reservation {
    fn drop(&mut self) {
        RESERVED.fetch_sub(self.0, Ordering::Relaxed);
    }
}

pub(super) struct Yuv {
    y: i32,
    offset: i32,
    rv: i32,
    gu: i32,
    gv: i32,
    bu: i32,
}
impl Yuv {
    pub(super) fn new(full: bool, bt709: bool) -> Self {
        // Fixed-point Q8 coefficients rounded from BT.601 and BT.709.
        let [y, offset, rv, gu, gv, bu] = match (full, bt709) {
            (false, false) => [298, 16, 409, 100, 208, 516],
            (false, true) => [298, 16, 459, 55, 136, 541],
            (true, false) => [256, 0, 359, 88, 183, 454],
            (true, true) => [256, 0, 403, 48, 120, 475],
        };
        Self {
            y,
            offset,
            rv,
            gu,
            gv,
            bu,
        }
    }
    #[inline]
    pub(super) fn chroma(&self, u: u8, v: u8) -> [i32; 3] {
        let (u, v) = (i32::from(u) - 128, i32::from(v) - 128);
        [self.rv * v, -self.gu * u - self.gv * v, self.bu * u]
    }
    #[inline]
    pub(super) fn pixel(&self, y: u8, channels: [i32; 3]) -> u32 {
        let luma = (i32::from(y) - self.offset) * self.y + 128;
        let [r, g, b] = channels.map(|ch| ((luma + ch) >> 8).clamp(0, 255) as u8);
        u32::from_be_bytes([255, r, g, b])
    }
}

impl Yuv {
    pub(super) fn picture(
        &self,
        index: usize,
        id: usize,
        width: usize,
        height: usize,
        planes: [(&[u8], usize); 3],
    ) -> Result<Picture, Error> {
        let [(y, ys), (u, us), (v, vs)] = planes;
        for (i, (plane, stride)) in planes.into_iter().enumerate() {
            let divisor = if i == 0 { 1 } else { 2 };
            let minimum = stride
                .checked_mul(height.div_ceil(divisor))
                .ok_or(Error::Limit)?;
            if stride < width.div_ceil(divisor) || plane.len() < minimum {
                return Err(Error::Frame);
            }
        }
        let mut pixels = Vec::new();
        pixels
            .try_reserve_exact(width * height)
            .map_err(|_| Error::Limit)?;
        for row in 0..height {
            let y = &y[row * ys..][..width];
            let u = &u[(row / 2) * us..];
            let v = &v[(row / 2) * vs..];
            let mut pairs = y.chunks_exact(2);
            for (i, pair) in pairs.by_ref().enumerate() {
                let rgb = self.chroma(u[i], v[i]);
                pixels.push(self.pixel(pair[0], rgb));
                pixels.push(self.pixel(pair[1], rgb));
            }
            if let Some(&last) = pairs.remainder().first() {
                pixels.push(self.pixel(last, self.chroma(u[width / 2], v[width / 2])));
            }
        }
        Ok(Picture {
            index,
            identity: id ^ index,
            image: Arc::new(BitmapWallpaper::video(width, height, pixels).ok_or(Error::Frame)?),
        })
    }
}
