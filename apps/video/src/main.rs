//! Orbita's player owns the indexed input, time base and decoders.
//! The desktop receives RGB frames and short batches of mono PCM.
mod launch;
mod player;
mod presentation;
mod stream;

use orbita_sdk::{
    sys::{appearance::{Language, snapshot}, time::now_ms},
    view::{self, Event, Ui, ViewError, media},
};
use launch::Launch;
use player::{Clock, Playlist, timestamp};
use presentation::{Frame, Presentation, Stats};
use std::process::ExitCode;
use stream::{Error, Movie};

#[derive(Clone, Copy)]
enum Action {
    Previous, Back, Toggle, Forward, Next, Repeat, Folder, Seek, Volume, Mute,
    StepBack, StepNext, Quieter, Louder, Start, End, Speed, Normal,
}

const ACTIONS: &[(&str, Action)] = &[
    ("video.previous", Action::Previous),
    ("video.back", Action::Back),
    ("video.toggle", Action::Toggle),
    ("video.forward", Action::Forward),
    ("video.next", Action::Next),
    ("video.repeat", Action::Repeat),
    ("video.folder", Action::Folder),
    ("video.seek", Action::Seek),
    ("video.volume", Action::Volume),
    ("video.mute", Action::Mute),
    ("video.step-back", Action::StepBack),
    ("video.step-next", Action::StepNext),
    ("video.quieter", Action::Quieter),
    ("video.louder", Action::Louder),
    ("video.start", Action::Start),
    ("video.end", Action::End),
    ("video.speed", Action::Speed),
    ("video.normal", Action::Normal),
];

fn language() -> Language {
    snapshot().map(|s| s.appearance.language).unwrap_or_default()
}

fn message(err: Error, lang: Language) -> &'static str {
    match err {
        Error::Read => lang.text("Ошибка чтения файла", "Cannot read this file"),
        Error::Invalid => lang.text("Повреждённый кадр или файл", "Damaged frame or file"),
        Error::Codec => lang.text("Формат не поддерживается", "Unsupported format"),
        Error::Limit => lang.text("Превышен лимит размера", "Size limit exceeded"),
        Error::Display => lang.text("Кадр отклонён", "Frame rejected"),
    }
}

struct Player {
    launch: Launch,
    playlist: Playlist,
    clock: Clock,
    movie: Result<Movie, Error>,
    lang: Language,
    last_second: u64,
    volume: u16,
    muted: bool,
    buffering: bool,
    display: Presentation,
    stats: Stats,
    reports_left: u8,
}

impl Player {
    fn new(playlist: Playlist, launch: Launch) -> Self {
        Self {
            launch,
            playlist,
            clock: Clock::start(0, false, 0),
            movie: Err(Error::Read),
            lang: Language::default(),
            last_second: u64::MAX,
            volume: launch.volume.filter(|v| *v > 0).unwrap_or(700),
            muted: launch.volume == Some(0),
            buffering: false,
            display: Presentation::default(),
            stats: Stats::default(),
            reports_left: 6,
        }
    }

    fn select(&mut self, ui: &mut Ui) {
        // Release the previous frame buffer before allocating another movie.
        self.movie = Err(Error::Read);
        self.movie = self.playlist.open();
        let duration = self.movie.as_ref().map_or(0, Movie::duration);
        let speed = self.clock.speed;
        self.clock = Clock::start(duration, self.playlist.current().is_none(), now_ms());
        self.clock.speed = speed;
        self.last_second = u64::MAX;
        self.buffering = false;
        self.display = Presentation::default();
        ui.text("track", self.playlist.title());
    }

    fn set_volume(&mut self, value: u16) {
        self.muted = value == 0;
        if !self.muted { self.volume = value.min(1000); }
    }

    fn change_volume(&mut self, louder: bool) {
        let level = if self.muted { 0 } else { self.volume };
        self.set_volume(if louder { level + 50 } else { level.saturating_sub(50) });
    }

