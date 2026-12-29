//! Incremental ISO-BMFF input for a browser MediaSource. The source and
//! its unfinished boxes travel to the worker together. The UI receives
//! immutable, verified indexes, never partial offsets into a growing Vec.
//! Each source has its own init and mdat address space. No file or network
//! access is performed by this module.
use super::super::{embedded::MAX_INLINE, hls::Prefix};
use super::{
    Error, Movie, Tables, bytes, bytes_at_handler, lookup, next, required, u32_at, u64_at,
};
use alloc::{borrow::Cow, vec::Vec};

const MAX_APPEND: usize = 256 * 1024;
const MAX_BOXES: usize = 512;
const MAX_PARTS: usize = 32;
const TOLERANCE: f64 = 0.080;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fault {
    Invalid,
    Limit,
    Closed,
}

impl From<Error> for Fault {
    fn from(error: Error) -> Self {
        match error {
            Error::Limit => Self::Limit,
            _ => Self::Invalid,
        }
    }
}

pub(crate) enum Append {
    /// An incomplete header, an init segment or a pending audio boundary.
    More,
    /// One or more complete, independently verified video fragments.
    Ready(Prefix),
    /// All encoded bytes have been accounted for.
    End,
}

type Result<T> = core::result::Result<T, Fault>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Video,
    Audio,
    Combined,
}

impl Role {
    /// Inspect the initialization segment even when its first media data
    /// is split across many later appends. The complete movie indexer
    /// still checks every sample description and decode timestamp.
    fn identify(mut moov: &[u8]) -> Result<Self> {
        if lookup(moov, b"pssh")?.is_some() {
            return Err(Fault::Invalid);
        }
        let _ = required(moov, b"mvex")?;
        let (mut video, mut audio) = (false, false);
        while !moov.is_empty() {
            let child = next(&mut moov)?;
            if child.kind != *b"trak" {
                continue;
            }
            let media = required(child.body, b"mdia")?;
            let table = Tables::read(media, true)?;
            match (&bytes_at_handler(media)?, &table.sample.kind) {
                (b"vide", b"avc1" | b"avc3") if !video => {
                    let config = table.sample.body.get(78..).ok_or(Fault::Invalid)?;
                    let _ = required(config, b"avcC")?;
                    video = true;
                }
                (b"vide", b"vp09" | b"av01") if !video => {
                    // Check profile, colour and decoder limits even if
                    // the page has not yet supplied any media fragments.
                    super::codecs::track(&table.sample, table.video_size()?)?;
                    video = true;
                }
                #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
                (b"soun", b"Opus") if !audio => {
                    super::fragments::opus::identify(media, &table).ok_or(Fault::Invalid)?;
                    audio = true;
                }
                (b"soun", b"mp4a") if !audio => {
                    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
                    super::audio::track_config(&table).ok_or(Fault::Invalid)?;
                    audio = true;
                }
                _ => return Err(Fault::Invalid),
            }
        }
        match (video, audio) {
            (true, false) => Ok(Self::Video),
            (false, true) => Ok(Self::Audio),
            (true, true) => Ok(Self::Combined),
            (false, false) => Err(Fault::Invalid),
        }
    }
}

/// Cursor changes are provisional until the entire append has passed
/// validation. A short header or body leaves cursor pointing to its start.
#[derive(Clone, Copy, Default)]
struct Scan {
    cursor: usize,
    file_type: bool,
    header: Option<Role>,
    init: usize,
    open: bool,
    complete: usize,
    previous: usize,
    boxes: usize,
    parts: usize,
}

