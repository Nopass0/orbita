//! Incremental WebM byte streams for a muxed track or separate video and Opus. The mutable
//! prefixes live only on a worker. We identify boundaries from EBML sizes,
//! never by searching coded frames for a byte pattern.
use super::super::{Append, Fault, embedded::MAX_INLINE, hls::Prefix};
use super::{
    ebml::{self, Element},
    tracks,
};
use alloc::{borrow::Cow, vec::Vec};

const MAX_APPEND: usize = 256 * 1024;
const MAX_CLUSTERS: usize = 32;
const MAX_ELEMENTS: usize = 128;
const TOLERANCE: f64 = 0.080;
type Result<T> = core::result::Result<T, Fault>;

const HEADER: u32 = 0x1a45dfa3;
const SEGMENT: u32 = 0x18538067;
const INFO: u32 = 0x1549a966;
const TRACKS: u32 = 0x1654ae6b;
const CLUSTER: u32 = 0x1f43b675;
const SEEK: u32 = 0x114d9b74;
const CUES: u32 = 0x1c53bb6b;
const TAGS: u32 = 0x1254c367;
const CHAPTERS: u32 = 0x1043a770;
const ATTACHMENTS: u32 = 0x1941a469;
const VOID: u32 = 0xec;
const CRC: u32 = 0xbf;

#[derive(Clone, Copy)]
struct Header {
    id: u32,
    size: usize,
    body: usize,
    end: Option<usize>,
}

impl Header {
    /// A missing width or length byte is ordinary backpressure. A bad
    /// leading bit or an impossible size is invalid as soon as observed.
    fn read(data: &[u8], cursor: usize) -> Result<Option<Self>> {
        let Some(first) = data.get(cursor) else {
            return Ok(None);
        };
        let n = first.leading_zeros() as usize + 1;
        if n > 4 {
            return Err(Fault::Invalid);
        }
        let size = cursor + n;
        let Some(first) = data.get(size) else {
            return Ok(None);
        };
        let width = first.leading_zeros() as usize + 1;
        if width > 8 {
            return Err(Fault::Invalid);
        }
        let body = size + width;
        if body > data.len() {
            return Ok(None);
        }
        let id = data[cursor..size]
            .iter()
            .fold(0u32, |v, &b| (v << 8) | u32::from(b));
        let (len, _) = ebml::vint(&data[size..body])?;
        let end = if len == (1u64 << (7 * width)) - 1 {
            None
        } else {
            let len = usize::try_from(len).map_err(|_| Fault::Limit)?;
            if id != SEGMENT && len > MAX_INLINE {
                return Err(Fault::Limit);
            }
            Some(body.checked_add(len).ok_or(Fault::Limit)?)
        };
        Ok(Some(Self {
            id,
            size,
            body,
            end,
        }))
    }
}

#[derive(Default, Clone, Copy)]
struct Scan {
    cursor: usize,
    header: bool,
    segment: Option<Header>,
    info: bool,
    video: bool,
    audio: Option<bool>,
    init: usize,
    complete: usize,
    previous: usize,
    open: Option<Header>,
    count: usize,
    elements: usize,
    blocks: usize,
}

#[derive(Clone, Copy)]
struct Cluster {
    size: usize,
    body: usize,
    end: usize,
}

impl Scan {
    fn finish_open(&mut self, unknown: &mut Vec<Cluster>) -> Result<()> {
        let h = self.open.take().ok_or(Fault::Invalid)?;
        if h.body >= self.cursor {
            return Err(Fault::Invalid);
        }
        unknown.try_reserve(1).map_err(|_| Fault::Limit)?;
        unknown.push(Cluster {
            size: h.size,
            body: h.body,
            end: self.cursor,
        });
        self.previous = self.complete;
        self.complete = self.cursor;
        Ok(())
    }

