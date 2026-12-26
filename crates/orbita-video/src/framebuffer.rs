use crate::{Color, PixelFormat, Point, Rect, Size};

/// Basic framebuffer description used by early boot and kernel rendering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FramebufferInfo {
    pub base: *mut u8,
    pub size_bytes: usize,
    pub width: usize,
    pub height: usize,
    pub stride: usize,
    pub bytes_per_pixel: usize,
    pub format: PixelFormat,
}

impl FramebufferInfo {
    /// The full last scanline must fit in the advertised CPU-visible
    /// aperture. Reject wraparound, overlapping rows and unaligned stores.
    pub fn valid_aperture(self) -> bool {
        let start = self.base as usize;
        start != 0
            && start.is_multiple_of(4)
            && self.width != 0
            && self.height != 0
            && self.stride >= self.width
            && self.bytes_per_pixel == 4
            && self
                .stride
                .checked_mul(self.height)
                .and_then(|n| n.checked_mul(4))
                .is_some_and(|need| need <= self.size_bytes)
            && start
                .checked_add(self.size_bytes)
                .is_some_and(|end| end <= (1u64 << 47) as usize)
    }

    /// Two GOP handles can point at the same console surface. Never
    /// treat aliases as independent screens, even with different pitches.
    pub fn overlaps(self, other: Self) -> bool {
        let (a, b) = (self.base as usize, other.base as usize);
        a < b.saturating_add(other.size_bytes) && b < a.saturating_add(self.size_bytes)
    }

    pub const fn size(self) -> Size {
        Size::new(self.width, self.height)
    }
}

/// A linear framebuffer backed by raw memory.
pub struct Framebuffer {
    pub info: FramebufferInfo,
}

impl Framebuffer {
    pub const fn new(info: FramebufferInfo) -> Self {
        Self { info }
    }

    pub const fn width(&self) -> usize {
        self.info.width
    }

    pub const fn height(&self) -> usize {
        self.info.height
    }

    pub const fn size(&self) -> Size {
        self.info.size()
    }

    pub fn fill(&mut self, color: Color) {
        self.fill_rect(Rect::new(0, 0, self.width(), self.height()), color);
    }

    pub fn clear(&mut self) {
        self.fill(Color::BLACK);
    }

    pub fn fill_rect(&mut self, rect: Rect, color: Color) {
        let clipped = match rect.intersect(Rect::new(0, 0, self.width(), self.height())) {
            Some(rect) => rect,
            None => return,
        };

        for y in clipped.y..clipped.bottom() {
            for x in clipped.x..clipped.right() {
                self.write_pixel(x, y, color);
            }
        }
    }

    pub fn draw_rect(&mut self, rect: Rect, color: Color) {
        if rect.width == 0 || rect.height == 0 {
            return;
        }

        let x2 = rect.right().saturating_sub(1);
        let y2 = rect.bottom().saturating_sub(1);
        self.draw_hline(rect.x, rect.y, rect.width, color);
        self.draw_hline(rect.x, y2, rect.width, color);
        self.draw_vline(rect.x, rect.y, rect.height, color);
        self.draw_vline(x2, rect.y, rect.height, color);
    }

    pub fn draw_hline(&mut self, x: usize, y: usize, width: usize, color: Color) {
        if y >= self.height() || width == 0 {
            return;
        }
        let end = core::cmp::min(x.saturating_add(width), self.width());
        for px in x..end {
            self.write_pixel(px, y, color);
        }
    }

    pub fn draw_vline(&mut self, x: usize, y: usize, height: usize, color: Color) {
        if x >= self.width() || height == 0 {
            return;
        }
        let end = core::cmp::min(y.saturating_add(height), self.height());
        for py in y..end {
            self.write_pixel(x, py, color);
        }
    }

