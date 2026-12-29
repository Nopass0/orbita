//! Bounded JPEG and PNG decoding for static desktop wallpapers.
//!
//! Supports opaque 8-bit truecolor PNGs without interlacing. The compressed
//! bytes, inflated scanlines and pixel surface all have explicit bounds.

use alloc::{sync::Arc, vec::Vec};
use miniz_oxide::inflate::{core::{DecompressorOxide, decompress, inflate_flags}, TINFLStatus};

mod android;
mod icons;
pub(crate) use icons::IconFilter;
mod palette;
mod spans;
pub mod photos;
pub mod svg;
mod scale;
mod window;

/// Bound the physical destination independently of decoded media dimensions.
/// A 1920-pixel frame can cover a 3440-pixel display without a larger bitmap.
pub(crate) const MAX_MEDIA_EDGE: i32 = 4096;
/// Maximum number of physical pixels touched by one media card before clipping.
pub(crate) const MAX_MEDIA_AREA: i32 = 4096 * 2160;

/// Accept landscape and portrait display surfaces within the same area limit.
pub fn media_destination(width: i32, height: i32) -> bool {
    (1..=MAX_MEDIA_EDGE).contains(&width)
        && (1..=MAX_MEDIA_EDGE).contains(&height)
        && width * height <= MAX_MEDIA_AREA
}

// RGB Sub is used for every row of the bundled Full HD artwork. Three
// independent byte sums reconstruct one BGRA pixel directly. If the next
// scanline is None or Sub, no one needs an intermediate unfiltered row.
fn sub_rgb<const KEEP: bool>(row: &mut [u8], pixels: &mut Vec<u32>) {
    let mut left = [0u8; 3];
    let (triples, _) = row.as_chunks_mut::<3>();
    pixels.extend(triples.iter_mut().map(|rgb| {
        for i in 0..3 {
            left[i] = left[i].wrapping_add(rgb[i]);
        }
        if KEEP { *rgb = left; }
        u32::from_be_bytes([255, left[0], left[1], left[2]])
    }));
}

// Keep one RGB triplet on either side of the predictor. Chunking by the
// known pixel size moves channel, top and left edge checks outside the loop.
fn predict_rgb(
    row: &mut [u8],
    previous: &[u8],
    pixels: &mut Vec<u32>,
    predict: impl Fn(u8, u8, u8) -> u8,
) {
    let mut left = [0; 3];
    let mut corner = [0; 3];
    let (above, _) = previous.as_chunks::<3>();
    let (triples, _) = row.as_chunks_mut::<3>();
    pixels.extend(triples.iter_mut().zip(above).map(|(rgb, up)| {
        for i in 0..3 {
            left[i] = rgb[i].wrapping_add(predict(left[i], up[i], corner[i]));
        }
        corner = *up;
        *rgb = left;
        u32::from_be_bytes([255, left[0], left[1], left[2]])
    }));
}

const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const MAX_PNG_BYTES: usize = 8 * 1024 * 1024;
const MAX_WIDTH: usize = 1920;
const MAX_HEIGHT: usize = 1080;

/// Why a wallpaper could not be decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PngError {
    /// PNG signature, chunk order, or framing is invalid.
    Format,
    /// Pixel format is not opaque, non-interlaced RGB8.
    Unsupported,
    /// File size or image dimensions exceed the wallpaper bound.
    Limit,
    /// A chunk checksum is invalid.
    Checksum,
    /// Invalid zlib data, scanline length, or row filter.
    Data,
}

/// Decoded BGRA surface. Wallpaper resources are limited to 1920×1080. They are
/// opaque. Transparent icon pixels are stored with premultiplied alpha.
#[derive(Debug)]
pub struct BitmapWallpaper {
    width: usize,
    height: usize,
    // The software compositor can keep the actual decoded buffer when
    // it exactly fills the desktop. The pixels never change after decode.
    pixels: Arc<Vec<u32>>,
    // True only for a decoder that guarantees alpha=255 for every texel.
    pub(super) opaque: bool,
}

fn be_u32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

impl BitmapWallpaper {
    // Already composited onto an opaque window, retained at thumbnail size only.
    pub(super) fn task_surface(width: usize, height: usize, pixels: Vec<u32>) -> Option<Self> {
        if width.checked_mul(height)? != pixels.len() || pixels.is_empty() { return None; }
        Some(Self { width, height, pixels: Arc::new(pixels), opaque: true })
    }

    pub(super) fn native_surface(&self, width: u32, height: u32) -> Option<Arc<Vec<u32>>> {
        (self.opaque && self.dimensions() == (width as usize, height as usize))
            .then(|| self.pixels.clone())
    }

    /// Copy one isolated canvas into the compositor's premultiplied BGRA layout.
    pub(crate) fn from_canvas_rgba(width: usize, height: usize, data: &[u8]) -> Option<Self> {
        let count = width.checked_mul(height)?;
        if !(1..=2048).contains(&width)
            || !(1..=2048).contains(&height)
            || count > 65536
            || data.len() != count * 4
        {
            return None;
        }
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(count).ok()?;
        let mut opaque = true;
        for p in data.chunks_exact(4) {
            let a = p[3];
            opaque &= a == 255;
            let channel = |v: u8| ((u16::from(v) * u16::from(a) + 127) / 255) as u8;
            pixels.push(u32::from_be_bytes([
                a,
                channel(p[0]),
                channel(p[1]),
                channel(p[2]),
            ]));
        }
        Some(Self {
            width,
            height,
            pixels: Arc::new(pixels),
            opaque,
        })
    }

    /// Copy one bounded packed RGB24 surface into the compositor's native
    /// pixel format. No pointers to user memory survive this operation.
    pub fn from_rgb24(width: u64, height: u64, data: &[u8]) -> Option<Self> {
        if orbita_abi::nr::frame_len(width, height)? != data.len() { return None; }
        Self::copy_rgb24(width, height, data)
    }

    /// Copy a full-size frame from a window that requested extended input.
    pub fn from_window_rgb24(width: u64, height: u64, data: &[u8]) -> Option<Self> {
        if orbita_abi::nr::window_frame_len(width, height)? != data.len() { return None; }
        Self::copy_rgb24(width, height, data)
    }

    /// Copy a checked browser workspace frame directly to native BGRA storage.
    /// The workspace exchange owns exactly one such immutable surface per reply.
    pub fn from_browser_rgb24(width: u64, height: u64, data: &[u8]) -> Option<Self> {
        if orbita_abi::nr::browser_frame_len(width, height)? != data.len() { return None; }
        Self::copy_rgb24(width, height, data)
    }

    fn copy_rgb24(width: u64, height: u64, data: &[u8]) -> Option<Self> {
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(data.len() / 3).ok()?;
        pixels.extend(data.chunks_exact(3).map(|p| u32::from_be_bytes([255, p[0], p[1], p[2]])));
        Some(Self { width: width as usize, height: height as usize, pixels: Arc::new(pixels), opaque: true })
    }