impl Scan {
    fn read(&mut self, data: &[u8], input: usize, split: bool) -> Result<()> {
        loop {
            let row = data.get(self.cursor..).ok_or(Fault::Invalid)?;
            if row.len() < 8 {
                break;
            }
            let kind = bytes::<4>(row, 4)?;
            let (len, header) = match u32_at(row, 0)? {
                // A top-level zero size would refer to an unknown EOF.
                0 => return Err(Fault::Invalid),
                1 if row.len() < 16 => break,
                1 => (u64_at(row, 8)?, 16),
                n => (n, 8),
            };
            if len < header {
                return Err(Fault::Invalid);
            }
            let end = self.cursor.checked_add(len).ok_or(Fault::Limit)?;
            if end > MAX_INLINE || self.boxes >= MAX_BOXES {
                return Err(Fault::Limit);
            }
            let Some(body) = row.get(header..len) else {
                break;
            };
            match &kind {
                b"ftyp" if !self.file_type && self.header.is_none() && body.len() >= 8 => {
                    self.file_type = true;
                }
                b"moov" if self.file_type && self.header.is_none() => {
                    let role = Role::identify(body)?;
                    if (input == 1) != (role == Role::Audio) || split && role == Role::Combined {
                        return Err(Fault::Invalid);
                    }
                    self.header = Some(role);
                    self.init = end;
                }
                b"moof" if self.header.is_some() && !self.open => {
                    if self.parts >= MAX_PARTS {
                        return Err(Fault::Limit);
                    }
                    let _ = required(body, b"mfhd")?;
                    self.open = true;
                }
                b"mdat" if self.open && !body.is_empty() => {
                    self.previous = self.complete;
                    self.complete = end;
                    self.open = false;
                    self.parts += 1;
                }
                // Segment indexes, side data and padding never supply
                // addresses or modify clocks. Decode only local mdat.
                b"styp" | b"sidx" | b"prft" | b"emsg" | b"mfra"
                    if self.header.is_some() && !self.open => {}
                b"free" | b"skip" => {}
                _ => return Err(Fault::Invalid),
            }
            self.boxes += 1;
            self.cursor = end;
        }
        Ok(())
    }
}

/// Validate complete top-level box boundaries at each declared end
/// without copying any fragment. Keep the file-relative address space.
pub(in crate::apps::video) fn hls_ranges(bytes: &[u8], ends: &[usize]) -> Option<()> {
    let mut scan = Scan::default();
    for (i, &end) in ends.iter().enumerate() {
        let previous = scan.parts;
        scan.read(bytes.get(..end)?, 0, false).ok()?;
        if scan.cursor != end || scan.open || scan.header.is_none() {
            return None;
        }
        // The first slice is the initialization section only. Each
        // following slice must contain at least one complete fragment.
        if (i == 0 && scan.parts != 0) || (i != 0 && scan.parts == previous) {
            return None;
        }
    }
    (scan.parts > 0 && scan.cursor == bytes.len()).then_some(())
}

#[derive(Default)]
struct Input {
    bytes: Vec<u8>,
    scan: Scan,
}

impl Input {
    fn add(&mut self, chunk: &[u8], id: usize, split: bool) -> Result<()> {
        let size = self.bytes.len();
        let wanted = size.checked_add(chunk.len()).ok_or(Fault::Limit)?;
        if wanted > MAX_INLINE {
            return Err(Fault::Limit);
        }
        if wanted > self.bytes.capacity() {
            let reserve = wanted.next_multiple_of(16 * 1024).min(MAX_INLINE);
            self.bytes
                .try_reserve_exact(reserve - size)
                .map_err(|_| Fault::Limit)?;
        }
        self.bytes.extend_from_slice(chunk);
        let mut scan = self.scan;
        if let Err(err) = scan.read(&self.bytes, id, split) {
            self.bytes.truncate(size);
            return Err(err);
        }
        self.scan = scan;
        Ok(())
    }

    fn discard(&self, to: usize, id: usize, split: bool) -> Result<Self> {
        if to > self.scan.complete || to != 0 && to < self.scan.init {
            return Err(Fault::Invalid);
        }
        let mut out = Self::default();
        if self.scan.init != 0 {
            out.add(&self.bytes[..self.scan.init], id, split)?;
        }
        out.add(&self.bytes[to.max(self.scan.init)..], id, split)?;
        Ok(out)
    }

    fn finished(&self) -> bool {
        self.scan.complete > 0 && !self.scan.open && self.scan.cursor == self.bytes.len()
    }
}

#[derive(Clone, Copy)]
struct Point {
    // Preserve overlapping audio and any required decoder pre-roll.
    video: usize,
    audio: usize,
    audio_end: usize,
    mismatch: f64,
    combined_opus: bool,
    time: f64,
    frames: usize,
}

#[derive(Default)]
pub(crate) struct MediaSource {
    tracks: [Input; 2],
    separate: bool,
    sealed_bytes: Option<usize>,
    origin: f64,
    points: Vec<Point>,
}

