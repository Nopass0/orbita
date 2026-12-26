//! A bounded RIFF/AVI reader for one independently decodable MJPEG stream.
//! The index is built from actual movi chunks, never the untrusted idx1
//! table, declared frame count, or suggested buffer size.
use super::{
    AudioTrack, Error,
    pcm::{Pcm, Sound},
};
use crate::{
    gfx::bitmap::BitmapWallpaper,
    system::{SystemPort, parent_path},
};
use alloc::{borrow::Cow, sync::Arc, vec::Vec};
use core::ops::Range;

pub(super) const DEMO: &[u8] = include_bytes!("spiral.avi");
pub(super) const MAX_FILE: usize = 8 * 1024 * 1024;
pub(super) const MAX_FRAME: usize = 1024 * 1024;
pub(super) const MAX_FRAMES: usize = 4096;

#[derive(Clone)]
pub(super) struct Movie {
    pub(super) data: Arc<Cow<'static, [u8]>>,
    pub(super) audio: Option<Sound>,
    pub(super) audio_only: Option<super::audio::Info>,
    /// In a not-yet-complete file, B-frame references can extend
    /// beyond the last supplied AAC sample. Keep the decode order and
    /// display timestamps intact, but stop the clock at the audio edge.
    pub(super) playable_until: Option<f64>,
    pub(super) frames: Arc<[Range<usize>]>,
    // An optional display timeline, with a sentinel at the duration.
    pub(super) timeline: Option<Arc<[f64]>>,
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    pub(super) avc: Option<Arc<super::avc::Config>>,
    // Shared packet decoder for VP8, VP9 and AV1 in WebM or MP4.
    pub(super) webm: Option<Arc<super::webm::Config>>,
    pub(super) fps: f64,
    pub(super) width: usize,
    pub(super) height: usize,
}

pub(super) struct Picture {
    pub(super) index: usize,
    pub(super) identity: usize,
    pub(super) image: Arc<BitmapWallpaper>,
}

fn four(data: &[u8], at: usize) -> Result<[u8; 4], Error> {
    data.get(at..at + 4)
        .ok_or(Error::Format)?
        .try_into()
        .map_err(|_| Error::Format)
}

fn number(data: &[u8], at: usize) -> Result<usize, Error> {
    four(data, at).map(|b| u32::from_le_bytes(b) as usize)
}

struct Chunk {
    tag: [u8; 4],
    bytes: Range<usize>,
}

impl Chunk {
    fn next(data: &[u8], parent: &mut Range<usize>) -> Result<Option<Self>, Error> {
        if parent.start == parent.end {
            return Ok(None);
        }
        if parent.len() < 8 {
            return Err(Error::Format);
        }
        let tag = four(data, parent.start)?;
        let len = number(data, parent.start + 4)?;
        let start = parent.start + 8;
        let end = start.checked_add(len).ok_or(Error::Format)?;
        // RIFF payload lengths exclude an alignment byte for odd lengths.
        parent.start = end.checked_add(len & 1).ok_or(Error::Format)?;
        if parent.start > parent.end {
            return Err(Error::Format);
        }
        Ok(Some(Self {
            tag,
            bytes: start..end,
        }))
    }

    fn list(&self, data: &[u8], kind: &[u8; 4]) -> Option<Range<usize>> {
        if &self.tag != b"LIST" || !data[self.bytes.clone()].starts_with(kind) {
            return None;
        }
        Some(self.bytes.start + 4..self.bytes.end)
    }
}

struct Video {
    stream: [u8; 2],
    width: usize,
    height: usize,
    fps: f64,
}

fn headers(data: &[u8], mut headers: Range<usize>) -> Result<(Video, Option<Pcm>), Error> {
    let (mut video, mut audio) = (None, None);
    let mut id = 0u8;
    while let Some(list) = Chunk::next(data, &mut headers)? {
        let Some(mut stream) = list.list(data, b"strl") else {
            continue;
        };
        if id > 99 {
            return Err(Error::Limit);
        }
        let stream_id = [b'0' + id / 10, b'0' + id % 10];
        id += 1;
        let (mut header, mut format) = (None, None);
        while let Some(part) = Chunk::next(data, &mut stream)? {
            match &part.tag {
                b"strh" => header = Some(&data[part.bytes]),
                b"strf" => format = Some(&data[part.bytes]),
                _ => {}
            }
        }
        let header = header.ok_or(Error::Format)?;
        // A delayed track needs edit-list handling. Keep the picture
        // available even when the audio format is unsupported.
        if header.starts_with(b"auds") && audio.is_none() && number(header, 28) == Ok(0) {
            audio = format.and_then(|fmt| Pcm::new(stream_id, fmt));
        }
        if video.is_some() || !header.starts_with(b"vids") {
            continue;
        }
        let format = format.ok_or(Error::Format)?;
        if header.len() < 48 || format.len() < 40 || number(format, 0)? < 40 {
            return Err(Error::Format);
        }
        if !four(format, 16)?.eq_ignore_ascii_case(b"MJPG") {
            return Err(Error::Codec);
        }
        let (width, height) = (number(format, 4)?, number(format, 8)?);
        let (scale, rate) = (number(header, 20)?, number(header, 24)?);
        if width == 0 || height == 0 || rate == 0 || scale == 0 {
            return Err(Error::Format);
        }
        let fps = rate as f64 / scale as f64;
        if width > 1920
            || height > 1920
            || width * height > 1920 * 1080
            || !(1.0..=60.0).contains(&fps)
        {
            return Err(Error::Limit);
        }
        video = Some(Video {
            stream: stream_id,
            width,
            height,
            fps,
        });
    }
    Ok((video.ok_or(Error::Codec)?, audio))
}

