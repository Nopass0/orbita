//! A player for bytes already fetched by a separate, permission-aware caller.
//! An attached surface may enqueue decode work and a revocable mixer stream.
//! It never receives a path or requests access to a file or network.
mod buffer;
#[cfg(feature = "web-timing")]
mod probe;
use super::{Movie, Player};
use crate::{
    apps::{AppCx, Request},
    color::Color,
    geom::Rect,
    ui::Ui,
};
use alloc::vec::Vec;

pub(super) const MAX_INLINE: usize = 4 * 1024 * 1024;

/// Muted, paused-by-default video surface for the browser or a native view.
/// Keep each instance paired with a distinct stream ID for damage tracking.
pub struct Embedded {
    player: Player,
    buffer: buffer::Buffer,
    muted: bool,
    poster: bool,
    volume: u8,
    binding: Option<super::pcm::Binding>,
    submitted: Option<Submission>,
    #[cfg(feature = "web-timing")]
    probe: probe::Probe,
}

// Keep track of pictures submitted to the software compositor, not clock
// advances. A paused redraw, a stale decoder reply and a move into PiP
// must not increase the browser's presentedFrames counter.
struct Submission {
    image: usize,
    count: u32,
    // Ordinals are comparable only within a continuous decode sequence.
    index: Option<u32>,
    dropped: u32,
    at_ms: u64,
    pts_us: u64,
}

impl Embedded {
    /// Take ownership of at most four MiB of encoded video without copying it.
    /// The first compressed frame is decoded lazily at the first draw.
    pub fn parse(bytes: Vec<u8>) -> Option<Self> {
        Some(Self::from_movie(super::hls::Prefix::complete(bytes)?.0))
    }

    fn from_movie(movie: Movie) -> Self {
        Self::from_player(Player::new(movie))
    }

    /// Attaching a prefetched image does not submit a frame. The first
    /// visible draw owns that event and its presentation timestamp.
    pub(in crate::apps) fn from_preview(reply: super::DecodeReply) -> Option<Self> {
        Some(Self::from_player(reply.into_preview()?))
    }

    #[cfg(test)]
    pub(in crate::apps) fn has_picture(&self) -> bool {
        self.player.picture.is_some()
    }

    fn from_player(mut player: Player) -> Self {
        player.playing = false;
        Self {
            player,
            buffer: buffer::Buffer::default(),
            muted: true,
            poster: true,
            volume: 100,
            binding: None,
            submitted: None,
            #[cfg(feature = "web-timing")]
            probe: probe::Probe::default(),
        }
    }

    /// A standalone recording has no frames to export or scale.
    pub fn audio_only(&self) -> bool {
        self.player.movie.audio_only.is_some()
    }

    /// Natural size of the viewport, including a compact audio transport.
    pub fn size(&self) -> (usize, usize) {
        if self.audio_only() {
            (336, 76)
        } else {
            (self.player.movie.width, self.player.movie.height)
        }
    }

    /// Playback state. No sound or file operations are initiated here.
    pub fn playing(&self) -> bool {
        self.buffer
            .waiting
            .map_or(self.player.playing, |(_, resume)| resume)
    }

    /// Start or resume at the next draw, replaying from zero at the end.
    pub fn play(&mut self) {
        #[cfg(feature = "web-timing")]
        if !self.playing() {
            self.probe.begin();
        }
        self.poster = false;
        if let Some((_, resume)) = &mut self.buffer.waiting {
            *resume = true;
        } else if !self.playing() {
            if self.player.position >= self.player.movie.duration() {
                let at = self.position();
                let start = if !self.loading() && at >= self.duration() {
                    0.
                } else {
                    at
                };
                self.jump(start, true);
                return;
            }
            self.player.toggle();
            self.freeze();
        }
    }

    /// Pause without discarding the decoded picture.
    pub fn pause(&mut self) {
        #[cfg(feature = "web-timing")]
        self.probe.split();
        if let Some((_, resume)) = &mut self.buffer.waiting {
            *resume = false;
        }
        self.player.playing = false;
        self.freeze();
    }

