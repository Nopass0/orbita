//! Same paint and input paths on a desktop or a touch screen. The decoder
//! owns only the bytes received for this element, never a path or a URL.
use super::resources::{Picture, Quality, Resources, Surface, captions::Captions};
use crate::{
    Color,
    apps::video::Embedded,
    geom::Rect,
    gfx::Paint,
    icons::Icon,
    tokens::text,
    ui::{CursorKind, Ui, id2},
};
use alloc::format;
use orbita_abi::appearance::Language;

pub(super) enum PlayTarget {
    Movie(u32),
    Live(u32),
    MediaSource(u32),
}

impl super::Tab {
    // Only the native, visible surface can be targeted. An arbitrary HTML
    // link, label, image or script's click handler is never a media control.
    pub(super) fn play_target(&self) -> Option<PlayTarget> {
        let r = &self.resources;
        if self.panel != super::Panel::Page
            || self.session.hidden
            || self.pending.is_some()
            || self.problem.is_some()
            || r.pip.is_some()
            || r.fullscreen.is_some()
        {
            return None;
        }
        let key = r.visible_video?;
        let tree = &self.document.tree;
        if tree.nodes[tree.index(key)?].tag != "video" {
            return None;
        }
        if r.live_poster(key) == Some(false) {
            return Some(PlayTarget::Live(key));
        }
        if r.unloaded_source() == Some(key) {
            return Some(PlayTarget::MediaSource(key));
        }
        let (loaded, _, clip) = r.loaded_movie()?;
        (loaded == key && !clip.audio_only() && !clip.playing() && clip.size().0 != 0)
            .then_some(PlayTarget::Movie(key))
    }

    // Play is idempotent under repeated key-down events. Do not synthesize
    // a DOM activation, grant a script a gesture or change the audio gate.
    pub(super) fn play_visible_video(&mut self) -> bool {
        match self.play_target() {
            Some(PlayTarget::Live(key)) => self.resources.start_live(key, true),
            Some(PlayTarget::MediaSource(key)) => {
                let Some(start) = self.resources.pending_source_start(key) else {
                    return false;
                };
                *start = Some(super::resources::source::Start {
                    muted: true,
                    volume: 100,
                    #[cfg(feature = "web-timing")]
                    from_script: false,
                });
            }
            Some(PlayTarget::Movie(key)) => {
                let Some(Surface::Movie(clip)) = self.resources.surfaces.get_mut(&key) else {
                    return false;
                };
                clip.play();
            }
            None => return false,
        }
        true
    }
}

impl Resources {
    pub fn freeze(&mut self) {
        self.pip = None;
        self.fullscreen = None;
        self.visible_video = None;
        self.hide_live();
        for surface in self.surfaces.values_mut() {
            if let Surface::Movie(movie) = surface {
                movie.freeze();
            }
        }
    }

