//! Controls use the desktop's active palette, language and input routing.
use super::{Error, Player, SPEEDS, VideoApp, controls::Bar};
use crate::{
    apps::{AppCx, AppKind, Request},
    color::Color,
    geom::Rect,
    gfx::Paint,
    icons::Icon,
    input::Key,
    tokens::{TextStyle, text},
    ui::{Ui, id2},
};
use alloc::format;
use orbita_abi::appearance::Language;

impl Error {
    fn message(self, lang: Language) -> &'static str {
        match self {
            Self::Open => lang.text("Файл недоступен", "File unavailable"),
            Self::Format => lang.text("Неверный формат AVI", "Invalid AVI file"),
            Self::Codec => lang.text("Нужен кодек MJPEG", "MJPEG required"),
            Self::Limit => lang.text("Превышен лимит видео", "Video exceeds limits"),
            Self::Frame => lang.text("Повреждён кадр JPEG", "Damaged JPEG frame"),
        }
    }
}

impl VideoApp {
    /// Draw one player frame. The desktop can sleep when playback is paused.
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        if body.w < 188. || body.h < 116. {
            if let Ok(player) = &mut self.player {
                player.last = None;
            }
            if self.audio.take().is_some() {
                cx.requests.push(Request::VideoAudio {
                    owner: cx.wid,
                    track: None,
                });
            }
            return;
        }
        let scope = cx.id("video");
        let lang = cx.settings.language;
        if let Ok(player) = &mut self.player {
            if self.demo && player.picture.is_none() && !cx.ui.look.animations {
                player.playing = false;
            }
            let subtitles = self.subtitles.available();
            let bar = self
                .controls
                .before(cx, player, subtitles, &self.folder, body);
            if let Err(error) = player.decode() {
                self.player = Err(error);
            } else {
                player.draw(cx.ui, scope, body, self.controls.cover);
                if !self.controls.captions_hidden {
                    if let Some(cue) = self.subtitles.at(player.position) {
                        subtitle(cx.ui, body, &bar, cue);
                    }
                }
                if self.controls.info {
                    let m = &player.movie;
                    let info = format!(
                        "{} × {}   ·   {:.1} fps   ·   MJPEG{}",
                        m.width,
                        m.height,
                        m.fps,
                        if m.has_audio() { " + PCM" } else { "" }
                    );
                    let label = &self.name;
                    let w = cx
                        .ui
                        .p
                        .measure(&text::LABEL_SM, &info)
                        .max(cx.ui.p.measure(&text::LABEL_MD, label))
                        + 36.;
                    let pane = Rect::new(body.x + 14., body.y + 14., w.min(body.w - 28.), 64.);
                    cx.ui
                        .p
                        .rect(pane, 16., Paint::Solid(Color::BLACK.fade(0.76)));
                    let (title, format) = pane.inset_xy(16., 10.).split_top(24.);
                    cx.ui
                        .p
                        .text_in(title, &text::LABEL_MD, label, Color::WHITE, 0.);
                    cx.ui
                        .p
                        .text_in(format, &text::LABEL_SM, &info, Color::WHITE.fade(0.78), 0.);
                }
                self.controls
                    .after(cx, player, subtitles, &self.folder, body, bar);
            }
        }
        let ui = &mut *cx.ui;
        // The AC'97 refill loop advances the cursor independently. Replace it
        // only after discontinuities, never on an ordinary display tick.
        let active = self.player.as_ref().ok().filter(|p| {
            cx.settings.mixer.pcm
                && p.movie.has_audio()
                && !p.suspended
                && p.playing
                && ui.active != Some(id2(scope, 2))
        });
        let stamp = active.map(|p| (p.revision, p.speed));
        if self.audio != stamp {
            self.audio = stamp;
            let track = active.and_then(|p| p.movie.track(p.position, SPEEDS[p.speed]));
            cx.requests.push(Request::VideoAudio {
                owner: cx.wid,
                track,
            });
        }
        if let Err(error) = &self.player {
            let theme = ui.theme;
            let area = body.inset_xy(12., 6.);
            let open = Rect::new(area.right() - 36., area.y, 36., 32.);
            let folder = ui.icon_button(id2(scope, 1), open, Icon::IFolder, false);
            if folder.hovered {
                ui.show_tooltip(lang.text("Открыть папку", "Open folder"), open);
            }
            if folder.clicked {
                cx.requests
                    .push(Request::Open(AppKind::Files, Some(self.folder.clone())));
            }
            let mut message = area.center_box(area.w, 24.);
            message.y -= 14.;
            ui.p.text_in(
                message,
                &text::LABEL_MD,
                error.message(lang),
                theme.danger,
                0.5,
            );
            message.y += 28.;
            let hint = if area.w >= 272. {
                lang.text(
                    "AVI · MJPEG · до 1920×1080 и 8 МиБ",
                    "AVI · MJPEG · up to 1920×1080 and 8 MiB",
                )
            } else {
                "AVI · MJPEG"
            };
            ui.p.text_in(message, &text::BODY_SM, hint, theme.ink_muted, 0.5);
        }
    }
}

