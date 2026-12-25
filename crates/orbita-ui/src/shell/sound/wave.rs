//! RIFF PCM input kept at its original sample rate. Linear interpolation
//! directly into the mix avoids a second uncompressed copy of the file.

use super::RATE;
use alloc::vec::Vec;

pub(super) const LIMIT: usize = 4 * 1024 * 1024;

pub(super) struct Wave {
    bytes: Vec<u8>,
    start: usize,
    stride: usize,
    frames: usize,
    rate: u64,
    position: u64,
}

fn u16_at(data: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        data.get(offset..offset + 2)?.try_into().ok()?,
    ))
}
fn u32_at(data: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        data.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

impl Wave {
    pub(super) fn parse(bytes: Vec<u8>) -> Option<Self> {
        if bytes.len() > LIMIT
            || bytes.get(..4)? != b"RIFF"
            || bytes.get(8..12)? != b"WAVE"
            || u32_at(&bytes, 4)? as usize != bytes.len() - 8
        {
            return None;
        }
        let mut offset = 12;
        let (mut format, mut data) = (None, None);
        while offset < bytes.len() {
            let kind = bytes.get(offset..offset + 4)?;
            let len = u32_at(&bytes, offset + 4)? as usize;
            let start = offset + 8;
            let chunk = bytes.get(start..start.checked_add(len)?)?;
            match kind {
                b"fmt " => {
                    let channels = u16_at(chunk, 2)?;
                    let rate = u32_at(chunk, 4)?;
                    if format.is_some()
                        || u16_at(chunk, 0)? != 1
                        || !matches!(channels, 1 | 2)
                        || !(8000..=96000).contains(&rate)
                        || u16_at(chunk, 14)? != 16
                        || u16_at(chunk, 12)? != channels * 2
                        || u32_at(chunk, 8)? != rate * u32::from(channels) * 2
                    {
                        return None;
                    }
                    format = Some((usize::from(channels) * 2, u64::from(rate)));
                }
                b"data" => {
                    if data.is_some() || len == 0 {
                        return None;
                    }
                    data = Some((start, len));
                }
                _ => {}
            }
            offset = start + len + (len & 1);
        }
        let (stride, rate) = format?;
        let (start, len) = data?;
        if offset != bytes.len() || len % stride != 0 {
            return None;
        }
        Some(Self {
            bytes,
            start,
            stride,
            rate,
            frames: len / stride,
            position: 0,
        })
    }

    pub(super) fn next(&mut self) -> Option<[i32; 2]> {
        let frame = (self.position / RATE) as usize;
        if frame >= self.frames {
            return None;
        }
        let frac = (self.position % RATE) as i64;
        let p = self.start + self.stride * frame;
        let q = if frame + 1 < self.frames {
            p + self.stride
        } else {
            p
        };
        self.position += self.rate;
        let sample = |i| i64::from(i16::from_le_bytes([self.bytes[i], self.bytes[i + 1]]));
        let interpolate = |ch| {
            let a = sample(p + ch);
            let b = sample(q + ch);
            (a + (b - a) * frac / RATE as i64) as i32
        };
        Some([interpolate(0), interpolate(self.stride - 2)])
    }
}