    /// Decodes `png` into an opaque BGRA bitmap or returns the reason it was
    /// rejected. No filesystem, dynamic format plugins, or unsafe code.
    ///
    /// Files up to 8 MiB, 1–1920 pixels wide, and 1–1080 high are accepted.
    /// Trailing bytes, corrupt chunks and extra inflated data are rejected.
    pub fn decode_png(png: &[u8]) -> Result<Self, PngError> {
        Self::decode(png, false, false)
    }

    pub(crate) fn picture(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > MAX_PNG_BYTES { return None; }
        if bytes.starts_with(&[255, 216]) {
            return Self::decode_jpeg(bytes, Vec::try_reserve_exact);
        }
        Self::decode(bytes, true, false).ok()
    }

    // Both full-image allocations can fail on a fragmented desktop heap.
    // Keep RGB output for every JPEG color model supported by the decoder.
    fn decode_jpeg(
        bytes: &[u8],
        reserve: impl FnOnce(&mut Vec<u8>, usize) -> Result<(), alloc::collections::TryReserveError>,
    ) -> Option<Self> {
        use zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
        let options = DecoderOptions::default()
            .set_max_width(MAX_WIDTH)
            .set_max_height(MAX_HEIGHT)
            .jpeg_set_out_colorspace(ColorSpace::RGB);
        let mut decoder = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(bytes), options);
        decoder.decode_headers().ok()?;
        let (width, height) = decoder.dimensions()?;
        let len = width.checked_mul(height)?.checked_mul(3)?;
        if len == 0 || decoder.output_buffer_size()? != len { return None; }
        let mut rgb = Vec::new();
        reserve(&mut rgb, len).ok()?;
        rgb.resize(len, 0);
        decoder.decode_into(&mut rgb).ok()?;
        drop(decoder);
        Self::copy_rgb24(width as u64, height as u64, &rgb)
    }

    /// Decode a bounded explorer preview without retaining the source image.
    pub fn thumbnail(bytes: &[u8]) -> Option<Self> {
        Some(Self::picture(bytes)?.small())
    }

    /// Preserve PNG transparency for the desktop, user icons and file view.
    /// Premultiplication precedes bilinear resampling, so fully transparent
    /// edge pixels never introduce black or colored outlines.
    pub(crate) fn icon(png: &[u8]) -> Option<Self> {
        Self::decode(png, true, true).ok()
    }

    fn decode(png: &[u8], allow_alpha: bool, sprite: bool) -> Result<Self, PngError> {
        let mut channels = 3;
        let mut indexed = None;
        if png.len() > MAX_PNG_BYTES {
            return Err(PngError::Limit);
        }
        let mut chunks = png.strip_prefix(SIGNATURE).ok_or(PngError::Format)?;
        let mut dims = None;
        // The Full HD wallpapers have a single IDAT. Borrow its exact
        // slice from immutable storage. Concatenate only split streams.
        let mut first_idat = &[][..];
        let mut combined = Vec::new();
        let mut idat_seen = false;
        let mut idat_closed = false;
        let mut end = false;
        while let Some(header) = chunks.get(..8) {
            let len = be_u32(header) as usize;
            let kind = &header[4..];
            let next = len.checked_add(12).ok_or(PngError::Format)?;
            let chunk = chunks.get(..next).ok_or(PngError::Format)?;
            let body = &chunk[8..8 + len];
            let expected_crc = be_u32(&chunk[8 + len..]);
            if crc32(&chunk[4..8 + len]) != expected_crc {
                return Err(PngError::Checksum);
            }
            chunks = &chunks[next..];
            if dims.is_none() && kind != b"IHDR" {
                return Err(PngError::Format);
            }
            if idat_seen && kind != b"IDAT" {
                idat_closed = true;
            }
            match kind {
                b"IHDR" => {
                    if dims.is_some() || body.len() != 13 {
                        return Err(PngError::Format);
                    }
                    let width = be_u32(body) as usize;
                    let height = be_u32(&body[4..]) as usize;
                    if width == 0 || height == 0 || width > MAX_WIDTH || height > MAX_HEIGHT {
                        return Err(PngError::Limit);
                    }
                    if allow_alpha && body[8..] == [8, 6, 0, 0, 0] { channels = 4; }
                    else if sprite && body[9..] == [3, 0, 0, 0] {
                        indexed = Some(palette::Palette::new(body[8], width, height)?);
                        channels = 1;
                    }
                    else if body[8..] != [8, 2, 0, 0, 0] {
                        return Err(PngError::Unsupported);
                    }
                    dims = Some((width, height));
                }
                b"IDAT" => {
                    if idat_closed {
                        return Err(PngError::Format);
                    }
                    idat_seen = true;
                    if first_idat.is_empty() {
                        first_idat = body;
                    } else if !body.is_empty() {
                        if combined.is_empty() {
                            combined.try_reserve_exact(png.len()).map_err(|_| PngError::Limit)?;
                            combined.extend_from_slice(first_idat);
                        }
                        combined.extend_from_slice(body);
                    }
                }
                b"IEND" => {
                    if !body.is_empty() || !chunks.is_empty() || first_idat.is_empty() {
                        return Err(PngError::Format);
                    }
                    end = true;
                    break;
                }
                b"PLTE" if !idat_seen && indexed.is_some() => {
                    indexed.as_mut().ok_or(PngError::Format)?.colors(body)?;
                }
                b"tRNS" if !idat_seen && indexed.is_some() => {
                    indexed.as_mut().ok_or(PngError::Format)?.transparency(body)?;
                }
                b"PLTE" if !idat_seen && !body.is_empty() && body.len() <= 768 && body.len() % 3 == 0 => {}
                b"tRNS" | b"acTL" | b"fcTL" | b"fdAT" => return Err(PngError::Unsupported),
                _ if kind[0] & 32 != 0 && kind.iter().all(u8::is_ascii_alphabetic) => {}
                _ => return Err(PngError::Format),
            }
        }
        if !end {
            return Err(PngError::Format);
        }
        let (width, height) = dims.ok_or(PngError::Format)?;
        let stride = 1 + indexed.as_ref().map_or(width * channels, |p| p.stride(width));
        let mut scanlines = Vec::new();
        scanlines.try_reserve_exact(stride * height).map_err(|_| PngError::Limit)?;
        scanlines.resize(stride * height, 0);
        let mut state = alloc::boxed::Box::<DecompressorOxide>::default();
        let flags = inflate_flags::TINFL_FLAG_PARSE_ZLIB_HEADER
            | inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF;
        let compressed = if combined.is_empty() { first_idat } else { combined.as_slice() };
        let (status, read, written) = decompress(&mut state, compressed, &mut scanlines, 0, flags);
        if status != TINFLStatus::Done || read != compressed.len() || written != scanlines.len() {
            return Err(PngError::Data);
        }
        drop(combined);
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(width * height).map_err(|_| PngError::Limit)?;
        for y in 0..height {
            let (prev, current) = scanlines.split_at_mut(y * stride);
            let filter = current[0];
            if filter > 4 {
                return Err(PngError::Data);
            }
            let keep = current.get(stride).is_some_and(|&next| next >= 2);
            let row = &mut current[1..stride];
            // The common None, Sub and Up filters need no per-byte predictor
            // dispatch. Up is a contiguous byte sum the compiler can vectorize.
            let previous = &prev[prev.len().saturating_sub(stride - 1)..];
            if channels == 3 {
                match filter {
                    1 => {
                        if keep { sub_rgb::<true>(row, &mut pixels); }
                        else { sub_rgb::<false>(row, &mut pixels); }
                        continue;
                    }
                    3 if y > 0 => {
                        predict_rgb(row, previous, &mut pixels, |a, b, _| {
                            ((u16::from(a) + u16::from(b)) / 2) as u8
                        });
                        continue;
                    }
                    4 if y > 0 => {
                        predict_rgb(row, previous, &mut pixels, paeth);
                        continue;
                    }
                    _ => {}
                }
            }
            if filter == 1 {
                for x in channels..row.len() {
                    row[x] = row[x].wrapping_add(row[x - channels]);
                }
            } else if filter == 2 {
                for (value, &above) in row.iter_mut().zip(previous) {
                    *value = value.wrapping_add(above);
                }
            } else if filter >= 3 {
                for x in 0..row.len() {
                    let left = if x >= channels { row[x - channels] } else { 0 };
                    let up = if y > 0 { previous[x] } else { 0 };
                    let corner = if x >= channels && y > 0 { previous[x - channels] } else { 0 };
                    row[x] = row[x].wrapping_add(match filter {
                        3 => ((u16::from(left) + u16::from(up)) / 2) as u8,
                        _ => paeth(left, up, corner),
                    });
                }
            }
            if let Some(palette) = &indexed {
                palette.unpack(row, width, &mut pixels)?;
                continue;
            }
            pixels.extend(row.chunks_exact(channels).map(|rgb| {
                if channels == 4 {
                    let a = u32::from(rgb[3]);
                    if sprite {
                        let premul = |v:u8| ((u32::from(v) * a + 127) / 255) as u8;
                        return u32::from_be_bytes([rgb[3],premul(rgb[0]),premul(rgb[1]),premul(rgb[2])]);
                    }
                    let blend = |v:u8| ((u32::from(v) * a + 40 * (255 - a)) / 255) as u8;
                    return u32::from_be_bytes([255,blend(rgb[0]),blend(rgb[1]),blend(rgb[2])]);
                }
                0xff00_0000 | (u32::from(rgb[0]) << 16) | (u32::from(rgb[1]) << 8) | u32::from(rgb[2])
            }));
        }
        Ok(Self { width, height, pixels: Arc::new(pixels), opaque: channels==3 || !sprite })
    }

    /// Sample a background through the same crop and bilinear weights used by
    /// the compositor. There is no readback of app contents or partial frames.
    pub(crate) fn cover_color(&self, view: crate::Rect, p: crate::Vec2) -> crate::Color {
        let w = (view.w as usize).max(1);
        let h = (view.h as usize).max(1);
        let scale = (w as f32 / self.width as f32).max(h as f32 / self.height as f32);
        let (x0, x1, dx) = sample_axis(((p.x - view.x) as usize).min(w - 1), w, self.width, scale);
        let (y0, y1, dy) = sample_axis(((p.y - view.y) as usize).min(h - 1), h, self.height, scale);
        let row = |y: usize| {
            let start = y * self.width;
            interpolate(self.pixels[start + x0], self.pixels[start + x1], dx)
        };
        crate::Color::rgb_hex(interpolate(row(y0), row(y1), dy))
    }

    /// Average luminance under a label, in the same centered cover projection as the background.
    /// Uses a fixed sample grid, independent of label or framebuffer resolution.
    pub(crate) fn label_luma(&self, viewport: crate::Rect, r: crate::Rect) -> (u8, u8) {
        if viewport.is_empty() || r.is_empty() { return (0, 0); }
        let scale = (viewport.w / self.width as f32).max(viewport.h / self.height as f32);
        let midpoint = viewport.center();
        let mut total = 0;
        let (mut low, mut high) = (255_u32, 0_u32);
        for row in 0..3 {
            let y = (r.y + (row as f32 + 0.5)*r.h/3. - midpoint.y)/scale + self.height as f32 * 0.5;
            for col in 0..7 {
                let x = (r.x + (col as f32 + 0.5)*r.w/7. - midpoint.x)/scale + self.width as f32 * 0.5;
                let px = self.pixels[(y as usize).min(self.height-1)*self.width + (x as usize).min(self.width-1)];
                let luma = 54 * ((px>>16)&255) + 183 * ((px>>8)&255) + 19 * (px&255);
                low = low.min(luma >> 8);
                high = high.max(luma >> 8);
                total += luma;
            }
        }
        ((total / (21*256)) as u8, (high - low) as u8)
    }

    /// Whether the decoder guaranteed a completely opaque surface.
    /// Atlas uploads may skip clearing a reused slot only in this case.
    pub fn is_opaque(&self) -> bool {
        self.opaque
    }

    /// Dimensions of the decoded bitmap in source pixels.
    pub fn dimensions(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    /// Paint one opaque 96×60 preview into the damaged portion of a BGRA target.
    ///
    /// `target` has `height` rows of `stride` pixels; `width` is the visible
    /// width, excluding stride padding. `card` is [left, top, width, height]
    /// in physical pixels (positive extents up to 384×240). `clip` is the
    /// half-open physical damage rectangle [left, top, right, bottom].
    /// Returns true only when at least one visible pixel is written. Invalid
    /// inputs are unchanged. Sampling uses the full card geometry even when
    /// clipped, matching the wallpaper's bilinear center-cover mapping.
    /// No pixel or scratch allocations; alpha and rounded clipping are the
    /// responsibility of the caller.
    ///
    /// ```
    /// use orbita_ui::shell::wallpaper::{PreviewCache, Wallpaper};
    /// let mut cache = PreviewCache::default();
    /// let photo = cache.get(Wallpaper::Alpine).unwrap();
    /// let mut screen = [0; 16];
    /// assert!(photo.blit_preview(&mut screen, (4, 4, 4), [0, 0, 4, 4], [0, 0, 2, 4]));
    /// assert_eq!(screen[2], 0); // outside this damage region
    /// ```
    pub fn blit_preview(
        &self,
        target: &mut [u32],
        viewport: (usize, usize, usize),
        card: [i32; 4],
        clip: [i32; 4],
    ) -> bool {
        if card[2] > 384 || card[3] > 240 { return false; }
        self.blit_rounded_preview(target, viewport, card, clip, 0)
    }

    /// Draw a bounded wallpaper preview over an opaque BGRA target with rounded corners.
    ///
    /// `viewport`, `card` and `clip` use the same physical coordinates as
    /// [Self::blit_preview]. `radius` is in pixels and capped to half the
    /// shortest edge. Coverage is sampled in a fixed 4×4 grid only in the
    /// corner boxes. Filtering uses fixed-size stack tiles. Zero coverage leaves the
    /// target untouched; partial coverage blends over the existing pixel.
    /// Returns false if inputs are invalid or no visible pixel is written.
    pub fn blit_rounded_preview(
        &self,
        target: &mut [u32],
        viewport: (usize, usize, usize),
        card: [i32; 4],
        clip: [i32; 4],
        radius: u16,
    ) -> bool {
        if card[2] > 2048 || card[3] > 2048 { return false; }
        self.blit_sprite(target, viewport, card, clip, radius)
    }

    /// Draw media or a HiDPI tile into a surface. Accepts up to 8192 × 8192 physical
    /// pixels. The ordinary preview API keeps its smaller allocation limit.
    /// Coordinates, row stride and return value follow [Self::blit_preview].
    pub fn blit_sprite(
        &self, target: &mut [u32], viewport: (usize, usize, usize),
        card:[i32;4], clip:[i32;4], radius:u16,
    ) -> bool {
        self.blit_faded_preview(target, viewport, card, clip, radius, 1., None, [0.; 2])
    }

    /// Composite a media surface through its parent window's fixed-point opacity.
    pub(super) fn blit_fading_preview(
        &self,
        target: &mut [u32],
        viewport: (usize, usize, usize),
        card: [i32; 4],
        clip: [i32; 4],
        radius: u16,
        opacity: u32,
    ) -> bool {
        if !(1..=256).contains(&opacity) || !media_destination(card[2], card[3]) {
            return false;
        }
        self.blit_faded_preview(target, viewport, card, clip, radius, opacity as f32 / 256., None, [0.; 2])
    }

    pub(super) fn blit_faded_preview(
        &self,
        target: &mut [u32],
        viewport: (usize, usize, usize),
        card: [i32; 4],
        clip: [i32; 4],
        radius: u16,
        opacity: f32,
        rounded_clip: Option<(&super::Instance, usize)>,
        drift: [f32; 2],
    ) -> bool {
        let alpha = (opacity.clamp(0.,1.)*256. + 0.5) as u32;
        if alpha == 0 { return false; }
        let (width, height, stride) = viewport;
        let [x, y, w, h] = card;
        if !(1..=8192).contains(&w)
            || !(1..=8192).contains(&h) || width > stride
            || stride.checked_mul(height).is_none_or(|n| n > target.len())
        {
            return false;
        }
        let Ok(width) = i32::try_from(width) else { return false };
        let Ok(height) = i32::try_from(height) else { return false };
        let Some(right) = x.checked_add(w) else { return false };
        let Some(bottom) = y.checked_add(h) else { return false };
        let x0 = x.max(clip[0]).max(0);
        let y0 = y.max(clip[1]).max(0);
        let x1 = right.min(clip[2]).min(width);
        let y1 = bottom.min(clip[3]).min(height);
        if x0 >= x1 || y0 >= y1 {
            return false;
        }
        let (w, h) = (w as usize, h as usize);
        let radius = usize::from(radius).min(w / 2).min(h / 2);
        // The tiled scaler blends whole premultiplied rows over opaque
        // backgrounds. Preserve true alpha, fractional motion and outer
        // clip coverage on the more general sprite path.
        if self.opaque && drift == [0.; 2] && rounded_clip.is_none() {
            let region = [(x0 - x) as usize, (y0 - y) as usize, (x1 - x0) as usize, (y1 - y0) as usize];
            let pixels = &mut target[y0 as usize * stride + x0 as usize..];
            return self.paint_cover(pixels, stride, (w, h), region, (radius, alpha));
        }
        let scale = (w as f32 / self.width as f32).max(h as f32 / self.height as f32);
        let mut inner=y0..y0;
        if alpha==256 && self.opaque && drift == [0.; 2] && ((w,h)==self.dimensions() || x1-x0>=96) {
            let mut low=y0.max(y+radius as i32);
            let mut high=y1.min(bottom-radius as i32);
            if let Some((inst,start))=rounded_clip{
                // Skip the coverage calculation only for fully covered pixel
                // centres. The CPU coverage ramp extends half a pixel inwards.
                let clip=inst.clip;
                let r=inst.extra[0];
                if x0 as f32+0.5<clip[0]+1. || x1 as f32-0.5>clip[2]-1. {
                    high=low;
                } else {
                    // Between the left and right corner boxes every
                    // row inside the straight clip edges is opaque.
                    let edge=if (x0 as f32)>=clip[0]+r+1. && (x1 as f32)<=clip[2]-r-1. {0.} else {r};
                    low=low.max(libm::ceilf(clip[1]+edge+1.-start as f32) as i32);
                    high=high.min(libm::floorf(clip[3]-edge-1.-start as f32) as i32);
                }
            }
            if low<high {
                inner=low..high;
                self.opaque_rows(target,stride,card,x0..x1,inner.clone(),scale);
                if inner==(y0..y1) {return true;}
            }
        }
        // Native window buffers are opaque after the BGRA conversion.
        // During an opening fade only the *outer* clip needs antialiasing.
        // Blend the fully covered rows with the original fixed-point alpha.
        // Keep the first/last partial rows and all sprites on the scalar path.
        if inner.is_empty() && self.opaque && radius == 0 && drift == [0.; 2]
            && let Some((inst, first)) = rounded_clip
            && let Some(rows) = scale::window_rows(inst, first, x0..x1, y0..y1)
        {
            let region = [(x0 - x) as usize, (rows.start - y) as usize, (x1 - x0) as usize, rows.len()];
            let pixels = &mut target[rows.start as usize * stride + x0 as usize..];
            self.paint_cover(pixels, stride, (w, h), region, (0, alpha));
            if rows == (y0..y1) { return true; }
            inner = rows;
        }
        // Bound scratch on each worker even for a large translucent
        // window or a zoomed photo. Reuse the taps on every visible row.
        let mut taps = [(0u16, 0u16, 0u16); 384];
        let mut written = !inner.is_empty();
        for first in (x0..x1).step_by(taps.len()) {
            let last = x1.min(first.saturating_add(taps.len() as i32));
            let xs = &mut taps[..(last - first) as usize];
            for (px,cache) in (first..last).zip(xs.iter_mut()) {
                let (left,right,weight)=sample_position((px-x) as f32 - drift[0],w,self.width,scale);
                *cache=(left as u16,right as u16,weight as u16);
            }
            for py in (y0..inner.start).chain(inner.end..y1) {
                let local_y = (py - y) as usize;
                let (top, bottom, wy) = sample_position(local_y as f32 - drift[1], h, self.height, scale);
                let a = &self.pixels[top * self.width..][..self.width];
                let b = &self.pixels[bottom * self.width..][..self.width];
                let row = py as usize * stride;
                for (px,&(left,right,wx)) in (first..last).zip(xs.iter()) {
                    let local_x = (px - x) as usize;
                    let mut weight = (corner_weight(local_x, local_y, w, h, radius) * alpha + 128) >> 8;
                    if let Some((inst, start)) = rounded_clip {
                        let coverage = super::soft::clip_coverage(inst,px as f32+0.5,(py as usize+start) as f32+0.5);
                        weight = (weight as f32 * coverage + 0.5) as u32;
                    }
                    if weight == 0 { continue; }
                    let (left,right,wx)=(left as usize,right as usize,wx as u32);
                    let photo = interpolate(interpolate(a[left], a[right], wx), interpolate(b[left], b[right], wx), wy);
                    let destination = &mut target[row + px as usize];
                    let source = if photo >> 24 == 255 { photo } else { over(photo, *destination) };
                    *destination = if weight == 256 { source } else { interpolate(*destination,source,weight) };
                    written = true;
                }
            }
        }
        written
    }

    /// Fills `target` (a packed BGRA buffer) by center-cropping the image
    /// to cover `width × height`. Uses bilinear sampling without allocating
    /// a second full-size scaled surface. Empty targets are left unchanged.
    pub(super) fn fill_cover(&self, target: &mut [u32], width: usize, height: usize) {
        if width == 0 || height == 0 || width.checked_mul(height).is_none_or(|n| n > target.len()) {
            return;
        }
        let dest = &mut target[..width * height];
        if (width, height) == self.dimensions() {
            dest.copy_from_slice(&self.pixels);
        } else {
            self.paint_cover(dest, width, (width, height), [0, 0, width, height], (0, 256));
        }
    }
}