impl Player {
    pub(super) fn keyboard(&mut self, ui: &mut Ui) {
        let input = &ui.input;
        if input.pressed(Key::Space) || input.pressed(Key::Enter) {
            self.toggle();
        } else if input.pressed(Key::Home) {
            self.seek(0.);
        } else if input.pressed(Key::End) {
            self.seek(self.movie.duration());
        } else if input.pressed(Key::Left) || input.pressed(Key::Right) {
            let step = if input.pressed(Key::Left) { -1 } else { 1 };
            if input.mods.ctrl {
                self.step(step);
            } else {
                self.seek(self.position + step as f64 * if input.mods.shift { 5. } else { 1. });
            }
        } else if input.pressed(Key::Up) {
            self.speed = (self.speed + 1).min(SPEEDS.len() - 1);
        } else if input.pressed(Key::Down) {
            self.speed = self.speed.saturating_sub(1);
        } else if input.pressed(Key::Char('l')) {
            self.repeat = !self.repeat;
        } else {
            return;
        }
        ui.keys_taken = true;
        ui.anims.mark_active();
    }

    fn draw(&self, ui: &mut Ui, scope: u64, body: Rect, cover: bool) {
        ui.p.rect(body, 0., Paint::Solid(Color::BLACK));
        if let Some(photo) = &self.picture {
            let (w, h) = (self.movie.width as f32, self.movie.height as f32);
            let scale = if cover {
                (body.w / w).max(body.h / h)
            } else {
                (body.w / w).min(body.h / h)
            };
            let scale = scale.min(8192. / (ui.p.scale * w.max(h)));
            if cover {
                ui.p.push_clip(body, 0.);
            }
            ui.p.media_frame(
                scope,
                body.center_box(w * scale, h * scale),
                photo.identity,
                &photo.image,
            );
            if cover {
                ui.p.pop_clip();
            }
        }
        if self.playing && !self.suspended {
            ui.anims.mark_active();
        }
    }
}

fn subtitle(ui: &mut Ui, body: Rect, bar: &Bar, caption: &str) {
    let size = ui.views.video.font.min((body.h / 9.).max(14.));
    let style = TextStyle {
        size,
        line: size * 1.30,
        ..text::LABEL_MD
    };
    let lines = caption.lines().take(3).count();
    let bottom = body.bottom() - 18. - (body.bottom() - bar.rect.y - 6.) * bar.opacity;
    let y = (bottom - lines as f32 * style.line).max(body.y + 6.);
    for (i, line) in caption.lines().take(3).enumerate() {
        let width = (ui.p.measure(&style, line) + 20.).min(body.w - 20.);
        let r = Rect::new(
            body.center().x - width / 2.,
            y + i as f32 * style.line,
            width,
            style.line,
        );
        ui.p.rect(r, 4., Paint::Solid(Color::BLACK.fade(0.77)));
        ui.p.text_in(r.inset_xy(9., 0.), &style, line, Color::WHITE, 0.5);
    }
}