impl MediaSource {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Encoded bytes retained by both source buffers, including init,
    /// segment headers, ignored boxes and any unfinished payload.
    pub(crate) fn len(&self) -> usize {
        self.sealed_bytes
            .unwrap_or_else(|| self.tracks[0].bytes.len() + self.tracks[1].bytes.len())
    }

    pub(crate) fn separate_audio(&mut self) -> Result<()> {
        if self.sealed_bytes.is_some() {
            return Err(Fault::Closed);
        }
        let video = self.tracks[0].scan;
        if self.separate || video.open || video.complete > 0 || video.header == Some(Role::Combined)
        {
            return Err(Fault::Invalid);
        }
        self.separate = true;
        Ok(())
    }

    /// Worker-only operation. Length and parser checks are transactional.
    /// A quota error can be retried after removing a consumed group.
    pub(crate) fn append(&mut self, input: u8, data: &[u8]) -> Result<Append> {
        if self.sealed_bytes.is_some() {
            return Err(Fault::Closed);
        }
        let id = usize::from(input);
        if id > usize::from(self.separate)
            || !cfg!(any(not(target_os = "uefi"), target_feature = "sse2"))
        {
            return Err(Fault::Invalid);
        }
        if data.len() > MAX_APPEND || self.len().saturating_add(data.len()) > MAX_INLINE {
            return Err(Fault::Limit);
        }
        let before = self.tracks[id].scan;
        let size = self.tracks[id].bytes.len();
        self.tracks[id].add(data, id, self.separate)?;
        if self.tracks[id].scan.complete == before.complete {
            return Ok(Append::More);
        }
        match self.publish() {
            Ok(progress) => Ok(progress),
            Err(err) => {
                self.tracks[id].scan = before;
                self.tracks[id].bytes.truncate(size);
                Err(err)
            }
        }
    }

    fn publish(&mut self) -> Result<Append> {
        let video = self.tracks[0].scan;
        let audio = self.tracks[1].scan;
        if video.complete == 0
            || self.separate && audio.complete == 0
            || self
                .points
                .last()
                .is_some_and(|p| p.video == video.complete)
        {
            return Ok(Append::More);
        }
        let (mut prefix, heard) = index(&self.tracks)?;
        let duration = prefix.0.duration();
        if self.separate && heard + TOLERANCE < duration {
            return Ok(Append::More);
        }
        let time = self.origin + duration;
        if heard <= 0.
            || self
                .points
                .last()
                .is_some_and(|p| p.time >= time || p.frames >= prefix.0.frames.len())
        {
            return Err(Fault::Invalid);
        }
        if !self.separate && heard + TOLERANCE < duration {
            prefix.0.playable_until = Some(heard);
        }
        // Opus needs at least 80 ms of preceding packets after a seek.
        // Only drop a separately indexed prefix whose *latest* possible
        // end leaves that much pre-roll. Keep all audio if in doubt.
        #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
        let opus = matches!(prefix.0.audio.as_ref(), Some(super::Sound::Opus(_)));
        #[cfg(all(target_os = "uefi", not(target_feature = "sse2")))]
        let opus = false;
        self.points.try_reserve(1).map_err(|_| Fault::Limit)?;
        self.points.push(Point {
            video: video.complete,
            audio_end: audio.complete,
            mismatch: (heard - duration).abs(),
            combined_opus: !self.separate && opus,
            audio: if self.separate && opus {
                self.points
                    .iter()
                    .rev()
                    .find(|p| p.time + p.mismatch + 0.080 <= time)
                    .map_or(audio.init, |p| p.audio_end)
            } else if heard > duration + 0.001 {
                audio.previous
            } else {
                audio.complete
            },
            time,
            frames: prefix.0.frames.len(),
        });
        Ok(Append::Ready(prefix))
    }