/// Sample an axis-aligned rounded shape with a fixed unbiased subpixel grid.
fn corner_weight(x: usize, y: usize, width: usize, height: usize, radius: usize) -> u32 {
    // Mirror into the top-left quadrant. Every point outside the corner box
    // is fully covered, including all pixels for a zero-radius card.
    let x = x.min(width - 1 - x);
    let y = y.min(height - 1 - y);
    if x >= radius || y >= radius {
        return 256;
    }
    let radius = (radius * 8) as i32;
    let x = radius - (x * 8) as i32;
    let y = radius - (y * 8) as i32;
    // Interior and exterior corners need no 4x4 sample loop.
    if (x-1)*(x-1)+(y-1)*(y-1)<=radius*radius { return 256; }
    if (x-7)*(x-7)+(y-7)*(y-7)>radius*radius { return 0; }
    let mut covered = 0;
    for oy in [1, 3, 5, 7] {
        for ox in [1, 3, 5, 7] {
            let xx = x - ox;
            let yy = y - oy;
            covered += u32::from(xx * xx + yy * yy <= radius * radius);
        }
    }
    covered * 16
}

/// Converts a target pixel center to a clamped source pair plus fixed-point weight.
pub(super) fn sample_axis(p: usize, dest: usize, src: usize, scale: f32) -> (usize, usize, u32) {
    sample_position(p as f32, dest, src, scale)
}

