//! Bounded YUV4MPEG2 reader for 8-bit planar 420, 422, 444 and monochrome.
use super::{Codec, Error, Index, MAX_HEIGHT, MAX_WIDTH, Rate, Reader, Result, allocate};
use std::io::{BufRead, Read};

#[derive(Clone, Copy)]
pub(super) struct Format {
    width: u32,
    height: u32,
    hsub: u32,
    vsub: u32,
    full: bool,
}

fn line(reader: &mut Reader) -> Result<String> {
    let mut text = String::new();
    reader.take(1024).read_line(&mut text)?;
    if !text.ends_with('\n') { return Err(Error::Invalid); }
    Ok(text)
}

pub(super) fn index(reader: &mut Reader, len: u32) -> Result<Index> {
    let header = line(reader)?;
    let mut fields = header.split_ascii_whitespace();
    if fields.next() != Some("YUV4MPEG2") { return Err(Error::Invalid); }
    let (mut w, mut h) = (0u32, 0u32);
    let mut rate = Rate::new(25, 1)?;
    let mut chroma = "420";
    let mut full = false;
    let number = |s: &str| s.parse::<u32>().map_err(|_| Error::Invalid);
    for field in fields {
        if let Some(s) = field.strip_prefix('W') { w = number(s)?; }
        if let Some(s) = field.strip_prefix('H') { h = number(s)?; }
        if let Some(s) = field.strip_prefix('C') { chroma = s; }
        if field == "XCOLORRANGE=FULL" { full = true; }
        if let Some(s) = field.strip_prefix('F') {
            let (n, d) = s.split_once(':').ok_or(Error::Invalid)?;
            rate = Rate::new(number(n)?, number(d)?)?;
        }
    }
    if !(1..=MAX_WIDTH).contains(&w) || !(1..=MAX_HEIGHT).contains(&h) {
        return Err(Error::Limit);
    }
    let (hsub, vsub) = match chroma {
        "420" | "420jpeg" | "420mpeg2" | "420paldv" => (2, 2),
        "422" => (2, 1),
        "444" => (1, 1),
        "mono" => (0, 0),
        _ => return Err(Error::Codec),
    };
    let samples = if hsub == 0 { 0 } else { w.div_ceil(hsub) * h.div_ceil(vsub) };
    let frame_len = w * h + 2 * samples;
    let format = Format { width: w, height: h, hsub, vsub, full };
    let mut index = Index { frames: Vec::new(), codec: Codec::Yuv(format), rate };
    let mut pos = header.len() as u32;
    while pos < len {
        let marker = line(reader)?;
        if marker.split_ascii_whitespace().next() != Some("FRAME") { return Err(Error::Invalid); }
        pos += marker.len() as u32;
        if pos + frame_len > len { return Err(Error::Invalid); }
        index.push(pos, frame_len)?;
        reader.seek_relative(i64::from(frame_len))?;
        pos += frame_len;
    }
    Ok(index)
}

impl Format {
    pub(super) fn decode(self, r: &mut Reader, rgb: &mut Vec<u8>) -> Result<(u32, u32)> {
        allocate(rgb, self.width, self.height)?;
        let mut row = [0; MAX_WIDTH as usize];
        let w = self.width as usize;
        // Use channels of the destination to store the luma and Cb planes
        // until the corresponding Cr scanline arrives.
        for line in rgb.chunks_exact_mut(3 * w) {
            r.read_exact(&mut row[..w])?;
            for (pixel, &luma) in line.chunks_exact_mut(3).zip(&row) {
                if self.hsub == 0 {
                    pixel.copy_from_slice(&convert(luma, 128, 128, self.full));
                } else {
                    pixel[0] = luma;
                }
            }
        }
        if self.hsub != 0 {
            let cols = self.width.div_ceil(self.hsub) as usize;
            for plane in [1, 2] {
                for lines in rgb.chunks_mut(3 * w * self.vsub as usize) {
                    r.read_exact(&mut row[..cols])?;
                    for line in lines.chunks_exact_mut(3 * w) {
                        for (x, p) in line.chunks_exact_mut(3).enumerate() {
                            let c = row[x / self.hsub as usize];
                            if plane == 1 {
                                p[1] = c;
                            } else {
                                p.copy_from_slice(&convert(p[0], p[1], c, self.full));
                            }
                        }
                    }
                }
            }
        }
        Ok((self.width, self.height))
    }
}

pub(super) fn convert(y: u8, cb: u8, cr: u8, full: bool) -> [u8; 3] {
    let u = i32::from(cb) - 128;
    let v = i32::from(cr) - 128;
    let values = if full {
        let luma = i32::from(y) * 256;
        [luma + 359 * v, luma - 88 * u - 183 * v, luma + 454 * u]
    } else {
        let luma = (i32::from(y) - 16) * 298;
        [luma + 409 * v, luma - 100 * u - 208 * v, luma + 516 * u]
    };
    values.map(|c| ((c + 128) >> 8).clamp(0, 255) as u8)
}
