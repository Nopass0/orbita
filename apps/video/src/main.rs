//! Orbita's player owns the indexed input, time base and decoders.
//! The desktop receives RGB frames and short batches of mono PCM.
mod launch;
mod player;
mod stream;

use orbita_sdk::{
    sys::{appearance::{Language, snapshot}, time::now_ms},
    view::{self, Event, Ui, ViewError, media},
};
use launch::Launch;
use player::{Clock, Playlist, timestamp};
use std::process::ExitCode;
use stream::{Error, Movie};

#[derive(Clone, Copy)]
enum Action { Previous, Back, Toggle, Forward, Next, Repeat, Folder, Seek, Volume, Mute }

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
        }
    }

    fn select(&mut self, ui: &mut Ui) {
        // Release the previous frame buffer before allocating another movie.
        self.movie = Err(Error::Read);
        self.movie = self.playlist.open();
        let duration = self.movie.as_ref().map_or(0, Movie::duration);
        self.clock = Clock::start(duration, self.playlist.current().is_none(), now_ms());
        self.last_second = u64::MAX;
        self.buffering = false;
        ui.text("track", self.playlist.title());
    }

    fn event(&mut self, event: Event<Action>, ui: &mut Ui) {
        let playing = self.clock.playing;
        let before = self.clock.position;
        if self.buffering { self.clock.rebase(now_ms()); }
        else { self.clock.advance(now_ms()); }
        match event {
            Event::Mount => {
                self.select(ui);
                self.launch.apply(&mut self.clock);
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
            Event::Action(Action::Volume) => {
                if let Some(volume) = ui.progress_value() {
                    self.muted = volume == 0;
                    if !self.muted { self.volume = volume; }
                }
            }
            Event::Action(Action::Toggle) if self.movie.is_err() => self.select(ui),
            Event::Action(action) => self.clock.control(action),
            Event::Timer => {}
        }
        let mut refresh = !matches!(event, Event::Timer)
            || self.buffering || playing != self.clock.playing;
        let mut delay = 0;
        let reset = self.clock.position < before || playing != self.clock.playing
            || matches!(event, Event::Action(Action::Seek | Action::Forward | Action::Back |
                Action::Previous | Action::Next | Action::Mute | Action::Volume));
        if reset { media::audio_clear(); }
        if let Ok(movie) = self.movie.as_mut() {
            if reset { movie.reset_audio(); }
            let index = movie.frame_at(self.clock.position);
            let decoded = movie.decode_step(index, 3).and_then(|changed| {
                if changed && !media::present(&movie.pixels, movie.width, movie.height) {
                    return Err(Error::Display);
                }
                Ok(())
            });
            if let Err(err) = decoded {
                media::audio_clear();
                self.movie = Err(err);
                self.clock = Clock::start(0, false, now_ms());
                refresh = true;
            } else if movie.current.is_none() {
                if !self.buffering {
                    media::audio_clear();
                    movie.reset_audio();
                }
                self.buffering = true;
                delay = 1;
            } else {
                self.buffering = false;
                if self.clock.playing {
                    let sound = movie.sound() && !self.muted;
                    if sound { movie.audio(self.clock.position, self.volume, media::audio); }
                    delay = self.clock.delay(movie.deadline(index), sound, now_ms());
                }
            }
        }
        ui.timer(delay);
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
    }

    fn labels(&self, ui: &mut Ui) {
        let lang = self.lang;
        ui.text("position", timestamp(self.clock.position));
        ui.text("duration", timestamp(self.clock.duration));
        let repeat = if self.clock.repeat { lang.text("Цикл вкл", "Loop on") }
            else { lang.text("Цикл выкл", "Loop off") };
        ui.text("repeat", repeat);
        let sound = self.movie.as_ref().is_ok_and(Movie::sound);
        ui.text("volume", if self.muted || !sound { 0 } else { self.volume }.to_string());
        ui.text("mute", if !sound { lang.text("Без звука", "No audio").into() }
            else if self.muted { lang.text("Включить", "Unmute").into() }
            else { format!("{}%", (self.volume + 5) / 10) });
        match &self.movie {
            Ok(movie) => {
                if self.buffering {
                    ui.text("format",lang.text("Поиск кадра…","Seeking…"));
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
                movie.decode(movie.frame_at(launch.start_ms.min(movie.duration())))?;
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
