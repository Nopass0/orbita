//! Small, bounded decoders for classic uncompressed interchange formats.
//! Integer row extents, palette indices and each resource offset are checked.
use super::{BitmapWallpaper, area, decode};
use alloc::{vec, vec::Vec};

fn short(bytes: &[u8], pos: usize) -> Option<usize> {
    Some(u16::from_le_bytes(bytes.get(pos..pos + 2)?.try_into().ok()?) as usize)
}
fn word(bytes: &[u8], pos: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(pos..pos + 4)?.try_into().ok()?,
    ))
}

pub(super) fn bmp(data: &[u8]) -> Option<BitmapWallpaper> {
    let off = (word(data, 10)? as usize).checked_sub(14)?;
    dib(data.get(14..)?, Some(off))
}

pub(super) fn ico(data: &[u8]) -> Option<BitmapWallpaper> {
    let count = short(data, 4)?;
    if !(1..=256).contains(&count) {
        return None;
    }
    let entries = data.get(6..6 + 16 * count)?.chunks_exact(16);
    let side = |n: u8| if n == 0 { 256 } else { usize::from(n) };
    let entry = entries.max_by_key(|e| (side(e[0]) * side(e[1]), short(e, 6)))?;
    let n = word(entry, 8)? as usize;
    let start = word(entry, 12)? as usize;
    let payload = data.get(start..start.checked_add(n)?)?;
    let expected = (side(entry[0]), side(entry[1]));
    let bitmap = if payload.starts_with(super::super::SIGNATURE) {
        if word(payload, 16)?.swap_bytes() as usize != expected.0
            || word(payload, 20)?.swap_bytes() as usize != expected.1
        {
            return None;
        }
        decode::png(payload)?.0
    } else {
        if word(payload, 4)? as usize != expected.0 || word(payload, 8)? as usize != expected.1 * 2
        {
            return None;
        }
        dib(payload, None)?
    };
    (bitmap.dimensions() == expected).then_some(bitmap)
}

fn dib(data: &[u8], file_offset: Option<usize>) -> Option<BitmapWallpaper> {
    let header = word(data, 0)? as usize;
    if !(40..=124).contains(&header) || short(data, 12)? != 1 {
        return None;
    }
    let w = word(data, 4)? as usize;
    let signed = word(data, 8)? as i32;
    let icon = file_offset.is_none();
    let h = signed.unsigned_abs() as usize / if icon { 2 } else { 1 };
    let n = area(w, h)?;
    let bits = short(data, 14)?;
    if !matches!(bits, 1 | 4 | 8 | 16 | 24 | 32) {
        return None;
    }
    let compression = word(data, 16)?;
    let mut table = header;
    let bitfields = compression == 3 && bits == 32;
    if bitfields {
        if [word(data, 40)?, word(data, 44)?, word(data, 48)?] != [0xff0000, 0xff00, 0xff] {
            return None;
        }
        table = header.max(52);
    } else if compression != 0 {
        return None;
    }
    let pal = if bits <= 8 {
        let count = word(data, 32)? as usize;
        if count > 1 << bits {
            return None;
        }
        if count == 0 { 1 << bits } else { count }
    } else {
        0
    };
    let palette = data.get(table..table + 4 * pal)?;
    let off = file_offset.unwrap_or(table + palette.len());
    if off < table + palette.len() {
        return None;
    }
    let stride = (w * bits).div_ceil(32) * 4;
    let end = off.checked_add(h * stride)?;
    let rows = data.get(off..end)?;
    let mask_stride = w.div_ceil(32) * 4;
    let mask = data.get(end..end + h * mask_stride);
    let alpha = bits == 32
        && (icon || (bitfields && header >= 56 && word(data, 52)? == 0xff000000))
        && rows.chunks_exact(4).any(|p| p[3] != 0);
    if icon && !alpha && mask.is_none() {
        return None;
    }
    let mut rgba = Vec::with_capacity(n * 4);
    for y in 0..h {
        let row = if signed > 0 { h - 1 - y } else { y };
        let line = &rows[row * stride..][..stride];
        for x in 0..w {
            let bgr = match bits {
                1 | 4 | 8 => {
                    let pos = x * bits;
                    let idx =
                        ((line[pos / 8] as usize) >> (8 - bits - pos % 8)) & ((1 << bits) - 1);
                    palette.get(idx * 4..idx * 4 + 3)?
                }
                16 => {
                    let packed = short(line, x * 2)?;
                    let expand = |c: usize| (((c & 31) * 255 + 15) / 31) as u8;
                    &[expand(packed), expand(packed >> 5), expand(packed >> 10)]
                }
                _ => &line[x * (bits / 8)..][..3],
            };
            let a = if alpha {
                line[4 * x + 3]
            } else if icon && mask?[row * mask_stride + x / 8] & (128 >> (x % 8)) != 0 {
                0
            } else {
                255
            };
            rgba.extend([bgr[2], bgr[1], bgr[0], a]);
        }
    }
    decode::raw(w, h, &rgba, 4)
}

