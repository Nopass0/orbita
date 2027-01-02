//! Native Motion JPEG, H.264, WebM and audio playback driven by the desktop clock.
//! The reader indexes compressed data once. Repainting a paused window
//! reuses its bitmap, and slow frames skip directly to the current time.
#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
mod aac;
mod audio;
pub(in crate::apps) use audio::{layout as channel_layout, sample_rate};
#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
mod avc;
mod avi;
mod captions;
mod cinema;
pub(in crate::apps) use captions::{
    CaptionChoice, SubtitleStyle, Track as CaptionTrack, caption_menu, language_label,
};
mod controls;
pub(crate) use controls::glyphs::{skip as seek_glyph, transport as transport_glyph};
pub(crate) mod dash;
mod decoded;
pub(crate) mod design;
mod embedded;
#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
mod flac;
pub(crate) mod hls;
#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
mod mp3;
mod mp4;
pub(crate) use mp4::media_source::{Append, Fault};
mod source;
pub(crate) use source::MediaSource;
#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
mod opus;
#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
mod ring;
mod webm;
pub use embedded::Embedded;
mod opening;
mod pcm;
mod playback;
pub use playback::Playback;
pub(in crate::apps) mod queue;
pub(crate) use queue::LibraryQueue;
mod scrub;
#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
mod ts;
pub use pcm::AudioTrack;
mod view;
mod worker;
pub use worker::{DecodeJob, DecodeReply};

use crate::system::{SystemPort, parent_path};
use alloc::string::String;
use avi::{Movie, Picture};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Error {
    Opening,
    Open,
    Format,
    Codec,
    #[cfg(all(target_os = "uefi", not(target_feature = "sse2")))]
    RequiresSse2,
    Limit,
    Frame,
}

pub(crate) fn audio_extension(ext: &str) -> bool {
    ["ogg", "opus", "weba", "aac", "wav", "m4a", "mp3", "flac"]
        .iter()
        .any(|s| ext.eq_ignore_ascii_case(s))
}

pub(super) fn extension(ext: &str) -> bool {
    audio_extension(ext)
        || ["avi", "mp4", "mov", "m4v", "webm"]
            .iter()
            .any(|s| ext.eq_ignore_ascii_case(s))
}

/// The worker extracts embedded art or measures one bounded slice of
/// the recording. It never sends samples to the audio device.
pub(crate) fn audio_card(bytes: alloc::vec::Vec<u8>) -> Option<crate::gfx::bitmap::photos::Output> {
    let movie = Movie::parse(alloc::borrow::Cow::Owned(bytes)).ok()?;
    let info = movie.audio_only?;
    let tags = audio::tags::Tags::read(&movie, true);
    let signal = crate::gfx::bitmap::photos::Signal {
        rate: info.rate as u32,
        channels: info.channels as u8,
        levels: if tags.cover.is_none() {
            worker::levels(&movie)
        } else {
            None
        },
    };
    let labels =
        (!tags.title.is_empty() || !tags.artist.is_empty()).then_some((tags.title, tags.artist));
    Some(crate::gfx::bitmap::photos::Output::Recording {
        duration: info.duration,
        signal,
        cover: tags.cover,
        labels,
    })
}

pub(crate) fn poster(bytes: alloc::vec::Vec<u8>) -> Option<(crate::system::Thumbnail, f64)> {
    let movie = Movie::parse(alloc::borrow::Cow::Owned(bytes)).ok()?;
    let picture = worker::Stream::default().step(&movie, 0).ok()??;
    let thumb = picture.image.library_card(picture.identity);
    Some((thumb, movie.duration()))
}

// The PCM clock uses exact quarter-step increments (see pcm::AudioTrack).
const SPEEDS: [f64; 8] = [0.25, 0.5, 0.75, 1., 1.25, 1.5, 1.75, 2.];
const NORMAL_SPEED: usize = 3;

struct Player {
    movie: Movie,
    pipeline: worker::Pipeline,
    picture: Option<Picture>,
    position: f64,
    last: Option<f64>,
    speed: usize,
    preserve_pitch: bool,
    playing: bool,
    suspended: bool,
    repeat: bool,
    finished: bool,
    revision: u64,
}

impl Player {
    fn new(movie: Movie) -> Self {
        Self {
            movie,
            pipeline: worker::Pipeline::default(),
            picture: None,
            position: 0.,
            last: None,
            speed: NORMAL_SPEED,
            preserve_pitch: true,
            playing: true,
            suspended: false,
            repeat: false,
            finished: false,
            revision: 0,
        }
    }

    fn tick(&mut self, now: f64, scrubbing: bool) {
        if self.suspended {
            return;
        }
        let Some(last) = self.last.replace(now) else {
            return;
        };
        if !self.playing || scrubbing || self.pipeline.waiting {
            return;
        }
        self.position += (now - last).max(0.) * SPEEDS[self.speed];
        let end = self.movie.duration();
        if self.position >= end {
            if self.repeat {
                self.position %= end;
                self.revision = self.revision.wrapping_add(1);
            } else {
                self.seek(end);
                self.finished = true;
            }
        }
    }