    fn advance(&mut self, data: &[u8], unknown: &mut Vec<Cluster>, eof: bool) -> Result<()> {
        if let Some(end) = self.segment.and_then(|s| s.end)
            && data.len() > end
        {
            return Err(Fault::Invalid);
        }
        while let Some(h) = Header::read(data, self.cursor)? {
            if let Some(max) = self.segment.and_then(|s| s.end) {
                if data.len() > max || h.end.unwrap_or(h.body) > max {
                    return Err(Fault::Invalid);
                }
            }
            if self.open.is_some() {
                match h.id {
                    CLUSTER | CUES | TAGS | SEEK | CHAPTERS | ATTACHMENTS => {
                        self.finish_open(unknown)?
                    }
                    // Only level-two children belong to an unknown-length
                    // cluster. Skip complete blocks, including their payload.
                    0xe7 | 0xa3 | 0xa0 | 0xa7 | 0xab | 0x5854 | VOID | CRC => {
                        let end = h.end.ok_or(Fault::Invalid)?;
                        if end > data.len() {
                            break;
                        }
                        self.blocks += 1;
                        if self.blocks > super::MAX_AUDIO + super::MAX_PACKETS + 128 {
                            return Err(Fault::Limit);
                        }
                        self.cursor = end;
                        continue;
                    }
                    _ => return Err(Fault::Invalid),
                }
            }
            if h.id == SEGMENT {
                if !self.header || self.segment.is_some() || h.end.is_some_and(|e| e < data.len()) {
                    return Err(Fault::Invalid);
                }
                self.segment = Some(h);
                self.cursor = h.body;
                continue;
            }
            if self.elements == MAX_ELEMENTS {
                return Err(Fault::Limit);
            }
            if h.id == CLUSTER {
                if !self.info || self.audio.is_none() {
                    return Err(Fault::Invalid);
                }
                if self.count >= MAX_CLUSTERS {
                    return Err(Fault::Limit);
                }
                if self.count == 0 {
                    self.init = self.cursor;
                }
                if let Some(end) = h.end {
                    if end == h.body {
                        return Err(Fault::Invalid);
                    }
                    if end > data.len() {
                        break;
                    }
                    self.cursor = end;
                    self.previous = self.complete;
                    self.complete = end;
                } else {
                    self.open = Some(h);
                    self.blocks = 0;
                    self.cursor = h.body;
                }
                self.count += 1;
                self.elements += 1;
                continue;
            }
            let end = h.end.ok_or(Fault::Invalid)?;
            let Some(payload) = data.get(h.body..end) else {
                break;
            };
            let field = Element {
                id: h.id,
                payload,
                at: h.body,
            };
            match h.id {
                HEADER if !self.header && self.segment.is_none() => {
                    tracks::doc(field)?;
                    self.header = true;
                }
                _ if self.segment.is_none() => return Err(Fault::Invalid),
                INFO if !self.info && self.count == 0 => {
                    tracks::timing(field, true)?;
                    self.info = true;
                }
                TRACKS if self.audio.is_none() && self.count == 0 => {
                    let tracks = tracks::read(field)?;
                    if tracks.video.is_none() && tracks.audio.is_none()
                        || tracks.audio.is_some()
                            && cfg!(all(target_os = "uefi", not(target_feature = "sse2")))
                    {
                        return Err(Fault::Invalid);
                    }
                    self.video = tracks.video.is_some();
                    self.audio = Some(tracks.audio.is_some());
                }
                SEEK | CUES | TAGS | CHAPTERS | ATTACHMENTS | CRC | VOID => {}
                _ => return Err(Fault::Invalid),
            }
            self.elements += 1;
            self.cursor = end;
        }
        if eof {
            if self.cursor != data.len()
                || self
                    .segment
                    .and_then(|s| s.end)
                    .is_some_and(|e| e != data.len())
            {
                return Err(Fault::Invalid);
            }
            if self.open.is_some() {
                self.finish_open(unknown)?;
            }
            if self.complete == 0 {
                return Err(Fault::Invalid);
            }
        }
        Ok(())
    }
}

/// Rewrite only the EBML *size* field. Frame data and block timestamps
/// always remain byte-for-byte identical to the input.
fn set_size(data: &mut [u8], length: Option<usize>) -> Result<()> {
    let width = data.len();
    if !(1..=8).contains(&width) {
        return Err(Fault::Invalid);
    }
    let marker = 1u64 << (width * 7);
    let len = match length {
        Some(n) if (n as u64) < marker - 1 => n as u64,
        None => marker - 1,
        _ => return Err(Fault::Limit),
    };
    data.copy_from_slice(&(marker | len).to_be_bytes()[8 - width..]);
    Ok(())
}

