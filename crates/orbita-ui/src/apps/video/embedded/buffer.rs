//! Streaming state belongs to one visible surface. While the next group
//! of segments is being indexed, the active decoder keeps its references,
//! PCM ring and playback clock. Replacing a future index does not seek the
//! active movie or restart audio.
mod media;
use super::{Embedded, Movie, Player};
use crate::apps::video::hls::Prefix;
use alloc::{sync::Arc, vec::Vec};

/// A continuous group in a single rendition. An index owns immutable
/// references to encoded frames, not a second decoder or pixel buffers.
struct Span {
    at: f64,
    movie: Movie,
}

#[derive(Default)]
pub(super) struct Buffer {
    pub(super) advertised: Option<f64>,
    spans: Vec<Span>,
    current: usize,
    pub(super) repeat: bool,
    live: bool,
    pub(super) waiting: Option<(f64, bool)>,
}

impl Buffer {
    pub(super) fn origin(&self) -> f64 {
        self.spans.get(self.current).map_or(0., |s| s.at)
    }
}

impl Embedded {
    /// The final index supplies the precise end timestamp. Direct files
    /// and single-part movies need no timeline allocation.
    pub(crate) fn initial(index: Prefix, seconds: f64, last: bool) -> Self {
        let mut clip = Self::from_movie(index.0);
        if !last {
            clip.buffer.advertised = Some(seconds);
            clip.buffer.spans.push(Span {
                at: 0.,
                movie: clip.player.movie.clone(),
            });
        }
        clip
    }

    /// Stage a newly validated prefix without interrupting the active
    /// decoder. Only the last rendition's running index is extended.
    pub(crate) fn extend(&mut self, index: Prefix, last: bool) -> bool {
        let new = index.0;
        let Some(span) = self.buffer.spans.last_mut() else {
            return false;
        };
        let old = &span.movie;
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
        span.movie = new;
        self.accepted(last);
        true
    }

    /// Only admit complete, independent AVC groups whose measured clocks
    /// agree with the aligned playlists. AVC indexing requires an initial
    /// IDR. Each group retains its own SPS, PPS, AAC config and timestamp base.
    pub(crate) fn switch_rendition(
        &mut self,
        index: Prefix,
        boundary: f64,
        length: f64,
        last: bool,
    ) -> bool {
        let movie = index.0;
        let end = self.buffered();
        if !self.loading()
            || self.buffer.spans.len() >= 3
            || self.player.movie.codec() != "H.264"
            || movie.codec() != "H.264"
            || movie.has_audio() != self.has_audio()
            || (boundary - end).abs() > 0.080
            || (length - movie.duration()).abs() > 0.080
        {
            return false;
        }
        self.buffer.spans.push(Span { at: end, movie });
        self.accepted(last);
        true
    }

    /// Commit a complete manually selected rendition in one step.
    /// Preserve control state and retire any old audio binding before
    /// installing a decoder with a different reference chain.
    pub(crate) fn replace_rendition(&mut self, next: Prefix) -> bool {
        let movie = next.0;
        if self.loading()
            || self.audio_only()
            || self.player.movie.codec() != movie.codec()
            || self.has_audio() != movie.has_audio()
            || (self.duration() - movie.duration()).abs() > 0.080
        {
            return false;
        }
        let at = self.position();
        let repeat = self.buffer.repeat;
        let mut player = Player::new(movie);
        player.playing = self.playing();
        player.speed = self.player.speed;
        player.preserve_pitch = self.player.preserve_pitch;
        player.seek(at);
        self.freeze();
        self.break_frame_sequence();
        self.buffer = Buffer {
            repeat,
            ..Buffer::default()
        };
        self.player = player;
        true
    }

    fn accepted(&mut self, last: bool) {
        if last {
            self.buffer.advertised = None;
        }
        if let Some((target, resume)) = self.buffer.waiting {
            if last || target < self.buffered() {
                self.jump(target, resume);
            }
        } else if !self.playing() {
            self.jump(self.position(), false);
        }
    }

    /// First available timestamp after removal of older MediaSource frames.
    pub(in crate::apps) fn buffered_start(&self) -> f64 {
        self.buffer.spans.first().map_or(0., |span| span.at)
    }

    /// End of the last verified span. Incomplete HTTP responses never
    /// count towards the playable range.
    pub fn buffered(&self) -> f64 {
        self.buffer.spans.last().map_or_else(
            || self.player.movie.duration(),
            |s| s.at + s.movie.duration(),
        )
    }

    /// The playback clock is at a network boundary or waiting for seek data.
    pub fn buffering(&self) -> bool {
        self.buffer.waiting.is_some()
    }

