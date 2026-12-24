//! Streaming state belongs to one visible surface. While the next group
//! of segments is being indexed, the active decoder keeps its references,
//! PCM ring and playback clock. Replacing a future index does not seek the
//! active movie or restart audio.
use super::{Embedded, Movie, Player};
use crate::apps::video::hls::Prefix;
use alloc::boxed::Box;

#[derive(Default)]
pub(super) struct Buffer {
    pub(super) advertised: Option<f64>,
    successor: Option<Box<Movie>>,
    pub(super) repeat: bool,
    pub(super) waiting: Option<(f64, bool)>,
}

impl Embedded {
    /// First independently valid prefix. Keep the advertised total on the
    /// timeline until the final index supplies the precise end timestamp.
    pub(crate) fn initial(index: Prefix, seconds: f64, last: bool) -> Self {
        let mut clip = Self::from_movie(index.0);
        clip.buffer.advertised = (!last).then_some(seconds);
        clip
    }

    /// Stage a newly validated prefix. Never let a future frame replace
    /// the image, audio or user controls currently in use.
    pub(crate) fn extend(&mut self, index: Prefix, last: bool) -> bool {
        let new = index.0;
        let old = self
            .buffer
            .successor
            .as_deref()
            .unwrap_or(&self.player.movie);
        if self.buffer.advertised.is_none()
            || new.frames.len() <= old.frames.len()
            || new.duration() <= old.duration()
            || new.width != old.width
            || new.height != old.height
            || new.codec() != old.codec()
            || old.has_audio() && !new.has_audio()
        {
            return false;
        }
        self.buffer.successor = Some(Box::new(new));
        if last {
            self.buffer.advertised = None;
        }
        if let Some((target, resume)) = self.buffer.waiting {
            if last || target < self.buffered() {
                self.jump(target, resume);
            }
        } else if !self.playing() {
            self.install();
        }
        true
    }

    /// End of the playable prefix, in seconds. Holds at the end of an
    /// incomplete HTTP response never count as a buffered segment.
    pub fn buffered(&self) -> f64 {
        self.buffer
            .successor
            .as_deref()
            .unwrap_or(&self.player.movie)
            .duration()
    }

    /// The playback clock is at a network boundary or waiting for seek data.
    pub fn buffering(&self) -> bool {
        self.buffer.waiting.is_some()
    }

    /// More segments are being loaded for this element.
    pub fn loading(&self) -> bool {
        self.buffer.advertised.is_some()
    }

    fn install(&mut self) {
        let Some(movie) = self.buffer.successor.take() else {
            return;
        };
        self.freeze();
        let mut updated = Player::new(*movie);
        updated.picture = self.player.picture.take();
        updated.playing = self.player.playing;
        updated.speed = self.player.speed;
        updated.seek(self.player.position);
        self.player = updated;
    }

    pub(super) fn jump(&mut self, seconds: f64, resume: bool) {
        let target = seconds.clamp(0., self.duration());
        self.freeze();
        if target >= self.buffered() && self.loading() {
            self.buffer.waiting = Some((target, resume));
            self.player.playing = false;
            return;
        }
        self.buffer.waiting = None;
        if target >= self.player.movie.duration() {
            self.install();
        }
        self.player.playing = resume;
        self.player.seek(target);
    }

    pub(super) fn advance(&mut self, now: f64) {
        if self.buffering() {
            return;
        }
        let before = self.player.playing;
        self.player.repeat =
            self.buffer.repeat && !self.loading() && self.buffer.successor.is_none();
        let revision = self.player.revision;
        self.player.tick(now, false);
        if self.player.revision != revision {
            self.binding = None;
        }
        if before && !self.player.playing && (self.loading() || self.buffer.successor.is_some()) {
            self.jump(self.player.position, true);
        }
    }
}

#[cfg(all(test, any(not(target_os = "uefi"), target_feature = "sse2")))]
mod tests {
    use super::*;
    use alloc::{sync::Arc, vec, vec::Vec};

    const I: &[u8] = include_bytes!("../fixtures/hls/init.mp4");
    const A: &[u8] = include_bytes!("../fixtures/hls/part0.m4s");
    const B: &[u8] = include_bytes!("../fixtures/hls/part1.m4s");
    const T: &[u8] = include_bytes!("../fixtures/hls/ts0.ts");
    const U: &[u8] = include_bytes!("../fixtures/hls/ts1.ts");

    fn clips(mapped: bool) -> (Embedded, Prefix) {
        let mut chunks = if mapped {
            vec![Arc::new(I.to_vec()), Arc::new(A.to_vec())]
        } else {
            vec![Arc::new(T.to_vec())]
        };
        let partial = Prefix::read(&chunks, mapped).expect("first playable group");
        let clip = Embedded::initial(partial, 2., false);
        chunks.push(Arc::new(if mapped { B } else { U }.to_vec()));
        (clip, Prefix::read(&chunks, mapped).unwrap())
    }

