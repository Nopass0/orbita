//! Fragment indexing for a complete, bounded fMP4 file or a finite HLS
//! presentation. No live queues, callbacks, or asynchronous reads here.
//! Decode time must advance continuously within each track. A run cannot
//! point back through an earlier segment or overlap another track.
use super::{
    Error, MAX_FRAME, MAX_FRAMES, Movie, R, Samples, Tables, bytes_at_handler, next, required,
    u32_at, u64_at,
};
use alloc::{borrow::Cow, sync::Arc, vec::Vec};
use core::ops::Range;

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
pub(super) mod opus;

const MAX_RUNS: usize = 4096;
const AUDIO_UNITS: usize = 32768;

#[derive(Clone, Copy)]
struct Defaults {
    duration: usize,
    size: usize,
}

struct Track<'a> {
    id: usize,
    defaults: Defaults,
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    source: &'a [u8],
    table: Tables<'a>,
    video: bool,
    samples: Samples,
    origin: Option<usize>,
    end: usize,
    last_data: usize,
}

fn versioned(blob: &[u8]) -> R<usize> {
    match u32_at(blob, 0)? {
        0 if blob.len() == 8 => u32_at(blob, 4),
        0x0100_0000 if blob.len() == 12 => u64_at(blob, 4),
        _ => Err(Error::Format),
    }
}

fn defaults(mut mvex: &[u8], id: usize) -> R<Defaults> {
    let mut found = None;
    while !mvex.is_empty() {
        let item = next(&mut mvex)?;
        if item.kind != *b"trex" || u32_at(item.body, 4)? != id {
            continue;
        }
        if found.is_some()
            || item.body.len() != 24
            || u32_at(item.body, 0)? != 0
            || u32_at(item.body, 8)? != 1
        {
            return Err(Error::Format);
        }
        found = Some(Defaults {
            duration: u32_at(item.body, 12)?,
            size: u32_at(item.body, 16)?,
        });
    }
    found.ok_or(Error::Format)
}

impl<'a> Track<'a> {
    fn new(source: &'a [u8], mvex: &[u8]) -> R<Self> {
        let head = required(source, b"tkhd")?;
        let id = u32_at(
            head,
            match head.first() {
                Some(0) => 12,
                Some(1) => 20,
                _ => return Err(Error::Format),
            },
        )?;
        if id == 0 {
            return Err(Error::Format);
        }
        let mdia = required(source, b"mdia")?;
        let video = match &bytes_at_handler(mdia)? {
            b"vide" => true,
            b"soun" => false,
            _ => return Err(Error::Codec),
        };
        let table = Tables::read(mdia, true)?;
        if matches!(&table.sample.kind, b"encv" | b"enca") {
            return Err(Error::Codec);
        }
        Ok(Self {
            id,
            defaults: defaults(mvex, id)?,
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            source,
            table,
            video,
            samples: Samples::default(),
            origin: None,
            end: 0,
            last_data: 0,
        })
    }

    fn append(&mut self, traf: &[u8], head: &[u8], segment: &mut Segment) -> R<()> {
        let time = versioned(required(traf, b"tfdt")?)?;
        if self.origin.is_some() && time != self.end {
            return Err(Error::Format);
        }
        self.origin.get_or_insert(time);
        self.end = time;
        let flags = u32_at(head, 0)?;
        // tfhd v0. Reject duration-is-empty and ambiguous bases.
        if flags & !0x02003b != 0 || flags & 0x020001 == 0x020001 {
            return Err(Error::Format);
        }
        let mut pos = 8;
        let base = if flags & 1 != 0 {
            pos += 8;
            u64_at(head, 8)?
        } else if flags & 0x020000 != 0 {
            segment.start
        } else {
            segment.tail
        };
        if base > segment.end {
            return Err(Error::Format);
        }
        if field(head, &mut pos, flags & 2, 1)? != 1 {
            return Err(Error::Codec);
        }
        let defaults = Defaults {
            duration: field(head, &mut pos, flags & 8, self.defaults.duration)?,
            size: field(head, &mut pos, flags & 16, self.defaults.size)?,
        };
        field(head, &mut pos, flags & 32, 0)?;
        if pos != head.len() {
            return Err(Error::Format);
        }
        let mut items = traf;
        let mut run_start = base;
        let before = segment.runs.len();
        while !items.is_empty() {
            let part = next(&mut items)?;
            match &part.kind {
                b"trun" => {
                    let run = self.run(part.body, base, run_start, defaults)?;
                    run_start = run.end;
                    segment.add(run)?;
                }
                b"senc" | b"saiz" | b"saio" => return Err(Error::Codec),
                _ => {}
            }
        }
        if segment.runs.len() == before {
            return Err(Error::Format);
        }
        Ok(())
    }