    /// Forget the last clock sample while the surface is hidden. A resumed
    /// draw stays at the previous position until the next visible frame.
    pub fn freeze(&mut self) {
        self.player.last = None;
        self.binding = None;
    }

    /// Current source clock multiplier. Audio and video use the same rate.
    pub fn rate(&self) -> f64 {
        super::SPEEDS[self.player.speed]
    }

    /// A rate change invalidates the old resampler even if a seek is pending.
    pub fn set_rate(&mut self, rate: f64) -> bool {
        let Some(speed) = super::SPEEDS.iter().position(|&s| s == rate) else {
            return false;
        };
        if speed != self.player.speed {
            self.freeze();
            self.player.speed = speed;
        }
        true
    }

    /// Whether playback at a different speed should retain the source pitch.
    pub(in crate::apps) fn preserves_pitch(&self) -> bool {
        self.player.preserve_pitch
    }

    /// Replace the audio cursor on the next draw, without seeking the video.
    pub(in crate::apps) fn set_preserves_pitch(&mut self, value: bool) {
        if self.player.preserve_pitch != value {
            self.player.preserve_pitch = value;
            self.binding = None;
        }
    }

    /// Loop only at the real end, never at the edge of a partial HLS index.
    pub fn set_loop(&mut self, yes: bool) {
        self.buffer.repeat = yes;
    }

    /// Jump within the clip, in seconds. Ignore non-finite arguments.
    pub fn seek(&mut self, seconds: f64) {
        if seconds.is_finite() {
            self.poster = false;
            self.jump(seconds, self.playing());
        }
    }

    /// Duration of the current source in seconds.
    pub fn duration(&self) -> f64 {
        self.buffer.advertised.unwrap_or(0.).max(self.buffered())
    }

    /// Position of the presentation clock in seconds.
    pub fn position(&self) -> f64 {
        self.buffer
            .waiting
            .map_or(self.buffer.origin() + self.player.position, |(time, _)| {
                time
            })
    }

    /// The container has a supported and usable audio stream.
    pub fn has_audio(&self) -> bool {
        self.player.movie.has_audio()
    }

    /// A video poster is available only before the first play or seek.
    pub(crate) fn shows_poster(&self) -> bool {
        self.poster && !self.audio_only()
    }

    /// Whether audio is disabled for this surface. Initially true.
    pub fn muted(&self) -> bool {
        self.muted
    }

    /// Change muting without changing the stored per-element volume.
    /// The mixer receives no stream before playback and unmuting.
    pub fn set_muted(&mut self, yes: bool) {
        self.muted = yes;
        if yes {
            self.binding = None;
        }
    }

    /// Per-element gain in percent, before browser and master volume.
    pub fn volume(&self) -> u8 {
        self.volume
    }

    /// Update the active stream without substituting another PCM cursor.
    pub fn set_volume(&mut self, percent: u8) {
        self.volume = percent.min(100);
        if let Some(b) = &self.binding {
            b.volume(self.volume);
        }
    }

    /// Hidden-window mixer requests must originate from this precise
    /// decoder binding. Replays after a seek or navigation are stale.
    pub(crate) fn owns_sound(&self, track: &super::AudioTrack) -> bool {
        self.binding.as_ref().is_some_and(|b| b.owns(track))
    }

    /// Number, submission time and media timestamp of the last visible frame.
    pub(in crate::apps) fn presented_frame(&self) -> Option<(u32, u64, u64)> {
        self.submitted
            .as_ref()
            .map(|s| (s.count, s.at_ms, s.pts_us))
    }

    /// Counts for the current source, independent of JS callback frequency.
    pub(in crate::apps) fn playback_quality(&self) -> (u32, u32) {
        self.submitted
            .as_ref()
            .map_or((0, 0), |s| (s.count, s.dropped))
    }