    pub fn draw_line(&mut self, from: Point, to: Point, color: Color) {
        let mut x0 = from.x as isize;
        let mut y0 = from.y as isize;
        let x1 = to.x as isize;
        let y1 = to.y as isize;
        let dx = (x1 - x0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let dy = -(y1 - y0).abs();
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut err = dx + dy;

        loop {
            if x0 >= 0 && y0 >= 0 {
                self.write_pixel(x0 as usize, y0 as usize, color);
            }
            if x0 == x1 && y0 == y1 {
                break;
            }
            let e2 = err * 2;
            if e2 >= dy {
                err += dy;
                x0 += sx;
            }
            if e2 <= dx {
                err += dx;
                y0 += sy;
            }
        }
    }

    pub fn draw_circle(&mut self, center: Point, radius: usize, color: Color) {
        let mut x = radius as isize;
        let mut y = 0isize;
        let mut err = 1isize - x;

        while x >= y {
            self.plot_circle_points(center, x, y, color);
            y += 1;
            if err < 0 {
                err += 2 * y + 1;
            } else {
                x -= 1;
                err += 2 * (y - x) + 1;
            }
        }
    }

    pub fn draw_checkerboard(&mut self, tile: usize, a: Color, b: Color) {
        if tile == 0 {
            return;
        }
        for y in 0..self.height() {
            for x in 0..self.width() {
                let choose_a = ((x / tile) + (y / tile)) % 2 == 0;
                self.write_pixel(x, y, if choose_a { a } else { b });
            }
        }
    }

    pub fn draw_gradient(&mut self, top_left: Color, bottom_right: Color) {
        let width = self.width().max(1);
        let height = self.height().max(1);

        for y in 0..self.height() {
            for x in 0..self.width() {
                let xr = x as u32 * 255 / width as u32;
                let yr = y as u32 * 255 / height as u32;
                let mix = ((xr + yr) / 2) as u8;
                let color = Color::rgba(
                    lerp(top_left.r, bottom_right.r, mix),
                    lerp(top_left.g, bottom_right.g, mix),
                    lerp(top_left.b, bottom_right.b, mix),
                    0xff,
                );
                self.write_pixel(x, y, color);
            }
        }
    }

    /// Present a clipped span of software-rendered `0xAARRGGBB` pixels.
    /// BGR scanout can copy directly (its fourth byte is reserved). RGB
    /// scanout needs the red and blue bytes exchanged. Invalid rows, partial
    /// final scanlines and non-32-bit framebuffer descriptions are ignored.
    ///
    /// # Safety
    /// The framebuffer must provide a writable, aligned mapping for
    /// `info.size_bytes` disjoint from `pixels`, owned by this display thread.
    #[inline]
    pub unsafe fn write_bgra_row(&mut self, x: usize, y: usize, pixels: &[u32]) {
        let info = self.info;
        if y >= info.height
            || x >= info.width
            || pixels.is_empty()
            || info.bytes_per_pixel != 4
            || info.stride < info.width
        {
            return;
        }
        let len = pixels.len().min(info.width - x);
        let Some(row) = y.checked_mul(info.stride) else {
            return;
        };
        if row
            .checked_add(info.width)
            .is_none_or(|end| end > info.size_bytes / 4)
        {
            return;
        }
        // SAFETY: the full visible row fits the caller's disjoint mapping;
        // the span ends at or before the visible width, never in the pitch gap.
        unsafe {
            let dst = info.base.cast::<u32>().add(row + x);
            match info.format {
                PixelFormat::Bgr | PixelFormat::Abgr => {
                    core::ptr::copy_nonoverlapping(pixels.as_ptr(), dst, len);
                }
                PixelFormat::Rgb | PixelFormat::Argb => {
                    for (i, &pixel) in pixels[..len].iter().enumerate() {
                        let [b, g, r, a] = pixel.to_le_bytes();
                        dst.add(i).write(info.format.pack(Color::rgba(r, g, b, a)));
                    }
                }
            }
        }
    }

    /// Copy a rectangle of software-rendered `0xAARRGGBB` pixels to GOP.
    ///
    /// The source begins at the first pixel to present. `stride` counts
    /// source pixels between consecutive rows. `width` is their visible
    /// span. Only complete source spans and completely mapped destination
    /// scanlines are eligible. Horizontal and vertical clipping preserve
    /// both pitches. Large transfers on SSE2 targets stream aligned cache
    /// lines and use one store fence for the entire rectangle.
    ///
    /// # Safety
    /// As in [Self::write_bgra_row], the caller owns the writable
    /// `u32`-aligned framebuffer mapping, disjoint from `pixels`.
    #[inline]
    pub unsafe fn write_bgra_rect(
        &mut self,
        x: usize,
        y: usize,
        pixels: &[u32],
        stride: usize,
        width: usize,
    ) {
        let info = self.info;
        if x >= info.width
            || y >= info.height
            || info.bytes_per_pixel != 4
            || info.stride < info.width
            || width == 0
            || stride < width
            || pixels.len() < width
        {
            return;
        }
        // Include the last full visible scanline even if the mapping ends
        // before its pitch gap. The bound also proves all row offsets fit.
        let Some(last) = (info.size_bytes / 4).checked_sub(info.width) else {
            return;
        };
        let mapped = (last / info.stride + 1).min(info.height);
        let rows = (1 + (pixels.len() - width) / stride).min(mapped.saturating_sub(y));
        let len = width.min(info.width - x);
        if rows == 0 {
            return;
        }

        #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
        if len >= 128 && rows * len >= 32 * 1024 {
            // SAFETY: rows fit both surfaces by construction. Only the
            // full, aligned middle of a scanline uses streaming stores.
            unsafe {
                let dst = info.base.cast::<u32>().add(y * info.stride + x);
                match info.format {
                    PixelFormat::Bgr | PixelFormat::Abgr => {
                        stream_rect::<false, true>(dst, info.stride, pixels, stride, len, rows)
                    }
                    PixelFormat::Rgb => {
                        stream_rect::<true, false>(dst, info.stride, pixels, stride, len, rows)
                    }
                    PixelFormat::Argb => {
                        stream_rect::<true, true>(dst, info.stride, pixels, stride, len, rows)
                    }
                }
            }
            return;
        }
        for i in 0..rows {
            let start = i * stride;
            // SAFETY: same mapping and disjointness as the caller.
            unsafe {
                self.write_bgra_row(x, y + i, &pixels[start..start + len]);
            }
        }
    }

    /// Bulk row copy: packs and writes `pixels` starting at `(x, y)`.
    /// One bounds check and one format decision per row instead of per
    /// pixel — this is the hot path for presenting back buffers.
    pub fn write_row(&mut self, x: usize, y: usize, pixels: &[Color]) {
        if y >= self.height() || x >= self.width() || pixels.is_empty() {
            return;
        }
        let count = pixels.len().min(self.width() - x);
        let row_offset = y
            .saturating_mul(self.info.stride)
            .saturating_add(x)
            .saturating_mul(self.info.bytes_per_pixel);
        let base = self.info.base as *mut u32;
        // Early boot framebuffer writes are raw and intentionally unbuffered.
        unsafe {
            for (i, color) in pixels.iter().take(count).enumerate() {
                base.add(row_offset / 4 + i)
                    .write_volatile(self.info.format.pack(*color));
            }
        }
    }

    pub fn write_pixel(&mut self, x: usize, y: usize, color: Color) {
        if x >= self.width() || y >= self.height() {
            return;
        }
        let offset = y
            .saturating_mul(self.info.stride)
            .saturating_add(x)
            .saturating_mul(self.info.bytes_per_pixel);
        let value = self.info.format.pack(color);
        // Early boot framebuffer writes are raw and intentionally unbuffered.
        unsafe {
            self.info
                .base
                .add(offset)
                .cast::<u32>()
                .write_volatile(value);
        }
    }

    fn plot_circle_points(&mut self, center: Point, x: isize, y: isize, color: Color) {
        let cx = center.x as isize;
        let cy = center.y as isize;
        let points = [
            (cx + x, cy + y),
            (cx + y, cy + x),
            (cx - y, cy + x),
            (cx - x, cy + y),
            (cx - x, cy - y),
            (cx - y, cy - x),
            (cx + y, cy - x),
            (cx + x, cy - y),
        ];

        for (px, py) in points {
            if px >= 0 && py >= 0 {
                self.write_pixel(px as usize, py as usize, color);
            }
        }
    }
}

// A large present goes to scanout memory and is never read back by the
// compositor. Avoid fetching destination cache lines just to overwrite them.
// Complements the small-damage path, which usually writes less than one row.
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
unsafe fn stream_rect<const SWAP: bool, const ALPHA: bool>(
    base: *mut u32,
    pitch: usize,
    pixels: &[u32],
    stride: usize,
    width: usize,
    rows: usize,
) {
    use core::arch::x86_64::*;
    let edge = |v: u32| {
        if SWAP {
            let mask = if ALPHA { 0xff00_ff00 } else { 0x0000_ff00 };
            (v & mask) | (v & 255) << 16 | (v >> 16) & 255
        } else {
            v
        }
    };
    // SAFETY: the caller establishes SSE2, width >= 128 and valid disjoint
    // full rows. A u32-aligned destination has at most 15 leading pixels
    // before a 64-byte boundary. Each 16-pixel body is fully in bounds.
    unsafe {
        for row in 0..rows {
            let src = pixels.as_ptr().add(row * stride);
            let dst = base.add(row * pitch);
            let first = (dst.addr().wrapping_neg() & 63) / 4;
            let end = first + (width - first) / 16 * 16;
            for i in 0..first {
                dst.add(i).write(edge(src.add(i).read()));
            }
            for i in (first..end).step_by(16) {
                for delta in [0, 4, 8, 12] {
                    let mut v = _mm_loadu_si128(src.add(i + delta).cast());
                    if SWAP {
                        let mask = if ALPHA {
                            0xff00_ff00u32 as i32
                        } else {
                            0x0000_ff00
                        };
                        let rb = _mm_and_si128(v, _mm_set1_epi32(0x00ff_00ff));
                        v = _mm_or_si128(
                            _mm_and_si128(v, _mm_set1_epi32(mask)),
                            _mm_or_si128(_mm_srli_epi32::<16>(rb), _mm_slli_epi32::<16>(rb)),
                        );
                    }
                    _mm_stream_si128(dst.add(i + delta).cast(), v);
                }
            }
            for i in end..width {
                dst.add(i).write(edge(src.add(i).read()));
            }
        }
        // Complete all non-temporal stores before handing the mapping back.
        _mm_sfence();
    }
}

fn lerp(a: u8, b: u8, t: u8) -> u8 {
    let a = a as u16;
    let b = b as u16;
    let t = t as u16;
    (((a * (255 - t)) + (b * t)) / 255) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgra_rect_preserves_pitch_and_channels_across_every_cache_line_alignment() {
        let stride = 287;
        let input: alloc::vec::Vec<_> = (0..stride * 171 + 270)
            .map(|i| (i as u32).wrapping_mul(0x8195_8325))
            .collect();
        for format in [
            PixelFormat::Rgb,
            PixelFormat::Argb,
            PixelFormat::Bgr,
            PixelFormat::Abgr,
        ] {
            for start in 0..16 {
                let pitch = 278;
                let len = 173 * pitch + 265;
                let mut actual = alloc::vec![0xe187_2314u32; len + 64];
                let mut expected = actual.clone();
                let mut fb = Framebuffer::new(FramebufferInfo {
                    base: actual[start..].as_mut_ptr().cast(),
                    size_bytes: len * 4,
                    width: 265,
                    height: 180,
                    stride: pitch,
                    bytes_per_pixel: 4,
                    format,
                });
                // SAFETY: the mapping lies in the separate output vector.
                // One source span and one final framebuffer row are short.
                unsafe {
                    fb.write_bgra_rect(5, 3, &input, stride, 271);
                }
                for row in 0..171 {
                    for x in 0..260 {
                        let pixel = input[row * stride + x];
                        let [b, g, r, a] = pixel.to_le_bytes();
                        expected[start + (row + 3) * pitch + 5 + x] = match format {
                            PixelFormat::Bgr | PixelFormat::Abgr => pixel,
                            _ => format.pack(Color::rgba(r, g, b, a)),
                        };
                    }
                }
                assert!(actual == expected, "{format:?} offset {start}");
            }
        }
    }

    #[test]
    fn bgra_rect_ignores_short_rows_and_overflow_without_touching_padding() {
        let mut output = [0u32; 20];
        let mut fb = Framebuffer::new(FramebufferInfo {
            base: output.as_mut_ptr().cast(),
            size_bytes: 13 * 4,
            width: 4,
            height: 4,
            stride: 5,
            bytes_per_pixel: 4,
            format: PixelFormat::Bgr,
        });
        // SAFETY: all writes are bounded by the output array.
        unsafe {
            fb.write_bgra_rect(1, 0, &[1; 20], 0, 0);
            fb.write_bgra_rect(1, 0, &[1; 20], 2, 3);
            fb.write_bgra_rect(1, 0, &[1; 2], 3, 3);
            fb.write_bgra_rect(usize::MAX, 0, &[1; 20], 3, 3);
            fb.write_bgra_rect(0, usize::MAX, &[1; 20], 3, 3);
            fb.write_bgra_rect(1, 0, &[3, 4, 5, 0, 6, 7, 8, 0, 9, 10, 11], 4, 3);
        }
        assert_eq!(output[..10], [0, 3, 4, 5, 0, 0, 6, 7, 8, 0]);
        assert_eq!(output[10..], [0; 10]);
    }

    #[test]
    fn bgra_span_respects_channel_order_pitch_clipping_and_mapping_length() {
        for (format, expected) in [
            (PixelFormat::Bgr, 0xff42_80ec),
            (PixelFormat::Rgb, 0x00ec_8042),
            (PixelFormat::Abgr, 0xff42_80ec),
            (PixelFormat::Argb, 0xffec_8042),
        ] {
            let mut screen = [7u32; 12];
            let mut fb = Framebuffer::new(FramebufferInfo {
                base: screen.as_mut_ptr().cast(),
                size_bytes: screen.len() * 4,
                width: 3,
                height: 3,
                stride: 4,
                bytes_per_pixel: 4,
                format,
            });
            // SAFETY: the mapping points into screen, disjoint from the input.
            unsafe {
                fb.write_bgra_row(2, 1, &[0xff42_80ec, 0]);
                fb.write_bgra_row(3, 1, &[0]);
                fb.write_bgra_row(0, 3, &[0]);
                fb.info.size_bytes -= 8;
                fb.write_bgra_row(0, 2, &[0]);
            }
            assert_eq!(screen, [7, 7, 7, 7, 7, 7, expected, 7, 7, 7, 7, 7]);
        }
    }
}

#[cfg(test)]
mod firmware_tests {
    use super::*;
    #[test]
    fn reject_malformed_or_overlapping_apertures() {
        let fb = FramebufferInfo {
            base: core::ptr::without_provenance_mut(0x1_0000_0000),
            size_bytes: 2048 * 4 * 1080,
            width: 1920,
            height: 1080,
            stride: 2048,
            bytes_per_pixel: 4,
            format: PixelFormat::Bgr,
        };
        assert!(fb.valid_aperture());
        for bad in [
            FramebufferInfo { stride: 1900, ..fb },
            FramebufferInfo {
                stride: usize::MAX,
                ..fb
            },
            FramebufferInfo {
                size_bytes: fb.size_bytes - 1,
                ..fb
            },
            FramebufferInfo {
                base: core::ptr::null_mut(),
                ..fb
            },
            FramebufferInfo {
                base: core::ptr::without_provenance_mut(usize::MAX - 3),
                ..fb
            },
        ] {
            assert!(!bad.valid_aperture());
        }
        let duplicate = FramebufferInfo {
            base: fb.base.wrapping_add(4096),
            ..fb
        };
        assert!(fb.overlaps(duplicate));
        assert!(duplicate.overlaps(fb));
        let neighbour = FramebufferInfo {
            base: fb.base.wrapping_add(fb.size_bytes),
            ..fb
        };
        assert!(!fb.overlaps(neighbour));
    }
}