struct Tokens<'a>(&'a [u8]);

impl Tokens<'_> {
    fn number(&mut self) -> Option<usize> {
        loop {
            self.0 = self.0.trim_ascii_start();
            if self.0.first() != Some(&b'#') {
                break;
            }
            let eol = self.0.iter().position(|b| matches!(b, b'\r' | b'\n'))?;
            self.0 = &self.0[eol + 1..];
        }
        let end = self
            .0
            .iter()
            .position(|v| !v.is_ascii_digit())
            .unwrap_or(self.0.len());
        if !(1..=10).contains(&end) {
            return None;
        }
        let value = core::str::from_utf8(&self.0[..end]).ok()?.parse().ok()?;
        self.0 = &self.0[end..];
        Some(value)
    }
}

pub(super) fn pnm(bytes: &[u8]) -> Option<BitmapWallpaper> {
    let kind = *bytes.get(1)?;
    if !bytes.get(2)?.is_ascii_whitespace() {
        return None;
    }
    let mut input = Tokens(bytes.get(2..)?);
    let (w, h) = (input.number()?, input.number()?);
    let n = area(w, h)?;
    let mono = matches!(kind, b'1' | b'4');
    let max = if mono { 1 } else { input.number()? };
    if !(1..=65535).contains(&max) {
        return None;
    }
    let channels = if matches!(kind, b'3' | b'6') { 3 } else { 1 };
    if kind >= b'4' {
        if !input.0.first()?.is_ascii_whitespace() {
            return None;
        }
        input.0 = if let Some(rest) = input.0.strip_prefix(b"\r\n") {
            rest
        } else {
            &input.0[1..]
        };
    }
    let count = n * channels;
    let mut samples = Vec::new();
    if kind == b'4' {
        let stride = w.div_ceil(8);
        let rows = input.0.get(..stride * h)?;
        samples.try_reserve_exact(n).ok()?;
        for line in rows.chunks_exact(stride) {
            for x in 0..w {
                samples.push(if line[x / 8] & (128 >> (x % 8)) != 0 {
                    0
                } else {
                    255
                });
            }
        }
    } else {
        let wide = max > 255;
        if kind >= b'5' && input.0.len() < count * (1 + usize::from(wide)) {
            return None;
        }
        samples.try_reserve_exact(count).ok()?;
        for i in 0..count {
            let v = if kind <= b'3' {
                input.number()?
            } else if wide {
                u16::from_be_bytes([input.0[2 * i], input.0[2 * i + 1]]) as usize
            } else {
                input.0[i] as usize
            };
            if v > max {
                return None;
            }
            let v = if mono { 1 - v } else { v };
            samples.push(((v * 255 + max / 2) / max) as u8);
        }
    }
    decode::raw(w, h, &samples, channels)
}

pub(super) fn tga(data: &[u8]) -> Option<BitmapWallpaper> {
    let head = data.get(..18)?;
    let w = short(head, 12)?;
    let h = short(head, 14)?;
    let n = area(w, h)?;
    let kind = head[2];
    if head[1] != 0 || head[17] & 0xc0 != 0 {
        return None;
    }
    let channels = match (kind, head[16]) {
        (2 | 10, 24) => 3,
        (2 | 10, 32) => 4,
        (3 | 11, 8) => 1,
        (3 | 11, 16) => 2,
        _ => return None,
    };
    let mut input = data.get(18 + head[0] as usize..)?;
    let mut samples = vec![0; n * channels];
    let mut i = 0;
    while i < n {
        let (count, repeat) = if kind >= 10 {
            let tag = *input.first()?;
            input = &input[1..];
            (1 + (tag & 127) as usize, tag & 128 != 0)
        } else {
            (n, false)
        };
        if count > n - i {
            return None;
        }
        for k in 0..count {
            let pixel = input.get(..channels)?;
            let (mut x, mut y) = (i % w, i / w);
            if head[17] & 0x10 != 0 {
                x = w - 1 - x;
            }
            if head[17] & 0x20 == 0 {
                y = h - 1 - y;
            }
            let dst = &mut samples[(y * w + x) * channels..][..channels];
            dst.copy_from_slice(pixel);
            if channels >= 3 {
                dst.swap(0, 2);
            }
            if channels == 4 && head[17] & 15 == 0 {
                dst[3] = 255;
            }
            i += 1;
            if !repeat || k + 1 == count {
                input = &input[channels..];
            }
        }
    }
    decode::raw(w, h, &samples, channels)
}