    #[test]
    fn completed_segment_plays_and_waits_without_resetting_the_clock() {
        for mapped in [false, true] {
            let (mut clip, next) = clips(mapped);
            assert!(clip.loading());
            assert!(clip.muted() && clip.has_audio() && !clip.playing());
            assert!((clip.buffered() - 1.).abs() < 0.001);
            assert!((clip.duration() - 2.).abs() < 0.001);
            for _ in 0..10 {
                clip.player.decode().unwrap();
                if !clip.player.pipeline.waiting {
                    break;
                }
            }
            assert!(clip.player.picture.is_some());
            clip.set_volume(31);
            clip.set_muted(false);
            clip.play();
            clip.advance(10.);
            clip.advance(10.35);
            assert!((clip.position() - 0.35).abs() < 1e-8);
            clip.advance(11.2);
            assert!(clip.playing() && clip.buffering());
            clip.advance(231.);
            assert_eq!(clip.position(), clip.buffered());
            assert!(clip.extend(next, true));
            assert!(!clip.loading() && !clip.buffering());
            assert!(clip.playing() && !clip.muted());
            assert_eq!(clip.volume(), 31);
            assert_eq!(clip.player.movie.at(clip.position()), 6);
            assert_eq!(clip.buffered(), clip.duration());
            clip.advance(240.);
            assert_eq!(clip.player.movie.at(clip.position()), 6);
            clip.advance(240.21);
            assert_eq!(clip.player.movie.at(clip.position()), 7);
            clip.advance(241.);
            assert!(!clip.playing() && !clip.buffering());
        }
    }

    #[test]
    fn seeking_ahead_respects_pause_and_a_newer_seek() {
        for mapped in [true, false] {
            for cancel in [true, false] {
                let (mut clip, next) = clips(mapped);
                clip.play();
                clip.seek(1.75);
                assert_eq!(clip.position(), 1.75);
                assert!(clip.buffering() && clip.playing());
                clip.pause();
                assert!(!clip.playing());
                if cancel {
                    clip.seek(0.25);
                    assert!(!clip.buffering());
                }
                assert!(clip.extend(next, true));
                assert!(!clip.buffering() && !clip.loading() && !clip.playing());
                assert_eq!(clip.position(), if cancel { 0.25 } else { 1.75 });
                assert_eq!(
                    clip.player.movie.at(clip.position()),
                    if cancel { 1 } else { 10 }
                );
            }
        }
    }

    #[test]
    fn future_index_does_not_reset_a_live_prefix_or_audio_cursor() {
        let (mut clip, next) = clips(true);
        clip.play();
        clip.advance(10.);
        clip.advance(10.5);
        let first = clip.player.movie.data.clone();
        assert!(clip.extend(next, true));
        assert!(Arc::ptr_eq(&first, &clip.player.movie.data));
        assert!(clip.playing() && !clip.loading());
        assert_eq!(clip.position(), 0.5);
        clip.advance(10.75);
        assert_eq!(clip.position(), 0.75);
        clip.seek(1.35);
        assert!(!Arc::ptr_eq(&first, &clip.player.movie.data));
        assert!(clip.playing());
    }

    #[test]
    fn malformed_segments_and_repeated_indexes_cannot_advance_a_timeline() {
        let (mut clip, next) = clips(false);
        let (other, _) = clips(false);
        assert!(!clip.extend(Prefix(other.player.movie), false));
        assert_eq!(clip.buffered(), 1.);
        assert!(clip.extend(next, true));
        assert!(!clip.loading());
        assert!(Prefix::read(&[Arc::new(Vec::new())], false).is_none());
        assert!(Prefix::read(&[Arc::new(T[..T.len() - 1].to_vec())], false).is_none());
        assert!(Prefix::read(&[Arc::new(I.to_vec())], true).is_none());
        assert!(Prefix::read(&[Arc::new(I.to_vec()), Arc::new(B.to_vec())], false).is_none());
    }

    #[test]
    fn rate_and_repeat_survive_a_prefix_change_without_repeating_an_incomplete_playlist() {
        let (mut clip, full) = clips(true);
        let edge = clip.buffered();
        assert!(!clip.set_rate(f64::NAN));
        assert!(!clip.set_rate(-1.));
        assert_eq!(clip.rate(), 1.);
        assert!(clip.set_rate(1.5));
        clip.set_loop(true);
        clip.play();
        clip.advance(0.);
        clip.advance(edge / 1.5 + 0.01);
        assert!(clip.buffering());
        assert!(clip.position() >= edge);
        assert!(clip.extend(full, true));
        assert!(!clip.buffering());
        assert_eq!(clip.rate(), 1.5);
        clip.advance(10.);
        clip.advance(10. + (clip.duration() - edge + 0.03) / 1.5);
        assert!((clip.position() - 0.03).abs() < 0.001);
        assert!(clip.playing());
        clip.set_loop(false);
        clip.advance(15.);
        assert!(!clip.playing());
    }
}
