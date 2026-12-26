//! The rendering thread owns the playback clock. A job owns just the
//! immutable movie, optional codec state and requested presentation index.
//! Dropping the ticket on close cannot access a window or the filesystem.
use super::{Error, Movie, Picture, Player, audio::tags::Tags};
use crate::system::{SystemPort, ThumbnailRequest, ThumbnailTicket};
use alloc::boxed::Box;
use core::task::Poll;

#[derive(Default)]
pub(super) struct Stream {
    webm: Option<Box<super::webm::Cursor>>,
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    mp3: Option<Box<super::mp3::Producer>>,
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    opus: Option<Box<super::opus::Producer>>,
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    cursor: Option<Box<super::avc::Cursor>>,
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    aac: Option<Box<super::aac::Producer>>,
}

impl Stream {
    pub(super) fn step(&mut self, movie: &Movie, index: usize) -> Result<Option<Picture>, Error> {
        #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
        if let Some(config) = &movie.avc {
            // Bound work between consecutive GUI polls even on one CPU.
            // Two access units also cover the decoder's one-frame pipeline.
            return super::avc::Cursor::step(&mut self.cursor, movie, config, index, 2);
        }
        if movie.audio_only.is_some() {
            return Ok(None);
        }
        if let Some(config) = &movie.webm {
            return super::webm::Cursor::step(&mut self.webm, movie, config, index);
        }
        movie.picture(index).map(Some)
    }
}

/// Encoded, validated video input and exclusive ownership of one codec
/// cursor. May be transferred to a worker. Contains no UI or volume handle.
pub struct DecodeJob {
    tags: bool,
    stream: Stream,
    source: Source,
    index: Option<usize>,
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    audio: Option<usize>,
    revision: u64,
}

enum Source {
    Playing(Movie),
    Index {
        bytes: alloc::vec::Vec<u8>,
        audio_only: bool,
    },
}

/// One completed scheduling slice. The cursor returns even on a partial
/// decode so a long seek can yield repeatedly without redoing earlier work.
pub struct DecodeReply {
    indexed: Option<Box<Movie>>,
    tags: Option<Box<Tags>>,
    stream: Stream,
    result: Result<Option<Picture>, Error>,
    revision: u64,
}

impl DecodeReply {
    /// Keep the first image, reference planes and immutable movie together.
    /// No audio or mixer state is started by a preview. A codec that needs
    /// another slice or a reservation retry keeps its usual first-draw path.
    pub(in crate::apps) fn prime_preview(index: &super::hls::Prefix) -> Option<Box<Self>> {
        let movie = &index.0;
        if movie.width.saturating_mul(movie.height) > 640 * 360
            || !movie.webm.as_ref().is_some_and(|cfg| cfg.can_prime())
        {
            return None;
        }
        let mut stream = Stream::default();
        let Ok(Some(first)) = stream.step(movie, 0) else {
            return None;
        };
        Some(Box::new(Self {
            indexed: Some(Box::new(movie.clone())),
            tags: None,
            stream,
            result: Ok(Some(first)),
            revision: 0,
        }))
    }

    pub(super) fn into_preview(mut self) -> Option<Player> {
        let mut player = Player::new(*self.indexed.take()?);
        player.accept(Some(self)).ok()?;
        player.picture.as_ref()?;
        Some(player)
    }

    pub(super) fn indexed(reply: Option<Self>) -> Result<Movie, Error> {
        let completed = reply.ok_or(Error::Open)?;
        completed.result?;
        completed.indexed.map(|movie| *movie).ok_or(Error::Format)
    }
}

impl DecodeJob {
    pub(super) fn index(bytes: alloc::vec::Vec<u8>, audio_only: bool) -> Self {
        Self {
            tags: false,
            stream: Stream::default(),
            source: Source::Index { bytes, audio_only },
            index: None,
            revision: 0,
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            audio: None,
        }
    }

