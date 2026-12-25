//! FLAC subframes. All reads are confined to the bytes preceding the
//! frame's CRC. Predictor input is range-checked at each reconstructed
//! sample so corrupt streams cannot overflow the signed 64-bit accumulator.
use super::index::{Info, Packet};
use alloc::{vec, vec::Vec};

struct Bits<'a> {
    bytes: &'a [u8],
    bit: usize,
}

impl Bits<'_> {
    fn take(&mut self, n: u8) -> Option<u32> {
        if n > 32 {
            return None;
        }
        let mut left = n;
        let mut value = 0u32;
        while left != 0 {
            let current = *self.bytes.get(self.bit / 8)?;
            let used = (self.bit % 8) as u8;
            let step = left.min(8 - used);
            value = (value << step) | u32::from((current << used) >> (8 - step));
            self.bit += step as usize;
            left -= step;
        }
        Some(value)
    }

    fn signed(&mut self, n: u8) -> Option<i64> {
        if n == 0 {
            return Some(0);
        }
        let shift = 64u8.checked_sub(n)?;
        Some((i64::from(self.take(n)?) << shift) >> shift)
    }

    fn unary(&mut self, maximum: u32) -> Option<u32> {
        let mut total = 0u32;
        loop {
            let value = self.bytes.get(self.bit / 8)?;
            let used = self.bit % 8;
            let bits = *value << used;
            let run = if bits == 0 {
                8 - used
            } else {
                bits.leading_zeros() as usize
            };
            total = total.checked_add(run as u32)?;
            if total > maximum {
                return None;
            }
            self.bit += run;
            if bits != 0 {
                self.bit += 1;
                return Some(total);
            }
        }
    }

    fn residual(&mut self, lane: &mut [i64], order: usize) -> Option<()> {
        let width = match self.take(2)? {
            0 => 4,
            1 => 5,
            _ => return None,
        };
        let partitions = 1usize << self.take(4)?;
        if !lane.len().is_multiple_of(partitions) {
            return None;
        }
        let samples = lane.len() / partitions;
        if samples <= order {
            return None;
        }
        for (i, block) in lane.chunks_exact_mut(samples).enumerate() {
            let k = self.take(width)? as u8;
            let start = if i == 0 { order } else { 0 };
            if k == (1 << width) - 1 {
                let raw = self.take(5)? as u8;
                for item in &mut block[start..] {
                    *item = self.signed(raw)?;
                }
            } else {
                for item in &mut block[start..] {
                    let code = (self.unary(u32::MAX >> k)? << k) | self.take(k)?;
                    *item = i64::from(code >> 1) ^ -i64::from(code & 1);
                }
            }
        }
        Some(())
    }

    fn subframe(&mut self, depth: u8, lane: &mut [i64]) -> Option<()> {
        if self.take(1)? != 0 {
            return None;
        }
        let code = self.take(6)? as usize;
        let wasted = if self.take(1)? == 0 {
            0
        } else {
            1 + self.unary(u32::from(depth) - 1)? as u8
        };
        if wasted >= depth {
            return None;
        }
        let bits = depth - wasted;
        match code {
            0 => lane.fill(self.signed(bits)?),
            1 => {
                for a in lane.iter_mut() {
                    *a = self.signed(bits)?;
                }
            }
            8..=12 | 32..=63 => {
                let lpc = code >= 32;
                let order = if lpc { code - 31 } else { code - 8 };
                for a in lane.get_mut(..order)? {
                    *a = self.signed(bits)?;
                }
                let mut coefficients = [0i64; 32];
                let filter = &mut coefficients[..order];
                let shift = if lpc {
                    let precision = self.take(4)? as u8 + 1;
                    let shift = self.signed(5)?;
                    if precision == 16 || shift < 0 {
                        return None;
                    }
                    for coefficient in &mut *filter {
                        *coefficient = self.signed(precision)?;
                    }
                    shift
                } else {
                    filter.copy_from_slice(match order {
                        0 => &[],
                        1 => &[1],
                        2 => &[2, -1],
                        3 => &[3, -3, 1],
                        4 => &[4, -6, 4, -1],
                        _ => return None,
                    });
                    0
                };
                self.residual(lane, order)?;
                let limit = 1i64 << (bits - 1);
                for i in order..lane.len() {
                    let prediction = filter
                        .iter()
                        .zip(lane[i - order..i].iter().rev())
                        .map(|(&a, &s)| a * s)
                        .sum::<i64>()
                        >> shift;
                    let value = prediction + lane[i];
                    if !(-limit..limit).contains(&value) {
                        return None;
                    }
                    lane[i] = value;
                }
            }
            _ => return None,
        }
        if wasted != 0 {
            for a in lane {
                *a <<= wasted;
            }
        }
        Some(())
    }
}

fn stereo(a: i64, b: i64, mode: u8) -> Option<(i64, i64)> {
    match mode {
        0 => Some((a, a)),
        1 => Some((a, b)),
        8 => Some((a, a - b)),
        9 => Some((a + b, b)),
        10 => {
            let mid = (a << 1) | (b & 1);
            Some(((mid + b) >> 1, (mid - b) >> 1))
        }
        _ => None,
    }
}

pub(super) fn decode(info: Info, packet: &Packet, source: &[u8]) -> Option<Vec<[i16; 2]>> {
    let data = source.get(packet.body.clone())?;
    let mut input = Bits {
        bytes: data,
        bit: 0,
    };
    let mut samples = vec![0i64; packet.samples * info.channels];
    let (first, second) = samples.split_at_mut(packet.samples);
    input.subframe(info.depth + u8::from(packet.mode == 9), first)?;
    if info.channels == 2 {
        input.subframe(info.depth + u8::from(matches!(packet.mode, 8 | 10)), second)?;
    }
    let remaining = data.len().checked_mul(8)?.checked_sub(input.bit)?;
    if remaining > 7 || input.take(remaining as u8)? != 0 {
        return None;
    }
    let limit = 1i64 << (info.depth - 1);
    let sample = |x: i64| {
        if !(-limit..limit).contains(&x) {
            return None;
        }
        Some(((x << 16) >> info.depth) as i16)
    };
    let mut out = Vec::with_capacity(packet.samples);
    for (i, &a) in first.iter().enumerate() {
        let (left, right) = stereo(a, second.get(i).copied().unwrap_or(0), packet.mode)?;
        out.push([sample(left)?, sample(right)?]);
    }
    Some(out)
}