    pub fn draw_media(
        &mut self,
        cx: &mut crate::apps::AppCx,
        scope: u64,
        key: u32,
        area: Rect,
        radius: f32,
        cover: bool,
        controls: bool,
        looping: bool,
        allow_pip: bool,
    ) {
        if self.in_pip(key) {
            if let Some(Surface::Movie(movie)) = self.surfaces.get_mut(&key) {
                movie.set_loop(looping);
                if !area.is_empty() {
                    self.placeholder(
                        cx.ui,
                        area,
                        radius,
                        id2(id2(scope, 0x706970), key as u64),
                        controls,
                        cx.settings.language,
                    )
                }
            }
            return;
        }
        if area.is_empty() {
            if let Some(Surface::Movie(movie)) = self.surfaces.get_mut(&key) {
                movie.freeze();
            }
            return;
        }
        let ui = &mut *cx.ui;
        let id = id2(id2(scope, 0x4d44), key as u64);
        let t = ui.theme;
        let lang = cx.settings.language;
        if controls {
            self.captions.apply(ui, key, id);
        }
        if controls
            && let Some(q) = self.quality(key, id)
            && let Some(choice) = ui.take_popup_result(q.owner)
        {
            self.select_quality(key, choice);
            ui.anims.mark_active();
        }
        if let Some(playing) = self.live_poster(key) {
            ui.p.rect(area, radius, Paint::Solid(Color::BLACK));
            ui.push_clip(area, radius);
            if let Some(poster) = self.posters.get_mut(&key) {
                picture(ui, poster, area, radius, cover);
            }
            if playing {
                ui.anims.mark_active();
            }
            if controls {
                let hit = ui.interact(id2(id, 0x31ad), area);
                if hit.hovered {
                    ui.cursor = CursorKind::Hand;
                }
                let slot = area.center_box(area.w.min(124.), area.h.min(46.));
                let pill = if slot.w >= 98. {
                    slot
                } else {
                    slot.center_box(slot.h.min(slot.w), slot.h.min(slot.w))
                };
                if ui.views.browser.media_glass {
                    ui.p.fresh_lenses();
                    ui.lens(pill, pill.h * 0.5, Color::BLACK.fade(0.54));
                } else {
                    ui.p.rect(
                        pill,
                        pill.h * 0.5,
                        Paint::Solid(t.surface_raised.fade(0.75)),
                    );
                }
                let (symbol, label) = if pill.w >= 98. {
                    pill.split_left(44.)
                } else {
                    (pill, Rect::new(0., 0., 0., 0.))
                };
                let icon = symbol.center_box(18., 18.);
                if playing {
                    ui.activity(icon, Color::WHITE);
                } else {
                    ui.icon(Icon::IPlay, icon, Color::WHITE);
                }
                if label.w > 0. {
                    ui.p.text_in(
                        label,
                        &text::LABEL_MD,
                        if playing {
                            lang.text("Стоп", "Stop")
                        } else {
                            lang.text("Эфир", "Live")
                        },
                        Color::WHITE,
                        0.,
                    );
                }
                if hit.clicked {
                    self.start_live(key, !playing);
                    ui.anims.mark_active();
                }
            }
            ui.pop_clip();
            return;
        }
        let offer = if self.fullscreen.is_none() && controls
            && area.w >= 156.
            && area.h >= 104.
            && matches!(self.surfaces.get(&key),Some(Surface::Movie(m)) if !m.audio_only()) {
            if allow_pip { 2 } else { 1 }
        } else {
            0
        };
        let quality = self.quality(key, id);
        if let Some(poster) = self.posters.get_mut(&key)
            && self
                .surfaces
                .get(&key)
                .is_none_or(|s| matches!(s,Surface::Movie(m) if m.shows_poster()))
        {
            ui.p.rect(area, radius, Paint::Solid(Color::BLACK));
            ui.push_clip(area, radius);
            picture(ui, poster, area, radius, cover);
            if let Some(Surface::Movie(movie)) = self.surfaces.get_mut(&key) {
                movie.freeze();
                movie.set_loop(looping);
                if controls {
                    if let Some((q, slot)) = transport(
                        ui,
                        id,
                        area,
                        movie,
                        quality,
                        lang,
                        &self.captions,
                        key,
                        offer,
                    ) {
                        self.quality_menu(ui, key, q, slot, lang);
                    }
                    if offer != 0 {
                        self.video_buttons(ui, key, id, area, lang, allow_pip);
                    }
                }
            }
            ui.pop_clip();
            return;
        }
        let Some(surface) = self.surfaces.get_mut(&key) else {
            ui.p.rect(area, radius, Paint::Solid(t.surface_sunken));
            let size = 26f32.min(area.w).min(area.h);
            let slot = area.center_box(size, size);
            if self.busy() {
                ui.activity(slot, t.accent_text);
            } else {
                ui.icon(Icon::IImage, slot, t.ink_faint);
            }
            return;
        };
        match surface {
            Surface::Picture(photo) => picture(ui, photo, area, radius, cover),
            Surface::Movie(clip) => {
                clip.set_loop(looping);
                ui.p.rect(area, radius, Paint::Solid(Color::BLACK));
                ui.push_clip(area, radius);
                if clip.draw_attached(cx, id, area) {
                    if !clip.audio_only() {
                        let bottom = if controls && area.h > cx.ui.views.browser.media_height + 32.
                        {
                            cx.ui.views.browser.media_height + 6.
                        } else {
                            0.
                        };
                        self.captions.paint(
                            cx.ui,
                            key,
                            area.split_bottom(bottom).0,
                            clip.position(),
                        );
                    }
                    if controls {
                        if let Some((q, slot)) = transport(
                            cx.ui,
                            id,
                            area,
                            clip,
                            quality,
                            lang,
                            &self.captions,
                            key,
                            offer,
                        ) {
                            self.quality_menu(cx.ui, key, q, slot, lang);
                        }
                        if offer != 0 {
                            self.video_buttons(cx.ui, key, id, area, lang, allow_pip);
                        }
                    } else if clip.playing() {
                        cx.ui.anims.mark_active();
                    }
                } else {
                    cx.ui
                        .icon(Icon::IFilmstrip, area.center_box(24., 24.), Color::WHITE);
                }
                cx.ui.pop_clip();
            }
        }
    }
}

fn picture(ui: &mut Ui, photo: &mut Picture, area: Rect, radius: f32, cover: bool) {
    let (w, h) = photo.dimensions();
    let r = if cover {
        area
    } else {
        let scale = (area.w / w as f32).min(area.h / h as f32);
        area.center_box(w as f32 * scale, h as f32 * scale)
    };
    let frame = photo.frame(ui);
    ui.p.bitmap_card(r, radius, ui.theme.surface_raised, || Some(frame));
}

