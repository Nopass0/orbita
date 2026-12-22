//! Playback advances by elapsed monotonic time, not by counting timer events.
//! Late ticks skip directly to the currently due frame.
use super::{Action, stream::{Error, Movie}};
use orbita_sdk::sys::fs;
use std::{fs::File, io::Cursor};

pub const DEMO: &[u8] = include_bytes!("../assets/orbit.mp4");

pub struct Playlist {
    pub folder: String,
    pub items: Vec<Option<String>>,
    pub selected: usize,
}

fn supported(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, ext)| {
        ["avi", "mjpg", "mjpeg", "y4m", "mp4", "m4v", "h264", "264"].iter().any(|s| ext.eq_ignore_ascii_case(s))
    })
}

fn join(folder: &str, name: &str) -> String {
    format!("{}/{}", folder.trim_end_matches('/'), name)
}

impl Playlist {
    pub fn load(arg: Option<String>) -> Self {
        let path = arg.map(|s| {
            if s.starts_with('/') { s } else {
                let cwd = std::env::current_dir().unwrap_or_default();
                join(cwd.to_str().unwrap_or("/"), &s)
            }
        });
        let directory = path.as_deref().is_some_and(|p| std::fs::metadata(p).is_ok_and(|m| m.is_dir()));
        let folder = if directory { path.as_deref() } else {
            path.as_deref().and_then(|s| s.rsplit_once('/').map(|(p, _)| p))
        }.unwrap_or("/home/user");
        let folder = if folder.is_empty() { "/" } else { folder };
        let entries = fs::list_dir(folder).unwrap_or_default();
        Self::from_entries(folder, path.as_deref().filter(|_| !directory), directory, entries)
    }

    fn from_entries(folder: &str, requested: Option<&str>, directory: bool, mut entries: Vec<String>) -> Self {
        entries.retain(|name| !name.contains('/') && supported(name));
        entries.sort_unstable();
        entries.dedup();
        let mut items = vec![None]; // Bundled movie remains reachable without filesystem access.
        items.extend(entries.into_iter().take(256).map(|name| Some(join(folder, &name))));
        let selected = if let Some(path) = requested {
            items.iter().position(|s| s.as_deref() == Some(path)).unwrap_or_else(|| {
                items.push(Some(path.into()));
                items.len() - 1
            })
        } else {
            usize::from(directory && items.len() > 1)
        };
        Self { folder: folder.into(), items, selected }
    }

    pub fn change(&mut self, next: bool) {
        let n = self.items.len();
        self.selected = (self.selected + if next { 1 } else { n - 1 }) % n;
    }

    pub fn current(&self) -> Option<&str> { self.items[self.selected].as_deref() }

    pub fn open(&self) -> Result<Movie, Error> {
        match self.current() {
            Some(path) => Movie::open(File::open(path)?),
            None => Movie::open(Cursor::new(DEMO)),
        }
    }

    pub fn title(&self) -> String {
        let name = self.current().and_then(|path| path.rsplit('/').next()).unwrap_or("Orbit.mp4");
        let short = &name[..name.floor_char_boundary(210)];
        if self.items.len() == 1 { return String::from(short); }
        format!("{} / {}   ·   {}", self.selected + 1, self.items.len(), short)
    }
}

/// Playback ratio in quarters. AAC and video use this same rational clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Speed(u8);

impl Default for Speed {
    fn default() -> Self { Self(4) }
}

impl Speed {
    const SETTINGS: [(u8, &'static str); 6] = [
        (2, "0.5"), (3, "0.75"), (4, "1"), (5, "1.25"), (6, "1.5"), (8, "2"),
    ];

    pub fn parse(value: &str) -> Option<Self> {
        Self::SETTINGS.into_iter().find(|s| s.1 == value).map(|s| Self(s.0))
    }

    pub fn label(self) -> &'static str {
        Self::SETTINGS.into_iter().find(|s| s.0 == self.0).unwrap().1
    }

