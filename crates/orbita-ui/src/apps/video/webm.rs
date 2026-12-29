//! A bounded, sequential EBML index for complete WebM files. Cue offsets
//! are never used to locate payloads. The AP decodes from the preceding
//! coded key frame, including any hidden reference packets.
mod ebml;
pub(super) mod media_source;
mod tags;
#[cfg(test)]
mod tests;
mod tracks;
pub(super) use tags::read as tags;
mod vpx;

use super::{
    Error, Movie,
    avi::{MAX_FRAME, MAX_FRAMES},
    pcm::Sound,
};
use alloc::{borrow::Cow, sync::Arc, vec::Vec};
use core::ops::Range;
use ebml::{Block, Element};
use tracks::{Tracks, replace};
pub(super) use vpx::Cursor;

const SECONDS: f64 = 600.;
// The MSE bridge reports times as u32 milliseconds. This mirrors
// MediaSource.duration without changing the maximum indexed window.
const MSE_NANOS: u64 = (u32::MAX as u64 / 1000) * 1_000_000_000;
const MAX_AUDIO: usize = 32768;
const MAX_PACKETS: usize = MAX_FRAMES * 2;
const MAX_CLUSTER: usize = 4096;
type Result<T> = core::result::Result<T, Error>;

#[derive(Clone, Copy)]
enum Codec {
    Vp8,
    Vp9,
    Av1(fabric_av1::fixed::Limits),
}

pub(super) struct Config {
    codec: Codec,
    setup: Vec<u8>,
    colors: Option<(bool, bool)>,
    packets: Vec<Range<usize>>,
    visible: Vec<usize>,
    keys: Vec<usize>,
    id: usize,
}

impl Config {
    // Only one independently visible, small VP8 packet can share the
    // indexing worker's first slice. Other codecs retain the normal
    // revocable decode queue and the same memory reservations.
    pub(super) fn can_prime(&self) -> bool {
        matches!(self.codec, Codec::Vp8)
            && self.visible.first() == Some(&0)
            && self.packets.first().is_some_and(|p| p.len() <= 128 * 1024)
    }

    pub(super) fn name(&self) -> &'static str {
        match self.codec {
            Codec::Vp8 => "VP8",
            Codec::Vp9 => "VP9",
            Codec::Av1(_) => "AV1",
        }
    }
}

/// Validated ISO-BMFF sample description, usable before the first mdat.
/// No frame storage or decoder is allocated for an init segment alone.
pub(super) struct Mp4Track<'a> {
    codec: Codec,
    size: (usize, usize),
    setup: &'a [u8],
    colors: Option<(bool, bool)>,
}

impl<'a> Mp4Track<'a> {
    pub(super) fn new(
        size: (usize, usize),
        av1c: Option<&'a [u8]>,
        colors: Option<(bool, bool)>,
    ) -> Result<Self> {
        let (width, height) = size;
        let codec = match av1c {
            Some(setup) => {
                let limits = fabric_av1::fixed::Limits::new(width as u32, height as u32, setup)
                    .map_err(|_| Error::Codec)?;
                Codec::Av1(limits)
            }
            None => Codec::Vp9,
        };
        // Validate before storing offsets and before any plane allocation.
        vpx::charge(codec, width, height)?;
        Ok(Self {
            codec,
            size,
            setup: av1c.unwrap_or_default(),
            colors,
        })
    }

    /// Require one visible picture per sample and an in-band coded key.
    /// Neither stss nor a trun sync flag suffices after a seek or removal.
    pub(super) fn index(self, data: &[u8], samples: &[Range<usize>]) -> Result<Config> {
        if !(1..=MAX_FRAMES).contains(&samples.len()) {
            return Err(Error::Limit);
        }
        let mut keys = Vec::new();
        for (i, span) in samples.iter().enumerate() {
            let bytes = data.get(span.clone()).ok_or(Error::Format)?;
            if bytes.len() > MAX_FRAME {
                return Err(Error::Limit);
            }
            let (key, display) = vpx::inspect(bytes, self.codec, self.size)?;
            if key {
                keys.push(i);
            }
            if !display || keys.is_empty() {
                return Err(Error::Codec);
            }
        }
        Ok(Config {
            codec: self.codec,
            setup: self.setup.to_vec(),
            colors: self.colors,
            packets: samples.to_vec(),
            visible: (0..samples.len()).collect(),
            keys,
            id: super::decoded::identity(),
        })
    }
}

