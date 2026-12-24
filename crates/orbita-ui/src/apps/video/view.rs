//! Controls use the desktop's active palette, language and input routing.
use super::{CaptionChoice, Error, Player, SPEEDS, VideoApp, caption_menu, controls::CC};
use crate::{
    apps::{AppCx, AppKind, Request},
    color::Color,
    geom::Rect,
    gfx::Paint,
    icons::Icon,
    input::Key,
    tokens::text,
    ui::{Ui, id2},
};
use alloc::format;
use orbita_abi::appearance::Language;

impl Error {
    fn message(self, lang: Language) -> &'static str {
        match self {
            Self::Opening => lang.text("Открытие", "Opening"),
            Self::Open => lang.text("Файл недоступен", "File unavailable"),
            Self::Format => lang.text("Неверный формат файла", "Invalid video file"),
            Self::Codec => lang.text("Неподдерживаемый кодек", "Unsupported codec"),
            #[cfg(all(target_os = "uefi", not(target_feature = "sse2")))]
            Self::RequiresSse2 => lang.text(
                "Для H.264 нужна сборка SSE2",
                "H.264 requires the SSE2 build",
            ),
            Self::Limit => lang.text("Превышен лимит видео", "Video exceeds limits"),
            Self::Frame => lang.text("Повреждён кадр", "Damaged frame"),
        }
    }
}