    pub fn quarters(self) -> u8 { self.0 }

    pub fn next(self) -> Self {
        Self(Self::SETTINGS.into_iter().find(|s| s.0 > self.0).unwrap_or(Self::SETTINGS[0]).0)
    }
}

pub struct Clock {
    pub position: u64,
    pub duration: u64,
    pub playing: bool,
    pub repeat: bool,
    pub speed: Speed,
    fraction: u8,
    stamp: u64,
}

impl Clock {
    pub fn stamp(&self) -> u64 { self.stamp }
    pub fn rebase(&mut self, now: u64) { self.stamp = now; }

    // Convert an absolute presentation time to wall time without losing the
    // sub-millisecond remainder on every event. Audio lead is in wall time.
    pub fn time_left(&self, deadline: u64, now: u64) -> u64 {
        let due = deadline.saturating_sub(self.position).saturating_mul(4)
            .saturating_sub(u64::from(self.fraction));
        due.div_ceil(u64::from(self.speed.0)).saturating_sub(now.wrapping_sub(self.stamp()))
    }

    pub fn delay(&self, deadline: u64, audio: bool, now: u64) -> u32 {
        if !self.playing { return 0; }
        let mut remaining = self.time_left(deadline, now);
        if audio { remaining = remaining.min(70u64.saturating_sub(now.wrapping_sub(self.stamp()))); }
        remaining.clamp(1,60_000) as u32
    }

    pub fn start(duration: u64, repeat: bool, now: u64) -> Self {
        Self { position: 0, duration, playing: duration != 0, repeat, stamp: now,
            speed: Speed::default(), fraction: 0 }
    }

    /// Return true on a wrap, even if we skipped one whole loop.
    pub fn advance(&mut self, now: u64) -> bool {
        let elapsed = now.wrapping_sub(self.stamp);
        self.stamp = now;
        if !self.playing || self.duration == 0 { return false; }
        let ticks = elapsed.saturating_mul(u64::from(self.speed.0)).saturating_add(u64::from(self.fraction));
        self.fraction = (ticks % 4) as u8;
        self.position = self.position.saturating_add(ticks / 4);
        if self.position >= self.duration {
            if self.repeat {
                self.position %= self.duration;
                return true;
            }
            self.position = self.duration;
            self.playing = false;
            self.fraction = 0;
        }
        false
    }

    pub fn control(&mut self, action: Action) {
        match action {
            Action::Toggle if self.duration > 0 => {
                if self.position >= self.duration { self.position = 0; }
                self.playing = !self.playing;
            }
            Action::Back => {
                self.position = self.position.saturating_sub(5000);
                self.fraction = 0;
            }
            Action::Forward => {
                self.fraction = 0;
                self.position = (self.position + 5000).min(self.duration);
                if self.position == self.duration { self.playing = false; }
            }
            Action::Repeat => self.repeat = !self.repeat,
            Action::Speed => self.speed = self.speed.next(),
            Action::Normal => self.speed = Speed::default(),
            _ => {}
        }
    }

    pub fn seek(&mut self, value: u16) {
        if value > 1000 { return; }
        self.fraction = 0;
        self.position = ((self.duration as u128 * u128::from(value)) / 1000) as u64;
        if self.position == self.duration { self.playing = false; }
    }

    pub fn cue(&mut self, position: u64) {
        self.fraction = 0;
        self.position = position.min(self.duration);
        self.playing = false;
    }

    pub fn progress(&self) -> u64 {
        (self.position * 1000).checked_div(self.duration).unwrap_or(0)
    }
}

