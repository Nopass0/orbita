//! Controls use the desktop's active palette, language and input routing.
use super::{Error, Player, SPEEDS, VideoApp};
use crate::{
    apps::{AppCx, AppKind, Request},
    color::Color,
    geom::{Rect, Vec2},
    gfx::Paint,
    icons::Icon,
    input::Key,
    tokens::{radius, text},
    ui::{ButtonKind, ButtonSize, CursorKind, Ui, id2},
};
use alloc::{format, string::String};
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

fn timestamp(seconds: f64) -> String {
    let secs = seconds as u32;
    format!("{:02}:{:02}", secs / 60, secs % 60)
}

impl VideoApp {
    /// Draw one player frame. The desktop can sleep when playback is paused.
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        if body.w < 194. || body.h < 144. {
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
        let ui = &mut *cx.ui;
        let theme = ui.theme;
        let (header, area) = body.inset_xy(14., 8.).split_top(36.);
        let (mut caption, open) = header.split_right(32.);
        let open = Rect::new(open.x, open.y, 32., 30.);
        let folder = ui.icon_button(id2(scope, 1), open, Icon::IFolder, false);
        if folder.hovered {
            ui.show_tooltip(lang.text("Открыть папку", "Open folder"), open);
        }
        if folder.clicked {
            cx.requests
                .push(Request::Open(AppKind::Files, Some(self.folder.clone())));
        }
        if let Ok(p) = &self.player {
            let m = &p.movie;
            let audio = if m.has_audio() && cx.settings.mixer.pcm {
                "PCM"
            } else {
                lang.text("Без звука", "Silent")
            };
            let info = if caption.w > 330. {
                format!(
                    "{} × {}   ·   {:.1} fps   ·   {audio}",
                    m.width, m.height, m.fps
                )
            } else {
                String::from(audio)
            };
            let length = ui.p.measure(&text::LABEL_SM, &info) + 8.;
            let (left, right) = caption.split_right(length);
            caption = left;
            ui.p.text_in(right, &text::LABEL_SM, &info, theme.ink_muted, 0.);
        }
        let name = ui.p.ellipsize(&text::LABEL_MD, &self.name, caption.w - 8.);
        ui.p.text_in(caption, &text::LABEL_MD, &name, theme.ink, 0.);
        if let Ok(player) = &mut self.player {
            if self.demo && player.picture.is_none() && !ui.look.animations {
                player.playing = false;
            }
            if let Err(error) = player.ui(ui, scope, lang, area, cx.focused) {
                self.player = Err(error);
            }
        }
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
            ui.p.rect(area, radius::MD, Paint::Solid(theme.surface_sunken));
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
                    "AVI · MJPEG · до 1280×720 и 8 МиБ",
                    "AVI · MJPEG · up to 1280×720 and 8 MiB",
                )
            } else {
                "AVI · MJPEG"
            };
            ui.p.text_in(message, &text::BODY_SM, hint, theme.ink_muted, 0.5);
        }
    }
}