    fn run(
        &mut self,
        body: &[u8],
        base: usize,
        cursor: usize,
        defaults: Defaults,
    ) -> R<Range<usize>> {
        let flags = u32_at(body, 0)?;
        let count = u32_at(body, 4)?;
        let (limit, max_size) = if self.video {
            (MAX_FRAMES, MAX_FRAME)
        } else {
            (AUDIO_UNITS, 8192)
        };
        if count == 0 || count > limit - self.samples.frames.len() {
            return Err(Error::Limit);
        }
        if flags & !0x01000f05 != 0 || flags & 0x404 == 0x404 {
            return Err(Error::Format);
        }
        let mut pos = 8;
        let start = if flags & 1 != 0 {
            let offset = field(body, &mut pos, 1, 0)? as i32;
            base.checked_add_signed(offset as isize)
                .ok_or(Error::Format)?
        } else {
            cursor
        };
        if start < self.last_data {
            return Err(Error::Format);
        }
        field(body, &mut pos, flags & 4, 0)?;
        let stride = (flags & 0xf00).count_ones() as usize * 4;
        if pos + stride * count != body.len() {
            return Err(Error::Format);
        }
        let mut at = start;
        for _ in 0..count {
            let dt = field(body, &mut pos, flags & 0x100, defaults.duration)?;
            let size = field(body, &mut pos, flags & 0x200, defaults.size)?;
            field(body, &mut pos, flags & 0x400, 0)?;
            let offset = field(body, &mut pos, flags & 0x800, 0)?;
            if size == 0 || size > max_size || dt == 0 {
                return Err(Error::Limit);
            }
            let end = at.checked_add(size).ok_or(Error::Limit)?;
            self.end = self.end.checked_add(dt).ok_or(Error::Limit)?;
            self.samples.frames.push(at..end);
            self.samples.dt.push(dt as i64);
            self.samples.offsets.push(if flags >> 24 == 1 {
                i64::from(offset as i32)
            } else {
                offset as i64
            });
            at = end;
        }
        self.last_data = at;
        Ok(start..at)
    }
}

fn field(data: &[u8], pos: &mut usize, present: usize, fallback: usize) -> R<usize> {
    if present == 0 {
        return Ok(fallback);
    }
    let n = u32_at(data, *pos)?;
    *pos += 4;
    Ok(n)
}

struct Segment<'a> {
    start: usize,
    end: usize,
    tail: usize,
    media: &'a [Range<usize>],
    runs: Vec<Range<usize>>,
}

impl Segment<'_> {
    fn add(&mut self, run: Range<usize>) -> R<()> {
        if self.runs.len() >= MAX_RUNS {
            return Err(Error::Limit);
        }
        if run.start < self.start
            || run.end > self.end
            || !self
                .media
                .iter()
                .any(|m| run.start >= m.start && run.end <= m.end)
        {
            return Err(Error::Format);
        }
        self.tail = run.end;
        self.runs.push(run);
        Ok(())
    }

    fn index(&mut self, mut moof: &[u8], tracks: &mut [Track<'_>]) -> R<()> {
        let mut seen = 0;
        while !moof.is_empty() {
            let part = next(&mut moof)?;
            if part.kind != *b"traf" {
                continue;
            }
            let head = required(part.body, b"tfhd")?;
            let id = u32_at(head, 4)?;
            let i = tracks
                .iter()
                .position(|track| track.id == id)
                .ok_or(Error::Format)?;
            let mask = 1usize << i;
            if seen & mask != 0 {
                return Err(Error::Format);
            }
            seen |= mask;
            tracks[i].append(part.body, head, self)?;
        }
        if self.runs.is_empty() {
            return Err(Error::Format);
        }
        self.runs.sort_unstable_by_key(|r| r.start);
        if self.runs.windows(2).any(|pair| pair[0].end > pair[1].start) {
            return Err(Error::Format);
        }
        Ok(())
    }
}

fn indexed<'a>(
    len: usize,
    metadata: &'a [u8],
    fragments: &[(usize, &[u8])],
    media: &[Range<usize>],
) -> R<Vec<Track<'a>>> {
    let mvex = required(metadata, b"mvex")?;
    let mut moov = metadata;
    let mut tracks = Vec::<Track>::new();
    while !moov.is_empty() {
        let item = next(&mut moov)?;
        if item.kind != *b"trak" {
            continue;
        }
        if tracks.len() >= 2 {
            return Err(Error::Codec);
        }
        let track = Track::new(item.body, mvex)?;
        if tracks
            .iter()
            .any(|t| t.video == track.video || t.id == track.id)
        {
            return Err(Error::Codec);
        }
        tracks.push(track);
    }
    let mut sequence = None;
    for (i, &(start, body)) in fragments.iter().enumerate() {
        let seq = versioned(required(body, b"mfhd")?)?;
        if sequence.is_some_and(|n: usize| n.wrapping_add(1) != seq) {
            return Err(Error::Format);
        }
        sequence = Some(seq);
        let end = fragments.get(i + 1).map_or(len, |next| next.0);
        let mut segment = Segment {
            start,
            end,
            tail: start,
            media,
            runs: Vec::new(),
        };
        segment.index(body, &mut tracks)?;
    }
    Ok(tracks)
}