#[inline]
fn sample_position(p: f32, dest: usize, src: usize, scale: f32) -> (usize, usize, u32) {
    let center = (p + 0.5 - dest as f32 * 0.5) / scale + src as f32 * 0.5 - 0.5;
    let c = center.clamp(0.0, (src - 1) as f32);
    let left = c as usize;
    (left, (left + 1).min(src - 1), ((c - left as f32) * 256.0) as u32)
}

/// Mix premultiplied RGBA in pairs. Weights total 256 so each intermediate
/// fits in its own 16-bit lane, including rounding.
#[inline]
fn interpolate(a: u32, b: u32, weight: u32) -> u32 {
    let pair = |x:u32, y:u32| {
        (((x & 0xff00ff) * (256-weight) + (y & 0xff00ff)*weight + 0x800080) >> 8) & 0xff00ff
    };
    pair(a,b) | (pair(a>>8,b>>8)<<8)
}

/// Source-over, with either transparent atlas pixels or composed BGRA as
/// the destination. Input channels never exceed their respective alpha.
#[inline]
fn over(source:u32, dest:u32) -> u32 {
    let inv=255-(source>>24);
    let lane=|v:u32| {
        let t=(v & 0xff00ff)*inv + 0x800080;
        ((t+((t>>8)&0xff00ff))>>8)&0xff00ff
    };
    source + (lane(dest) | (lane(dest>>8)<<8))
}

