//! Strict native FLAC container and frame index (RFC 9639). Boundaries
//! require the header CRC, the previous frame CRC and sequential numbering.
//! A false sync word inside residuals cannot extend a read outside its frame.
use alloc::vec::Vec;
use core::ops::Range;

const MAX_BLOCK: usize = 16_384;
const MAX_PACKET: usize = 1024 * 1024;
const MAX_COUNT: usize = 32_768;

#[derive(Clone, Copy, Debug)]
pub(super) struct Info {
    pub(super) rate: usize,
    pub(super) channels: usize,
    pub(super) depth: u8,
    pub(super) block: usize,
    minimum: usize,
    count: usize,
    small: usize,
    large: usize,
}

#[derive(Clone, Debug)]
pub(super) struct Packet {
    pub(super) body: Range<usize>,
    pub(super) start: usize,
    pub(super) samples: usize,
    pub(super) mode: u8,
}

#[derive(Clone, Copy)]
struct Header {
    bytes: usize,
    samples: usize,
    mode: u8,
    variable: bool,
    number: usize,
}

fn number(data: &[u8]) -> usize {
    (usize::from(data[0]) << 16) | (usize::from(data[1]) << 8) | usize::from(data[2])
}

fn info(data: &[u8]) -> Option<Info> {
    if data.len() != 34 {
        return None;
    }
    let minimum = u16::from_be_bytes(data[0..2].try_into().ok()?) as usize;
    let block = u16::from_be_bytes(data[2..4].try_into().ok()?) as usize;
    let small = number(&data[4..7]);
    let large = number(&data[7..10]);
    let format = u64::from_be_bytes(data[10..18].try_into().ok()?);
    let rate = (format >> 44) as usize;
    let channels = ((format >> 41) & 7) as usize + 1;
    let depth = ((format >> 36) & 31) as u8 + 1;
    let count = usize::try_from(format & 0xfffffffff).ok()?;
    if minimum < 16
        || block < minimum
        || block > MAX_BLOCK
        || large > MAX_PACKET
        || (large != 0 && small > large)
        || !(8000..=96000).contains(&rate)
        || channels > 2
        || !matches!(depth, 8 | 12 | 16 | 20 | 24)
        || count > rate * 600
    {
        return None;
    }
    Some(Info {
        rate,
        channels,
        depth,
        block,
        minimum,
        count,
        small,
        large,
    })
}

fn metadata(data: &[u8]) -> Option<(Info, usize)> {
    if !data.starts_with(b"fLaC") {
        return None;
    }
    let mut pos = 4;
    let mut stream = None;
    for i in 0..128 {
        let h = data.get(pos..pos + 4)?;
        let n = number(&h[1..]);
        pos += 4;
        let body = data.get(pos..pos + n)?;
        match h[0] & 127 {
            0 if i == 0 => stream = Some(info(body)?),
            0 | 127 => return None,
            _ if i == 0 => return None,
            _ => {}
        }
        pos += n;
        if pos > 1024 * 1024 {
            return None;
        }
        if h[0] & 128 != 0 {
            return Some((stream?, pos));
        }
    }
    None
}