pub(super) fn read(
    data: Arc<Cow<'static, [u8]>>,
    metadata: &[u8],
    fragments: &[(usize, &[u8])],
    media: &[Range<usize>],
) -> R<Movie> {
    let mut tracks = indexed(data.len(), metadata, fragments, media)?;
    let index = tracks.iter().position(|t| t.video).ok_or(Error::Codec)?;
    let mut video = tracks.swap_remove(index);
    let (movie, _first) = video
        .table
        .render(data, core::mem::take(&mut video.samples))?;
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    if let Some(audio) = tracks.pop() {
        let mut movie = movie;
        movie.audio = sound(&movie.data, metadata, metadata, &video, _first, audio);
        return Ok(movie);
    }
    Ok(movie)
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
fn single(bytes: &[u8], video: bool) -> R<(&[u8], Track<'_>)> {
    let file = super::layout(bytes)?;
    let mut tracks = indexed(bytes.len(), file.metadata, &file.fragments, &file.ranges)?;
    if file.fragments.is_empty() || tracks.len() != 1 || tracks[0].video != video {
        return Err(Error::Codec);
    }
    Ok((file.metadata, tracks.swap_remove(0)))
}

/// Validate each fMP4 address space before translating audio sample ranges
/// into shared storage. A forged run offset can never refer across files.
#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
pub(super) fn split(data: Arc<Cow<'static, [u8]>>, at: usize) -> R<Movie> {
    let (picture, recording) = data.split_at_checked(at).ok_or(Error::Format)?;
    let (vide, mut video) = single(picture, true)?;
    let (soun, mut audio) = single(recording, false)?;
    for unit in &mut audio.samples.frames {
        *unit = unit.start.checked_add(at).ok_or(Error::Limit)?
            ..unit.end.checked_add(at).ok_or(Error::Limit)?;
    }
    let (mut movie, first) = video
        .table
        .render(data.clone(), core::mem::take(&mut video.samples))?;
    movie.audio = Some(sound(&data, vide, soun, &video, first, audio).ok_or(Error::Codec)?);
    Ok(movie)
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
fn sound(
    data: &[u8],
    vide: &[u8],
    soun: &[u8],
    video: &Track<'_>,
    first: i64,
    audio: Track<'_>,
) -> Option<super::Sound> {
    use super::super::aac;
    use super::{Sound, audio};
    if audio.table.sample.kind == *b"Opus" {
        return opus::sound(data, vide, soun, video, first, audio);
    }
    let config = audio::track_config(&audio.table)?;
    let rate = audio.table.clock;
    let clock = video.table.clock;
    let (v_skip, v_pad, _) = audio::edit(video.source, audio::movie_scale(vide), clock)?;
    let (a_skip, a_pad, length) = audio::edit(audio.source, audio::movie_scale(soun), rate)?;
    let Samples {
        frames,
        mut dt,
        offsets,
    } = audio.samples;
    let tail = usize::try_from(dt.pop()?).ok()?;
    if tail > 1024 || offsets.iter().any(|&n| n != 0) {
        return None;
    }
    // Some muxers encode the leading video composition delay in the
    // duration of AAC's priming packet, without a separate edit list.
    let lead = dt.first().copied().unwrap_or(1024) - 1024;
    if lead < 0 || lead as usize > 30 * rate || dt.iter().skip(1).any(|&n| n != 1024) {
        return None;
    }
    // Align two absolute decode timestamps to the *displayed* first
    // video picture. Epochs may be large. Keep integer precision until
    // the difference is known and reject offsets outside our time budget.
    let vf = video.origin? as i128 + first as i128 + v_pad as i128 - v_skip as i128;
    let af = audio.origin? as i128 + lead as i128 + a_pad as i128 - a_skip as i128;
    let delta = af - (vf * rate as i128 + (vf.signum() * clock as i128 / 2)) / clock as i128;
    if delta.abs() > 30 * rate as i128 {
        return None;
    }
    let skip = (-delta).max(0) as usize;
    let silence = delta.max(0) as usize;
    let mut count = dt.len() * 1024 + tail;
    if let Some(length) = length {
        count = count.min(a_skip.checked_add(length)?);
    }
    Some(Sound::Aac(Arc::new(aac::Track::new(
        config, frames, skip, silence, count,
    )?)))
}

#[cfg(all(test, any(not(target_os = "uefi"), target_feature = "sse2")))]
mod tests {
    use super::super::super::{Embedded, pcm::Sound};
    use super::*;
    const INIT: &[u8] = include_bytes!("../fixtures/hls/init.mp4");
    const A: &[u8] = include_bytes!("../fixtures/hls/part0.m4s");
    const B: &[u8] = include_bytes!("../fixtures/hls/part1.m4s");

    fn fixture() -> Vec<u8> {
        [INIT, A, B].concat()
    }

    fn tag(bytes: &[u8], name: &[u8; 4], n: usize) -> usize {
        bytes
            .windows(4)
            .enumerate()
            .filter(|(_, b)| *b == name)
            .nth(n)
            .unwrap()
            .0
    }

    #[test]
    fn concatenated_segments_preserve_the_decode_order_and_relative_clocks() {
        let original =
            Movie::parse(Cow::Borrowed(include_bytes!("../fixtures/chart.mp4"))).unwrap();
        let movie = Movie::parse(Cow::Owned(fixture())).unwrap();
        assert_eq!(movie.frames.len(), 12);
        assert_eq!(movie.timeline.as_deref(), original.timeline.as_deref());
        for (a, b) in movie.frames.iter().zip(original.frames.iter()) {
            assert_eq!(&movie.data[a.clone()], &original.data[b.clone()]);
        }
        let Some(Sound::Aac(track)) = &movie.audio else {
            panic!("missing AAC")
        };
        // Two independent MP4 edit lists. FFmpeg's first PTS is 4092
        // video ticks and 13671 audio ticks. Round to the nearest sample.
        assert_eq!(
            (track.rate, track.skip, track.silence, track.frames),
            (44100, 1015, 0, 89224)
        );
        assert_eq!(track.request(1.), (Some(44), true));
        let player = Embedded::parse(fixture()).unwrap();
        assert!(player.has_audio() && player.muted() && !player.playing());
        assert_eq!(player.duration(), 2.);
        assert_eq!(player.size(), (96, 64));
    }

    #[test]
    fn broken_clocks_offsets_and_repeated_fragments_are_rejected() {
        for (name, n, pos, value) in [
            (b"trun", 0, 12, 4u32),        // Into the moof itself.
            (b"trun", 0, 12, 0x8000_0000), // Signed offset underflow.
            (b"trun", 0, 8, u32::MAX),
            (b"trun", 2, 20, u32::MAX),
            (b"tfhd", 0, 8, 3),       // Unknown track.
            (b"tfhd", 0, 12, 0),      // Default sample duration is required.
            (b"tfdt", 2, 12, 0x3001), // One tick of drift.
            (b"tfdt", 3, 12, 0),
            (b"mfhd", 1, 8, 3),
            (b"trex", 1, 12, 2),
        ] {
            let mut bytes = fixture();
            let at = tag(&bytes, name, n) + pos;
            bytes[at..at + 4].copy_from_slice(&value.to_be_bytes());
            assert!(
                Movie::parse(Cow::Owned(bytes)).is_err(),
                "{name:?} {n} +{pos}"
            );
        }
        // styp and sidx are advisory. Beginning at the actual moof
        // header is legal, omitting its length field is a truncation.
        let pos = tag(A, b"moof", 0);
        assert!(Embedded::parse([INIT, &A[pos - 4..]].concat()).is_some());
        for bytes in [
            [INIT, A, A].concat(),
            [INIT, B, A].concat(),
            [INIT, A, &B[..B.len() - 1]].concat(),
            [INIT, &A[pos..]].concat(),
        ] {
            assert!(Embedded::parse(bytes).is_none());
        }
    }

    #[test]
    fn simultaneous_tracks_cannot_alias_the_same_payload() {
        let mut bytes = fixture();
        let v = tag(&bytes, b"trun", 0) + 12;
        let a = tag(&bytes, b"trun", 1) + 12;
        bytes.copy_within(v..v + 4, a);
        assert!(Movie::parse(Cow::Owned(bytes)).is_err());
    }

    #[test]
    fn no_protected_tracks_or_auxiliary_encryption() {
        for (from, to) in [
            (b"mp4a", b"enca"),
            (b"avc1", b"encv"),
            (b"udta", b"pssh"),
            (b"sidx", b"pssh"),
        ] {
            let mut bytes = fixture();
            let at = tag(&bytes, from, 0);
            bytes[at..at + 4].copy_from_slice(to);
            assert!(Embedded::parse(bytes).is_none(), "{from:?}");
        }
    }
}
