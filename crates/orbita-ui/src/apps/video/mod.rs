//! Native Motion JPEG and PCM playback driven by the desktop clock.
//! The reader indexes compressed data once. Repainting a paused window
//! reuses its bitmap, and slow frames skip directly to the current time.
mod avi;
mod captions;
mod controls;
pub(crate) mod design;
mod pcm;
pub use pcm::AudioTrack;
mod view;

use crate::system::{SystemPort, parent_path};
use alloc::string::String;
use avi::{Movie, Picture};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Error {
    Open,
    Format,
    Codec,
    Limit,
    Frame,
}

const SPEEDS: [f64; 5] = [0.25, 0.5, 1., 1.5, 2.];

struct Player {
    movie: Movie,
    picture: Option<Picture>,
    position: f64,
    last: Option<f64>,
    speed: usize,
    playing: bool,
    suspended: bool,
    repeat: bool,
    revision: u64,
}

impl Player {
    fn new(movie: Movie) -> Self {
        Self {
            movie,
            picture: None,
            position: 0.,
            last: None,
            speed: 2,
            playing: true,
            suspended: false,
            repeat: false,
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
        if !self.playing || scrubbing {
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
            }
        }
    }

    fn toggle(&mut self) {
        if self.position >= self.movie.duration() {
            self.position = 0.;
        }
        self.playing = !self.playing;
    }

    fn seek(&mut self, position: f64) {
        self.position = position.clamp(0., self.movie.duration());
        self.revision = self.revision.wrapping_add(1);
        if self.position >= self.movie.duration() {
            self.playing = false;
        }
    }

    fn step(&mut self, direction: isize) {
        self.playing = false;
        let index = self
            .movie
            .at(self.position)
            .saturating_add_signed(direction);
        let last = self.movie.at(self.movie.duration());
        self.seek(index.min(last) as f64 / self.movie.fps);
    }

    fn decode(&mut self) -> Result<(), Error> {
        let index = self.movie.at(self.position);
        if self.picture.as_ref().is_none_or(|p| p.index != index) {
            self.picture = Some(self.movie.picture(index)?);
        }
        Ok(())
    }
}

/// An independent video player and its current file or playback error.
pub struct VideoApp {
    pub(super) name: String,
    controls: controls::Controls,
    subtitles: captions::Track,
    folder: String,
    demo: bool,
    player: Result<Player, Error>,
    audio: Option<(u64, usize)>,
}

impl VideoApp {
    /// Freeze the media clock while the shell is hiding this window. Keep
    /// user pause/play state, and rebuild the soundtrack on the next draw.
    pub(crate) fn suspend(&mut self, hidden: bool) -> bool {
        let Ok(p) = &mut self.player else {
            return false;
        };
        if p.suspended == hidden {
            return false;
        }
        p.suspended = hidden;
        p.last = None;
        self.audio = None;
        true
    }

    /// Open a local AVI path, or play the included four-second test clip
    /// if the user launched Video without selecting a file.
    pub fn new(arg: Option<&str>, sys: &mut dyn SystemPort) -> Self {
        Self {
            name: String::from(
                arg.and_then(|p| p.rsplit('/').next())
                    .unwrap_or("Spiral.avi"),
            ),
            folder: arg
                .map(parent_path)
                .unwrap_or_else(|| String::from("/home/user")),
            player: Movie::open(arg, sys).map(Player::new),
            controls: controls::Controls::default(),
            subtitles: arg
                .and_then(|path| captions::Track::load(path, sys))
                .unwrap_or_default(),
            demo: arg.is_none(),
            audio: None,
        }
    }
}

#[cfg(test)]
mod tests;
