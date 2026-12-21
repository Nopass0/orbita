//! Orbita's video-only player. A process owns its file, time base, compressed
//! sample index and RGB buffer. The desktop receives only the current picture.
mod player;
mod stream;

use orbita_sdk::{
    sys::{appearance::{Language, snapshot}, time::now_ms},
    view::{self, Event, Ui, ViewError, media},
};
use player::{Clock, Playlist, timestamp};
use std::process::ExitCode;
use stream::{Error, Movie};

#[derive(Clone, Copy)]
enum Action { Previous, Back, Toggle, Forward, Next, Repeat, Folder, Seek }

const ACTIONS: &[(&str, Action)] = &[
    ("video.previous", Action::Previous),
    ("video.back", Action::Back),
    ("video.toggle", Action::Toggle),
    ("video.forward", Action::Forward),
    ("video.next", Action::Next),
    ("video.repeat", Action::Repeat),
    ("video.folder", Action::Folder),
    ("video.seek", Action::Seek),
];

fn language() -> Language {
    snapshot().map(|s| s.appearance.language).unwrap_or_default()
}

fn message(err: Error, lang: Language) -> &'static str {
    match err {
        Error::Read => lang.text("Ошибка чтения файла", "Cannot read this file"),
        Error::Invalid => lang.text("Повреждённый кадр или файл", "Damaged frame or file"),
        Error::Codec => lang.text("Нужен MJPEG или Y4M", "Use MJPEG or Y4M"),
        Error::Limit => lang.text("Превышен лимит размера", "Size limit exceeded"),
        Error::Display => lang.text("Кадр отклонён", "Frame rejected"),
    }
}

struct Player {
    playlist: Playlist,
    clock: Clock,
    movie: Result<Movie, Error>,
    lang: Language,
    last_second: u64,
}

impl Player {
    fn new(playlist: Playlist) -> Self {
        Self {
            playlist,
            clock: Clock::start(0, false, 0),
            movie: Err(Error::Read),
            lang: Language::default(),
            last_second: u64::MAX,
        }
    }

    fn select(&mut self, ui: &mut Ui) {
        // Release the previous frame buffer before allocating another movie.
        self.movie = Err(Error::Read);
        self.movie = self.playlist.open();
        let duration = self.movie.as_ref().map_or(0, Movie::duration);
        self.clock = Clock::start(duration, self.playlist.current().is_none(), now_ms());
        self.last_second = u64::MAX;
        ui.text("track", self.playlist.title());
    }

    fn event(&mut self, event: Event<Action>, ui: &mut Ui) {
        let playing = self.clock.playing;
        self.clock.advance(now_ms());
        match event {
            Event::Mount => self.select(ui),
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
            Event::Action(Action::Toggle) if self.movie.is_err() => self.select(ui),
            Event::Action(action) => self.clock.control(action),
            Event::Timer => {}
        }
        let mut refresh = !matches!(event, Event::Timer)
            || self.last_second != self.clock.position / 1000 || playing != self.clock.playing;
        let mut delay = 0;
        if let Ok(movie) = self.movie.as_mut() {
            let index = movie.frame_at(self.clock.position);
            let decoded = movie.decode(index).and_then(|changed| {
                if changed && !media::present(&movie.pixels, movie.width, movie.height) {
                    return Err(Error::Display);
                }
                Ok(())
            });
            if let Err(err) = decoded {
                self.movie = Err(err);
                self.clock = Clock::start(0, false, now_ms());
                refresh = true;
            } else if self.clock.playing {
                let deadline = movie.rate().time(index + 1);
                let due = deadline.saturating_sub(self.clock.position);
                delay = due.saturating_sub(now_ms().wrapping_sub(self.clock.stamp())).max(1) as u32;
            }
        }
        ui.timer(delay);
        ui.text("progress", self.clock.progress().to_string());
        if refresh {
            self.last_second = self.clock.position / 1000;
            self.lang = language();
            self.labels(ui);
        }
    }

    fn labels(&self, ui: &mut Ui) {
        let lang = self.lang;
        ui.text("position", timestamp(self.clock.position));
        ui.text("duration", timestamp(self.clock.duration));
        let repeat = if self.clock.repeat { lang.text("Цикл вкл", "Loop on") }
            else { lang.text("Цикл выкл", "Loop off") };
        ui.text("repeat", repeat);
        match &self.movie {
            Ok(movie) => {
                ui.text("format", format!("{}  ·  {} × {}  ·  {:.1} fps",
                    movie.codec(), movie.width, movie.height, movie.rate().fps()));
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
    let mut player = Player::new(Playlist::load(std::env::args().nth(1)));
    let result = orbita_sdk::window!("Видео").bindings(ACTIONS)
        .run(|event, ui| player.event(event, ui));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(ViewError::Unavailable) => {
            // Console launches can verify the source and report its duration.
            match player.playlist.open().and_then(|mut movie| {
                movie.decode(0)?;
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