fn index(
    data: &[u8],
    mut movi: Range<usize>,
    stream: [u8; 2],
    frames: &mut Vec<Range<usize>>,
    audio: &mut Option<Pcm>,
    allow_records: bool,
) -> Result<(), Error> {
    while let Some(part) = Chunk::next(data, &mut movi)? {
        if let Some(record) = part.list(data, b"rec ") {
            if !allow_records {
                return Err(Error::Format);
            }
            index(data, record, stream, frames, audio, false)?;
        } else if part.tag[..2] == stream && matches!(&part.tag[2..], b"dc" | b"db") {
            if frames.len() == MAX_FRAMES || part.bytes.len() > MAX_FRAME {
                return Err(Error::Limit);
            }
            // AVI encoders can insert zero-size chunks to hold the previous
            // picture for another tick. No extra compressed data is copied.
            let range = if part.bytes.is_empty() {
                frames.last().ok_or(Error::Format)?.clone()
            } else {
                if !data[part.bytes.clone()].starts_with(&[0xff, 0xd8]) {
                    return Err(Error::Frame);
                }
                part.bytes
            };
            frames.push(range);
        } else if let Some(track) = audio
            && !track.push(part.tag, part.bytes)
        {
            *audio = None;
        }
    }
    Ok(())
}

impl Movie {
    pub(super) fn open(path: Option<&str>, sys: &mut dyn SystemPort) -> Result<Self, Error> {
        let Some(path) = path else {
            return Self::parse(Cow::Borrowed(DEMO));
        };
        // SystemPort only supports whole-file reads. Check the real entry
        // first so a large file does not get copied just to be rejected.
        let name = path.rsplit('/').next().ok_or(Error::Open)?;
        let parent = parent_path(path);
        let entries = sys.list_dir(&parent).map_err(|_| Error::Open)?;
        let file = entries
            .iter()
            .find(|e| !e.is_dir && e.name == name)
            .ok_or(Error::Open)?;
        if file.size > MAX_FILE as u64 {
            return Err(Error::Limit);
        }
        drop(entries);
        let bytes = sys.read_limited(path, MAX_FILE).ok_or(Error::Open)?;
        Self::parse(Cow::Owned(bytes))
    }

