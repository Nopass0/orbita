//! Bounded WebM track and timebase metadata.
use super::{Codec, Error, Result, ebml::Element};

pub(super) struct Video<'a> {
    pub(super) setup: &'a [u8],
    pub(super) number: u64,
    pub(super) codec: Codec,
    pub(super) size: (usize, usize),
    pub(super) period: Option<u64>,
    pub(super) colors: Option<(bool, bool)>,
}

pub(super) struct Audio<'a> {
    pub(super) number: u64,
    pub(super) channels: usize,
    pub(super) delay: Option<u64>,
    pub(super) setup: &'a [u8],
}

pub(super) struct Tracks<'a> {
    pub(super) video: Option<Video<'a>>,
    pub(super) audio: Option<Audio<'a>>,
}

pub(super) fn replace<T>(dst: &mut Option<T>, value: T) -> Result<()> {
    if dst.replace(value).is_some() {
        Err(Error::Format)
    } else {
        Ok(())
    }
}

// RFC 8794, String elements permit trailing NUL padding. Old GStreamer
// muxers write a terminator to both DocType and CodecID. Never discard
// bytes *after* an interior NUL, or prefix matches could select a decoder.
fn identifier(mut bytes: &[u8]) -> &[u8] {
    while let Some((&0, rest)) = bytes.split_last() {
        bytes = rest;
    }
    bytes
}

pub(super) fn doc(header: Element) -> Result<()> {
    let mut webm = None;
    if header.payload.len() > 4096 {
        return Err(Error::Limit);
    }
    header.children(32, |e| {
        match e.id {
            0x4282 => replace(&mut webm, identifier(e.payload) == b"webm")?,
            0x42f7 if e.uint()? != 1 => return Err(Error::Codec),
            0x4285 if e.uint()? > 4 => return Err(Error::Codec),
            0x42f2 if e.uint()? > 4 => return Err(Error::Format),
            0x42f3 if e.uint()? > 8 => return Err(Error::Format),
            _ => {}
        };
        Ok(())
    })?;
    if webm == Some(true) {
        Ok(())
    } else {
        Err(Error::Codec)
    }
}

pub(super) fn timing(info: Element, streaming: bool) -> Result<(u64, Option<f64>)> {
    let (mut scale, mut duration) = (None, None);
    info.children(64, |e| {
        match e.id {
            0x2ad7b1 => replace(&mut scale, e.uint()?)?,
            0x4489 => replace(&mut duration, e.float()?)?,
            _ => {}
        }
        Ok(())
    })?;
    let scale = scale.unwrap_or(1_000_000);
    if !(1..=1_000_000_000).contains(&scale) {
        return Err(Error::Limit);
    }
    // Duration describes the complete Segment, not the retained MSE
    // prefix. Validate it in nanoseconds before the conversion to seconds.
    // Never let this hint set buffered time, allocation size or frame count.
    if streaming {
        if let Some(ticks) = duration {
            let ns = ticks * scale as f64;
            if !ns.is_finite() {
                return Err(Error::Format);
            }
            if ns > super::MSE_NANOS as f64 {
                return Err(Error::Limit);
            }
        }
        return Ok((scale, None));
    }
    let duration = duration.map(|d| d * scale as f64 * 1e-9);
    if duration.is_some_and(|n| n > super::SECONDS + 1.) {
        return Err(Error::Limit);
    }
    Ok((scale, duration))
}

fn colors(field: Element) -> Result<Option<(bool, bool)>> {
    let (mut full, mut matrix) = (None, None);
    field.children(32, |e| {
        match e.id {
            0x55b1 => replace(&mut matrix, e.uint()?)?,
            0x55b9 => replace(&mut full, e.uint()?)?,
            0x55ba if matches!(e.uint()?, 16 | 18) => return Err(Error::Codec),
            _ => {}
        }
        Ok(())
    })?;
    Ok(match matrix {
        Some(1) => Some((full == Some(2), true)),
        Some(5 | 6) => Some((full == Some(2), false)),
        _ => None,
    })
}

