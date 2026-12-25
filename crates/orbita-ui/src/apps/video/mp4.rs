//! A bounded reader for self-contained QuickTime, MP4 and fMP4
//! sources. Walk only the known hierarchy and never follow external media
//! references. Every byte range must lie wholly inside a local mdat.
#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
mod audio;
mod codecs;
mod fragments;
pub(super) mod media_source;
use super::{
    Error, Movie,
    avi::{MAX_FRAME, MAX_FRAMES},
    pcm::{Pcm, Sound},
};
use alloc::{borrow::Cow, sync::Arc, vec::Vec};
use core::ops::Range;

type R<T> = Result<T, Error>;

fn bytes<const N: usize>(b: &[u8], i: usize) -> R<[u8; N]> {
    b.get(i..)
        .and_then(|s| s.first_chunk())
        .copied()
        .ok_or(Error::Format)
}
fn u16_at(b: &[u8], i: usize) -> R<u16> {
    Ok(u16::from_be_bytes(bytes(b, i)?))
}
fn u32_at(b: &[u8], i: usize) -> R<usize> {
    Ok(u32::from_be_bytes(bytes(b, i)?) as usize)
}
fn u64_at(b: &[u8], i: usize) -> R<usize> {
    usize::try_from(u64::from_be_bytes(bytes(b, i)?)).map_err(|_| Error::Limit)
}

mod tags;
pub(super) use tags::read as tags;

struct Atom<'a> {
    kind: [u8; 4],
    body: &'a [u8],
}
fn next<'a>(input: &mut &'a [u8]) -> R<Atom<'a>> {
    let kind = bytes(input, 4)?;
    let (len, header) = match u32_at(input, 0)? {
        0 => (input.len(), 8),
        1 => (u64_at(input, 8)?, 16),
        n => (n, 8),
    };
    let body = input.get(header..len).ok_or(Error::Format)?;
    *input = &input[len..];
    Ok(Atom { kind, body })
}

fn lookup<'a>(mut container: &'a [u8], name: &[u8; 4]) -> R<Option<&'a [u8]>> {
    let mut found = None;
    while !container.is_empty() {
        let item = next(&mut container)?;
        if item.kind == *name && found.replace(item.body).is_some() {
            return Err(Error::Format);
        }
    }
    Ok(found)
}
fn required<'a>(container: &'a [u8], name: &[u8; 4]) -> R<&'a [u8]> {
    lookup(container, name)?.ok_or(Error::Format)
}

const MAX_CHUNKS: usize = 8192;

struct Tables<'a> {
    clock: usize,
    table: &'a [u8],
    sample: Atom<'a>,
    sizes: &'a [u8],
    fixed: usize,
    count: usize,
}

impl<'a> Tables<'a> {
    fn new(media: &'a [u8]) -> R<Self> {
        Self::read(media, false)
    }
    fn read(media: &'a [u8], fragmented: bool) -> R<Self> {
        let head = required(media, b"mdhd")?;
        let clock = u32_at(
            head,
            match head.first() {
                Some(0) => 12,
                Some(1) => 20,
                _ => return Err(Error::Format),
            },
        )?;
        let table = required(required(media, b"minf")?, b"stbl")?;
        let stsd = required(table, b"stsd")?;
        if clock == 0 || u32_at(stsd, 4)? != 1 {
            return Err(Error::Format);
        }
        let mut entries = &stsd[8..];
        let sample = next(&mut entries)?;
        if !entries.is_empty() || u16_at(sample.body, 6)? != 1 {
            return Err(Error::Format);
        }
        if fragmented && matches!(&sample.kind, b"av01" | b"vp09") {
            return Err(Error::Codec);
        }
        let sizes = required(table, b"stsz")?;
        let fixed = u32_at(sizes, 4)?;
        let count = u32_at(sizes, 8)?;
        if (count == 0) != fragmented || count > 4 * 1024 * 1024 {
            return Err(Error::Limit);
        }
        if sizes.len() != 12 + if fixed == 0 { count * 4 } else { 0 } {
            return Err(Error::Format);
        }
        Ok(Self {
            clock,
            table,
            sample,
            sizes,
            fixed,
            count,
        })
    }