    pub(super) fn parse(data: Cow<'static, [u8]>) -> Result<Self, Error> {
        if data.len() > MAX_FILE {
            return Err(Error::Limit);
        }
        if data.starts_with(b"fLaC")
            || data.starts_with(b"OggS")
            || data.starts_with(b"ID3")
            || data.first() == Some(&0xff)
        {
            return super::audio::parse(data);
        }
        if data.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
            return super::webm::parse(data);
        }
        if data.first() == Some(&0x47) {
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            return super::ts::parse(&data);
            #[cfg(all(target_os = "uefi", not(target_feature = "sse2")))]
            return Err(Error::RequiresSse2);
        }
        if &four(&data, 0)? != b"RIFF" {
            return super::mp4::parse(data);
        }
        let kind = four(&data, 8)?;
        if number(&data, 4)? != data.len() - 8 {
            return Err(Error::Format);
        }
        if &kind == b"WAVE" {
            return Self::wave(data);
        }
        if &kind != b"AVI " {
            return Err(Error::Format);
        }
        let mut top = 12..data.len();
        let (mut hdrl, mut movi) = (None, None);
        while let Some(part) = Chunk::next(&data, &mut top)? {
            if let Some(h) = part.list(&data, b"hdrl") {
                if hdrl.replace(h).is_some() {
                    return Err(Error::Format);
                }
            }
            if let Some(m) = part.list(&data, b"movi") {
                if movi.replace(m).is_some() {
                    return Err(Error::Format);
                }
            }
        }
        let (
            Video {
                stream,
                width,
                height,
                fps,
            },
            mut audio,
        ) = headers(&data, hdrl.ok_or(Error::Format)?)?;
        let mut frames = Vec::new();
        index(
            &data,
            movi.ok_or(Error::Format)?,
            stream,
            &mut frames,
            &mut audio,
            true,
        )?;
        if frames.is_empty() {
            return Err(Error::Format);
        }
        Ok(Self {
            data: Arc::new(data),
            playable_until: None,
            audio_only: None,
            audio: audio.filter(Pcm::ready).map(|v| Sound::Pcm(Arc::new(v))),
            frames: frames.into(),
            timeline: None,
            webm: None,
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            avc: None,
            width,
            height,
            fps,
        })
    }

    fn wave(data: Cow<'static, [u8]>) -> Result<Self, Error> {
        let mut top = 12..data.len();
        let (mut format, mut samples) = (None, None);
        while let Some(chunk) = Chunk::next(&data, &mut top)? {
            match &chunk.tag {
                b"fmt " if format.is_none() => {
                    format = Some(Pcm::new(*b"00", &data[chunk.bytes]).ok_or(Error::Codec)?)
                }
                b"data" if samples.is_none() => samples = Some(chunk.bytes),
                b"fmt " | b"data" => return Err(Error::Format),
                _ => {}
            }
        }
        let mut pcm = format.ok_or(Error::Codec)?;
        if !pcm.push(*b"00wb", samples.ok_or(Error::Format)?) || !pcm.ready() {
            return Err(Error::Format);
        }
        Self::audio(data, Sound::Pcm(Arc::new(pcm)), "WAV")
    }

    pub(super) fn has_audio(&self) -> bool {
        match &self.audio {
            Some(Sound::Pcm(_)) => true,
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            Some(Sound::Aac(track)) => track.playable(),
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            Some(Sound::Flac(track)) => track.playable(),
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            Some(Sound::Mp3(track)) => track.playable(),
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            Some(Sound::Opus(track)) => track.playable(),
            None => false,
        }
    }

    pub(super) fn audio_description(&self) -> &'static str {
        match &self.audio {
            Some(Sound::Pcm(_)) => " + PCM",
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            Some(Sound::Aac(track)) => {
                if track.playable() {
                    " + AAC"
                } else {
                    " · AAC ⚠"
                }
            }
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            Some(Sound::Mp3(_) | Sound::Flac(_)) => "",
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            Some(Sound::Opus(track)) => {
                if track.playable() {
                    " + Opus"
                } else {
                    " · Opus ⚠"
                }
            }
            None => "",
        }
    }

    pub(super) fn track(&self, position: f64, speed: f64) -> Option<AudioTrack> {
        self.playback_track(position, speed, false)
    }

    pub(super) fn playback_track(
        &self,
        position: f64,
        speed: f64,
        preserve_pitch: bool,
    ) -> Option<AudioTrack> {
        Some(AudioTrack::from_sound(
            self.audio.clone()?,
            self.data.clone(),
            position,
            self.duration(),
            speed,
            preserve_pitch,
        ))
    }

    pub(super) fn duration(&self) -> f64 {
        self.playable_until.unwrap_or_else(|| {
            self.audio_only
                .map_or_else(|| self.time(self.frames.len()), |a| a.duration)
        })
    }

    pub(super) fn time(&self, index: usize) -> f64 {
        if self.audio_only.is_some() {
            return 0.;
        }
        self.timeline
            .as_ref()
            .and_then(|t| t.get(index))
            .copied()
            .unwrap_or(index as f64 / self.fps)
    }

    pub(super) fn at(&self, seconds: f64) -> usize {
        if self.audio_only.is_some() {
            return 0;
        }
        let index = if let Some(starts) = &self.timeline {
            starts
                .partition_point(|s| *s <= seconds + 1e-9)
                .saturating_sub(1)
        } else {
            (seconds * self.fps + 1e-8) as usize
        };
        index.min(self.frames.len() - 1)
    }

    pub(super) fn codec(&self) -> &'static str {
        if let Some(audio) = self.audio_only {
            return audio.container;
        }
        #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
        if self.avc.is_some() {
            return "H.264";
        }
        if let Some(config) = &self.webm {
            return config.name();
        }
        "MJPEG"
    }

    pub(super) fn jpeg(&self, index: usize) -> Option<&[u8]> {
        #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
        if self.avc.is_some() {
            return None;
        }
        if self.webm.is_some() {
            return None;
        }
        self.data.get(self.frames.get(index)?.clone())
    }

    pub(super) fn picture(&self, index: usize) -> Result<Picture, Error> {
        let jpeg = self.jpeg(index).ok_or(Error::Frame)?;
        // Share the sensor's orientation and pre-decode pixel budget.
        let (identity, image) =
            crate::gfx::bitmap::photos::web_photo(jpeg, orbita_mobile::camera::PIXEL_LIMIT)
                .ok_or(Error::Frame)?;
        if image.dimensions() != (self.width, self.height) {
            return Err(Error::Frame);
        }
        Ok(Picture {
            index,
            identity,
            image,
        })
    }
}