    /// True only while a rolling, independently decodable stream is active.
    pub(crate) fn live(&self) -> bool {
        self.buffer.live
    }

    /// More segments are being loaded for this element.
    pub fn loading(&self) -> bool {
        self.buffer.advertised.is_some()
    }

    /// Remove fully consumed groups, keeping one group behind the
    /// playhead for small backwards seeks. Together with the next two
    /// this gives a hard bound of four one-MiB encoded groups.
    pub(crate) fn live_room(&mut self) -> bool {
        if !self.live() {
            return false;
        }
        while self.buffer.current > 1 {
            self.buffer.spans.remove(0);
            self.buffer.current -= 1;
            let offset = self.buffer.spans[0].at;
            for span in &mut self.buffer.spans {
                span.at -= offset;
            }
            if let Some((time, _)) = &mut self.buffer.waiting {
                *time = (*time - offset).max(0.);
            }
        }
        self.buffer.spans.len() < 4
    }

    pub(crate) fn begin_live(group: Prefix, duration: f64) -> Option<Self> {
        if group.0.codec() != "H.264" || (group.0.duration() - duration).abs() > 0.080 {
            return None;
        }
        let mut clip = Self::initial(group, 0., false);
        clip.buffer.live = true;
        clip.play();
        Some(clip)
    }

    pub(crate) fn continue_live(&mut self, group: Prefix, duration: f64, resync: bool) -> bool {
        let movie = group.0;
        if movie.codec() != "H.264"
            || movie.has_audio() != self.has_audio()
            || (movie.duration() - duration).abs() > 0.080
            || !self.live_room()
        {
            return false;
        }
        if resync {
            self.freeze();
            self.break_frame_sequence();
            let mut player = Player::new(movie.clone());
            player.speed = self.player.speed;
            player.preserve_pitch = self.player.preserve_pitch;
            player.playing = self.playing();
            self.player = player;
            self.buffer.spans.clear();
            self.buffer.current = 0;
            self.buffer.waiting = None;
        }
        let at = if self.buffer.spans.is_empty() {
            0.
        } else {
            self.buffered()
        };
        self.buffer.spans.push(Span { at, movie });
        self.accepted(false);
        true
    }

    pub(crate) fn finish_live(&mut self) {
        self.buffer.live = false;
        self.accepted(true);
    }

    fn install(&mut self, target: f64) {
        let next = self
            .buffer
            .spans
            .partition_point(|s| s.at <= target)
            .saturating_sub(1);
        let Some(span) = self.buffer.spans.get(next) else {
            return;
        };
        if Arc::ptr_eq(&span.movie.data, &self.player.movie.data) {
            return;
        }
        let mut updated = Player::new(span.movie.clone());
        if next == self.buffer.current {
            updated.picture = self.player.picture.take();
        }
        updated.speed = self.player.speed;
        updated.preserve_pitch = self.player.preserve_pitch;
        self.buffer.current = next;
        self.player = updated;
    }

    pub(super) fn jump(&mut self, seconds: f64, resume: bool) {
        let start = self.buffered_start();
        let target = seconds.clamp(start, self.duration());
        self.freeze();
        self.break_frame_sequence();
        if target >= self.buffered() && self.loading() {
            // A seek to the right edge of a full live window must free
            // old groups even when the last painted frame was in group 0.
            if self.live() {
                self.install(self.buffered());
            }
            self.buffer.waiting = Some((target, resume));
            self.player.playing = false;
            return;
        }
        self.buffer.waiting = None;
        self.install(target);
        self.player.playing = resume;
        self.player.seek(target - self.buffer.origin());
    }