    /// Map chunk runs to samples without expanding PCM into individual
    /// sample entries. A PCM block can hold thousands of adjacent samples.
    fn visit(
        &self,
        media: &[Range<usize>],
        joined: bool,
        mut emit: impl FnMut(Range<usize>) -> R<()>,
    ) -> R<()> {
        let (offsets, stride) = match (lookup(self.table, b"stco")?, lookup(self.table, b"co64")?) {
            (Some(v), None) => (v, 4),
            (None, Some(v)) => (v, 8),
            _ => return Err(Error::Format),
        };
        let chunks = u32_at(offsets, 4)?;
        let map = required(self.table, b"stsc")?;
        let records = u32_at(map, 4)?;
        if chunks > MAX_CHUNKS || records > chunks {
            return Err(Error::Limit);
        }
        if records == 0
            || offsets.len() != 8 + chunks * stride
            || map.len() != 8 + records * 12
            || u32_at(map, 8)? != 1
        {
            return Err(Error::Format);
        }
        let mut sample = 0;
        let mut previous_end = 0;
        let mut chunk = 0;
        for row in 0..records {
            let pos = 8 + row * 12;
            let per_chunk = u32_at(map, pos + 4)?;
            let end = if row + 1 == records {
                chunks
            } else {
                u32_at(map, pos + 12)?.checked_sub(1).ok_or(Error::Format)?
            };
            if end <= chunk || end > chunks || per_chunk == 0 || u32_at(map, pos + 8)? != 1 {
                return Err(Error::Format);
            }
            while chunk < end {
                let offset = 8 + stride * chunk;
                let mut start = if stride == 4 {
                    u32_at(offsets, offset)?
                } else {
                    u64_at(offsets, offset)?
                };
                if start < previous_end || per_chunk > self.count - sample {
                    return Err(Error::Format);
                }
                let first = start;
                if joined {
                    let len = self.fixed.checked_mul(per_chunk).ok_or(Error::Limit)?;
                    start = start.checked_add(len).ok_or(Error::Limit)?;
                } else {
                    for i in sample..sample + per_chunk {
                        let len = if self.fixed == 0 {
                            u32_at(self.sizes, 12 + 4 * i)?
                        } else {
                            self.fixed
                        };
                        if len == 0 || len > MAX_FRAME {
                            return Err(Error::Limit);
                        }
                        let stop = start.checked_add(len).ok_or(Error::Limit)?;
                        // Emit offsets only, never index input until all chunks
                        // have passed the mdat containment check below.
                        emit(start..stop)?;
                        start = stop;
                    }
                }
                if !media.iter().any(|r| first >= r.start && start <= r.end) {
                    return Err(Error::Format);
                }
                if joined {
                    emit(first..start)?;
                }
                sample += per_chunk;
                previous_end = start;
                chunk += 1;
            }
        }
        if sample != self.count {
            return Err(Error::Format);
        }
        Ok(())
    }

    fn pcm(&self, media: &[Range<usize>]) -> Option<Pcm> {
        if self.sample.kind != *b"sowt" || u16_at(self.sample.body, 18).ok()? != 16 {
            return None;
        }
        let channels = u16_at(self.sample.body, 16).ok()?;
        let rate = u32_at(self.sample.body, 24).ok()? >> 16;
        if rate != self.clock || self.fixed != channels as usize * 2 {
            return None;
        }
        let stts = required(self.table, b"stts").ok()?;
        if u32_at(stts, 4).ok()? != 1
            || u32_at(stts, 8).ok()? != self.count
            || u32_at(stts, 12).ok()? != 1
        {
            return None;
        }
        let mut pcm = Pcm::linear(*b"00", rate as u32, channels)?;
        self.visit(media, true, |block| {
            pcm.push(*b"00wb", block).then_some(()).ok_or(Error::Format)
        })
        .ok()?;
        pcm.ready().then_some(pcm)
    }

    fn timing(&self, tag: &[u8; 4]) -> R<Vec<i64>> {
        let mut values = Vec::with_capacity(self.count);
        if let Some(table) = lookup(self.table, tag)? {
            let rows = u32_at(table, 4)?;
            let signed = table.first() == Some(&1) && tag == b"ctts";
            if rows > self.count || table.len() != 8 + rows * 8 || table[0] != u8::from(signed) {
                return Err(Error::Format);
            }
            for row in table[8..].chunks_exact(8) {
                let count = u32_at(row, 0)?;
                let value = u32_at(row, 4)?;
                if count == 0 || count > self.count - values.len() || (tag == b"stts" && value == 0)
                {
                    return Err(Error::Format);
                }
                let value = if signed {
                    i64::from(value as i32)
                } else {
                    value as i64
                };
                values.resize(values.len() + count, value);
            }
        } else if tag == b"ctts" {
            values.resize(self.count, 0);
        }
        if values.len() != self.count {
            return Err(Error::Format);
        }
        Ok(values)
    }