#[derive(Clone, Copy)]
struct Point {
    end: [usize; 2],
    audio_cut: usize,
    frames: usize,
    time: f64,
    delta: f64,
}

#[derive(Default)]
struct Input {
    bytes: Vec<u8>,
    scan: Scan,
    unknown: Vec<Cluster>,
}

#[derive(Clone, Copy)]
struct Checkpoint {
    scan: Scan,
    markers: usize,
    size: usize,
}

impl Input {
    fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            scan: self.scan,
            markers: self.unknown.len(),
            size: self.bytes.len(),
        }
    }

    fn restore(&mut self, at: Checkpoint) {
        self.scan = at.scan;
        self.unknown.truncate(at.markers);
        self.bytes.truncate(at.size);
    }

    fn validate(&mut self, audio: bool, separate: bool, eof: bool) -> Result<()> {
        self.scan.advance(&self.bytes, &mut self.unknown, eof)?;
        if let Some(sound) = self.scan.audio
            && (self.scan.video == audio || separate && sound != audio)
        {
            return Err(Fault::Invalid);
        }
        Ok(())
    }

    fn write(&mut self, data: &[u8]) -> Result<()> {
        let next = self
            .bytes
            .len()
            .checked_add(data.len())
            .ok_or(Fault::Limit)?;
        if next > MAX_INLINE {
            return Err(Fault::Limit);
        }
        if next > self.bytes.capacity() {
            let capacity = next.next_multiple_of(16 * 1024).min(MAX_INLINE);
            self.bytes
                .try_reserve_exact(capacity - self.bytes.len())
                .map_err(|_| Fault::Limit)?;
        }
        self.bytes.extend_from_slice(data);
        Ok(())
    }

    /// A complete prefix is a legal independent WebM document. A finite
    /// outer size becomes unknown and each delimited open Cluster receives
    /// its true length. Never trust the file's global Duration for a prefix.
    fn normalize(&self, packet: &mut Vec<u8>) -> Result<()> {
        let segment = self.scan.segment.ok_or(Fault::Invalid)?;
        let input = self.bytes.get(..self.scan.complete).ok_or(Fault::Invalid)?;
        let base = packet.len();
        let capacity = input.len() + self.unknown.len() * 3;
        if base
            .checked_add(capacity)
            .is_none_or(|total| total > MAX_INLINE)
        {
            return Err(Fault::Limit);
        }
        packet
            .try_reserve_exact(capacity)
            .map_err(|_| Fault::Limit)?;
        let mut first = 0;
        for c in &self.unknown {
            packet.extend_from_slice(input.get(first..c.size).ok_or(Fault::Invalid)?);
            let mut size = [0u8; 4];
            set_size(&mut size, Some(c.end - c.body))?;
            packet.extend_from_slice(&size);
            first = c.body;
        }
        packet.extend_from_slice(input.get(first..).ok_or(Fault::Invalid)?);
        if packet.len() > MAX_INLINE {
            return Err(Fault::Limit);
        }
        set_size(
            packet
                .get_mut(base + segment.size..base + segment.body)
                .ok_or(Fault::Invalid)?,
            None,
        )?;
        Ok(())
    }

    fn discard(&self, cut: usize, audio: bool, separate: bool) -> Result<Self> {
        let mut retained = Self::default();
        let first = self.scan.init;
        let removed = cut.checked_sub(first).ok_or(Fault::Invalid)?;
        retained.write(self.bytes.get(..first).ok_or(Fault::Invalid)?)?;
        retained.write(self.bytes.get(cut..).ok_or(Fault::Invalid)?)?;
        if let Some(segment) = self.scan.segment
            && let Some(end) = segment.end
        {
            let size = end
                .checked_sub(segment.body + removed)
                .ok_or(Fault::Invalid)?;
            set_size(&mut retained.bytes[segment.size..segment.body], Some(size))?;
        }
        retained.validate(audio, separate, false)?;
        Ok(retained)
    }
}