#[derive(Default)]
struct Index {
    packets: Vec<Range<usize>>,
    keys: Vec<usize>,
    visible: Vec<usize>,
    timeline: Vec<f64>,
    first: Option<u64>,
    last: Option<u64>,
    end: Option<u64>,
    audio: Vec<(u64, Range<usize>)>,
    padding: Option<u64>,
}

impl Index {
    fn push(
        &mut self,
        source: &[u8],
        tracks: &Tracks<'_>,
        block: Block<'_>,
        duration: Option<u64>,
        padding: Option<u64>,
    ) -> Result<()> {
        if let Some(video) = tracks.video.as_ref().filter(|v| block.track == v.number) {
            if padding.is_some() || self.packets.len() >= MAX_PACKETS {
                return Err(Error::Limit);
            }
            let span = block.video()?;
            if span.len() > MAX_FRAME {
                return Err(Error::Limit);
            }
            let (key, display) = vpx::inspect(&source[span.clone()], video.codec, video.size)?;
            if key {
                self.keys.push(self.packets.len());
            }
            if self.keys.is_empty() {
                return Err(Error::Codec);
            }
            if display && block.flags & 8 == 0 {
                if self.visible.len() >= MAX_FRAMES {
                    return Err(Error::Limit);
                }
                let first = *self.first.get_or_insert(block.stamp);
                let elapsed = block.stamp.checked_sub(first).ok_or(Error::Format)?;
                if self.last.is_some_and(|n| n >= elapsed) || elapsed > 600_000_000_000 {
                    return Err(Error::Format);
                }
                self.last = Some(elapsed);
                self.end = duration
                    .map(|d| elapsed.checked_add(d).ok_or(Error::Format))
                    .transpose()?;
                self.visible.push(self.packets.len());
                self.timeline.push(elapsed as f64 * 1e-9);
            }
            self.packets.push(span);
        } else if tracks
            .audio
            .as_ref()
            .is_some_and(|t| t.number == block.track)
        {
            if self.padding.is_some() || self.audio.last().is_some_and(|(ts, _)| *ts > block.stamp)
            {
                return Err(Error::Format);
            }
            self.padding = padding.filter(|&ns| ns != 0);
            block.audio(|r| {
                if self.audio.len() >= MAX_AUDIO || r.len() > 8192 {
                    return Err(Error::Limit);
                }
                self.audio.push((block.stamp, r));
                Ok(())
            })?;
        } else {
            return Err(Error::Format);
        }
        Ok(())
    }

    fn cluster(
        &mut self,
        source: &[u8],
        tracks: &Tracks<'_>,
        scale: u64,
        cluster: Element,
    ) -> Result<()> {
        let mut time = None;
        cluster.children(MAX_AUDIO + MAX_PACKETS + 128, |e| {
            match e.id {
                0xe7 => replace(&mut time, e.uint()?)?,
                0xa3 => self.push(
                    source,
                    tracks,
                    e.block(time.ok_or(Error::Format)?, scale)?,
                    None,
                    None,
                )?,
                0xa0 => {
                    let (mut block, mut duration, mut padding) = (None, None, None);
                    e.children(32, |sub| {
                        match sub.id {
                            0xa1 => replace(&mut block, sub)?,
                            0x9b => replace(
                                &mut duration,
                                sub.uint()?.checked_mul(scale).ok_or(Error::Limit)?,
                            )?,
                            0x75a2 => replace(
                                &mut padding,
                                u64::try_from(sub.signed()?).map_err(|_| Error::Codec)?,
                            )?,
                            0x75a1 | 0xa2 => return Err(Error::Codec),
                            _ => {}
                        }
                        Ok(())
                    })?;
                    let block = block
                        .ok_or(Error::Format)?
                        .block(time.ok_or(Error::Format)?, scale)?;
                    self.push(source, tracks, block, duration, padding)?;
                }
                0xaf => return Err(Error::Codec),
                _ => {}
            }
            Ok(())
        })?;
        time.ok_or(Error::Format)?;
        Ok(())
    }