    /// Playback, wait and failure flags, submission count and the best
    /// continuous presentation run on this surface, including both clocks.
    #[cfg(feature = "web-timing")]
    pub(in crate::apps) fn decoder_sample(&self) -> [u32; 8] {
        let [run, media_ms, wall_ms] = self.probe.sample();
        [
            u32::from(self.probe.started),
            u32::from(self.playing()),
            u32::from(self.buffering() || self.player.pipeline.waiting),
            u32::from(self.probe.failed),
            self.playback_quality().0,
            run,
            media_ms,
            wall_ms,
        ]
    }

    // Seeking, looping or replacing a decoder changes which ordinal is due
    // next. Keep the source totals, but never bill a seek as missed frames.
    fn break_frame_sequence(&mut self) {
        #[cfg(feature = "web-timing")]
        self.probe.split();
        if let Some(frame) = &mut self.submitted {
            frame.index = None;
        }
    }

    fn present(&mut self, ui: &mut Ui, scope: u64, r: Rect) {
        self.player.draw(ui, scope, r, false);
        let Some(picture) = &self.player.picture else {
            return;
        };
        let pts = self.buffer.origin() + self.player.movie.time(picture.index);
        let pts_us = (pts * 1_000_000. + 0.5) as u64;
        let index = picture.index as u32;
        let (count, dropped) = if let Some(frame) = &mut self.submitted {
            if frame.image == picture.identity && frame.pts_us == pts_us {
                // A same-frame seek can complete without a new image. Do
                // not re-arm a stale thumbnail awaiting an async decoder.
                if frame.index.is_none()
                    && self.buffer.waiting.is_none()
                    && self.player.movie.at(self.player.position) == picture.index
                {
                    frame.index = Some(index);
                }
                return;
            }
            let missed = frame
                .index
                .map_or(0, |last| index.saturating_sub(last).saturating_sub(1));
            (
                frame.count.saturating_add(1),
                frame.dropped.saturating_add(missed),
            )
        } else {
            (1, 0)
        };
        let at_ms = (ui.now * 1000.) as u64;
        #[cfg(feature = "web-timing")]
        self.probe.submitted(self.player.playing, at_ms, pts_us);
        self.submitted = Some(Submission {
            image: picture.identity,
            count,
            index: Some(index),
            dropped,
            at_ms,
            pts_us,
        });
    }

    /// Draw in the browser, advancing the codec on a worker when available.
    /// False signals a damaged frame. The mixer receives a revocable audio
    /// cursor only when an explicit action has enabled sound. Call
    /// [Self::freeze] when a tab or element leaves the visible document.
    pub fn draw_attached(&mut self, cx: &mut AppCx, scope: u64, r: Rect) -> bool {
        if r.is_empty() || r.intersect(&cx.ui.screen()).is_empty() {
            self.freeze();
            return true;
        }
        self.advance(cx.ui.now);
        self.player.pipeline.sound =
            !self.muted && self.player.playing && self.has_audio() && cx.settings.mixer.pcm;
        match self.player.service(cx.sys) {
            Ok(true) => cx.ui.anims.mark_active(),
            Ok(false) => {}
            Err(_) => {
                #[cfg(feature = "web-timing")]
                {
                    self.probe.failed = true;
                }
                self.pause();
                return false;
            }
        }
        #[cfg(feature = "web-timing")]
        let before = self.presented_frame();
        self.present(cx.ui, scope, r);
        #[cfg(feature = "web-timing")]
        if !self.audio_only()
            && let Some((frames, _, pts_us)) = self.presented_frame()
            && self.presented_frame() != before
        {
            cx.sys.web_video(scope, frames, pts_us, self.playback_quality().1);
        }
        if self.buffering() || self.player.pipeline.waiting {
            cx.ui.activity(r.center_box(24., 24.), Color::WHITE);
        }
        if !self.player.pipeline.sound || self.player.pipeline.waiting || !self.has_audio() {
            self.binding = None;
        } else if self.binding.as_ref().is_none_or(|b| !b.live()) {
            if let Some(mut track) = self.player.movie.playback_track(
                self.player.position,
                self.rate(),
                self.preserves_pitch(),
            ) {
                self.binding = Some(track.attach(self.volume));
                cx.requests.push(Request::VideoAudio {
                    owner: cx.wid,
                    track: Some(track),
                });
            }
        }
        true
    }

