//! One complete, unchained Ogg Opus stream. Read laces, never scan
//! for a capture pattern within packet data. Offsets address a single
//! reassembled buffer regardless of the number of continued pages.
use super::super::opus;
use super::{Error, Movie, Sound};
use alloc::{borrow::Cow, sync::Arc, vec::Vec};

const MAX_PACKETS: usize = 32_768;
const MAX_TAGS: usize = 128 * 1024;
const CRC: [u32; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut word = (i as u32) << 24;
        let mut b = 0;
        while b < 8 {
            word = if word >> 31 != 0 {
                (word << 1) ^ 0x04c1_1db7
            } else {
                word << 1
            };
            b += 1;
        }
        table[i] = word;
        i += 1;
    }
    table
};

fn checksum(page: &[u8]) -> u32 {
    let mut v = 0u32;
    for (i, &b) in page.iter().enumerate() {
        let b = if (22..26).contains(&i) { 0 } else { b };
        v = (v << 8) ^ CRC[usize::from((v >> 24) as u8 ^ b)];
    }
    v
}

struct Page<'a> {
    end: bool,
    granule: u64,
    serial: [u8; 4],
    lengths: &'a [u8],
    payload: &'a [u8],
}

fn page<'a>(input: &mut &'a [u8], seq: u32, continued: bool) -> Option<Page<'a>> {
    let raw = *input;
    let header = raw.get(..27)?;
    if header[..5] != *b"OggS\0"
        || header[5] & !7 != 0
        || (header[5] & 1 != 0) != continued
        || (header[5] & 2 != 0) != (seq == 0)
        || header[18..22] != seq.to_le_bytes()
        || header[26] == 0
    {
        return None;
    }
    let offset = 27 + usize::from(header[26]);
    let lengths = raw.get(27..offset)?;
    let total = lengths.iter().map(|&n| usize::from(n)).sum::<usize>();
    let (page, rest) = raw.split_at_checked(offset + total)?;
    if header[22..26] != checksum(page).to_le_bytes() {
        return None;
    }
    *input = rest;
    Some(Page {
        end: header[5] & 4 != 0,
        granule: u64::from_le_bytes(header[6..14].try_into().ok()?),
        serial: header[14..18].try_into().ok()?,
        lengths,
        payload: &page[offset..],
    })
}

fn tags(packet: &[u8]) -> Option<()> {
    fn count(bytes: &mut &[u8]) -> Option<usize> {
        let (len, rest) = bytes.split_at_checked(4)?;
        *bytes = rest;
        Some(u32::from_le_bytes(len.try_into().ok()?) as usize)
    }
    let mut body = packet.strip_prefix(b"OpusTags")?;
    let vendor = count(&mut body)?;
    body = body.get(vendor..)?;
    let fields = count(&mut body)?;
    if fields > 1024 {
        return None;
    }
    for _ in 0..fields {
        let n = count(&mut body)?;
        body = body.get(n..)?;
    }
    Some(())
}

fn ns(samples: u64) -> u64 {
    (samples * 1_000_000_000 + 24_000) / 48_000
}

pub(super) fn parse(mut input: &[u8]) -> Result<Movie, Error> {
    let head = page(&mut input, 0, false).ok_or(Error::Format)?;
    let h = head.payload;
    if head.lengths != [19]
        || head.end
        || head.granule != 0
        || h[..9] != *b"OpusHead\x01"
        || !matches!(h[9], 1 | 2)
        || h[18] != 0
    {
        return Err(Error::Codec);
    }
    let preskip = usize::from(u16::from_le_bytes([h[10], h[11]]));
    let gain = i16::from_le_bytes([h[16], h[17]]);
    let mut data = Vec::new();
    data.try_reserve_exact(input.len())
        .map_err(|_| Error::Limit)?;
    let mut units = Vec::new();
    let mut total = 0u64;
    let mut start = 0;
    let mut serial = 1;
    let mut have_tags = false;
    let mut origin = None;
    let mut last = 0;
    let mut trim = None;
    while !input.is_empty() {
        if serial > MAX_PACKETS as u32 + 256 || trim.is_some() {
            return Err(Error::Limit);
        }
        let p = page(&mut input, serial, start < data.len()).ok_or(Error::Format)?;
        serial += 1;
        if p.serial != head.serial || p.end != input.is_empty() {
            return Err(Error::Format);
        }
        let mut body = p.payload;
        let before = total;
        for (i, &len) in p.lengths.iter().enumerate() {
            let (fragment, rest) = body.split_at(usize::from(len));
            body = rest;
            data.extend_from_slice(fragment);
            let bytes = &data[start..];
            if bytes.len() > if have_tags { 8192 } else { MAX_TAGS } {
                return Err(Error::Limit);
            }
            if len == 255 {
                continue;
            }
            if !have_tags {
                if i + 1 != p.lengths.len() {
                    return Err(Error::Format);
                }
                tags(bytes).ok_or(Error::Format)?;
                // Keep the verified OpusTags prefix for the local library.
                // Audio packet offsets start immediately after this block.
                have_tags = true;
            } else {
                if units.len() >= MAX_PACKETS {
                    return Err(Error::Limit);
                }
                let length = opus::samples(bytes).ok_or(Error::Format)?;
                units.push((ns(total), start..data.len()));
                total += length as u64;
            }
            start = data.len();
        }
        if total == 0 {
            if p.end || p.granule != 0 {
                return Err(Error::Format);
            }
        } else if total == before {
            if p.end || p.granule != u64::MAX {
                return Err(Error::Format);
            }
        } else {
            if p.granule == u64::MAX || p.granule < last {
                return Err(Error::Format);
            }
            // A captured stream may begin at a nonzero granule. Its
            // absolute epoch must not create hours of leading silence.
            let offset = *origin.get_or_insert(p.granule.saturating_sub(total));
            let expected = offset.checked_add(total).ok_or(Error::Limit)?;
            if p.end {
                let padding = expected.checked_sub(p.granule).ok_or(Error::Format)?;
                if start != data.len() || padding > 5760 || padding > total - before {
                    return Err(Error::Format);
                }
                trim = Some(ns(padding));
            } else if p.granule != expected {
                return Err(Error::Format);
            }
            last = p.granule;
        }
    }
    let config = opus::Config {
        channels: usize::from(h[9]),
        preskip,
        gain,
        first: 0,
        padding: trim.ok_or(Error::Format)?,
    };
    let track = opus::Track::new(&data, units, config).ok_or(Error::Codec)?;
    Movie::audio(Cow::Owned(data), Sound::Opus(Arc::new(track)), "Ogg")
}