// Input timestamps can have a large absolute origin. Subtract it while
// still in integer nanoseconds and check both the coded and browser clocks
// before committing an index, including after eviction and seeking.
fn interval(zero: u64, stamp: u64, duration: f64) -> Result<(f64, f64)> {
    let elapsed = stamp.checked_sub(zero).ok_or(Fault::Invalid)?;
    if !(duration > 0. && duration <= super::SECONDS)
        || duration > (u64::MAX - stamp) as f64 / 1_000_000_000.
    {
        return Err(Fault::Invalid);
    }
    let remaining = super::MSE_NANOS.checked_sub(elapsed).ok_or(Fault::Limit)?;
    if duration > remaining as f64 / 1_000_000_000. {
        return Err(Fault::Limit);
    }
    let start = elapsed as f64 / 1_000_000_000.;
    Ok((start, start + duration))
}

#[derive(Default)]
pub(in crate::apps::video) struct Source {
    tracks: [Input; 2],
    separate: bool,
    points: Vec<Point>,
    first: Option<u64>,
    sealed: Option<usize>,
}

impl Source {
    pub(in crate::apps::video) fn len(&self) -> usize {
        self.sealed
            .unwrap_or(self.tracks[0].bytes.len() + self.tracks[1].bytes.len())
    }

    pub(in crate::apps::video) fn separate_audio(&mut self) -> Result<()> {
        if self.sealed.is_some() {
            return Err(Fault::Closed);
        }
        let primary = self.tracks[0].scan;
        if self.separate
            || primary.count != 0
            || primary.audio == Some(true)
            || cfg!(all(target_os = "uefi", not(target_feature = "sse2")))
        {
            return Err(Fault::Invalid);
        }
        self.separate = true;
        Ok(())
    }

    fn ends(&self) -> [usize; 2] {
        [self.tracks[0].scan.complete, self.tracks[1].scan.complete]
    }

    fn index(&self) -> Result<(Prefix, u64, f64)> {
        let mut packet = Vec::new();
        self.tracks[0].normalize(&mut packet)?;
        let split = if self.separate {
            let offset = packet.len();
            self.tracks[1].normalize(&mut packet)?;
            Some(offset)
        } else {
            None
        };
        let (movie, stamp) = super::indexed(Cow::Owned(packet), true, split)?;
        let heard = if self.separate || self.tracks[0].scan.audio == Some(true) {
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            {
                let Some(super::Sound::Opus(track)) = movie.audio.as_ref() else {
                    return Err(Fault::Invalid);
                };
                track.frames() as f64 / 48_000.
            }
            #[cfg(all(target_os = "uefi", not(target_feature = "sse2")))]
            return Err(Fault::Invalid);
        } else {
            movie.duration()
        };
        Ok((Prefix(movie), stamp, heard))
    }

    fn publish(&mut self, eof: bool) -> Result<Append> {
        let end = self.ends();
        if end[0] == 0 || self.separate && end[1] == 0 {
            return if eof {
                Err(Fault::Invalid)
            } else {
                Ok(Append::More)
            };
        }
        if let Some(p) = self.points.last()
            && p.end[0] == end[0]
        {
            // Audio can run ahead of video. It may be completed by the
            // next append, but a final file must end on the published pair.
            if eof && (p.delta > TOLERANCE || p.end != end) {
                return Err(Fault::Invalid);
            }
            return Ok(if eof { Append::End } else { Append::More });
        }
        let (mut prefix, stamp, heard) = self.index()?;
        let zero = self.first.unwrap_or(stamp);
        let duration = prefix.0.duration();
        let (_, time) = interval(zero, stamp, duration)?;
        if self.separate && heard + TOLERANCE < duration {
            return if eof {
                Err(Fault::Invalid)
            } else {
                Ok(Append::More)
            };
        }
        // Keep the overlapping Opus cluster as pre-roll on eviction.
        // If audio is a full cluster ahead, retain the whole previous
        // window until both sources have advanced again.
        let a = self.tracks[1].scan;
        let point = Point {
            end,
            audio_cut: if heard > duration + TOLERANCE {
                a.init
            } else if heard > duration + 0.001 {
                a.previous.max(a.init)
            } else {
                a.complete
            },
            frames: prefix.0.frames.len(),
            time,
            delta: (heard - duration).abs(),
        };
        if heard <= 0.
            || eof && point.delta > TOLERANCE
            || self
                .points
                .last()
                .is_some_and(|p| point.frames <= p.frames || point.time <= p.time)
        {
            return Err(Fault::Invalid);
        }
        if heard + TOLERANCE < duration {
            prefix.0.playable_until = Some(heard);
        }
        self.points.try_reserve(1).map_err(|_| Fault::Limit)?;
        self.points.push(point);
        self.first = Some(zero);
        Ok(Append::Ready(prefix))
    }