// Timeline and play button share the page's gesture arbitration. A vertical
// scroll which started on the track must neither seek nor toggle playback.
fn transport(
    ui: &mut Ui,
    id: u64,
    area: Rect,
    movie: &mut Embedded,
    quality: Option<Quality>,
    lang: Language,
    captions: &Captions,
    media: u32,
    offer: u8,
) -> Option<(Quality, Rect)> {
    let mut choose = None;
    let duration = movie.duration();
    let playing = movie.playing();
    if playing {
        ui.anims.mark_active();
    }
    let d = ui.views.browser;
    let height = d.media_height;
    let radius = d.media_radius.min(height * 0.5);
    let large = area.w >= 118. && area.h >= height + 20. && duration > 0.;
    let visible =
        movie.audio_only() || !playing || movie.buffering() || ui.touch || ui.hovering(area);
    let alpha = ui.hover_t(id, visible);
    let mut toggle = false;
    if large && alpha > 0.01 {
        let margin = 6f32.min(area.w * 0.025);
        let bar = area.inset(margin).split_bottom(height).1;
        ui.p.push_opacity(alpha);
        if d.media_glass {
            ui.p.fresh_lenses();
            ui.lens(bar, radius, Color::BLACK.fade(0.64));
        } else {
            ui.p.rect(bar, radius, Paint::Solid(Color::BLACK.fade(0.84)));
        }
        let size = height.min(40.);
        let mut row = bar.inset_xy(3., 0.);
        let options = quality.is_some() && d.media().any(|a| a == 5);
        let cc = if movie.audio_only() {
            None
        } else {
            captions.enabled(media)
        };
        let mut widths = [
            size,
            0.,
            65.,
            size,
            84.,
            if options { 65. } else { 0. },
            if cc.is_some() { size } else { 0. },
        ];
        if options && row.w < 399. {
            widths[2] = 0.;
        }
        if !movie.has_audio() {
            widths[3] = 0.;
            widths[4] = 0.;
        }
        // Reduce secondary controls before sacrificing a usable seek rail.
        for optional in [4, 2, 5, 3, 6] {
            let occupied = d.media().map(|i| widths[i]).sum::<f32>();
            if row.w - occupied < 56. {
                widths[optional] = 0.;
            }
        }
        widths[1] = (row.w - d.media().map(|i| widths[i]).sum::<f32>()).max(0.);
        for action in d.media() {
            let width = widths[action];
            if width <= 0. {
                continue;
            }
            let (slot, rest) = row.split_left(width);
            row = rest;
            let owner = id2(id, 10 + action as u64);
            match action {
                0 | 3 => {
                    let click = ui.interact(owner, slot);
                    if click.hovered {
                        ui.cursor = CursorKind::Hand;
                    }
                    if click.clicked {
                        if action == 0 {
                            toggle = true;
                        } else {
                            if movie.muted() && movie.volume() == 0 {
                                movie.set_volume(70);
                            }
                            movie.set_muted(!movie.muted());
                        }
                    }
                    let icon = match action {
                        0 if playing => Icon::IPause,
                        0 => Icon::IPlay,
                        _ if movie.muted() => Icon::IMute,
                        _ => Icon::IVolume,
                    };
                    let size = 15. + 2. * ui.hover_t(owner, click.hovered && !click.down);
                    ui.icon(icon, slot.center_box(size, size), Color::WHITE);
                }
                1 => {
                    let mut progress = (movie.position() / duration).clamp(0., 1.) as f32;
                    let track = slot.center_box(width - 20., 6.);
                    if ui.slider(owner, track, &mut progress) {
                        movie.seek(duration * progress as f64);
                    }
                    if movie.loading() && !movie.live() {
                        let buffered = (movie.buffered() / duration).clamp(0., 1.) as f32;
                        let width = (buffered * track.w).max(2.);
                        let line = Rect::new(track.x, slot.bottom() - 6., track.w, 2.);
                        ui.p.rect(line, 1., Paint::Solid(Color::WHITE.fade(0.21)));
                        ui.p.rect(
                            line.split_left(width).0,
                            1.,
                            Paint::Solid(Color::WHITE.fade(0.90)),
                        );
                    }
                }
                2 if movie.live() => {
                    let hit = ui.interact(owner, slot);
                    if hit.hovered {
                        ui.cursor = CursorKind::Hand;
                    }
                    if hit.clicked {
                        movie.seek((movie.buffered() - 0.35).max(0.));
                        movie.play();
                    }
                    let edge = movie.buffered() - movie.position() < 1.;
                    let dot = slot.split_left(15.).0.center_box(7., 7.);
                    ui.p.rect(
                        dot,
                        3.5,
                        Paint::Solid(if edge {
                            ui.theme.danger
                        } else {
                            Color::WHITE.fade(0.44)
                        }),
                    );
                    ui.p.text_in(
                        slot.split_left(15.).1,
                        &text::LABEL_SM,
                        lang.text("Эфир", "Live"),
                        Color::WHITE,
                        0.,
                    );
                }
                2 => {
                    let seconds = movie.position() as usize;
                    ui.p.text_in(
                        slot,
                        &text::LABEL_SM,
                        &format!("{}:{:02}", seconds / 60, seconds % 60),
                        Color::WHITE,
                        0.5,
                    );
                }
                6 => {
                    let hit = ui.interact(owner, slot);
                    if hit.hovered {
                        ui.cursor = CursorKind::Hand;
                        ui.show_tooltip(lang.text("Субтитры", "Captions"), slot);
                    }
                    if hit.clicked {
                        captions.menu(ui, media, id, slot, lang);
                    }
                    let k = ui.hover_t(owner, hit.hovered && !hit.down);
                    let lit = ui.hover_t(id2(owner, 1), cc == Some(true));
                    let icon = 17. + 2. * k;
                    ui.icon(
                        Icon::ICaptions,
                        slot.center_box(icon, icon),
                        Color::WHITE.fade(0.72 + 0.28 * lit),
                    );
                    if lit > 0.01 {
                        let line = Rect::new(
                            slot.center().x - 8. * lit,
                            slot.bottom() - 5.,
                            16. * lit,
                            2.,
                        );
                        ui.p.rect(line, 1., Paint::Solid(Color::WHITE.fade(lit)));
                    }
                }
                5 => {
                    let Some(q) = quality else { continue };
                    let hit = ui.interact(owner, slot);
                    let pill = slot.inset_xy(4., 6.);
                    ui.p.rect(
                        pill,
                        pill.h / 2.,
                        Paint::Solid(Color::WHITE.fade(if hit.hovered { 0.24 } else { 0.13 })),
                    );
                    if q.busy {
                        ui.activity(pill.center_box(16., 16.), Color::WHITE);
                    } else {
                        if hit.hovered {
                            ui.cursor = CursorKind::Hand;
                            if q.failed {
                                ui.show_tooltip(
                                    lang.text(
                                        "Смена качества не удалась",
                                        "Could not switch quality",
                                    ),
                                    slot,
                                );
                            } else {
                                let (w, h) = movie.size();
                                ui.show_tooltip(
                                    &format!(
                                        "{} · {} × {}",
                                        lang.text("Качество", "Quality"),
                                        w,
                                        h
                                    ),
                                    slot,
                                );
                            }
                        }
                        if hit.clicked {
                            choose = Some((q, slot));
                        }
                        let label;
                        let title = if q.automatic {
                            lang.text("Авто", "Auto")
                        } else if let Some(h) = q.height {
                            label = format!("{h}p");
                            &label
                        } else {
                            lang.text("Видео", "Video")
                        };
                        ui.p.text_in(pill, &text::LABEL_SM, title, Color::WHITE, 0.5);
                        if q.failed {
                            ui.p.rect(
                                Rect::new(pill.right() - 5., pill.y, 5., 5.),
                                2.5,
                                Paint::Solid(ui.theme.danger),
                            );
                        }
                    }
                }
                _ => {
                    let mut fraction = if movie.muted() {
                        0.
                    } else {
                        movie.volume() as f32 / 100.
                    };
                    if ui.slider(owner, slot.center_box(width - 16., 6.), &mut fraction) {
                        let pct = (fraction * 100. + 0.5) as u8;
                        movie.set_volume(pct);
                        movie.set_muted(pct == 0);
                    }
                }
            }
        }
        ui.p.pop_opacity();
    }
    let region = if large && alpha > 0.01 {
        area.split_bottom(height + 6.).0
    } else {
        area
    };
    let buttons = 46. * f32::from(offer);
    let click = if offer != 0 && Rect::new(area.right() - buttons - 3., area.y + 3., buttons, 46.).contains(ui.mouse)
    {
        Default::default()
    } else {
        ui.interact(id2(id, 3), region)
    };
    if click.hovered {
        ui.cursor = CursorKind::Hand;
    }
    if !large && visible {
        let size = area.w.min(area.h).min(36.);
        ui.p.rect(
            area.center_box(size, size),
            size / 2.,
            Paint::Solid(Color::BLACK.fade(0.48)),
        );
        ui.icon(
            if playing { Icon::IPause } else { Icon::IPlay },
            area.center_box(size * 0.48, size * 0.48),
            Color::WHITE,
        );
    }
    if toggle || click.clicked {
        if playing {
            movie.pause();
        } else {
            movie.play();
        }
        ui.anims.mark_active();
    }
    choose
}