    fn event(&mut self, event: Event<Action>, ui: &mut Ui) {
        let playing = self.clock.playing;
        let before = self.clock.position;
        let muted = self.muted;
        let speed = self.clock.speed;
        let wrapped = if self.buffering { self.clock.rebase(now_ms()); false }
        else { self.clock.advance(now_ms()) };
        match event {
            Event::Mount => {
                self.select(ui);
                self.launch.apply(&mut self.clock);
                if let (Some(frame), Ok(movie)) = (self.launch.frame, self.movie.as_ref()) {
                    self.clock.cue(movie.frame_start(frame));
                }
            }
            Event::Action(action @ (Action::Previous | Action::Next)) => {
                self.playlist.change(matches!(action, Action::Next));
                self.select(ui);
            }
            Event::Action(Action::Folder) => {
                view::open("explorer", &self.playlist.folder);
            }
            Event::Action(Action::Seek) => {
                if let Some(position) = ui.progress_value() { self.clock.seek(position); }
            }
            Event::Action(Action::Mute) => self.muted = !self.muted,
            Event::Action(action @ (Action::StepBack | Action::StepNext)) => {
                if let Ok(movie) = &self.movie {
                    // Step from the frame the user actually saw. Decode and
                    // scheduling time must not silently skip the next frame.
                    let i = self.display.visible.unwrap_or_else(|| movie.frame_at(before));
                    let next = if matches!(action, Action::StepNext) { i + 1 } else { i.saturating_sub(1) };
                    self.clock.cue(movie.frame_start(next));
                }
            }
            Event::Action(Action::End) => {
                if let Ok(movie) = &self.movie {
                    self.clock.cue(movie.frame_start(usize::MAX));
                }
            }
            Event::Action(Action::Start) => self.clock.seek(0),
            Event::Action(Action::Quieter) => self.change_volume(false),
            Event::Action(Action::Louder) => self.change_volume(true),
            Event::Action(Action::Volume) => {
                if let Some(volume) = ui.progress_value() {
                    self.set_volume(volume);
                }
            }
            Event::Action(Action::Toggle) if self.movie.is_err() => self.select(ui),
            Event::Action(action) => self.clock.control(action),
            Event::Timer => {}
        }
        let mut refresh = !matches!(event, Event::Timer)
            || self.buffering || playing != self.clock.playing;
        let mut delay = 0;
        let mut next_frame = None;
        let reset = wrapped || self.clock.position < before || playing != self.clock.playing
            || self.muted != muted || self.clock.speed != speed
            || matches!(event, Event::Action(Action::Seek | Action::Forward | Action::Back |
                Action::Previous | Action::Next |
                Action::StepBack | Action::StepNext | Action::Start | Action::End));
        if reset { media::audio_clear(); }
        if self.launch.stats && reset { self.stats = Stats::default(); }
        let mut report = None;
        if let Ok(movie) = self.movie.as_mut() {
            if reset { movie.reset_audio(); }
            let index = movie.frame_at(self.clock.position);
            let first = self.display.visible.is_none();
            let decoded = self.display.show(movie, index, media::present);
            if let Err(err) = decoded {
                media::audio_clear();
                self.movie = Err(err);
                self.clock = Clock::start(0, false, now_ms());
                refresh = true;
            } else if decoded == Ok(Frame::Seeking) {
                if !self.buffering {
                    media::audio_clear();
                    movie.reset_audio();
                }
                self.buffering = true;
                delay = 1;
            } else {
                if first || self.buffering { self.clock.rebase(now_ms()); }
                self.buffering = false;
                if self.clock.playing {
                    if self.launch.stats && let Ok(frame) = decoded {
                        report = self.stats.record(frame, index, now_ms());
                    }
                    let sound = movie.sound() && !self.muted;
                    if sound { movie.audio(self.clock.position, self.volume, self.clock.speed, media::audio); }
                    let deadline = movie.deadline(index);
                    let slack = self.clock.time_left(deadline, now_ms());
                    self.display.prepare(movie, slack);
                    next_frame = Some((deadline, sound));
                }
            }
        }
        ui.text("progress", self.clock.progress().to_string());
        if refresh || self.last_second != self.clock.position / 1000 {
            self.last_second = self.clock.position / 1000;
            let language=language();
            if refresh || self.lang!=language {
                self.lang=language;
                self.labels(ui);
            } else {
                ui.text("position",timestamp(self.clock.position));
            }
        }
        if let Some(stats) = report {
            // A background job retains its console output until close.
            // Keep diagnostics bounded even for an indefinitely looping clip.
            if self.reports_left > 0 && let Ok(movie) = &self.movie {
                println!("video: stats {}x{} speed={} {stats}",
                         movie.width, movie.height, self.clock.speed.label());
                self.reports_left -= 1;
            }
            ui.text("format", stats);
        }
        // Account for decoder work, audio submission, localizing labels
        // and any optional diagnostics before setting the remaining delay.
        if let Some((deadline, sound)) = next_frame {
            delay = self.clock.delay(deadline, sound, now_ms());
        }
        ui.timer(delay);
    }