impl Player {
    fn keyboard(&mut self, ui: &mut Ui) {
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

    fn ui(
        &mut self,
        ui: &mut Ui,
        scope: u64,
        lang: Language,
        area: Rect,
        focused: bool,
    ) -> Result<(), Error> {
        let (screen, controls) = area.split_bottom(76.);
        let (timeline, row) = controls.split_top(32.);
        let slider = id2(scope, 2);
        self.tick(ui.now, ui.active == Some(slider));
        if focused && ui.popup.is_none() && !ui.keys_taken {
            self.keyboard(ui);
        }
        let click = ui.interact(id2(scope, 3), screen);
        if click.hovered {
            ui.cursor = CursorKind::Hand;
        }
        if click.clicked {
            self.toggle();
            ui.anims.mark_active();
        }
        let theme = ui.theme;
        let (left, rest) = timeline.split_left(52.);
        let (track, right) = rest.split_right(52.);
        let mut value = (self.position / self.movie.duration()) as f32;
        if ui.slider(slider, track.inset_xy(2., 9.), &mut value) {
            self.seek(f64::from(value) * self.movie.duration());
            ui.anims.mark_active();
        }
        self.buttons(ui, scope, lang, row);
        ui.p.text_in(
            left,
            &text::MONO_SM,
            &timestamp(self.position),
            theme.ink,
            0.,
        );
        ui.p.text_in(
            right,
            &text::MONO_SM,
            &timestamp(self.movie.duration()),
            theme.ink_muted,
            1.,
        );
        self.decode()?;
        if let Some(photo) = &self.picture {
            ui.p.rect(screen, radius::MD, Paint::Solid(Color::BLACK));
            let (w, h) = (self.movie.width as f32, self.movie.height as f32);
            // Both preview renderers accept at most 384×240 physical px.
            let scale = (screen.w / w)
                .min(screen.h / h)
                .min(382. / (ui.p.scale * w))
                .min(238. / (ui.p.scale * h));
            let card = screen.center_box(w * scale, h * scale);
            ui.p.bitmap_card(card, radius::SM, Color::BLACK, || {
                Some((photo.identity, photo.image.clone()))
            });
        }
        if self.playing && !self.suspended {
            ui.anims.mark_active();
        }
        Ok(())
    }

    fn buttons(&mut self, ui: &mut Ui, scope: u64, lang: Language, row: Rect) {
        let center = row.center_box(40., 40.);
        let left = Rect::new(center.x - 42., center.y + 2., 36., 36.);
        let right = Rect::new(center.right() + 6., left.y, 36., 36.);
        for (n, rect, icon, tip, direction) in [
            (
                5,
                left,
                Icon::IChevL,
                lang.text("Кадр назад", "Previous frame"),
                -1,
            ),
            (
                6,
                right,
                Icon::IChevR,
                lang.text("Кадр вперёд", "Next frame"),
                1,
            ),
        ] {
            let r = ui.icon_button(id2(scope, n), rect, icon, false);
            if r.hovered {
                ui.show_tooltip(tip, rect);
            }
            if r.clicked {
                self.step(direction);
                ui.anims.mark_active();
            }
        }
        if row.w >= 310. {
            let speed = Rect::new(row.x, row.y + 7., 80., 30.);
            if let Some(index) = ui.select(
                id2(scope, 7),
                speed,
                &["0.25×", "0.5×", "1×", "1.5×", "2×"],
                self.speed,
            ) {
                self.speed = index;
            }
            let repeat = Rect::new(row.right() - 80., speed.y, 80., 30.);
            let kind = if self.repeat {
                ButtonKind::Primary
            } else {
                ButtonKind::Neutral
            };
            if ui
                .button(
                    id2(scope, 8),
                    repeat,
                    lang.text("Повтор", "Repeat"),
                    kind,
                    ButtonSize::Sm,
                    None,
                )
                .clicked
            {
                self.repeat = !self.repeat;
                ui.anims.mark_active();
            }
        }
        let play = id2(scope, 4);
        let r = ui.interact(play, center);
        if r.clicked {
            self.toggle();
            ui.anims.mark_active();
        }
        if r.hovered {
            ui.cursor = CursorKind::Hand;
            let label = if self.playing {
                lang.text("Пауза", "Pause")
            } else {
                lang.text("Пуск", "Play")
            };
            ui.show_tooltip(label, center);
        }
        let t = ui.theme;
        let h = ui.hover_t(play, r.hovered);
        let background = if r.down {
            t.accent_pressed
        } else {
            t.accent.mix(t.accent_hover, h)
        };
        ui.p.rect(center, 20., Paint::Solid(background));
        let p = center.center();
        let fg = Paint::Solid(t.on_accent);
        if self.playing {
            for x in [p.x - 6., p.x + 2.] {
                ui.p.rect(Rect::new(x, p.y - 7., 4., 14.), 1.5, fg);
            }
        } else {
            let pts = [
                Vec2::new(p.x - 5., p.y - 8.),
                Vec2::new(p.x + 8., p.y),
                Vec2::new(p.x - 5., p.y + 8.),
            ];
            ui.p.polyline(&pts, true, 0., 1., fg, center);
        }
    }
}