impl VideoApp {
    /// Draw one player frame. The desktop can sleep when playback is paused.
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        self.edges = None;
        if self.opening.is_some() {
            self.loading_view(cx, body);
            return;
        }
        if body.w < 188. || body.h < 116. {
            if let Ok(player) = &mut self.player {
                player.last = None;
            }
            if !self.standalone() && self.audio.take().is_some() {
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
            if player.movie.audio_only.is_none() {
                self.subtitles.initialize(cx.sys, lang);
            }
            let subtitles = player.movie.audio_only.is_none() && self.subtitles.available();
            let cc = id2(scope, CC);
            if subtitles
                && let Some(choice) = cx
                    .ui
                    .take_popup_result(cc)
                    .and_then(|i| CaptionChoice::from_index(i, self.subtitles.len()))
            {
                match choice {
                    CaptionChoice::Off => self.controls.captions_hidden = true,
                    CaptionChoice::Style(choice) => self.subtitles.style = choice,
                    CaptionChoice::Language(index) => {
                        if self.subtitles.choose(cx.sys, index) {
                            self.controls.captions_hidden = false;
                        } else {
                            use crate::shell::{Notice, Status};
                            cx.notify(
                                Notice::new(
                                    lang.text("Субтитры недоступны", "Captions unavailable"),
                                    lang.text(
                                        "Проверьте формат и кодировку UTF-8",
                                        "Check the format and UTF-8 encoding",
                                    ),
                                    Status::Warning,
                                )
                                .from_app(AppKind::Video),
                            );
                        }
                    }
                }
                cx.ui.anims.mark_active();
            }
            self.controls.captions_ready = self.subtitles.selected().is_some();
            let held = self.controls.queue.panel_open().then(|| cx.ui.hold_input());
            let bar = self
                .controls
                .before(cx, player, subtitles, &self.folder, body);
            player.pipeline.sound = cx.settings.mixer.pcm
                && player.playing
                && !player.suspended
                && !self.controls.queue.loading()
                && !self.controls.scrub.active
                && cx.ui.active != Some(id2(scope, 2));
            let reply = if self.controls.queue.loading() {
                Ok(true)
            } else {
                player.service(cx.sys)
            };
            if matches!(reply, Ok(true)) {
                cx.ui.anims.mark_active();
            }
            if let Err(error) = reply {
                self.player = Err(error);
            } else {
                let (tint, target) = if player.movie.audio_only.is_some() {
                    let artwork = player.recording(
                        cx.ui,
                        scope,
                        body,
                        Some((&self.name, &bar, &mut self.edges, lang)),
                    );
                    (None, artwork)
                } else {
                    player.draw_with_halo(
                        cx.ui,
                        scope,
                        body,
                        self.controls.cover,
                        Some(&mut self.controls.halo),
                    )
                };
                if let Some(page) = &mut self.catalogue {
                    page.library
                        .player_arrival(cx.ui, body, target, &self.name, &self.folder);
                }
                cx.ui.p.fresh_lenses();
                if player.pipeline.waiting || self.controls.queue.loading() {
                    cx.ui.activity(body.center_box(30., 30.), Color::WHITE);
                }
                if !self.controls.captions_hidden
                    && let Some(track) = self.subtitles.track()
                {
                    let header = if bar.header {
                        cx.ui.views.video.margin + 55.
                    } else {
                        0.
                    };
                    let bottom = (body.bottom() - bar.rect.y - 5.).max(0.);
                    let area = body
                        .inset_xy(8., 10.)
                        .split_top(header * bar.opacity)
                        .1
                        .split_bottom(bottom * bar.opacity)
                        .0;
                    track.paint_tinted(cx.ui, area, player.position, self.subtitles.style, tint);
                }
                if self.controls.info {
                    let m = &player.movie;
                    let info = if let Some(audio) = m.audio_only {
                        format!(
                            "{}{}   ·   {}   ·   {}",
                            m.codec(),
                            m.audio_description(),
                            super::sample_rate(lang, audio.rate),
                            super::channel_layout(lang, audio.channels)
                        )
                    } else {
                        format!(
                            "{} × {}   ·   {:.1} fps   ·   {}{}",
                            m.width,
                            m.height,
                            m.fps,
                            m.codec(),
                            m.audio_description()
                        )
                    };
                    let label = &self.name;
                    let w = cx
                        .ui
                        .p
                        .measure(&text::LABEL_SM, &info)
                        .max(cx.ui.p.measure(&text::LABEL_MD, label))
                        + 36.;
                    let top = if bar.header {
                        cx.ui.views.video.margin + 58.
                    } else {
                        14.
                    };
                    let pane = Rect::new(body.x + 14., body.y + top, w.min(body.w - 28.), 64.);
                    let fill = Color::BLACK.fade(0.76);
                    if cx.ui.views.video.glass {
                        cx.ui.lens(pane, 21., fill);
                    } else {
                        cx.ui.p.rect(pane, 16., Paint::Solid(fill));
                    }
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
                if let Some(rect) = self.controls.captions_requested.take() {
                    let selected = self
                        .subtitles
                        .selected()
                        .filter(|_| !self.controls.captions_hidden);
                    caption_menu(
                        cx.ui,
                        cc,
                        rect,
                        self.subtitles.labels(lang),
                        selected,
                        self.subtitles.style,
                        lang,
                    );
                }
            }
            if let Some(held) = held {
                cx.ui.resume_input(held);
            }
            if let Ok(player) = self.player.as_mut() {
                self.controls.queue.panel(cx, player, body);
            }
        }
        let ui = &mut *cx.ui;
        // Standalone audio is synchronized after the shade and window
        // transitions, including frames on which this view is not drawn.
        let dragging = self.controls.scrub.active || ui.active == Some(id2(scope, 2));
        if !self.standalone()
            && let Some(track) = self.sound_update(cx.settings.mixer.pcm, dragging)
        {
            cx.requests.push(Request::VideoAudio {
                owner: cx.wid,
                track,
            });
        }
        if let Err(error) = &self.player {
            let theme = ui.theme;
            let area = body.inset_xy(12., 6.);
            let open = Rect::new(area.right() - 36., area.y, 36., 32.);
            if self.catalogue.is_some() {
                let back = Rect::new(area.x, area.y, 40., 36.);
                let hit = ui.icon_button(id2(scope, 53), back, Icon::IGrid, false);
                if hit.hovered {
                    ui.show_tooltip(lang.text("Медиатека", "Library"), back);
                }
                if hit.clicked || (cx.focused && !ui.keys_taken && ui.input.pressed(Key::Escape)) {
                    cx.requests.push(Request::Open(AppKind::Photos, None));
                }
            }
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
                    "AVI, MP4, MOV, WebM · до 8 МиБ",
                    "AVI, MP4, MOV, WebM · up to 8 MiB",
                )
            } else {
                "AVI · MP4 · MOV · WebM"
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

    pub(super) fn draw(&self, ui: &mut Ui, scope: u64, body: Rect, cover: bool) {
        if self.movie.audio_only.is_some() {
            let _ = self.recording(ui, scope, body, None);
            return;
        }
        let _ = self.draw_with_halo(ui, scope, body, cover, None);
    }

    fn draw_with_halo(
        &self,
        ui: &mut Ui,
        scope: u64,
        body: Rect,
        cover: bool,
        halo: Option<&mut super::cinema::Halo>,
    ) -> (Option<Color>, Option<Rect>) {
        let mut target = None;
        ui.p.rect(body, 0., Paint::Solid(Color::BLACK));
        let mut tint = None;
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
            let frame = body.center_box(w * scale, h * scale);
            target = Some(frame.intersect(&body));
            if let Some(halo) = halo {
                tint = halo.paint(ui, scope, body, frame, photo);
            }
            ui.p.media_frame(scope, frame, photo.identity, &photo.image);
            if cover {
                ui.p.pop_clip();
            }
        }
        if self.playing && !self.suspended {
            ui.anims.mark_active();
        }
        (tint, target)
    }
}