    fn toggle(&mut self) {
        self.finished = false;
        if self.position >= self.movie.duration() {
            self.position = 0.;
        }
        self.playing = !self.playing;
    }

    fn seek(&mut self, position: f64) {
        self.finished = false;
        self.position = position.clamp(0., self.movie.duration());
        self.revision = self.revision.wrapping_add(1);
        if self.position >= self.movie.duration() {
            self.playing = false;
        }
    }

    fn step(&mut self, direction: isize) {
        self.playing = false;
        if self.movie.audio_only.is_some() {
            self.seek(self.position + direction as f64 * 5.);
            return;
        }
        let index = self
            .movie
            .at(self.position)
            .saturating_add_signed(direction);
        let last = self.movie.at(self.movie.duration());
        self.seek(self.movie.time(index.min(last)));
    }
}

/// An independent video player and its current file or playback error.
pub struct VideoApp {
    pub(super) catalogue: Option<super::media::Catalogue>,
    pub(super) name: String,
    controls: controls::Controls,
    subtitles: captions::Local,
    opening: Option<alloc::boxed::Box<opening::Opening>>,
    folder: String,
    demo: bool,
    file_id: Option<u64>,
    pub(crate) library_preview: bool,
    player: Result<Player, Error>,
    audio: Option<(u64, usize, bool)>,
    edges: Option<(crate::Color, crate::Color)>,
}

impl VideoApp {
    /// Continue the active audio surface into phone safe areas. Never
    /// sample movie frames or depend on a particular wallpaper.
    pub fn phone_colors(&self) -> Option<(crate::Color, crate::Color)> {
        let p = self.player.as_ref().ok()?;
        if p.movie.audio_only.is_none() || p.suspended {
            return None;
        }
        self.edges
    }

    /// A moving picture can inhibit passive dimming on a phone.
    pub(crate) fn keeps_screen_on(&self) -> bool {
        self.player.as_ref().is_ok_and(|p| {
            p.playing && !p.suspended && p.movie.audio_only.is_none() && !self.demo
        })
    }

    /// Active user-opened local playback. The built-in demo and tracks
    /// without supported audio do not own a notification-center widget.
    pub(crate) fn playing_item(&self) -> Option<(&str, bool)> {
        let p = self.player.as_ref().ok()?;
        let title = p
            .pipeline
            .tags
            .as_ref()
            .map_or(self.name.as_str(), |tags| tags.name(&self.name));
        (!self.demo && !p.suspended && p.movie.has_audio()).then_some((title, p.playing))
    }

    /// Performer from the active recording. A file without embedded
    /// attribution uses the normal device label in system controls.
    pub fn playing_artist(&self) -> Option<&str> {
        self.playing_item()?;
        let artist = self
            .player
            .as_ref()
            .ok()?
            .pipeline
            .tags
            .as_ref()?
            .artist
            .as_str();
        (!artist.is_empty()).then_some(artist)
    }

    /// Share the immutable embedded artwork with a system transport.
    pub fn playing_cover(&self) -> Option<&crate::system::Thumbnail> {
        self.playing_item()?;
        self.player
            .as_ref()
            .ok()?
            .pipeline
            .tags
            .as_ref()?
            .cover
            .as_ref()
    }

    /// Toggle from a system transport. Reset the clock so the next update
    /// cannot charge time spent on pause, including a replay at the end.
    pub(crate) fn toggle_playback(&mut self) {
        if let Some(source) = &mut self.opening {
            source.paused = !source.paused;
            return;
        }
        if self.playing_item().is_some()
            && let Ok(p) = &mut self.player
        {
            p.toggle();
            p.last = None;
        }
    }

    /// Check the complete name and folder when routing an action. A
    /// display hash is insufficient to select an open file.
    pub(crate) fn recording_matches(&self, path: &str) -> bool {
        self.standalone()
            && path.rsplit_once('/').is_some_and(|(dir, name)| {
                name == self.name
                    && if dir.is_empty() {
                        self.folder == "/"
                    } else {
                        dir == self.folder
                    }
            })
    }

    pub(crate) fn library_position(&self) -> Option<(u64, bool, f32)> {
        let p = self.player.as_ref().ok()?;
        if !self.standalone() || p.suspended || !p.movie.has_audio() {
            return None;
        }
        let part = (p.position / p.movie.duration()).clamp(0., 1.) as f32;
        Some((self.file_id?, p.playing, part))
    }

    pub(super) fn ready_recording(&self) -> bool {
        self.opening.is_none() && self.standalone()
    }

    /// Only explicit standalone recordings can continue after leaving the app.
    pub(crate) fn standalone(&self) -> bool {
        if let Some(source) = &self.opening {
            return source.audio;
        }
        !self.demo
            && self
                .player
                .as_ref()
                .is_ok_and(|p| p.movie.audio_only.is_some())
    }

