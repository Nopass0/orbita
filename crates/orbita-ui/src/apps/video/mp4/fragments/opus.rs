//! Unencrypted Opus in fragmented ISO BMFF. The fragment index has already
//! checked every run against its local mdat. The Opus decoder receives only
//! those samples, without an intermediate Ogg or WebM file.
use super::{Samples, Track};
use crate::apps::video::{
    mp4::{Tables, audio, bytes, next, required, u16_at, u32_at},
    opus::{self, Config},
    pcm::Sound,
};
use alloc::{sync::Arc, vec::Vec};

const RATE: usize = 48_000;

struct Format {
    channels: usize,
    preskip: usize,
    gain: i16,
}

fn format(media: &[u8], table: &Tables<'_>) -> Option<Format> {
    if table.sample.kind != *b"Opus" || table.clock != RATE || table.count != 0 {
        return None;
    }
    // Only the first, self-contained data reference is meaningful here.
    let minf = required(media, b"minf").ok()?;
    let references = required(required(minf, b"dinf").ok()?, b"dref").ok()?;
    if u32_at(references, 0).ok()? != 0 || u32_at(references, 4).ok()? != 1 {
        return None;
    }
    let mut entries = references.get(8..)?;
    let local = next(&mut entries).ok()?;
    if local.kind != *b"url " || local.body != [0, 0, 0, 1] || !entries.is_empty() {
        return None;
    }
    let entry = table.sample.body;
    if entry.get(..6)? != [0; 6]
        || u16_at(entry, 6).ok()? != 1
        || entry.get(8..16)? != [0; 8]
        || u16_at(entry, 18).ok()? != 16
        || u32_at(entry, 20).ok()? != 0
        || u32_at(entry, 24).ok()? != RATE << 16
    {
        return None;
    }
    let mut children = entry.get(28..)?;
    let mut config = None;
    let mut rate = false;
    while !children.is_empty() {
        let child = next(&mut children).ok()?;
        match &child.kind {
            b"dOps" if config.is_none() => config = Some(child.body),
            b"btrt" if !rate && child.body.len() == 12 => rate = true,
            _ => return None,
        }
    }
    // Version zero, channel mapping family zero. InputSampleRate is
    // informational only. All Opus sample positions are in 48 kHz units.
    let d = config?;
    if d.len() != 11 || d[0] != 0 || d[10] != 0 || !matches!(d[1], 1 | 2) {
        return None;
    }
    let channels = usize::from(d[1]);
    let preskip = usize::from(u16_at(d, 2).ok()?);
    if channels != usize::from(u16_at(entry, 16).ok()?) || preskip > RATE {
        return None;
    }
    Some(Format {
        channels,
        preskip,
        gain: i16::from_be_bytes(bytes(d, 8).ok()?),
    })
}

pub(in crate::apps::video::mp4) fn identify(media: &[u8], table: &Tables<'_>) -> Option<()> {
    format(media, table).map(|_| ())
}

fn ns(samples: usize) -> Option<u64> {
    Some(
        (u64::try_from(samples)
            .ok()?
            .checked_mul(1_000_000_000)?
            .checked_add(24_000)?)
            / RATE as u64,
    )
}

pub(super) fn sound(
    data: &[u8],
    vide: &[u8],
    soun: &[u8],
    video: &Track<'_>,
    first: i64,
    track: Track<'_>,
) -> Option<Sound> {
    let cfg = format(required(track.source, b"mdia").ok()?, &track.table)?;
    let clock = video.table.clock;
    let (v_skip, v_pad, _) = audio::edit(video.source, audio::movie_scale(vide), clock)?;
    let (skip, pad, length) = audio::edit(track.source, audio::movie_scale(soun), RATE)?;
    // A priming edit describes the same leading samples as dOps. Never
    // subtract it twice, or infer arbitrary edits or missing leading sound.
    if (skip != 0 && skip != cfg.preskip) || pad != 0 || length.is_some() {
        return None;
    }
    let vf = video.origin? as i128 + i128::from(first) + v_pad as i128 - v_skip as i128;
    let picture = (vf * RATE as i128 + vf.signum() * clock as i128 / 2) / clock as i128;
    let delta = picture - track.origin? as i128;
    if !(0..=30 * RATE as i128).contains(&delta) {
        return None;
    }
    let Samples {
        frames,
        dt,
        offsets,
    } = track.samples;
    let count = frames.len();
    if count == 0 || count != dt.len() || count != offsets.len() || offsets.iter().any(|&n| n != 0)
    {
        return None;
    }
    let mut units = Vec::new();
    units.try_reserve_exact(count).ok()?;
    let mut elapsed = 0usize;
    let mut padding = 0;
    for (i, (unit, duration)) in frames.into_iter().zip(dt).enumerate() {
        let packet = data.get(unit.clone())?;
        let samples = opus::samples(packet)?;
        let duration = usize::try_from(duration).ok()?;
        if samples == 0
            || duration == 0
            || duration > samples
            || (duration != samples && i + 1 != count)
        {
            return None;
        }
        units.push((ns(elapsed)?, unit));
        elapsed = elapsed.checked_add(samples)?;
        padding = samples - duration;
    }
    let config = Config {
        channels: cfg.channels,
        preskip: cfg.preskip,
        first: ns(usize::try_from(delta).ok()?)?,
        padding: ns(padding)?,
        gain: cfg.gain,
    };
    Some(Sound::Opus(Arc::new(opus::Track::new(
        data, units, config,
    )?)))
}