const CRC16: [u16; 256] = {
    let mut table = [0u16; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = (i as u16) << 8;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 0x8000 == 0 {
                crc << 1
            } else {
                (crc << 1) ^ 0x8005
            };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

fn crc8(data: &[u8]) -> u8 {
    let mut crc = 0u8;
    for byte in data {
        crc ^= byte;
        for _ in 0..8 {
            crc = if crc & 128 == 0 {
                crc << 1
            } else {
                (crc << 1) ^ 7
            };
        }
    }
    crc
}

fn byte(data: &[u8], pos: &mut usize) -> Option<u8> {
    let b = data.get(*pos)?;
    *pos += 1;
    Some(*b)
}

fn word(data: &[u8], pos: &mut usize) -> Option<usize> {
    Some(u16::from_be_bytes([byte(data, pos)?, byte(data, pos)?]) as usize)
}

fn frame_id(data: &[u8], pos: &mut usize, variable: bool) -> Option<usize> {
    // This is an unsigned integer in a UTF-8-like representation, with
    // seven-byte encodings allowed only for a variable-block stream.
    let first = byte(data, pos)?;
    let n = first.leading_ones() as usize;
    if n == 0 {
        return Some(first as usize);
    }
    if n == 1 || n > if variable { 7 } else { 6 } {
        return None;
    }
    let mut value = u64::from(first & (0x7f >> n));
    for _ in 1..n {
        let x = byte(data, pos)?;
        if x & 0xc0 != 0x80 {
            return None;
        }
        value = (value << 6) | u64::from(x & 63);
    }
    let low = [0u64, 0, 128, 2048, 65536, 2097152, 67108864, 2147483648][n];
    (value >= low)
        .then(|| usize::try_from(value).ok())
        .flatten()
}

fn header(data: &[u8], stream: Info) -> Option<Header> {
    let h = data.get(..4)?;
    if h[0] != 0xff || h[1] & 0xfe != 0xf8 || h[3] & 1 != 0 {
        return None;
    }
    let variable = h[1] & 1 != 0;
    let mut pos = 4;
    let number = frame_id(data, &mut pos, variable)?;
    let samples = match h[2] >> 4 {
        0 => return None,
        1 => 192,
        code @ 2..=5 => 576 << (code - 2),
        6 => usize::from(byte(data, &mut pos)?) + 1,
        7 => word(data, &mut pos)? + 1,
        code => 256 << (code - 8),
    };
    let rate = match h[2] & 15 {
        0 => stream.rate,
        code @ 1..=11 => [
            0, 88200, 176400, 192000, 8000, 16000, 22050, 24000, 32000, 44100, 48000, 96000,
        ][code as usize],
        12 => usize::from(byte(data, &mut pos)?) * 1000,
        13 => word(data, &mut pos)?,
        14 => word(data, &mut pos)? * 10,
        _ => return None,
    };
    let mode = h[3] >> 4;
    let channels = match mode {
        0 => 1,
        1 | 8..=10 => 2,
        _ => return None,
    };
    let depth = [stream.depth, 8, 12, 0, 16, 20, 24, 32][usize::from((h[3] >> 1) & 7)];
    if channels != stream.channels
        || rate != stream.rate
        || depth != stream.depth
        || samples > stream.block
        || *data.get(pos)? != crc8(&data[..pos])
    {
        return None;
    }
    Some(Header {
        bytes: pos + 1,
        mode,
        samples,
        variable,
        number,
    })
}

pub(super) fn read(data: &[u8]) -> Option<(Info, Vec<Packet>, usize)> {
    let (stream, mut pos) = metadata(data)?;
    let mut packets = Vec::new();
    let mut count = 0;
    let mut h = header(data.get(pos..)?, stream)?;
    let nominal = h.samples;
    if h.number != 0 {
        return None;
    }
    loop {
        if packets.len() >= MAX_COUNT {
            return None;
        }
        let mut crc = 0u16;
        let mut end = pos;
        let mut next = None;
        let limit = if stream.large == 0 {
            MAX_PACKET
        } else {
            stream.large
        };
        while end < data.len() && end - pos < limit {
            let id = (crc >> 8) as u8 ^ data[end];
            crc = (crc << 8) ^ CRC16[id as usize];
            end += 1;
            if end >= pos + h.bytes + 3
                && crc == 0
                && data.get(end) == Some(&255)
                && let Some(candidate) = header(&data[end..], stream)
                && candidate.variable == h.variable
                && candidate.number
                    == if h.variable {
                        count + h.samples
                    } else {
                        packets.len() + 1
                    }
            {
                next = Some(candidate);
                break;
            }
        }
        if crc != 0
            || end < pos + h.bytes + 3
            || end - pos < stream.small
            || (next.is_none() && end != data.len())
            || (!h.variable && h.samples > nominal)
            || (next.is_some()
                && (h.samples < stream.minimum || (!h.variable && h.samples != nominal)))
        {
            return None;
        }
        packets.push(Packet {
            body: pos + h.bytes..end - 2,
            start: count,
            samples: h.samples,
            mode: h.mode,
        });
        count += h.samples;
        if count > stream.rate * 600 {
            return None;
        }
        let Some(upcoming) = next else {
            break;
        };
        h = upcoming;
        pos = end;
    }
    if stream.count != 0 && count != stream.count {
        return None;
    }
    Some((stream, packets, count))
}
