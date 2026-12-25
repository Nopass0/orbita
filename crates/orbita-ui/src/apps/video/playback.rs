//! A borrowed transport snapshot for shell surfaces. No paths, file reads
//! or decoder handles are exposed. A suspended session has no snapshot.
use super::{Player, VideoApp};
use crate::{
    Color, Rect,
    anim::Ease,
    gfx::Paint,
    system::Thumbnail,
    ui::{Ui, id2},
};

#[derive(Clone, Copy)]
/// Metadata and transport state borrowed for one frame of an approved shell surface.
pub struct Playback<'a> {
    /// Tagged recording title or its file name.
    pub title: &'a str,
    /// Artist tag if available, otherwise an empty string.
    pub artist: &'a str,
    /// Album tag if available, otherwise an empty string.
    pub album: &'a str,
    /// Decoded and bounded embedded artwork, when present.
    pub cover: Option<&'a Thumbnail>,
    /// Top and bottom tints sampled from the same artwork.
    pub palette: Option<[Color; 2]>,
    /// Decoded source envelope in [0, 1], zero during pause or buffering.
    pub level: f32,
    /// Position and duration in seconds.
    pub elapsed: f64,
    /// Duration of the active item in seconds.
    pub duration: f64,
    /// Whether the transport is running.
    pub playing: bool,
    /// Whether queue navigation is available.
    pub queued: bool,
    /// Whether a queue transition or decoder operation is pending.
    pub loading: bool,
}

/// Resolve the two colours that drive the recording and lock surfaces.
/// Keep the same six animation keys across track changes so an incoming
/// cover can redirect an unfinished transition from the displayed colour.
pub(super) fn palette(ui: &mut Ui, scope: u64, target: [Color; 2], animated: bool) -> [Color; 2] {
    let key = id2(scope, 0x1795);
    core::array::from_fn(|slot| {
        let c = target[slot];
        let mut channel = |i: u64, value| {
            ui.anim(
                id2(key, slot as u64 * 3 + i),
                value,
                if animated { 0.42 } else { 0. },
                Ease::Out,
            )
        };
        Color::rgba(channel(1, c.r), channel(2, c.g), channel(3, c.b), 1.)
    })
}

impl Playback<'_> {
    /// Dark, opaque backdrop suitable for white labels. The palette follows
    /// the active recording and only available PCM affects its brightness.
    /// No additional backdrop capture or animation timer is installed.
    pub fn ambient(&self, ui: &mut Ui, scope: u64, area: Rect) {
        let d = ui.views.video;
        if d.black {
            ui.p.rect(area, 0., Paint::Solid(Color::BLACK));
            return;
        }
        let fallback = [
            ui.theme.amb_indigo.with_alpha(1.),
            ui.theme.amb_cyan.with_alpha(1.),
        ];
        let [top, bottom] = self
            .palette
            .filter(|_| d.artwork && d.palette)
            .unwrap_or(fallback);
        let run = ui.look.animations && d.glow > 0.;
        let key = id2(scope, 0x17b0);
        let level = if run {
            ui.anim(key, self.level, 0.22, Ease::Out)
        } else {
            0.
        };
        let energy = d.glow * level;
        let [top, bottom] = palette(ui, key, [top.saturate(1.32), bottom.saturate(1.24)], run);
        let base = Color::rgb_hex(0x0b0c12);
        ui.p.rect(
            area,
            0.,
            Paint::Linear {
                angle: 180.,
                c0: base.mix(top, 0.27 + energy * 0.24),
                c1: base.mix(top.mix(bottom, 0.54), 0.37 + energy * 0.32),
                c2: base.mix(bottom, 0.18 + energy * 0.19),
                mid: 0.47 + energy * 0.35,
            },
        );
    }
}

impl Player {
    pub(super) fn envelope(&self) -> f32 {
        if self.playing && !self.suspended && !self.pipeline.waiting {
            super::audio::level(self.movie.track(self.position, 1.))
        } else {
            0.
        }
    }
}

impl VideoApp {
    /// Borrow the current transport while the session is active.
    pub fn playback(&self) -> Option<Playback<'_>> {
        let (title, playing) = self.playing_item()?;
        let p = self.player.as_ref().ok()?;
        let tags = p.pipeline.tags.as_ref();
        let loading = self.controls.queue.loading() || p.pipeline.waiting;
        Some(Playback {
            title,
            artist: tags.map_or("", |t| t.artist.as_str()),
            album: tags.map_or("", |t| t.album.as_str()),
            cover: tags.and_then(|t| t.cover.as_ref()),
            palette: tags.and_then(|t| t.palette),
            level: if loading { 0. } else { p.envelope() },
            elapsed: p.position,
            duration: p.movie.duration(),
            playing,
            queued: self.controls.queue.enabled(),
            loading,
        })
    }

    /// Seek the current recording without resuming it or advancing an import.
    pub fn seek_fraction(&mut self, fraction: f32) -> bool {
        if !fraction.is_finite()
            || self.playing_item().is_none()
            || self.controls.queue.loading()
            || self.opening.is_some()
        {
            return false;
        }
        let Ok(p) = &mut self.player else {
            return false;
        };
        p.seek(p.movie.duration() * f64::from(fraction.clamp(0., 1.)));
        p.last = None;
        true
    }

    /// Request the next or previous item in the current queue.
    pub fn skip_recording(&mut self, forward: bool) -> bool {
        if self.playing_item().is_none() || !self.controls.queue.enabled() || self.opening.is_some()
        {
            return false;
        }
        let Ok(p) = &mut self.player else {
            return false;
        };
        self.controls.queue.skip(p, forward);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::NullSystem;

    #[test]
    fn controls_share_one_clock_and_suspension_hides_every_field() {
        let path = "/home/user/actual.wav";
        let wav = include_bytes!("fixtures/spiral.wav");
        #[cfg(feature = "system")]
        let mut app = {
            let mut system = crate::system::DemoSystem::boxed();
            system.write_file(path, wav).unwrap();
            VideoApp::new(Some(path), system.as_mut())
        };
        #[cfg(not(feature = "system"))]
        let mut app = {
            // The minimal profile deliberately has no writable filesystem.
            // Drive the same native parser and player with the in-memory file.
            let mut app = VideoApp::new(Some(path), &mut NullSystem);
            let movie = super::super::Movie::parse(alloc::borrow::Cow::Borrowed(wav)).unwrap();
            app.player = Ok(super::super::opening::ready(movie));
            app
        };
        assert!(!app.seek_fraction(f32::NAN));
        assert!(app.seek_fraction(0.10));
        let snap = app.playback().unwrap();
        assert!(snap.playing && !snap.queued && !snap.loading);
        assert!((snap.elapsed / snap.duration - 0.1).abs() < 0.001);
        assert_eq!(snap.title, "actual.wav");
        assert!(!app.skip_recording(true));
        app.toggle_playback();
        assert_eq!(app.playback().unwrap().level, 0.);
        assert!(app.seek_fraction(0.49));
        assert!(!app.playback().unwrap().playing);
        app.suspend(true);
        assert!(app.playback().is_none());
        assert!(!app.seek_fraction(0.));
        assert!(!app.skip_recording(false));
        let sample = VideoApp::new(None, &mut NullSystem);
        assert!(sample.playback().is_none());
    }
}