pub fn timestamp(ms: u64) -> String {
    let seconds = ms / 1000;
    if seconds >= 3600 {
        format!("{}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
    } else { format!("{:02}:{:02}", seconds / 60, seconds % 60) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_changes_share_one_fractional_clock_across_irregular_events() {
        let mut clock = Clock::start(8000, true, 0);
        for (quarters, label) in Speed::SETTINGS {
            clock.speed = Speed::parse(label).unwrap();
            clock.seek(0);
            clock.rebase(0);
            for t in 1..=1001 {
                clock.advance(t);
                assert_eq!(clock.position, t * u64::from(quarters) / 4);
                let due = 2100u64 * 4;
                assert_eq!(clock.time_left(2100, t), due.div_ceil(u64::from(quarters)) - t);
            }
        }
        clock.control(Action::Speed);
        assert_eq!(clock.speed.label(), "0.5");
        clock.control(Action::Normal);
        assert_eq!(clock.speed.label(), "1");
        assert!(clock.advance(1001 + 8000));
        clock.cue(3000);
        clock.control(Action::Speed);
        clock.advance(20_000);
        assert_eq!(clock.position, 3000);
        assert_eq!(clock.delay(3067, true, 20_000), 0);
    }

    #[test]
    fn frame_timer_accounts_for_work_and_reserves_time_for_audio() {
        let mut clock=Clock::start(8000,true,100);
        assert_eq!(clock.delay(67,true,110),57);
        assert_eq!(clock.delay(67,true,172),1);
        assert_eq!(clock.delay(500,true,100),70);
        assert_eq!(clock.delay(500,false,100),500);
        clock.control(Action::Toggle);
        assert_eq!(clock.delay(67,true,100),0);
    }

    #[test]
    fn playlist_filters_folders_preserves_explicit_paths_and_wraps() {
        let mut list = Playlist::from_entries("/Фото", Some("/Фото/2.AVI"), false,
            ["3.mjpg", "1.y4m", "text", "2.AVI", "folder.avi/"].map(String::from).to_vec());
        assert_eq!(list.items.len(), 4);
        assert_eq!(list.selected, 2);
        list.change(true);
        assert_eq!(list.current(), Some("/Фото/3.mjpg"));
        list.change(true);
        assert_eq!(list.current(), None);
        list.change(false);
        assert_eq!(list.current(), Some("/Фото/3.mjpg"));
        let list = Playlist::from_entries("/", Some("/unlisted.avi"), false, vec![]);
        assert_eq!(list.current(), Some("/unlisted.avi"));
        let list = Playlist::from_entries("/", None, true, vec!["фильм.y4m".into()]);
        assert_eq!(list.current(), Some("/фильм.y4m"));
    }

    #[test]
    fn timeline_keeps_playback_state_and_stops_at_the_last_frame() {
        let mut clock = Clock::start(8000, true, 0);
        clock.seek(625);
        assert_eq!(clock.position, 5000);
        clock.advance(100);
        assert_eq!(clock.position, 5100);
        clock.control(Action::Toggle);
        clock.seek(500);
        clock.advance(8000);
        assert_eq!(clock.position, 4000);
        clock.seek(1001);
        assert_eq!(clock.position, 4000);
        clock.control(Action::Toggle);
        clock.seek(1000);
        assert_eq!(clock.position, 8000);
        assert!(!clock.playing);
        clock.seek(0);
        assert_eq!(clock.position, 0);
        assert!(!clock.playing);
    }

    #[test]
    fn late_frames_pause_resume_seek_loop_and_end_are_clock_based() {
        let mut clock = Clock::start(8000, false, 100);
        clock.advance(3100);
        assert_eq!(clock.progress(), 375);
        clock.control(Action::Toggle);
        clock.advance(9100);
        assert_eq!(clock.position, 3000);
        clock.control(Action::Back);
        assert_eq!(clock.position, 0);
        clock.control(Action::Forward);
        clock.control(Action::Toggle);
        clock.advance(13000);
        assert_eq!(clock.progress(), 1000);
        assert!(!clock.playing);
        clock.control(Action::Repeat);
        clock.control(Action::Toggle);
        clock.advance(30100);
        assert_eq!(clock.position, 1100);
        assert_eq!(timestamp(0), "00:00");
        assert_eq!(timestamp(79_999), "01:19");
        assert_eq!(timestamp(3_661_000), "1:01:01");
    }
}
