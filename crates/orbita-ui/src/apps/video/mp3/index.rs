//! Frame boundaries for MPEG-1, MPEG-2 and MPEG-2.5 Layer III.
//! Do not search for sync words inside tags or compressed data.
use super::Error;
use alloc::vec::Vec;
use core::ops::Range;

const V1: [usize; 14] = [
    32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
];
const V2: [usize; 14] = [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Format {
    pub(super) rate: u64,
    pub(super) channels: usize,
    pub(super) unit: usize,
}

struct Frame {
    format: Format,
    bytes: usize,
    side: usize,
}

impl Frame {
    fn read(data: &[u8]) -> Option<Self> {
        let h = data.get(..4)?;
        let version = (h[1] >> 3) & 3;
        if h[0] != 0xff || h[1] & 0xe6 != 0xe2 || version == 1 || h[3] & 3 == 2 {
            return None;
        }
        let mpeg1 = version == 3;
        let shift = match version {
            3 => 0,
            2 => 1,
            _ => 2,
        };
        let rate = [44100usize, 48000, 32000].get(((h[2] >> 2) & 3) as usize)? >> shift;
        let index = usize::from(h[2] >> 4).checked_sub(1)?;
        let kbps = (if mpeg1 { &V1 } else { &V2 }).get(index)?;
        let channels = if h[3] >> 6 == 3 { 1 } else { 2 };
        let unit = if mpeg1 { 1152 } else { 576 };
        let bytes = (unit / 8) * 1000 * kbps / rate + usize::from((h[2] >> 1) & 1);
        let side = match (mpeg1, channels) {
            (true, 2) => 32,
            (false, 1) => 9,
            _ => 17,
        } + if h[1] & 1 == 0 { 6 } else { 4 };
        (side < bytes && bytes <= data.len()).then_some(Self {
            format: Format {
                rate: rate as u64,
                channels,
                unit,
            },
            bytes,
            side,
        })
    }
}

fn id3(data: &[u8]) -> Option<usize> {
    if !data.starts_with(b"ID3") {
        return Some(0);
    }
    let h = data.get(..10)?;
    if !(2..=4).contains(&h[3]) || h[4] == 255 || h[5] & (0xff >> (h[3] as usize)) != 0 {
        return None;
    }
    let mut n = 0usize;
    for &b in &h[6..] {
        if b >= 128 {
            return None;
        }
        n = n * 128 + usize::from(b);
    }
    if n > 256 * 1024 {
        return None;
    }
    let mut first = 10 + n;
    if h[3] == 4 && h[5] & 16 != 0 {
        let footer = data.get(first..first + 10)?;
        if !footer.starts_with(b"3DI") || footer[3..] != h[3..] {
            return None;
        }
        first += 10;
    }
    Some(first)
}

#[derive(Default)]
struct Gapless {
    count: Option<usize>,
    skip: usize,
    trim: usize,
}

fn number(data: &[u8]) -> Option<usize> {
    Some(u32::from_be_bytes(data.get(..4)?.try_into().ok()?) as usize)
}

fn xing(data: &[u8]) -> Option<Gapless> {
    let flags = number(data.get(4..)?)?;
    if flags & !15 != 0 {
        return None;
    }
    let mut tags = Gapless::default();
    let mut rest = &data[8..];
    for (flag, n) in [(1, 4), (2, 4), (4, 100), (8, 4)] {
        if flags & flag == 0 {
            continue;
        }
        if flag == 1 {
            tags.count = Some(number(rest)?);
        }
        rest = rest.get(n..)?;
    }
    if rest.starts_with(b"LAME") || rest.starts_with(b"Lavf") || rest.starts_with(b"Lavc") {
        let b = rest.get(21..24)?;
        let delay = (usize::from(b[0]) << 4) | usize::from(b[1] >> 4);
        let padding = (usize::from(b[1] & 15) << 8) | usize::from(b[2]);
        // Layer III synthesis delays the first valid PCM sample by 529
        // samples. Those samples move from trailing padding to the front.
        let synthesis = padding.min(529);
        tags.skip = delay + synthesis;
        tags.trim = padding - synthesis;
    }
    Some(tags)
}

pub(super) struct Index {
    pub(super) format: Format,
    pub(super) units: Vec<Range<usize>>,
    pub(super) skip: usize,
    pub(super) frames: usize,
}

pub(super) fn read(data: &[u8]) -> Result<Index, Error> {
    let mut offset = id3(data).ok_or(Error::Format)?;
    let end = data
        .len()
        .checked_sub(128)
        .filter(|&i| data[i..].starts_with(b"TAG"))
        .unwrap_or(data.len());
    let first = Frame::read(data.get(offset..end).ok_or(Error::Format)?).ok_or(Error::Format)?;
    let header = &data[offset + first.side..offset + first.bytes];
    let tags = if header.starts_with(b"Xing") || header.starts_with(b"Info") {
        offset += first.bytes;
        xing(header).ok_or(Error::Format)?
    } else {
        Gapless::default()
    };
    let mut units = Vec::new();
    while offset < end {
        if units.len() == 32_768 {
            return Err(Error::Limit);
        }
        let frame = Frame::read(&data[offset..end]).ok_or(Error::Format)?;
        if frame.format != first.format {
            return Err(Error::Codec);
        }
        units.push(offset..offset + frame.bytes);
        offset += frame.bytes;
    }
    let format = first.format;
    let frames = (units.len() * format.unit)
        .checked_sub(tags.trim)
        .ok_or(Error::Format)?;
    if tags.count.is_some_and(|n| n != units.len()) || frames <= tags.skip {
        return Err(Error::Format);
    }
    Ok(Index {
        format,
        units,
        skip: tags.skip,
        frames,
    })
}