    fn sound(&mut self, source: &[u8], tracks: &Tracks<'_>) -> Option<Sound> {
        let setup = tracks.audio.as_ref()?;
        let head = setup.setup;
        if head.len() != 19
            || &head[..8] != b"OpusHead"
            || head[8] != 1
            || usize::from(head[9]) != setup.channels
            || head[18] != 0
        {
            return None;
        }
        let preskip = usize::from(u16::from_le_bytes([head[10], head[11]]));
        let gain = i16::from_le_bytes([head[16], head[17]]);
        let delay = setup
            .delay
            .unwrap_or((preskip as u64 * 1_000_000_000) / 48_000);
        if delay > 1_000_000_000
            || ((delay * 48_000 + 500_000_000) / 1_000_000_000).abs_diff(preskip as u64) > 1
        {
            return None;
        }
        #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
        {
            let first = self.first.or_else(|| self.audio.first().map(|p| p.0))?;
            let track = super::opus::Track::new(
                source,
                core::mem::take(&mut self.audio),
                super::opus::Config {
                    channels: setup.channels,
                    preskip,
                    first,
                    padding: self.padding.unwrap_or(0),
                    gain,
                },
            )?;
            Some(Sound::Opus(Arc::new(track)))
        }
        #[cfg(all(target_os = "uefi", not(target_feature = "sse2")))]
        {
            let _ = (source, gain);
            None
        }
    }
}

pub(super) fn parse(source: Cow<'static, [u8]>) -> Result<Movie> {
    indexed(source, false, None).map(|(movie, _)| movie)
}

struct Demux<'a> {
    tracks: Tracks<'a>,
    scale: u64,
    duration: Option<f64>,
    index: Index,
}

/// Each WebM input owns its own EBML document, TimecodeScale, track
/// numbers and byte offsets. Keep these independent until both are valid.
fn demux(source: &[u8], streaming: bool) -> Result<Demux<'_>> {
    let (mut header, mut segment) = (None, None);
    Element::root(source).children(16, |e| {
        match e.id {
            0x1a45dfa3 if segment.is_none() => replace(&mut header, tracks::doc(e)?)?,
            0x18538067 if header.is_some() => replace(&mut segment, e)?,
            _ => return Err(Error::Format),
        }
        Ok(())
    })?;
    let (mut info, mut tracks) = (None, None);
    let mut clusters = Vec::new();
    segment
        .ok_or(Error::Format)?
        .children(MAX_CLUSTER + 64, |e| {
            match e.id {
                0x1549a966 => replace(&mut info, tracks::timing(e, streaming)?)?,
                0x1654ae6b => replace(&mut tracks, tracks::read(e)?)?,
                0x1f43b675 if clusters.len() < MAX_CLUSTER => clusters.push(e),
                0x114d9b74 | 0x1c53bb6b | 0x1254c367 | 0x1043a770 | 0x1941a469 => {}
                _ => return Err(Error::Format),
            }
            Ok(())
        })?;
    let (scale, duration) = info.ok_or(Error::Format)?;
    let tracks = tracks.ok_or(Error::Format)?;
    let mut index = Index::default();
    for c in clusters {
        index.cluster(source, &tracks, scale, c)?;
    }
    Ok(Demux {
        tracks,
        scale,
        duration,
        index,
    })
}