fn video<'a>(
    field: Element,
    number: u64,
    raw: &[u8],
    period: Option<u64>,
    setup: &'a [u8],
) -> Result<Video<'a>> {
    let (mut width, mut height, mut color) = (None, None, None);
    field.children(64, |e| {
        match e.id {
            0xb0 => replace(&mut width, e.uint()?)?,
            0xba => replace(&mut height, e.uint()?)?,
            0x55b0 => color = colors(e)?,
            0x53c0 | 0x53b8 | 0x54aa | 0x54bb | 0x54cc | 0x54dd if e.uint()? != 0 => {
                return Err(Error::Codec);
            }
            _ => {}
        }
        Ok(())
    })?;
    let (w, h) = (width.ok_or(Error::Format)?, height.ok_or(Error::Format)?);
    let w = u32::try_from(w).map_err(|_| Error::Limit)?;
    let h = u32::try_from(h).map_err(|_| Error::Limit)?;
    let (codec, setup) = match raw {
        b"V_VP8" => (Codec::Vp8, &[][..]),
        b"V_VP9" => (Codec::Vp9, &[][..]),
        b"V_AV1" => {
            if setup.len() > 4096 {
                return Err(Error::Limit);
            }
            let limits = fabric_av1::fixed::Limits::new(w, h, setup).map_err(|_| Error::Codec)?;
            (Codec::Av1(limits), setup)
        }
        _ => return Err(Error::Codec),
    };
    super::vpx::charge(codec, w as usize, h as usize)?;
    Ok(Video {
        setup,
        number,
        codec,
        size: (w as usize, h as usize),
        period,
        colors: color,
    })
}

fn channels(field: Element) -> Result<usize> {
    let mut count = None;
    field.children(16, |e| {
        match e.id {
            0x9f => replace(&mut count, e.uint()?)?,
            0xb5 if e.float()? != 48000. => return Err(Error::Codec),
            _ => {}
        }
        Ok(())
    })?;
    let count = count.unwrap_or(1);
    if !(1..=2).contains(&count) {
        return Err(Error::Codec);
    }
    Ok(count as usize)
}

pub(super) fn read(field: Element) -> Result<Tracks> {
    if field.payload.len() > 128 * 1024 {
        return Err(Error::Limit);
    }
    let (mut movie, mut sound) = (None, None);
    field.children(16, |entry| {
        if entry.id != 0xae {
            return Ok(());
        }
        let (mut id, mut kind, mut codec, mut private, mut period, mut delay) =
            (None, None, None, None, None, None);
        let (mut pictures, mut samples) = (None, None);
        entry.children(96, |e| {
            match e.id {
                0xd7 => replace(&mut id, e.uint()?)?,
                0x83 => replace(&mut kind, e.uint()?)?,
                0x86 => replace(&mut codec, identifier(e.payload))?,
                0x63a2 => replace(&mut private, e.payload)?,
                0x23e383 => replace(&mut period, e.uint()?)?,
                0x56aa => replace(&mut delay, e.uint()?)?,
                0xe0 => replace(&mut pictures, e)?,
                0xe1 => replace(&mut samples, e)?,
                // Neither preprocessed nor encrypted tracks are accepted.
                0x6d80 | 0x23314f | 0x537f => return Err(Error::Codec),
                _ => {}
            }
            Ok(())
        })?;
        let number = id.filter(|&n| n > 0).ok_or(Error::Format)?;
        match (kind, codec) {
            (Some(1), Some(raw)) => {
                let info = video(
                    pictures.ok_or(Error::Format)?,
                    number,
                    raw,
                    period,
                    private.unwrap_or_default(),
                )?;
                replace(&mut movie, info)?;
            }
            (Some(2), Some(b"A_OPUS")) => {
                let channels = channels(samples.ok_or(Error::Format)?)?;
                let setup = private.ok_or(Error::Format)?;
                replace(
                    &mut sound,
                    Audio {
                        number,
                        channels,
                        delay,
                        setup,
                    },
                )?;
            }
            _ => return Err(Error::Codec),
        }
        Ok(())
    })?;
    if movie.is_none() && sound.is_none() {
        return Err(Error::Format);
    }
    if movie
        .as_ref()
        .zip(sound.as_ref())
        .is_some_and(|(v, s)| s.number == v.number)
    {
        return Err(Error::Format);
    }
    Ok(Tracks {
        video: movie,
        audio: sound,
    })
}