    /// Discard complete, consumed groups, preserving the init segment
    /// and sufficient sound at the destination boundary. Verify
    /// the retained window starts on a coded keyframe before committing.
    /// If the remaining video depends on an older GOP, nothing changes.
    pub(crate) fn remove_before(&mut self, seconds: f64) -> Result<Option<(f64, Prefix)>> {
        if self.sealed_bytes.is_some() {
            return Err(Fault::Closed);
        }
        if !seconds.is_finite() || seconds < 0. {
            return Err(Fault::Invalid);
        }
        let Some((&last, prior)) = self.points.split_last() else {
            return Ok(None);
        };
        let Some(at) = prior.iter().rposition(|p| p.time <= seconds) else {
            return Ok(None);
        };
        let cut = prior[at];
        // Dropping a joint group could lose Opus pre-roll. Its audio cannot
        // be retained independently without rewriting the multiplexed stream.
        if cut.combined_opus
            || self.tracks[0].scan.complete != last.video
            || self.tracks[1].scan.complete != last.audio_end
        {
            return Ok(None);
        }
        let retained = [
            self.tracks[0].discard(cut.video, 0, self.separate)?,
            self.tracks[1].discard(cut.audio, 1, self.separate)?,
        ];
        let (prefix, heard) = match index(&retained) {
            Ok(p) => p,
            Err(Fault::Limit) => return Err(Fault::Limit),
            Err(_) => return Ok(None),
        };
        let duration = prefix.0.duration();
        if heard + TOLERANCE < duration
            || (cut.time + duration - last.time).abs() > TOLERANCE
            || prefix.0.frames.len() != last.frames - cut.frames
        {
            return Ok(None);
        }
        let removed_video = self.tracks[0].bytes.len() - retained[0].bytes.len();
        let removed_audio = self.tracks[1].bytes.len() - retained[1].bytes.len();
        self.points.drain(..=at);
        for point in &mut self.points {
            point.video = point.video.saturating_sub(removed_video);
            point.audio = point.audio.saturating_sub(removed_audio);
            point.audio_end = point.audio_end.saturating_sub(removed_audio);
            point.frames = point.frames.saturating_sub(cut.frames);
        }
        if let Some(p) = self.points.last_mut() {
            p.mismatch = (duration - heard).abs();
        }
        self.tracks = retained;
        self.origin = cut.time;
        Ok(Some((cut.time, prefix)))
    }

    /// Only a fully published, complete pair may become seekable to EOF.
    /// Trailing incomplete boxes, missing audio and stray data are errors.
    pub(crate) fn close(&mut self) -> Result<Append> {
        if self.sealed_bytes.is_some() {
            return Err(Fault::Closed);
        }
        let last = self.points.last().ok_or(Fault::Invalid)?;
        if !self.tracks[0].finished()
            || self.separate && !self.tracks[1].finished()
            || last.video != self.tracks[0].scan.complete
            || last.audio_end != self.tracks[1].scan.complete
            || last.mismatch > TOLERANCE
        {
            return Err(Fault::Invalid);
        }
        // The element already owns the immutable index for all published
        // packets. Drop the append storage immediately, but retain the
        // encoded byte charge until the browser revokes this object URL.
        self.sealed_bytes = Some(self.len());
        self.tracks = Default::default();
        self.points = Vec::new();
        Ok(Append::End)
    }
}

fn index(tracks: &[Input; 2]) -> Result<(Prefix, f64)> {
    let [video, audio] = tracks;
    let split = audio.scan.complete != 0;
    let at = video.scan.complete;
    let mut data = Vec::new();
    data.try_reserve_exact(at + audio.scan.complete)
        .map_err(|_| Fault::Limit)?;
    data.extend_from_slice(&video.bytes[..at]);
    data.extend_from_slice(&audio.bytes[..audio.scan.complete]);
    let movie = if split {
        #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
        {
            super::split_tracks(data, at)?
        }
        #[cfg(all(target_os = "uefi", not(target_feature = "sse2")))]
        {
            return Err(Fault::Invalid);
        }
    } else {
        super::parse(Cow::Owned(data))?
    };
    let heard = validate(&movie, split || video.scan.header == Some(Role::Combined))?;
    Ok((Prefix(movie), heard))
}

fn validate(movie: &Movie, audio: bool) -> Result<f64> {
    let duration = movie.duration();
    if !matches!(movie.codec(), "H.264" | "VP9" | "AV1")
        || !duration.is_finite()
        || !(0.001..=600.).contains(&duration)
        || audio != movie.audio.is_some()
    {
        return Err(Fault::Invalid);
    }
    if let Some(sound) = &movie.audio {
        let (rate, _, count) = sound.format();
        if rate == 0 {
            return Err(Fault::Invalid);
        }
        return Ok(count as f64 / rate as f64);
    }
    Ok(duration)
}

#[cfg(all(test, any(not(target_os = "uefi"), target_feature = "sse2")))]
mod tests;