    pub(super) fn advance(&mut self, now: f64) {
        if self.buffering() {
            return;
        }
        let before = self.player.playing;
        let complete = !self.loading()
            && self.buffer.spans.len() <= 1
            && self.buffer.origin() + self.player.movie.duration() == self.buffered();
        self.player.repeat = self.buffer.repeat && complete;
        let revision = self.player.revision;
        let clock = self.position()
            + self
                .player
                .last
                .map_or(0., |t| (now - t).max(0.) * self.rate());
        self.player.tick(now, false);
        if self.player.revision != revision {
            self.binding = None;
            if self.player.repeat {
                self.break_frame_sequence();
            }
        }
        if before && !self.player.playing && !complete {
            let end = self.buffered();
            if self.loading() && self.position() >= end {
                // If delivery stalled, keep the first frame we have yet to play.
                self.jump(end, true);
            } else if clock >= end && self.buffer.repeat && !self.loading() {
                self.jump(clock % end, true);
            } else {
                self.jump(clock.min(end), true);
            }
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

    fn alternate() -> Prefix {
        let init = include_bytes!("../fixtures/hls/compact-init.mp4").to_vec();
        let segment = include_bytes!("../fixtures/hls/compact1.m4s").to_vec();
        Prefix::read(&[Arc::new(init), Arc::new(segment)], true)
            .expect("independently decodable second segment")
    }

    #[test]
    fn hls_live_bounded_timeline_retains_one_previous_group_and_recovers_at_the_edge() {
        let mut clip = Embedded::begin_live(alternate(), 1.).unwrap();
        clip.set_volume(63);
        clip.set_preserves_pitch(false);
        clip.set_muted(false);
        assert!(clip.set_rate(1.5));
        for _ in 0..3 {
            assert!(clip.continue_live(alternate(), 1., false));
        }
        assert!(!clip.live_room());
        assert!(!clip.continue_live(alternate(), 1., false));
        assert_eq!(clip.buffered(), 4.);
        clip.seek(clip.duration());
        assert!(clip.live_room() && clip.buffering() && clip.playing());
        assert_eq!(clip.buffered(), 2.);
        assert_eq!(clip.position(), 2.);
        assert!(clip.continue_live(alternate(), 1., false));
        assert!(!clip.buffering() && clip.playing());
        assert_eq!(clip.position(), 2.);
        for _ in 0..16 {
            clip.seek(clip.duration() - 0.35);
            assert!(clip.continue_live(alternate(), 1., false));
            assert_eq!(clip.buffer.spans.len(), 3);
            assert!((clip.position() - 1.65).abs() < 1e-8);
            assert!(!clip.buffering() && clip.playing());
        }
        clip.seek(clip.duration());
        clip.pause();
        clip.play();
        assert!(clip.buffering());
        assert!(clip.continue_live(alternate(), 1., true));
        assert_eq!(clip.position(), 0.);
        assert_eq!(clip.buffered(), 1.);
        assert_eq!(clip.rate(), 1.5);
        assert_eq!(clip.volume(), 63);
        assert!(!clip.preserves_pitch());
        assert!(!clip.buffering() && clip.playing() && !clip.muted());
        clip.finish_live();
        assert!(!clip.live() && !clip.loading());
        clip.advance(1.);
        clip.advance(2.);
        assert!(!clip.playing() && !clip.live_room());
    }

    #[test]
    fn independent_rendition_uses_a_local_pcm_cursor_and_a_global_seek_clock() {
        let (mut clip, _) = clips(true);
        clip.set_volume(57);
        clip.set_muted(false);
        clip.set_loop(true);
        clip.play();
        clip.advance(0.);
        clip.advance(0.25);
        let mut previous = clip.player.movie.track(clip.player.position, 1.).unwrap();
        clip.binding = Some(previous.attach(clip.volume()));
        assert!(!clip.switch_rendition(alternate(), 0.4, 1., true));
        assert!(!clip.switch_rendition(alternate(), 1., 0.75, true));
        assert!(clip.switch_rendition(alternate(), 1., 1., true));
        assert_eq!(clip.size(), (96, 64));
        assert_eq!(clip.position(), 0.25);
        assert!(previous.live());
        assert_eq!(clip.duration(), 2.);
        clip.advance(1.25);
        assert!(!previous.live());
        assert_eq!(clip.size(), (72, 48));
        assert_eq!(clip.position(), 1.25);
        assert_eq!(clip.player.position, 0.25);
        assert!(!clip.muted() && clip.playing());
        assert_eq!(clip.volume(), 57);
        let p = &mut clip.player;
        p.pipeline.sound = true;
        for _ in 0..40 {
            if !p.service(&mut crate::system::NullSystem).unwrap() {
                break;
            }
        }
        assert!(!p.pipeline.waiting && p.picture.is_some());
        let mut next = p.movie.track(p.position, 1.).unwrap();
        assert!((0..512).any(|_| next.next_sample().unwrap()[0].unsigned_abs() > 15));
        clip.advance(2.);
        clip.advance(2.875);
        assert_eq!(clip.position(), 0.125);
        assert_eq!(clip.size(), (96, 64));
        assert!(clip.playing());
        clip.set_loop(false);
        clip.seek(1.875);
        clip.advance(3.);
        clip.advance(4.);
        assert!(!clip.playing());
        assert_eq!(clip.position(), 2.);
        clip.play();
        assert_eq!(clip.position(), 0.);
        assert_eq!(clip.size(), (96, 64));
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