    /// The cover can adopt one already audible, local recording.
    /// Pending imports, queued opens and browser streams are excluded.
    pub(crate) fn lockable(&self) -> bool {
        self.ready_recording()
            && self.playback().is_some_and(|p| p.playing && !p.loading)
    }

    pub(crate) fn start_locked_audio(&mut self) {
        self.audio = None;
        self.controls.scrub = Default::default();
    }

    /// Stay on the already decoded source. A refill can submit a native
    /// decoder job, but this path cannot open a file or progress a queue.
    pub(crate) fn service_locked_audio(
        &mut self, sys: &mut dyn SystemPort, now: f64, pcm: bool,
    ) -> Option<(bool, Option<Option<AudioTrack>>)> {
        if !self.ready_recording() || self.controls.queue.loading() {
            return None;
        }
        let p = self.player.as_mut().ok()?;
        if p.suspended { return None; }
        if p.last != Some(now) { p.tick(now, false); }
        p.finished = false;
        p.pipeline.sound = pcm && p.playing;
        let active = p.service(sys).ok()? || p.playing;
        Some((active, self.sound_update(pcm,false)))
    }

    /// Called after window and transport actions settle. A window may still
    /// paint its closing pose on Home, so service each timestamp at most once.
    pub(crate) fn service_audio(
        &mut self,
        sys: &mut dyn SystemPort,
        now: f64,
        pcm: bool,
        hidden: bool,
    ) -> (bool, Option<Option<AudioTrack>>) {
        let mut active = false;
        if hidden {
            self.controls.scrub = Default::default();
        }
        let mut service = false;
        if let Ok(p) = &mut self.player
            && p.last != Some(now)
        {
            p.tick(now, self.controls.queue.loading());
            service = true;
        }
        match self.progress_queue(sys) {
            core::task::Poll::Pending => return (true, self.audio.take().map(|_| None)),
            core::task::Poll::Ready(true) => {
                service = true;
                active = true;
            }
            core::task::Poll::Ready(false) => {}
        }
        if let Ok(p) = &mut self.player {
            if service {
                p.pipeline.sound = pcm && p.playing && !p.suspended;
                match p.service(sys) {
                    Ok(pending) => active |= pending || p.playing,
                    Err(error) => self.player = Err(error),
                }
            } else {
                active |= p.playing;
            }
        }
        (active, self.sound_update(pcm, self.controls.scrub.active))
    }

    /// The mixer owns a separate sample cursor. Advance it independently
    /// and replace it only on play, seek, speed change or repeat.
    fn sound_update(&mut self, pcm: bool, dragging: bool) -> Option<Option<AudioTrack>> {
        let active = self.player.as_ref().ok().filter(|p| {
            pcm && !dragging
                && p.movie.has_audio()
                && !p.suspended
                && !p.pipeline.waiting
                && p.playing
        });
        let stamp = active.map(|p| (p.revision, p.speed, p.preserve_pitch));
        if self.audio == stamp {
            return None;
        }
        self.audio = stamp;
        Some(active.and_then(|p| {
            p.movie
                .playback_track(p.position, SPEEDS[p.speed], p.preserve_pitch)
        }))
    }

    /// Freeze the media clock while the shell is hiding this window. Keep
    /// user pause/play state, and rebuild the soundtrack on the next draw.
    pub(crate) fn suspend(&mut self, hidden: bool) -> bool {
        if let Some(source) = &mut self.opening {
            return source.suspend(hidden);
        }
        let Ok(p) = &mut self.player else {
            return false;
        };
        if p.suspended == hidden {
            return false;
        }
        // Unlike a minimization, an explicit suspension of a standalone
        // track means closing the window or crossing a session boundary.
        // Authentication must not restart it without a new user action.
        if hidden && p.movie.audio_only.is_some() {
            self.controls.queue.cancel();
            p.finished = false;
            p.playing = false;
        }
        p.suspended = hidden;
        p.last = None;
        self.audio = None;
        true
    }

    /// Open a local video path, or play the included four-second test clip
    /// if the user launched Video without selecting a file.
    pub fn new(arg: Option<&str>, sys: &mut dyn SystemPort) -> Self {
        let opening = arg.and_then(|path| opening::Opening::new(path, sys));
        let player = if opening.is_some() {
            Err(Error::Opening)
        } else {
            Movie::open(arg, sys).map(opening::ready)
        };
        let eager = opening.is_none();
        Self {
            name: String::from(
                arg.and_then(|p| p.rsplit('/').next())
                    .unwrap_or("Spiral.avi"),
            ),
            folder: arg
                .map(parent_path)
                .unwrap_or_else(|| String::from("/home/user")),
            opening,
            player,
            controls: controls::Controls::default(),
            subtitles: captions::Local::new(
                arg.filter(|p| {
                    eager
                        && p.rsplit_once('.')
                            .is_some_and(|(_, ext)| !audio_extension(ext))
                }),
                sys,
            ),
            demo: arg.is_none(),
            file_id: arg.map(crate::ui::id),
            library_preview: false,
            catalogue: None,
            edges: None,
            audio: None,
        }
    }
}

#[cfg(test)]
mod tests;