/// Selects the closest of the three preceding samples for PNG filter 4.
fn paeth(left: u8, up: u8, corner: u8) -> u8 {
    let (a, b, c) = (i16::from(left), i16::from(up), i16::from(corner));
    let p = a + b - c;
    let (da, db, dc) = ((p - a).abs(), (p - b).abs(), (p - c).abs());
    if da <= db && da <= dc { left } else if db <= dc { up } else { corner }
}

/// CRC-32 byte contributions for blocks of up to eight consecutive bytes.
const fn crc_table() -> [[u32; 256]; 8] {
    let mut table = [[0; 256]; 8];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut j = 0;
        while j < 8 {
            c = (c >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(c & 1));
            j += 1;
        }
        table[0][i] = c;
        i += 1;
    }
    let mut n = 1;
    while n < 8 {
        i = 0;
        while i < 256 {
            let c = table[n - 1][i];
            table[n][i] = (c >> 8) ^ table[0][(c & 255) as usize];
            i += 1;
        }
        n += 1;
    }
    table
}

/// Computes the CRC over a chunk type and payload.
pub(crate) fn crc32(bytes: &[u8]) -> u32 {
    static TABLE: [[u32; 256]; 8] = crc_table();
    let mut crc = u32::MAX;
    let mut blocks = bytes.chunks_exact(8);
    for b in &mut blocks {
        let first = (u32::from_le_bytes([b[0], b[1], b[2], b[3]]) ^ crc).to_le_bytes();
        crc = TABLE[7][first[0] as usize] ^ TABLE[6][first[1] as usize]
            ^ TABLE[5][first[2] as usize] ^ TABLE[4][first[3] as usize]
            ^ TABLE[3][b[4] as usize] ^ TABLE[2][b[5] as usize]
            ^ TABLE[1][b[6] as usize] ^ TABLE[0][b[7] as usize];
    }
    for &byte in blocks.remainder() {
        crc = (crc >> 8) ^ TABLE[0][((crc ^ u32::from(byte)) & 255) as usize];
    }
    !crc
}

