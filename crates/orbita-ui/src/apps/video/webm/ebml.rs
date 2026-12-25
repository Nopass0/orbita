//! All offsets are relative to the original immutable input. End markers
//! cannot run past a parent and every hierarchy level has a child budget.
use super::{Error, Result};
use core::ops::Range;

#[derive(Clone, Copy)]
pub(super) struct Element<'a> {
    pub(super) id: u32,
    pub(super) payload: &'a [u8],
    pub(super) at: usize,
}

pub(super) fn vint(data: &[u8]) -> Result<(u64, usize)> {
    let first = *data.first().ok_or(Error::Format)?;
    let n = first.leading_zeros() as usize + 1;
    if n > 8 || n > data.len() {
        return Err(Error::Format);
    }
    let value = data[1..n]
        .iter()
        .fold(u64::from(first & (0x7f >> (n - 1))), |v, &b| {
            (v << 8) | u64::from(b)
        });
    Ok((value, n))
}

impl<'a> Element<'a> {
    pub(super) fn root(data: &'a [u8]) -> Self {
        Self {
            id: 0,
            payload: data,
            at: 0,
        }
    }

    pub(super) fn children(
        self,
        cap: usize,
        mut visit: impl FnMut(Self) -> Result<()>,
    ) -> Result<()> {
        let mut pos = 0;
        let mut count = 0;
        while pos < self.payload.len() {
            count += 1;
            if count > cap {
                return Err(Error::Limit);
            }
            let (_, n) = vint(&self.payload[pos..])?;
            if n > 4 {
                return Err(Error::Format);
            }
            let id = self.payload[pos..pos + n]
                .iter()
                .fold(0u32, |v, &b| (v << 8) | u32::from(b));
            pos += n;
            let (length, n) = vint(&self.payload[pos..])?;
            pos += n;
            let end = if length == (1u64 << (7 * n)) - 1 {
                // Allow only the outer Segment to extend to EOF.
                if self.id != 0 || id != 0x18538067 {
                    return Err(Error::Format);
                }
                self.payload.len()
            } else {
                pos.checked_add(usize::try_from(length).map_err(|_| Error::Limit)?)
                    .ok_or(Error::Format)?
            };
            let payload = self.payload.get(pos..end).ok_or(Error::Format)?;
            if !matches!(id, 0xbf | 0xec) {
                visit(Self {
                    id,
                    payload,
                    at: self.at + pos,
                })?;
            }
            pos = end;
        }
        Ok(())
    }

    pub(super) fn uint(self) -> Result<u64> {
        if !(1..=8).contains(&self.payload.len()) {
            return Err(Error::Format);
        }
        Ok(self.payload.iter().fold(0, |v, &b| (v << 8) | u64::from(b)))
    }

    pub(super) fn signed(self) -> Result<i64> {
        let value = self.uint()?;
        let shift = (8 - self.payload.len()) * 8;
        Ok(((value << shift) as i64) >> shift)
    }

    pub(super) fn float(self) -> Result<f64> {
        let f = match self.payload.len() {
            4 => f32::from_bits(self.uint()? as u32) as f64,
            8 => f64::from_bits(self.uint()?),
            _ => return Err(Error::Format),
        };
        if !f.is_finite() || f <= 0. {
            return Err(Error::Format);
        }
        Ok(f)
    }

    pub(super) fn block(self, base: u64, scale: u64) -> Result<Block<'a>> {
        let (track, n) = vint(self.payload)?;
        let head = self.payload.get(n..n + 3).ok_or(Error::Format)?;
        if track == 0 || head[2] & 0x70 != 0 {
            return Err(Error::Format);
        }
        let rel = i16::from_be_bytes([head[0], head[1]]);
        let stamp = base
            .checked_add_signed(i64::from(rel))
            .and_then(|v| v.checked_mul(scale))
            .ok_or(Error::Format)?;
        let bytes = self
            .payload
            .get(n + 3..)
            .filter(|b| !b.is_empty())
            .ok_or(Error::Format)?;
        Ok(Block {
            track,
            stamp,
            flags: head[2],
            at: self.at + n + 3,
            bytes,
        })
    }
}

pub(super) struct Block<'a> {
    pub(super) track: u64,
    pub(super) stamp: u64,
    pub(super) flags: u8,
    at: usize,
    bytes: &'a [u8],
}

impl Block<'_> {
    pub(super) fn video(&self) -> Result<Range<usize>> {
        if self.flags & 6 != 0 {
            return Err(Error::Codec);
        }
        Ok(self.at..self.at + self.bytes.len())
    }

    /// Xiph, fixed-length and EBML lacing for Opus. Without lacing, the
    /// whole payload is one packet. All lengths must be strictly positive.
    pub(super) fn audio(&self, mut visit: impl FnMut(Range<usize>) -> Result<()>) -> Result<()> {
        let kind = (self.flags >> 1) & 3;
        if kind == 0 {
            return visit(self.at..self.at + self.bytes.len());
        }
        let count = usize::from(self.bytes[0]) + 1;
        if !(2..=64).contains(&count) {
            return Err(Error::Limit);
        }
        let mut offset = 1;
        let mut lengths = [0usize; 64];
        let mut total = 0;
        for index in 0..count - 1 {
            let len = match kind {
                1 => {
                    let mut len = 0usize;
                    loop {
                        let n = *self.bytes.get(offset).ok_or(Error::Format)?;
                        offset += 1;
                        len += usize::from(n);
                        if len > 8192 {
                            return Err(Error::Limit);
                        }
                        if n != 255 {
                            break;
                        }
                    }
                    len
                }
                2 => {
                    if !(self.bytes.len() - 1).is_multiple_of(count) {
                        return Err(Error::Format);
                    }
                    (self.bytes.len() - 1) / count
                }
                _ => {
                    let (value, n) = vint(self.bytes.get(offset..).ok_or(Error::Format)?)?;
                    offset += n;
                    let relative = if index == 0 {
                        value as i64
                    } else {
                        let bias = (1i64 << (7 * n - 1)) - 1;
                        lengths[index - 1] as i64 + value as i64 - bias
                    };
                    usize::try_from(relative).map_err(|_| Error::Format)?
                }
            };
            if !(1..=8192).contains(&len) {
                return Err(Error::Limit);
            }
            lengths[index] = len;
            total += len;
        }
        lengths[count - 1] = self
            .bytes
            .len()
            .checked_sub(offset + total)
            .ok_or(Error::Format)?;
        for &len in &lengths[..count] {
            if !(1..=8192).contains(&len) {
                return Err(Error::Limit);
            }
            visit(self.at + offset..self.at + offset + len)?;
            offset += len;
        }
        Ok(())
    }
}