    fn video(&self, data: Arc<Cow<'static, [u8]>>, media: &[Range<usize>]) -> R<Movie> {
        if self.count > MAX_FRAMES {
            return Err(Error::Limit);
        }
        let mut frames = Vec::with_capacity(self.count);
        self.visit(media, false, |r| {
            frames.push(r);
            Ok(())
        })?;
        let dt = self.timing(b"stts")?;
        let offsets = self.timing(b"ctts")?;
        self.render(
            data,
            Samples {
                frames,
                dt,
                offsets,
            },
        )
        .map(|(movie, _)| movie)
    }

    fn render(&self, data: Arc<Cow<'static, [u8]>>, samples: Samples) -> R<(Movie, i64)> {
        let Samples {
            mut frames,
            dt,
            offsets,
        } = samples;
        let count = frames.len();
        if !(1..=MAX_FRAMES).contains(&count) || dt.len() != count || offsets.len() != count {
            return Err(Error::Limit);
        }
        let width = u16_at(self.sample.body, 24)? as usize;
        let height = u16_at(self.sample.body, 26)? as usize;
        if !(1..=1920).contains(&width) || !(1..=1080).contains(&height) {
            return Err(Error::Limit);
        }
        // Normalize the first presentation time, preserving non-uniform
        // frame durations. stts is in decode order, ctts shifts to display.
        let mut pts = Vec::with_capacity(count);
        let mut duration = 0;
        for (i, (delta, offset)) in dt.into_iter().zip(offsets).enumerate() {
            pts.push((duration + offset, i));
            duration += delta;
        }
        pts.sort_unstable();
        let fps = count as f64 * self.clock as f64 / duration as f64;
        if !(1.0..=60.001).contains(&fps) {
            return Err(Error::Limit);
        }
        let first = pts[0].0;
        let mut timeline = Vec::with_capacity(count + 1);
        for &(time, _) in &pts {
            let t = time - first;
            let seconds = t as f64 / self.clock as f64;
            if t >= duration || timeline.last().is_some_and(|prev| *prev >= seconds) {
                return Err(Error::Format);
            }
            timeline.push(seconds);
        }
        timeline.push(duration as f64 / self.clock as f64);

        #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
        let mut avc = None;
        let mut webm = None;
        match &self.sample.kind {
            b"jpeg" | b"mjpg" | b"mjpa" => {
                if !frames
                    .iter()
                    .all(|r| data[r.clone()].starts_with(&[0xff, 0xd8]))
                {
                    return Err(Error::Frame);
                }
                frames = pts.into_iter().map(|(_, i)| frames[i].clone()).collect();
            }
            b"av01" | b"vp09" => {
                if pts.iter().enumerate().any(|(i, &(_, index))| i != index)
                    || *timeline.last().ok_or(Error::Format)? > 600.
                {
                    return Err(Error::Codec);
                }
                webm = Some(Arc::new(codecs::index(
                    &self.sample,
                    &data,
                    &frames,
                    (width, height),
                )?));
            }
            b"avc1" | b"avc3" => {
                #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
                {
                    let config =
                        required(self.sample.body.get(78..).ok_or(Error::Format)?, b"avcC")?;
                    let display = pts.into_iter().map(|(_, i)| i).collect();
                    avc = Some(Arc::new(super::avc::Config::new(
                        config, &data, &frames, display, width, height,
                    )?));
                }
                #[cfg(all(target_os = "uefi", not(target_feature = "sse2")))]
                return Err(Error::RequiresSse2);
            }
            _ => return Err(Error::Codec),
        }
        Ok((
            Movie {
                data,
                frames: frames.into(),
                timeline: Some(timeline.into()),
                #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
                avc,
                audio: None,
                playable_until: None,
                audio_only: None,
                webm,
                fps,
                width,
                height,
            },
            first,
        ))
    }
}

#[derive(Default)]
struct Samples {
    frames: Vec<Range<usize>>,
    dt: Vec<i64>,
    offsets: Vec<i64>,
}