    /// Restore the exact prior prefix on failure, including a partially
    /// consumed Cluster and its short header. Callers may retry a quota
    /// error after discarding older playback groups.
    pub(in crate::apps::video) fn append(&mut self, input: u8, data: &[u8]) -> Result<Append> {
        if self.sealed.is_some() {
            return Err(Fault::Closed);
        }
        let id = usize::from(input);
        if id > usize::from(self.separate) {
            return Err(Fault::Invalid);
        }
        if data.len() > MAX_APPEND || self.len().saturating_add(data.len()) > MAX_INLINE {
            return Err(Fault::Limit);
        }
        let before = self.tracks[id].checkpoint();
        self.tracks[id].write(data)?;
        let result = self.tracks[id]
            .validate(id != 0, self.separate, false)
            .and_then(|_| {
                if before.scan.complete == self.tracks[id].scan.complete {
                    return Ok(Append::More);
                }
                self.publish(false)
            });
        if result.is_err() {
            self.tracks[id].restore(before);
        }
        result
    }

    pub(in crate::apps::video) fn close(&mut self) -> Result<Append> {
        if self.sealed.is_some() {
            return Err(Fault::Closed);
        }
        let before = self.tracks.each_ref().map(Input::checkpoint);
        let result = self.tracks[0]
            .validate(false, self.separate, true)
            .and_then(|_| {
                if self.separate {
                    self.tracks[1].validate(true, true, true)
                } else {
                    Ok(())
                }
            })
            .and_then(|_| self.publish(true));
        if result.is_err() {
            for (track, point) in self.tracks.iter_mut().zip(before) {
                track.restore(point);
            }
        } else {
            *self = Self {
                sealed: Some(self.len()),
                ..Self::default()
            };
        }
        result
    }

    /// Keep a decodable independent key frame and the same timeline.
    /// Re-index both documents, including any partial final clusters,
    /// before replacing either buffer. A failed cut leaves both intact.
    pub(in crate::apps::video) fn remove_before(
        &mut self,
        seconds: f64,
    ) -> Result<Option<(f64, Prefix)>> {
        if self.sealed.is_some() {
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
        let Some(initial) = self.first else {
            return Ok(None);
        };
        if self.ends() != last.end {
            return Ok(None);
        }
        let cut = prior[at];
        let audio = &self.tracks[1];
        let drop_until = cut.audio_cut.max(audio.scan.init);
        let keep = if self.separate {
            audio.discard(drop_until, true, true)?
        } else {
            Input::default()
        };
        let mut retained = Self {
            tracks: [
                self.tracks[0].discard(cut.end[0], false, self.separate)?,
                keep,
            ],
            separate: self.separate,
            first: self.first,
            ..Self::default()
        };
        let (prefix, stamp, heard) = match retained.index() {
            Ok(p) => p,
            Err(Fault::Limit) => return Err(Fault::Limit),
            Err(_) => return Ok(None),
        };
        let duration = prefix.0.duration();
        let (origin, time) = interval(initial, stamp, duration)?;
        if (origin - cut.time).abs() > TOLERANCE
            || origin > seconds + 0.001
            || (time - last.time).abs() > TOLERANCE
            || heard + TOLERANCE < duration
            || prefix.0.frames.len() != last.frames - cut.frames
        {
            return Ok(None);
        }
        let drop_video = cut.end[0] - self.tracks[0].scan.init;
        let drop_audio = drop_until - audio.scan.init;
        retained.points = core::mem::take(&mut self.points);
        retained.points.drain(..=at);
        for p in &mut retained.points {
            p.end[0] -= drop_video;
            p.end[1] -= drop_audio;
            p.audio_cut = p.audio_cut.saturating_sub(drop_audio);
            p.frames -= cut.frames;
        }
        if let Some(p) = retained.points.last_mut() {
            p.delta = (heard - duration).abs();
        }
        *self = retained;
        Ok(Some((origin, prefix)))
    }
}

#[cfg(all(test, any(not(target_os = "uefi"), target_feature = "sse2")))]
mod tests;
