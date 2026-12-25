//! ISO/IEC 14496-1 descriptors, AAC access units and a common non-looping
//! edit list. A malformed or unsupported audio track leaves video usable.
use super::super::{aac::Track, pcm::Sound};
use super::{Error, Tables, bytes, lookup, required, u16_at, u32_at, u64_at};
use alloc::{sync::Arc, vec::Vec};
use core::ops::Range;
use ruaac::AudioSpecificConfig;

/// Each descriptor has its own 1–4 byte expandable length. Padding at
/// the front of this length is legal and common in fixed-size muxers.
fn descriptor(b: &[u8], tag: u8) -> Option<&[u8]> {
    if *b.first()? != tag {
        return None;
    }
    let mut length = 0usize;
    for i in 1..=4 {
        let byte = *b.get(i)?;
        length = (length << 7) | usize::from(byte & 127);
        if byte & 128 == 0 {
            return b.get(i + 1..i + 1 + length);
        }
    }
    None
}

fn config(esds: &[u8]) -> Option<AudioSpecificConfig> {
    if u32_at(esds, 0).ok()? != 0 {
        return None;
    }
    let es = descriptor(esds.get(4..)?, 3)?;
    // Do not follow dependencies, URL references or external OCR streams.
    if es.get(2)? & 0xe0 != 0 {
        return None;
    }
    let audio = descriptor(es.get(3..)?, 4)?;
    if !matches!(audio.first()?, 0x40 | 0x67) || audio.get(1)? >> 2 != 5 {
        return None;
    }
    let asc = descriptor(audio.get(13..)?, 5)?;
    if !(2..=256).contains(&asc.len()) {
        return None;
    }
    AudioSpecificConfig::parse(asc).ok()
}

pub(super) fn movie_scale(moov: &[u8]) -> Option<usize> {
    let header = required(moov, b"mvhd").ok()?;
    let clock = u32_at(
        header,
        match header.first()? {
            0 => 12,
            1 => 20,
            _ => return None,
        },
    )
    .ok()?;
    (clock != 0).then_some(clock)
}

/// Convert one ordinary media edit, optionally preceded by an empty
/// leading edit. The media offset accounts for encoder priming.
pub(super) fn edit(
    item: &[u8],
    scale: Option<usize>,
    rate: usize,
) -> Option<(usize, usize, Option<usize>)> {
    let Some(container) = lookup(item, b"edts").ok()? else {
        return Some((0, 0, None));
    };
    let elst = required(container, b"elst").ok()?;
    let stride = match elst.first()? {
        0 => 12,
        1 => 20,
        _ => return None,
    };
    let count = u32_at(elst, 4).ok()?;
    if !(1..=2).contains(&count) || elst.len() != 8 + stride * count {
        return None;
    }
    let mut silence = 0;
    for (i, row) in elst[8..].chunks_exact(stride).enumerate() {
        if u32_at(row, stride - 4).ok()? != (1 << 16) {
            return None;
        }
        let (duration, start) = if stride == 12 {
            (
                u32_at(row, 0).ok()?,
                i32::from_be_bytes(bytes(row, 4).ok()?) as i64,
            )
        } else {
            (
                u64_at(row, 0).ok()?,
                i64::from_be_bytes(bytes(row, 8).ok()?),
            )
        };
        let frames = duration.checked_mul(rate)?.checked_add(scale? / 2)? / scale?;
        if i + 1 < count {
            if start != -1 || frames > 30 * rate {
                return None;
            }
            silence = frames;
        } else {
            let skip = usize::try_from(start).ok()?;
            return Some((skip, silence, (frames != 0).then_some(frames)));
        }
    }
    None
}

pub(super) fn track_config(table: &Tables<'_>) -> Option<AudioSpecificConfig> {
    if table.count > 32768 || table.sample.kind != *b"mp4a" {
        return None;
    }
    let data = table.sample.body;
    let start = match u16_at(data, 8).ok()? {
        0 => 28,
        1 => 44,
        _ => return None,
    };
    let children = data.get(start..)?;
    let boxes = lookup(children, b"wave").ok()?.unwrap_or(children);
    let config = config(required(boxes, b"esds").ok()?)?;
    if config.sample_rate() as usize != table.clock {
        return None;
    }
    Some(config)
}

pub(super) fn read(
    table: &Tables<'_>,
    item: &[u8],
    media: &[Range<usize>],
    scale: Option<usize>,
) -> Option<Sound> {
    let config = track_config(table)?;
    let mut timing = table.timing(b"stts").ok()?;
    let tail = usize::try_from(timing.pop()?).ok()?;
    if tail > 1024 || timing.iter().any(|&n| n != 1024) {
        return None;
    }
    let (skip, silence, length) = edit(item, scale, table.clock)?;
    let mut frames = timing.len() * 1024 + tail;
    if let Some(duration) = length {
        frames = frames.min(skip.checked_add(duration)?);
    }
    let mut units = Vec::with_capacity(table.count);
    table
        .visit(media, false, |unit| {
            if unit.len() > 8192 {
                return Err(Error::Limit);
            }
            units.push(unit);
            Ok(())
        })
        .ok()?;
    Some(Sound::Aac(Arc::new(Track::new(
        config, units, skip, silence, frames,
    )?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expandable_lengths_and_descriptor_boundaries() {
        assert_eq!(descriptor(&[3, 0x80, 0x80, 0x80, 1, 3], 3), Some(&[3][..]));
        for input in [
            &[3, 0x81][..],
            &[3, 1],
            &[3, 0x80, 0x80, 0x80, 0x80, 0],
            &[4, 0],
        ] {
            assert!(descriptor(input, 3).is_none());
        }
    }
}