struct Layout<'a> {
    metadata: &'a [u8],
    ranges: Vec<Range<usize>>,
    fragments: Vec<(usize, &'a [u8])>,
}

/// All offsets here are relative to one *file*. Two DASH streams may
/// legitimately both use track 1 and offsets beginning at zero.
fn layout(data: &[u8]) -> R<Layout<'_>> {
    let mut bytes = data;
    let mut moov = None;
    let mut ranges = Vec::new();
    let mut fragments = Vec::new();
    while !bytes.is_empty() {
        let start = data.len() - bytes.len();
        let atom = next(&mut bytes)?;
        match &atom.kind {
            b"moov" if moov.is_some() => return Err(Error::Format),
            b"moov" => moov = Some(atom.body),
            b"moof" => {
                if moov.is_none() || fragments.len() >= 32 {
                    return Err(Error::Format);
                }
                fragments.push((start, atom.body));
            }
            b"pssh" => return Err(Error::Codec),
            b"mdat" => {
                if ranges.len() >= 32 {
                    return Err(Error::Limit);
                }
                let end = data.len() - bytes.len();
                ranges.push(end - atom.body.len()..end);
            }
            _ => {}
        }
    }
    if ranges.is_empty() {
        return Err(Error::Format);
    }
    let moov = moov.ok_or(Error::Format)?;
    if lookup(moov, b"pssh")?.is_some() {
        return Err(Error::Codec);
    }
    Ok(Layout {
        metadata: moov,
        ranges,
        fragments,
    })
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
pub(super) fn split_tracks(bytes: Vec<u8>, at: usize) -> R<Movie> {
    fragments::split(Arc::new(Cow::Owned(bytes)), at)
}

pub(super) fn parse(data: Cow<'static, [u8]>) -> R<Movie> {
    let data = Arc::new(data);
    let Layout {
        metadata: mut moov,
        ranges,
        fragments,
    } = layout(&data)?;
    if !fragments.is_empty() {
        return fragments::read(data.clone(), moov, &fragments, &ranges);
    }
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    let scale = audio::movie_scale(moov);
    let mut video = None;
    let mut audio = None;
    let mut tracks = 0;
    while !moov.is_empty() {
        let item = next(&mut moov)?;
        if item.kind != *b"trak" {
            continue;
        }
        tracks += 1;
        if tracks > 16 {
            return Err(Error::Limit);
        }
        let media = required(item.body, b"mdia")?;
        let role: [u8; 4] = bytes_at_handler(media)?;
        match &role {
            b"vide" if video.is_none() => {
                video = Some(Tables::new(media)?.video(data.clone(), &ranges)?)
            }
            b"soun" if audio.is_none() => {
                if let Ok(t) = Tables::new(media) {
                    audio = t.pcm(&ranges).map(|pcm| Sound::Pcm(Arc::new(pcm)));
                    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
                    if audio.is_none() {
                        audio = audio::read(&t, item.body, &ranges, scale);
                    }
                }
            }
            _ => {}
        }
    }
    let Some(mut movie) = video else {
        if tracks != 1 {
            return Err(Error::Codec);
        }
        return Movie::audio(data, audio.ok_or(Error::Codec)?, "M4A");
    };
    // Rewrapping a WebM packet stream into MP4 often rounds the last
    // video duration to milliseconds. Keep the final AAC samples when
    // both ends agree to one rounding tick and no PTS would be lost.
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    if movie.webm.is_some()
        && let Some(Sound::Aac(track)) = &audio
        && let Some(samples) = (track.frames - track.skip).checked_add(track.silence)
        && let Some(timeline) = movie.timeline.as_mut().and_then(Arc::get_mut)
        && let Some((end, frames)) = timeline.split_last_mut()
    {
        let exact = samples as f64 / track.rate as f64;
        let fps = frames.len() as f64 / exact;
        if (exact - *end).abs() <= 0.001_001
            && frames.last().is_some_and(|&t| t < exact)
            && exact <= 600.
            && (1.0..=60.001).contains(&fps)
        {
            *end = exact;
            movie.fps = fps;
        }
    }
    movie.audio = audio;
    Ok(movie)
}

fn bytes_at_handler(media: &[u8]) -> R<[u8; 4]> {
    bytes(required(media, b"hdlr")?, 8)
}