#[cfg(test)]
mod tests {
    use alloc::vec;
    #[test]
    fn large_media_destination_clips_to_the_target_without_changing_image_limits() {
        let image = super::BitmapWallpaper::from_rgb24(1, 1, &[0x10,0x1c,0x34]).unwrap();
        let mut target = [0; 8];
        let card = [-3437, -1312, 3440, 1314];
        let clip = [1, 0, 3, 2];
        assert!(image.blit_fading_preview(&mut target, (3, 2, 4), card, clip, 0, 256));
        assert_eq!(target, [0, 0xff101c34, 0xff101c34, 0, 0, 0xff101c34, 0xff101c34, 0]);
        assert!(!image.blit_rounded_preview(&mut target, (3, 2, 4), card, clip, 0));
        assert!(super::media_destination(4096, 2160));
        assert!(super::media_destination(2160, 4096));
        let old = target;
        for (w, h) in [(0, 1), (-1, 1), (4097, 1), (16, 4097), (4096, 2161), (i32::MAX, i32::MAX)] {
            assert!(!image.blit_fading_preview(&mut target, (3, 2, 4), [0, 0, w, h], clip, 0, 256));
            assert_eq!(target, old);
        }
    }

    #[test]
    fn browser_rgb24_rows_have_separate_limits_and_owned_pixels() {
        use super::BitmapWallpaper;
        let mut data = [0x33; 1920 * 3];
        assert!(BitmapWallpaper::from_rgb24(1920, 1, &data).is_none());
        assert!(BitmapWallpaper::from_browser_rgb24(1920, 1, &data[..5759]).is_none());
        assert!(BitmapWallpaper::from_browser_rgb24(1, 1920, &data).is_none());
        let image = BitmapWallpaper::from_browser_rgb24(1920, 1, &data).unwrap();
        data.fill(0);
        assert_eq!(image.dimensions(), (1920, 1));
        assert_eq!(image.pixels[1919], 0xff333333);
    }

    #[test]
    fn media_preserves_rgb_order_clip_and_row_padding() {
        let data = [0x11, 0x22, 0x33, 0xff, 0, 0, 0, 0, 0xff, 0, 0xff, 0];
        assert!(super::BitmapWallpaper::from_rgb24(2, 2, &data[..11]).is_none());
        let photo = super::BitmapWallpaper::from_rgb24(2, 2, &data).unwrap();
        let mut target = [0; 6];
        assert!(photo.blit_rounded_preview(&mut target, (2,2,3), [0,0,2,2], [1,0,2,2], 0));
        assert_eq!(target, [0,0xffff0000,0,0,0xff00ff00,0]);
    }

    #[test]
    fn preview_partial_blit_matches_full_scaling_and_preserves_stride() {
        let image = super::BitmapWallpaper { opaque: true, width: 96, height: 60,
            pixels: (0..96*60).map(|i| 0xff000000 | ((i as u32 * 173239) & 0xffffff)).collect::<Vec<_>>().into() };
        let mut expected = vec![0; 11*7];
        image.fill_cover(&mut expected, 11, 7);
        let mut target = [0x12; 10*12];
        for clip in [[0, 0, 3, 10], [3, 0, 12, 10]] {
            assert!(image.blit_preview(&mut target, (10, 10, 12), [-3, 2, 11, 7], clip));
        }
        for row in 0..10 {
            for col in 0..12 {
                let value = if (2..9).contains(&row) && col < 8 {
                    expected[(row - 2)*11 + col + 3]
                } else {
                    0x12
                };
                assert_eq!(target[row*12 + col], value, "({col}, {row})");
            }
        }
        let original = target;
        for (dst, card, clip) in [
            ((13, 10, 12), [0, 0, 11, 7], [0, 0, 10, 10]),
            ((10, 11, 12), [0, 0, 11, 7], [0, 0, 10, 10]),
            ((10, 10, 12), [i32::MAX, 0, 11, 7], [0, 0, 10, 10]),
            ((10, 10, 12), [0, 0, 385, 7], [0, 0, 10, 10]),
            ((10, 10, 12), [0, 0, 11, 7], [10, 0, 11, 10]),
        ] {
            assert!(!image.blit_preview(&mut target, dst, card, clip));
            assert_eq!(target, original);
        }
    }

    #[test]
    fn rounded_preview_leaves_corners_and_padding_and_matches_split_damage() {
        let fill = 0xffe8e8e8;
        let bg = 0xff101010;
        let image = BitmapWallpaper { opaque: true, width: 96, height: 60, pixels: vec![fill; 96*60].into() };
        let mut all = [bg; 10 * 12];
        let mut split = all;
        let card = [1, 1, 8, 8];
        assert!(image.blit_rounded_preview(&mut all, (10, 10, 12), card, [0, 0, 10, 10], 4));
        assert!(image.blit_rounded_preview(&mut split, (10, 10, 12), card, [0, 0, 3, 10], 400));
        assert!(image.blit_rounded_preview(&mut split, (10, 10, 12), card, [3, 0, 10, 10], 400));
        assert_eq!(split, all);
        assert_eq!(all[12 + 1], bg, "rounded corner must not overwrite");
        assert_eq!(all[5*12 + 5], fill);
        assert!(all.iter().any(|sample| *sample > bg && *sample < fill));
        assert!((0..10).all(|row| all[row * 12 + 10..row * 12 + 12] == [bg; 2]));
        let before = all;
        assert!(!image.blit_rounded_preview(&mut all, (10, 10, 12), card, [1, 1, 2, 2], 4));
        assert_eq!(all, before);
    }

    #[test]
    fn cover_matches_bilinear_reference_for_crop_and_scale() {
        let image = BitmapWallpaper { opaque: true, width: 8, height: 6,
            pixels: (0..48).map(|i| 0xff000000 | (i * 173239)).collect::<Vec<_>>().into() };
        for (w,h) in [(8,6),(8,4),(4,6),(7,6),(8,5),(11,9),(3,2)] {
            let scale = (w as f32 / 8.0).max(h as f32 / 6.0);
            let mix = |a:u32,b:u32,t:u32| [0,8,16].into_iter().fold(0xff000000, |v,k| {
                v | (((((a>>k)&255)*(256-t)+((b>>k)&255)*t+128)>>8)<<k)
            });
            let mut out = vec![0;w*h+1];
            image.fill_cover(&mut out,w,h);
            for y in 0..h {
                let (t,b,wy)=sample_axis(y,h,6,scale);
                for x in 0..w {
                    let (l,r,wx)=sample_axis(x,w,8,scale);
                    let row=|j:usize| mix(image.pixels[j*8+l],image.pixels[j*8+r],wx);
                    assert_eq!(out[y*w+x], mix(row(t),row(b),wy));
                }
            }
            assert_eq!(out[w*h],0);
        }
    }