/// A partially published stream does not have the duration of the entire
/// Segment. Return its first presentation timestamp for MSE eviction.
/// In a paired stream both documents share one immutable backing store.
fn indexed(
    source: Cow<'static, [u8]>,
    streaming: bool,
    paired_at: Option<usize>,
) -> Result<(Movie, u64)> {
    let split = paired_at.unwrap_or(source.len());
    let Demux {
        mut tracks,
        scale: _tick_ns,
        duration,
        mut index,
    } = demux(source.get(..split).ok_or(Error::Format)?, streaming)?;
    if paired_at.is_some() {
        let mut other = demux(source.get(split..).ok_or(Error::Format)?, streaming)?;
        if !streaming
            || tracks.video.is_none()
            || tracks.audio.is_some()
            || other.tracks.video.is_some()
            || other.tracks.audio.is_none()
        {
            return Err(Error::Codec);
        }
        // Rebase Opus offsets only. Capture times are already in nanoseconds.
        for (_, range) in &mut other.index.audio {
            if range.end > source.len() - split || range.start >= range.end {
                return Err(Error::Format);
            }
            range.start += split;
            range.end += split;
        }
        let first = index.first.ok_or(Error::Format)?;
        let start = other.index.audio.first().ok_or(Error::Format)?.0;
        // Removal may leave an earlier fragment for decoder pre-roll.
        // Never hide missing audio at the beginning with a long silence.
        if start > first.saturating_add(80_000_000) {
            return Err(Error::Format);
        }
        tracks.audio = other.tracks.audio;
        index.audio = other.index.audio;
        index.padding = other.index.padding;
    }
    let Some(video) = tracks.video.as_ref() else {
        let audio = index.sound(&source, &tracks).ok_or(Error::Codec)?;
        if streaming {
            return Err(Error::Codec);
        }
        return Movie::audio(source, audio, "WebM").map(|movie| (movie, 0));
    };
    let n = index.visible.len();
    let last = *index.timeline.last().ok_or(Error::Format)?;
    let end = if let Some(end) = index.end {
        end as f64 * 1e-9
    } else if let Some(period) = video.period {
        last + period as f64 * 1e-9
    } else if let Some(total) = duration.filter(|_| !streaming) {
        total - index.first.unwrap_or(0) as f64 * 1e-9
    } else if n >= 2 {
        last + (last - index.timeline[n - 2])
    } else {
        return Err(Error::Format);
    };
    let audio = index.sound(&source, &tracks);
    if paired_at.is_some() && audio.is_none() {
        return Err(Error::Codec);
    }
    // Millisecond time bases round the final video timestamp while
    // CodecDelay and DiscardPadding retain exact sample precision.
    // Use that boundary only when the two agree to within one tick.
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    let end = match &audio {
        Some(Sound::Opus(track)) => {
            let exact = track.frames() as f64 / 48_000.;
            if exact > last && (exact - end).abs() <= _tick_ns.min(2_000_000) as f64 * 1e-9 {
                exact
            } else {
                end
            }
        }
        _ => end,
    };
    let fps = n as f64 / end;
    if !(last < end && end <= SECONDS && (1.0..=60.1).contains(&fps)) {
        return Err(Error::Limit);
    }
    index.timeline.push(end);
    let (width, height) = video.size;
    let frames = index
        .visible
        .iter()
        .map(|&i| index.packets[i].clone())
        .collect::<Vec<_>>();
    let config = Config {
        packets: index.packets,
        visible: index.visible,
        keys: index.keys,
        codec: video.codec,
        setup: video.setup.to_vec(),
        colors: video.colors,
        id: super::decoded::identity(),
    };
    let first = index.first.ok_or(Error::Format)?;
    Ok((
        Movie {
            data: Arc::new(source),
            audio,
            playable_until: None,
            audio_only: None,
            frames: frames.into(),
            timeline: Some(index.timeline.into()),
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            avc: None,
            webm: Some(Arc::new(config)),
            fps,
            width,
            height,
        },
        first,
    ))
}