    fn labels(&self, ui: &mut Ui) {
        let lang = self.lang;
        ui.text("position", timestamp(self.clock.position));
        ui.text("duration", timestamp(self.clock.duration));
        let repeat = if self.clock.repeat { lang.text("По кругу", "Loop") }
            else { lang.text("Один раз", "Once") };
        ui.text("repeat", repeat);
        ui.text("speed", format!("{}×", self.clock.speed.label()));
        let sound = self.movie.as_ref().is_ok_and(Movie::sound);
        ui.text("volume", if self.muted || !sound { 0 } else { self.volume }.to_string());
        ui.text("mute", if !sound { lang.text("Без звука", "No audio").into() }
            else if self.muted { lang.text("Включить", "Unmute").into() }
            else { format!("{}%", (self.volume + 5) / 10) });
        match &self.movie {
            Ok(movie) => {
                if self.buffering {
                    ui.text("format",lang.text("Поиск кадра…","Seeking…"));
                } else if !self.clock.playing {
                    let frame = movie.frame_at(self.clock.position);
                    let ms = movie.frame_start(frame);
                    ui.text("format", format!("{} {} · {}.{:03}",
                        lang.text("Кадр", "Frame"), frame + 1, timestamp(ms), ms % 1000));
                } else {
                    ui.text("format", format!("{} · {}×{} · {:.1} fps",
                        movie.codec(), movie.width, movie.height, movie.rate().fps()));
                }
                let button = if self.clock.playing { lang.text("Пауза", "Pause") }
                    else if self.clock.position == self.clock.duration { lang.text("Сначала", "Replay") }
                    else { lang.text("Смотреть", "Play") };
                ui.text("toggle", button);
            }
            Err(err) => {
                // Avoid showing a previous movie under the new file name.
                media::present(&[12, 15, 25], 1, 1);
                ui.text("format", message(*err, lang));
                ui.text("toggle", lang.text("Повторить", "Retry"));
            }
        }
    }
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1).peekable();
    if args.peek().is_some_and(|s| s == "--help") {
        println!("{}", launch::USAGE);
        return ExitCode::SUCCESS;
    }
    let Some((launch, source)) = Launch::parse(args) else {
        println!("{}", launch::USAGE);
        return ExitCode::FAILURE;
    };
    let mut player = Player::new(Playlist::load(source), launch);
    let result = orbita_sdk::window!("Видео").bindings(ACTIONS)
        .run(|event, ui| player.event(event, ui));
    if result.is_ok() { media::audio_clear(); }
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(ViewError::Unavailable) => {
            // Console launches can verify the source and report its duration.
            match player.playlist.open().and_then(|mut movie| {
                let start = launch.frame.map_or(launch.start_ms, |i| movie.frame_start(i));
                let index = movie.frame_at(start.min(movie.duration()));
                if launch.stats { presentation::benchmark(&mut movie, index)?; }
                else { movie.decode(index)?; }
                println!("{} {}x{} {}", movie.codec(), movie.width, movie.height, timestamp(movie.duration()));
                Ok(())
            }) {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => { println!("video: {err:?}"); ExitCode::FAILURE }
            }
        }
        Err(_) => ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_steps_keep_a_restore_point_and_never_overflow() {
        let list = Playlist { folder: "/".into(), items: vec![None], selected: 0 };
        let mut player = Player::new(list, Launch::default());
        player.set_volume(830);
        player.set_volume(0);
        assert!(player.muted);
        assert_eq!(player.volume, 830);
        player.change_volume(true);
        assert!(!player.muted);
        assert_eq!(player.volume, 50);
        player.change_volume(false);
        assert!(player.muted);
        assert_eq!(player.volume, 50);
        for _ in 0..30 { player.change_volume(true); }
        assert_eq!(player.volume, 1000);
    }
}