    #[test]
    #[ignore = "release timing probe"]
    fn native_wallpaper_timing() {
        extern crate std;
        let (width, height) = (1920, 1080);
        let image = super::BitmapWallpaper { opaque: true, width, height, pixels:
            (0..width*height).map(|i| 0xff000000 | ((i as u32 * 17) & 0xffffff)).collect::<Vec<_>>().into() };
        let mut pixels = vec![0; width*height];
        let mut times = [0u128; 31];
        for t in &mut times {
            let start = std::time::Instant::now();
            image.fill_cover(std::hint::black_box(&mut pixels), width, height);
            *t = start.elapsed().as_nanos();
        }
        times.sort_unstable();
        assert_eq!(pixels, *image.pixels);
        std::println!("native-cover p50_ns={} p95_ns={}", times[15], times[29]);
    }

    use super::*;

    #[test]
    fn jpeg_wallpapers_match_rgb_decode_pixel_for_pixel() {
        use crate::shell::Wallpaper;
        use zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};

        for preset in [Wallpaper::TideDay, Wallpaper::LumenDay] {
            let bytes = preset.source().unwrap();
            let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB);
            let mut reference = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(bytes), options);
            let rgb = reference.decode().unwrap();
            let image = BitmapWallpaper::picture(bytes).unwrap();
            assert_eq!(image.dimensions(), reference.dimensions().unwrap());
            assert!(image.is_opaque());
            assert_eq!(image.pixels.len(), image.width * image.height);
            assert_eq!(rgb.len(), image.pixels.len() * 3);
            assert!(image.pixels.iter().zip(rgb.chunks_exact(3)).all(|(&pixel, p)| {
                pixel.to_be_bytes() == [255, p[0], p[1], p[2]]
            }), "{preset:?}");
        }
    }

    #[test]
    fn jpeg_returns_none_when_the_full_rgb_buffer_cannot_be_reserved() {
        let bytes = crate::shell::Wallpaper::LumenDay.source().unwrap();
        let mut requested = 0;
        let image = BitmapWallpaper::decode_jpeg(bytes, |rgb, len| {
            requested = len;
            // Fail the reservation deterministically without exhausting the host.
            rgb.try_reserve_exact(usize::MAX)
        });
        assert_eq!(requested, 1920 * 1080 * 3);
        assert!(image.is_none());
    }

    #[test]
    fn jpeg_rejects_broken_or_oversized_headers_before_allocating_pixels() {
        let mut bytes = crate::shell::Wallpaper::TideDay.source().unwrap().to_vec();
        let sof = bytes.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
        let reject = |input: &[u8]| {
            assert!(BitmapWallpaper::decode_jpeg(input, |_, _| panic!("unexpected RGB allocation")).is_none());
        };
        reject(&bytes[..sof + 6]);
        for (width, height) in [(0u16, 1u16), (1, 0), (1921, 1), (1, 1081)] {
            bytes[sof + 5..sof + 7].copy_from_slice(&height.to_be_bytes());
            bytes[sof + 7..sof + 9].copy_from_slice(&width.to_be_bytes());
            reject(&bytes);
        }
    }

    fn chunk(png: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        png.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = png.len();
        png.extend_from_slice(kind);
        png.extend_from_slice(data);
        png.extend_from_slice(&crc32(&png[start..]).to_be_bytes());
    }

    fn tiny(width: u32, height: u32, scanlines: &[u8]) -> Vec<u8> {
        let mut out = SIGNATURE.to_vec();
        let mut hdr = Vec::new();
        hdr.extend_from_slice(&width.to_be_bytes());
        hdr.extend_from_slice(&height.to_be_bytes());
        hdr.extend_from_slice(&[8, 2, 0, 0, 0]);
        chunk(&mut out, b"IHDR", &hdr);
        let data = miniz_oxide::deflate::compress_to_vec_zlib(scanlines, 4);
        let half = data.len() / 2;
        chunk(&mut out, b"IDAT", &data[..half]);
        chunk(&mut out, b"IDAT", &data[half..]);
        chunk(&mut out, b"IEND", &[]);
        out
    }

    #[test]
    fn rgba_import_blends_scaled_edges_without_leaking_the_hidden_matte() {
        let mut png=b"\x89PNG\r\n\x1a\n".to_vec();
        chunk(&mut png, b"IHDR", &[0,0,0,2,0,0,0,1,8,6,0,0,0]);
        let bytes=miniz_oxide::deflate::compress_to_vec_zlib(&[0,255,0,0,0,0,255,0,255],4);
        chunk(&mut png,b"IDAT",&bytes);
        chunk(&mut png,b"IEND",&[]);
        let icon=BitmapWallpaper::icon(&png).unwrap();
        assert_eq!(*icon.pixels,[0,0xff00ff00]);
        assert!(BitmapWallpaper::decode_png(&png).is_err());
        let mut panel=[0xff0000ff;3];
        let mut atlas=[0u32;3];
        for dest in [&mut panel,&mut atlas] {
            assert!(icon.blit_sprite(dest,(3,1,3),[0,0,3,1],[0,0,3,1],0));
        }
        assert_eq!(panel,[0xff0000ff,0xff00807f,0xff00ff00]);
        assert_eq!(atlas,[0,0x80008000,0xff00ff00]);
        assert_eq!(over(atlas[1],0xff0000ff),panel[1]);
        assert!(icon.blit_faded_preview(&mut panel,(3,1,3),[0,0,3,1],[1,0,2,1],0,0.5,None,[0.; 2]));
        assert_eq!(panel,[0xff0000ff,0xff00a05f,0xff00ff00]);
    }

    #[test]
    fn wide_alpha_sprites_preserve_crop_and_drift_over_tile_and_band_seams() {
        let source = BitmapWallpaper {
            width: 7, height: 3, opaque: false,
            pixels: (0..21).map(|i| 0x8020_0030 + (i * 3 << 8)).collect::<Vec<_>>().into(),
        };
        let draw = |target: &mut [u32], clip| {
            assert!(source.blit_faded_preview(target, (949, 53, 960), [-11, -2, 970, 57],
                clip, 19, 0.7, None, [0.375, -0.75]));
        };
        let mut full = vec![0xff1f_5718; 53 * 960];
        let mut split = full.clone();
        draw(&mut full, [0, 0, 949, 53]);
        for (x, r) in [(0, 161), (161, 516), (516, 753), (753, 949)] {
            for (y, b) in [(0, 15), (15, 53)] {
                draw(&mut split, [x, y, r, b]);
            }
        }
        assert!(full == split);
        assert!(full.chunks_exact(960).all(|row| row[949..] == [0xff1f_5718; 11]));
    }

    #[test]
    fn symbol_drift_moves_premultiplied_ink_without_moving_the_mask() {
        let mut pixels = alloc::vec![0u32; 25];
        pixels[2 * 5 + 2] = 0xffffffff;
        let image = BitmapWallpaper {width: 5, height: 5, pixels: pixels.into(), opaque: false};
        let mut all = [0u32; 25];
        let draw = |buf: &mut [u32], clip| {
            image.blit_faded_preview(buf,(5,5,5),[0,0,5,5],clip,1,1.,None,[0.5,-0.5])
        };
        assert!(draw(&mut all,[0,0,5,5]));
        for (i,px) in all.iter().enumerate() {
            let expected = if [7,8,12,13].contains(&i) { 0x40404040 } else { 0 };
            assert_eq!(*px,expected);
        }
        let mut split = [0u32; 25];
        for clip in [[0,0,3,5],[3,0,5,5]] {
            assert!(draw(&mut split,clip));
        }
        assert_eq!(all,split);
    }

    #[test]
    fn packed_source_over_agrees_with_scalar_reference_in_all_alpha_pairs() {
        for a in 0..=255u32 {
            let source=u32::from_be_bytes([a as u8,0,(a/2) as u8,a as u8]);
            for b in 0..=255u32 {
                let dest=u32::from_be_bytes([b as u8,b as u8,(b/3) as u8,0]);
                let expected=source+u32::from_be_bytes(dest.to_be_bytes().map(|v|((u32::from(v)*(255-a)+127)/255) as u8));
                assert_eq!(over(source,dest),expected);
            }
        }
    }

    #[test]
    fn png_checksum_matches_known_vector_and_every_alignment_and_tail() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        let data: Vec<_> = (0..256).map(|i| (i * 971 ^ (i >> 1)) as u8).collect();
        for offset in 0..8 {
            let mut expected = u32::MAX;
            for end in offset..=data.len() {
                assert_eq!(crc32(&data[offset..end]), !expected);
                if let Some(&byte) = data.get(end) {
                    expected ^= u32::from(byte);
                    for _ in 0..8 {
                        expected = if expected & 1 != 0 { (expected >> 1) ^ 0xedb8_8320 } else { expected >> 1 };
                    }
                }
            }
        }
    }

    #[test]
    fn single_split_and_empty_idat_chunks_decode_identically() {
        let scanline = [0, 0x21, 0x84, 0xc0];
        let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&scanline, 4);
        let template = tiny(1, 1, &scanline);
        for size in 1..=compressed.len() {
            let mut data = template[..33].to_vec();
            chunk(&mut data, b"IDAT", &[]);
            for part in compressed.chunks(size) {
                chunk(&mut data, b"IDAT", part);
                chunk(&mut data, b"IDAT", &[]);
            }
            chunk(&mut data, b"IEND", &[]);
            let image = BitmapWallpaper::decode_png(&data).unwrap();
            assert_eq!(*image.pixels, [0xff21_84c0]);
        }
    }

    #[test]
    fn validates_filters_and_exact_rgb_pixels() {
        let bytes = tiny(2, 5, &[
            0, 1, 2, 3, 4, 5, 6,
            1, 7, 8, 9, 3, 3, 3,
            2, 1, 2, 3, 4, 5, 6,
            3, 1, 1, 1, 6, 7, 8,
            4, 1, 1, 1, 5, 5, 5,
        ]);
        let b = BitmapWallpaper::decode_png(&bytes).unwrap();
        assert_eq!(b.dimensions(), (2, 5));
        assert_eq!(*b.pixels, [
            0xff010203, 0xff040506, 0xff070809, 0xff0a0b0c, 0xff080a0c,
            0xff0e1012, 0xff050607, 0xff0f1214, 0xff060708, 0xff141719,
        ]);
    }

    #[test]
    fn fast_rgb_rows_match_the_byte_predictor_for_every_pair_of_filters() {
        for width in [1usize, 2, 5, 17, 101, 1920] {
            // All possible transitions, including Sub followed by a filter
            // that actually reads the reconstructed row. Exercise wrapping.
            let filters = (0..=4u8).flat_map(|a| (0..=4u8).flat_map(move |b| [a, b]));
            let mut raw = Vec::new();
            let mut expected = Vec::new();
            let mut above = vec![0; width * 3];
            for (y, filter) in filters.enumerate() {
                let mut row = vec![0u8; width * 3];
                raw.push(filter);
                for x in 0..row.len() {
                    let delta = ((y * 19 + x * x * 233) ^ (x >> 1) ^ (x * y * 51)) as u8;
                    raw.push(delta);
                    let (left, corner) = if x < 3 { (0, 0) } else { (row[x - 3], above[x - 3]) };
                    let up = above[x];
                    row[x] = delta.wrapping_add(match filter {
                        0 => 0,
                        1 => left,
                        2 => up,
                        3 => ((u16::from(left) + u16::from(up)) / 2) as u8,
                        _ => paeth(left, up, corner),
                    });
                }
                expected.extend(row.chunks_exact(3).map(|p| u32::from_be_bytes([255,p[0],p[1],p[2]])));
                above = row;
            }
            let actual = BitmapWallpaper::decode_png(&tiny(width as u32, 50, &raw)).unwrap();
            assert!(*actual.pixels == expected, "width {width}");
        }
    }

    #[test]
    fn rejects_crc_trailing_truncation_bad_filter_and_inflate_overrun() {
        let valid = tiny(1, 1, &[0, 10, 20, 30]);
        let mut corrupt = valid.clone();
        corrupt[20] ^= 1;
        assert_eq!(BitmapWallpaper::decode_png(&corrupt).unwrap_err(), PngError::Checksum);
        assert_eq!(BitmapWallpaper::decode_png(&valid[..valid.len() - 1]).unwrap_err(), PngError::Format);
        let mut extra = valid;
        extra.push(0);
        assert_eq!(BitmapWallpaper::decode_png(&extra).unwrap_err(), PngError::Format);
        assert_eq!(BitmapWallpaper::decode_png(&tiny(1, 1, &[5, 0, 0, 0])).unwrap_err(), PngError::Data);
        assert_eq!(BitmapWallpaper::decode_png(&tiny(1, 1, &[0, 0, 0, 0, 0])).unwrap_err(), PngError::Data);
        assert_eq!(BitmapWallpaper::decode_png(&tiny(1921, 1, &[0; 4])).unwrap_err(), PngError::Limit);
    }

    #[test]
    fn center_crop_and_native_samples() {
        let b = BitmapWallpaper::decode_png(&tiny(4, 2, &[
            0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 0, 0,
            0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 0, 0,
        ])).unwrap();
        let mut dst = [0; 4];
        b.fill_cover(&mut dst, 2, 2);
        assert_eq!(dst, [0xff00ff00, 0xff0000ff, 0xff00ff00, 0xff0000ff]);
        for (w, h) in [(2, 2), (23, 7), (5, 11)] {
            let mut buffer = vec![0; w*h];
            b.fill_cover(&mut buffer, w, h);
            let view = crate::Rect::new(5., 7., w as f32, h as f32);
            for (i, &pixel) in buffer.iter().enumerate() {
                let p = crate::Vec2::new(5. + (i%w) as f32, 7. + (i/w) as f32);
                assert_eq!(b.cover_color(view,p).to_bgra_u32(), pixel);
            }
        }
        let mut dst = [0; 8];
        b.fill_cover(&mut dst, 4, 2);
        assert_eq!(dst, b.pixels.as_slice());
    }
}
