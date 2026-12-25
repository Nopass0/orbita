//! Packetized elementary streams. Accept one PES header and clock per
//! complete access unit (video) or group of ADTS packets (audio).
use super::{
    Error, Result,
    packet::{Continuity, Payload},
};
use alloc::vec::Vec;

pub(super) const CLOCK: i64 = 90_000;

// MPEG timestamps wrap at 2^33. A short VOD selection can never cover
// half a period, so the signed representative around the epoch is unique.
pub(super) fn distance(now: i64, epoch: i64) -> i64 {
    const HALF: i64 = 1 << 32;
    ((now - epoch + HALF) & ((HALF << 1) - 1)) - HALF
}

fn clock(bytes: &[u8], prefix: u8) -> Result<i64> {
    let b = bytes.get(..5).ok_or(Error::Format)?;
    if b[0] >> 4 != prefix || b[0] & b[2] & b[4] & 1 == 0 {
        return Err(Error::Format);
    }
    Ok((i64::from((b[0] >> 1) & 7) << 30)
        | (i64::from(b[1]) << 22)
        | (i64::from(b[2] >> 1) << 15)
        | (i64::from(b[3]) << 7)
        | i64::from(b[4] >> 1))
}

pub(super) struct Sample<'a> {
    pub pts: i64,
    pub dts: i64,
    pub body: &'a [u8],
}

impl<'a> Sample<'a> {
    fn read(data: &'a [u8], video: bool) -> Result<Self> {
        if data.len() < 14 || data[..3] != [0, 0, 1] {
            return Err(Error::Format);
        }
        let id = data[3];
        if video && id & 0xf0 != 0xe0 || !video && id & 0xe0 != 0xc0 {
            return Err(Error::Codec);
        }
        let length = u16::from_be_bytes([data[4], data[5]]) as usize;
        if (length == 0 && !video) || (length != 0 && length + 6 != data.len()) {
            return Err(Error::Format);
        }
        // MPEG-2, clear payload, PTS (optionally DTS), no extensions.
        if data[6] & 0xf0 != 0x80 || !matches!(data[7], 0x80 | 0xc0) {
            return Err(Error::Codec);
        }
        let end = 9 + data[8] as usize;
        let header = data.get(9..end).ok_or(Error::Format)?;
        let pts = clock(header, data[7] >> 6)?;
        let (dts, n) = if data[7] == 0xc0 {
            (clock(&header[5..], 1)?, 10)
        } else {
            (pts, 5)
        };
        if end == data.len() || header[n..].iter().any(|&b| b != 0xff) {
            return Err(Error::Format);
        }
        Ok(Self {
            pts,
            dts,
            body: &data[end..],
        })
    }
}

#[derive(Default)]
pub(super) struct Stream<const VIDEO: bool> {
    continuity: Continuity,
    payload: Vec<u8>,
}

impl<const VIDEO: bool> Stream<VIDEO> {
    pub fn packet(
        &mut self,
        packet: &Payload,
        sink: impl FnOnce(Sample) -> Result<()>,
    ) -> Result<()> {
        self.continuity.accept(packet)?;
        if packet.start {
            if !self.payload.is_empty() {
                sink(Sample::read(&self.payload, VIDEO)?)?;
                self.payload.clear();
            }
        } else if self.payload.is_empty() {
            return Err(Error::Format);
        }
        let limit = if VIDEO {
            super::super::avi::MAX_FRAME + 264
        } else {
            65535 + 6
        };
        if self.payload.len() + packet.bytes.len() > limit {
            return Err(Error::Limit);
        }
        self.payload
            .try_reserve(packet.bytes.len())
            .map_err(|_| Error::Limit)?;
        self.payload.extend_from_slice(packet.bytes);
        Ok(())
    }

    pub fn tail(&self) -> Result<Sample<'_>> {
        Sample::read(&self.payload, VIDEO)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pts_marker_bits_prefix_and_epoch_wrap() {
        assert_eq!(clock(&[0x21, 0, 9, 0xc2, 0xc1], 2), Ok(156000));
        assert_eq!(clock(&[0x2f, 255, 255, 255, 255], 2), Ok((1 << 33) - 1));
        for v in [
            [0x21, 0, 9, 0xc2, 0xc0],
            [0x20, 0, 9, 0xc2, 0xc1],
            [0x21, 0, 8, 0xc2, 0xc1],
            [0x31, 0, 9, 0xc2, 0xc1],
        ] {
            assert_eq!(clock(&v, 2), Err(Error::Format));
        }
        assert_eq!(distance(10, (1 << 33) - 5), 15);
        assert_eq!(distance((1 << 33) - 5, 10), -15);
    }
}