    /// Fit silently into the supplied rectangle, preserving aspect ratio. Returns
    /// false on decode failure, without substituting a previously valid frame.
    pub fn draw(&mut self, ui: &mut Ui, scope: u64, r: Rect) -> bool {
        if r.is_empty() || r.intersect(&ui.screen()).is_empty() {
            self.freeze();
            return true;
        }
        self.binding = None;
        self.advance(ui.now);
        if self.player.decode().is_err() {
            #[cfg(feature = "web-timing")]
            {
                self.probe.failed = true;
            }
            self.pause();
            return false;
        }
        if self.buffering() || self.player.pipeline.waiting {
            ui.anims.mark_active();
        }
        self.present(ui, scope, r);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::FrameInput;

    #[test]
    fn first_vp8_submission_keeps_the_primed_cursor_and_clock() {
        use super::super::{DecodeReply, hls::Prefix};
        let bytes = include_bytes!("fixtures/chart-vp8.webm");
        let prefix = Prefix::complete(bytes.to_vec()).unwrap();
        let reply = DecodeReply::prime_preview(&prefix).unwrap();
        let mut clip = Embedded::from_preview(*reply).unwrap();
        let mut reference = Embedded::parse(bytes.to_vec()).unwrap();
        let mut ui = Ui::new();
        assert!(clip.has_picture() && !reference.has_picture());
        assert_eq!(clip.presented_frame(), None);
        let mut draw = |clip: &mut Embedded, time| {
            ui.begin(&FrameInput {
                width: 200,
                height: 140,
                scale: 1.,
                time,
                ..Default::default()
            });
            assert!(clip.draw(&mut ui, 11, Rect::new(0., 0., 180., 120.)));
            ui.end();
        };
        for t in [1., 1.5, 2.] {
            draw(&mut clip, t);
        }
        assert_eq!(clip.presented_frame(), Some((1, 1000, 0)));
        assert_eq!(clip.position(), 0.);
        for i in 0..3 {
            let pos = reference.player.movie.time(i);
            clip.seek(pos);
            reference.seek(pos);
            draw(&mut clip, 3. + pos);
            draw(&mut reference, 3. + pos);
            let a = clip.player.picture.as_ref().unwrap();
            let b = reference.player.picture.as_ref().unwrap();
            assert_eq!((a.index, b.index), (i, i));
            assert_eq!(a.image.encode_png().unwrap(), b.image.encode_png().unwrap());
        }
        let vp9 = Prefix::complete(include_bytes!("fixtures/chart-vp9.webm").to_vec()).unwrap();
        assert!(DecodeReply::prime_preview(&vp9).is_none());
    }

    #[test]
    fn paused_then_plays_skips_hidden_time_and_restarts_at_end() {
        let mut clip = Embedded::parse(super::super::avi::DEMO.to_vec()).unwrap();
        let mut ui = Ui::new();
        let mut draw = |clip: &mut Embedded, time| {
            ui.begin(&FrameInput {
                width: 800,
                height: 600,
                scale: 1.,
                time,
                ..Default::default()
            });
            assert!(clip.draw(&mut ui, 13, Rect::new(0., 0., 400., 260.)));
            ui.end();
            assert_eq!(
                ui.p.frame()
                    .previews
                    .iter()
                    .filter(|p| p.stream.is_some())
                    .count(),
                1
            );
        };
        assert_eq!(clip.size(), (192, 108));
        assert!(!clip.playing());
        assert_eq!(clip.presented_frame(), None);
        draw(&mut clip, 1.);
        draw(&mut clip, 3.);
        assert_eq!(clip.presented_frame(), Some((1, 1000, 0)));
        assert_eq!(clip.position(), 0.);
        clip.play();
        draw(&mut clip, 4.);
        draw(&mut clip, 5.);
        assert_eq!(clip.position(), 1.);
        clip.freeze();
        draw(&mut clip, 45.);
        assert_eq!(clip.presented_frame(), Some((2, 5000, 1_000_000)));
        assert_eq!(clip.position(), 1.);
        clip.seek(f64::NAN);
        assert_eq!(clip.position(), 1.);
        clip.seek(90.);
        assert_eq!(clip.position(), clip.duration());
        assert!(!clip.playing());
        clip.play();
        draw(&mut clip, 46.);
        assert_eq!(clip.position(), 0.);
        clip.pause();
        draw(&mut clip, 48.);
        assert_eq!(clip.presented_frame(), Some((3, 46000, 0)));
        assert_eq!(clip.position(), 0.);
    }

    #[test]
    fn quality_counts_unsubmitted_frames_but_not_seeks_or_loops() {
        let mut clip = Embedded::parse(super::super::avi::DEMO.to_vec()).unwrap();
        let mut ui = Ui::new();
        let mut show = |clip: &mut Embedded, time| {
            ui.begin(&FrameInput {
                width: 640,
                height: 480,
                scale: 1.,
                time,
                ..Default::default()
            });
            assert!(clip.draw(&mut ui, 13, Rect::new(0., 0., 384., 216.)));
            ui.end();
        };
        let one_second = clip.player.movie.at(1.) as u32;
        assert!(one_second > 1);
        assert_eq!(clip.playback_quality(), (0, 0));
        show(&mut clip, 1.);
        clip.seek(0.);
        clip.play();
        show(&mut clip, 2.);
        assert_eq!(clip.playback_quality(), (1, 0));
        show(&mut clip, 3.);
        let missed = one_second - 1;
        assert_eq!(clip.playback_quality(), (2, missed));
        clip.pause();
        clip.seek(0.);
        show(&mut clip, 4.);
        clip.seek(1.);
        show(&mut clip, 5.);
        show(&mut clip, 6.);
        assert_eq!(clip.playback_quality(), (4, missed));
        clip.seek(0.);
        clip.set_loop(true);
        clip.play();
        show(&mut clip, 7.);
        let after_loop = 7. + clip.duration() + 1.;
        show(&mut clip, after_loop);
        assert_eq!(clip.playback_quality(), (6, missed));
        clip.freeze();
        show(&mut clip, after_loop + 60.);
        assert_eq!(clip.playback_quality(), (6, missed));
    }

    #[cfg(feature = "web-timing")]
    #[test]
    fn only_played_video_with_advancing_submissions_produces_motion_evidence() {
        let mut clip = Embedded::parse(include_bytes!("fixtures/chart-vp8.webm").to_vec()).unwrap();
        let mut ui = Ui::new();
        let mut show = |clip: &mut Embedded, time| {
            ui.begin(&FrameInput {
                width: 640,
                height: 480,
                scale: 1.,
                time,
                ..Default::default()
            });
            assert!(clip.draw(&mut ui, 13, Rect::new(0., 0., 384., 216.)));
            ui.end();
        };
        show(&mut clip, 1.);
        show(&mut clip, 1.2);
        assert_eq!(clip.decoder_sample(), [0, 0, 0, 0, 1, 0, 0, 0]);
        clip.play();
        for i in 0..6 {
            show(&mut clip, 2. + f64::from(i) * 0.15);
        }
        let [started, _, _, failed, total, run, media, wall] = clip.decoder_sample();
        assert!(started == 1 && failed == 0 && total > run && run >= 3);
        assert!(media >= 100 && wall >= 100);
        clip.pause();
        clip.seek(0.);
        show(&mut clip, 4.);
        assert_eq!(&clip.decoder_sample()[5..], &[run, media, wall]);
    }

    #[test]
    fn malformed_and_large_input_rejected_before_drawing() {
        assert!(Embedded::parse(alloc::vec![0; MAX_INLINE + 1]).is_none());
        assert!(Embedded::parse(b"RIFF".to_vec()).is_none());
    }
}