    /// Decode one JPEG, one VP8 or VP9 packet, or up to two AVC
    /// access units plus up to eight AAC, MPEG Layer III or Opus packets.
    pub fn run(mut self) -> DecodeReply {
        let movie = match self.source {
            Source::Playing(movie) => movie,
            Source::Index { bytes, audio_only } => {
                let result = Movie::parse(alloc::borrow::Cow::Owned(bytes)).and_then(|movie| {
                    if !audio_only || (movie.audio_only.is_some() && movie.has_audio()) {
                        Ok(movie)
                    } else {
                        Err(Error::Codec)
                    }
                });
                return DecodeReply {
                    result: result.as_ref().map(|_| None).map_err(|e| *e),
                    indexed: result.ok().map(Box::new),
                    tags: None,
                    stream: self.stream,
                    revision: 0,
                };
            }
        };
        #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
        if let (Some(super::pcm::Sound::Aac(track)), Some(first)) = (&movie.audio, self.audio) {
            super::aac::Producer::advance(&mut self.stream.aac, track, &movie.data, first);
        }
        #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
        if let (Some(super::pcm::Sound::Flac(track)), Some(first)) = (&movie.audio, self.audio) {
            track.advance(&movie.data, first);
        }
        #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
        if let (Some(super::pcm::Sound::Mp3(track)), Some(first)) = (&movie.audio, self.audio) {
            super::mp3::Producer::advance(&mut self.stream.mp3, track, &movie.data, first);
        }
        #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
        if let (Some(super::pcm::Sound::Opus(track)), Some(first)) = (&movie.audio, self.audio) {
            super::opus::Producer::advance(&mut self.stream.opus, track, &movie.data, first);
        }
        let result = if let Some(index) = self.index {
            self.stream.step(&movie, index)
        } else {
            Ok(None)
        };
        DecodeReply {
            indexed: None,
            tags: self.tags.then(|| Box::new(Tags::read(&movie, false))),
            stream: self.stream,
            result,
            revision: self.revision,
        }
    }
}

/// One scheduling slice only. Decoders and packet caches belong to this
/// temporary Movie. No stream is bound to the mixer and no AVC job runs.
/// After 64 ms we discard all samples and retain just 32 quantized levels.
pub(super) fn levels(movie: &Movie) -> Option<[u8; 32]> {
    let _ = movie.audio_only?;
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    if !matches!(movie.audio.as_ref()?, super::pcm::Sound::Pcm(_)) {
        let _ = DecodeJob {
            tags: false,
            stream: Stream::default(),
            source: Source::Playing(movie.clone()),
            index: None,
            audio: Some(0),
            revision: 0,
        }
        .run();
    }
    if !movie.has_audio() {
        return None;
    }
    let mut track = movie.track(0., 1.)?;
    track.coarsen();
    let mut out = [0; 32];
    for level in &mut out {
        let mut average = 0u32;
        // 24 frames sampled at a quarter of 48 kHz give two milliseconds.
        for _ in 0..24 {
            let Some([left, right]) = track.next_sample() else {
                break;
            };
            average += u32::from(left.unsigned_abs().max(right.unsigned_abs()));
        }
        *level = libm::sqrtf(average as f32 / 12.) as u8;
    }
    out.iter().any(|&v| v > 0).then_some(out)
}

#[derive(Default)]
pub(super) struct Pipeline {
    pub(super) want_tags: bool,
    pub(super) tags: Option<Box<Tags>>,
    stream: Stream,
    ticket: Option<Box<dyn ThumbnailTicket<DecodeReply>>>,
    pub(super) waiting: bool,
    pub(super) sound: bool,
    revision: u64,
}

impl Player {
    /// Synchronous slice for the browser and ports without a worker.
    pub(super) fn decode(&mut self) -> Result<(), Error> {
        let index = self.movie.at(self.position);
        if self.movie.audio_only.is_none() && self.picture.as_ref().is_none_or(|p| p.index != index)
        {
            if let Some(picture) = self.pipeline.stream.step(&self.movie, index)? {
                self.picture = Some(picture);
                self.pipeline.revision = self.revision;
                self.pipeline.waiting = false;
            } else {
                self.pipeline.waiting = true;
            }
        } else {
            self.pipeline.waiting = false;
        }
        Ok(())
    }

    fn refill(&self) -> (Option<usize>, bool) {
        if self.pipeline.sound {
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            if let Some(super::pcm::Sound::Aac(track)) = &self.movie.audio {
                return track.request(self.position);
            }
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            if let Some(super::pcm::Sound::Flac(track)) = &self.movie.audio {
                return track.request(self.position);
            }
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            if let Some(super::pcm::Sound::Mp3(track)) = &self.movie.audio {
                return track.request(self.position);
            }
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            if let Some(super::pcm::Sound::Opus(track)) = &self.movie.audio {
                return track.request(self.position);
            }
        }
        (None, false)
    }

    pub(super) fn service(&mut self, sys: &mut dyn SystemPort) -> Result<bool, Error> {
        let index = self.movie.at(self.position);
        let visual = self.movie.audio_only.is_none();
        if !visual && !self.movie.has_audio() {
            return Err(Error::Codec);
        }
        self.pipeline.waiting = visual
            && (self.picture.is_none() || self.pipeline.revision != self.revision)
            || self.refill().1;
        if let Some(mut ticket) = self.pipeline.ticket.take() {
            match ticket.poll() {
                Poll::Pending => {
                    self.pipeline.ticket = Some(ticket);
                    return Ok(true);
                }
                Poll::Ready(response) => self.accept(response)?,
            }
        }
        let (audio, priming) = self.refill();
        let missing = visual && self.picture.as_ref().is_none_or(|p| p.index != index);
        if !missing {
            self.pipeline.waiting = priming;
            self.pipeline.revision = self.revision;
            if audio.is_none() && !self.pipeline.want_tags {
                return Ok(false);
            }
        } else {
            self.pipeline.waiting |= priming;
        }
        let mut request = Some(DecodeJob {
            tags: self.pipeline.want_tags,
            stream: core::mem::take(&mut self.pipeline.stream),
            source: Source::Playing(self.movie.clone()),
            index: missing.then_some(index),
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            audio,
            revision: self.revision,
        });
        match sys.video(&mut request) {
            ThumbnailRequest::Ready(reply) => {
                self.accept(reply)?;
                Ok(visual
                    && self
                        .picture
                        .as_ref()
                        .is_none_or(|frame| frame.index != index)
                    || self.refill().0.is_some())
            }
            ThumbnailRequest::Pending(ticket) => {
                self.pipeline.ticket = Some(ticket);
                Ok(true)
            }
            ThumbnailRequest::Busy => {
                if let Some(job) = request {
                    self.pipeline.stream = job.stream;
                }
                Ok(true)
            }
        }
    }

    fn accept(&mut self, response: Option<DecodeReply>) -> Result<(), Error> {
        let reply = response.ok_or(Error::Frame)?;
        // A seek within this file cannot invalidate its embedded tags.
        if let Some(tags) = reply.tags {
            self.pipeline.want_tags = false;
            self.pipeline.tags = Some(tags);
        }
        // A drag can supersede a pending seek. Retain the reference pictures,
        // but do not present a stale result or abort a newer valid seek.
        if reply.revision == self.revision {
            if let Some(picture) = reply.result? {
                self.picture = Some(picture);
                self.pipeline.revision = reply.revision;
                self.pipeline.waiting = false;
            }
            self.pipeline.waiting |= self.refill().1;
            if self.movie.audio_only.is_some()
                || self
                    .picture
                    .as_ref()
                    .is_some_and(|p| p.index == self.movie.at(self.position))
            {
                self.pipeline.waiting = self.refill().1;
            }
            self.pipeline.stream = reply.stream;
        } else if reply.result.is_ok() {
            self.pipeline.stream = reply.stream;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::NullSystem;
    use alloc::borrow::Cow;

    #[test]
    fn retiring_a_seek_drops_an_old_picture_and_keeps_the_clock_frozen() {
        struct Delayed(Option<DecodeReply>, bool);
        impl ThumbnailTicket<DecodeReply> for Delayed {
            fn poll(&mut self) -> Poll<Option<DecodeReply>> {
                if core::mem::replace(&mut self.1, false) {
                    return Poll::Pending;
                }
                Poll::Ready(self.0.take())
            }
        }
        let movie = Movie::parse(Cow::Borrowed(super::super::avi::DEMO)).unwrap();
        let mut p = Player::new(movie);
        let job = DecodeJob {
            tags: false,
            stream: Stream::default(),
            source: Source::Playing(p.movie.clone()),
            index: Some(0),
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            audio: None,
            revision: 0,
        };
        p.pipeline.ticket = Some(Box::new(Delayed(Some(job.run()), true)));
        p.tick(1., false);
        p.seek(2.);
        assert!(p.service(&mut NullSystem).unwrap());
        p.tick(30., false);
        assert_eq!(p.position, 2.);
        assert!(!p.service(&mut NullSystem).unwrap());
        assert_eq!(p.picture.as_ref().unwrap().index, 24);
        p.tick(30.5, false);
        assert_eq!(p.position, 2.5);
    }
}
