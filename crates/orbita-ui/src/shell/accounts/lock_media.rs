//! Optional, owner-scoped transport for the lock cover. The cover can
//! manipulate only the recording already in memory. It cannot open paths,
//! advance the queue, activate windows, or dispatch application requests.
use super::*;
use crate::{
    Color, Rect,
    anim::Ease,
    apps::video::{Playback, VideoApp, seek_glyph, transport_glyph},
    gfx::{Paint, Shadow},
    icons::Icon,
    tokens::text,
    ui::{CursorKind, id, id2},
};
use alloc::format;

const PROFILE: &str = "/home/user/.orbita-lock-media";

fn preference(uid: u32, enabled: bool) -> [u8; 10] {
    let mut bytes = *b"OBLM\x01\0\0\0\0\0";
    bytes[5..9].copy_from_slice(&uid.to_le_bytes());
    bytes[9] = u8::from(enabled);
    bytes
}

/// An explicit per-home presentation preference. Missing, malformed, old,
/// unbound and differently owned profiles all have the original behaviour.
fn enabled(sys: &mut dyn SystemPort, uid: u32) -> bool {
    sys.read_limited(PROFILE, 10).as_deref() == Some(&preference(uid, true))
}

pub(super) struct Locked {
    owner: u32,
    window: u64,
    compact: bool,
}

impl Locked {
    fn allowed(d: &Desktop) -> bool {
        d.ui.accounts.lock_media && !d.settings.redact && d.ui.views.video.metadata
    }

    pub(super) fn select(d: &Desktop, current: Option<u32>, gate: &Gate) -> Option<Self> {
        if !Self::allowed(d) || gate.choose || gate.page != Page::Cover || gate.mode != Mode::Unlock
        {
            return None;
        }
        let owner = current?;
        let window = d
            .windows
            .iter()
            .rev()
            .find(|w| !w.closing && matches!(&w.app, App::Video(v) if v.lockable()))?
            .id;
        Some(Self {
            owner,
            window,
            compact: false,
        })
    }

    pub(super) fn window(&self) -> u64 {
        self.window
    }

    pub(super) fn draw(
        &mut self,
        d: &mut Desktop,
        primary: Rect,
        first: f32,
        drag: Option<f32>,
    ) -> bool {
        let Some(window) = d
            .windows
            .iter_mut()
            .find(|w| !w.closing && w.id == self.window)
        else {
            return false;
        };
        let App::Video(video) = &mut window.app else {
            return false;
        };
        let Some(item) = video.playback() else {
            return false;
        };
        let ui = &mut d.ui;
        let style = ui.accounts.design;
        let scope = id2(id("lock-recording"), self.window);
        let Some(area) = panel(ui, primary) else {
            return false;
        };
        let lift = drag.map_or(0., |y| {
            ((y - ui.mouse.y) / (primary.h * 0.34)).clamp(0., 1.)
        });
        let alpha = first * (1. - lift * 0.78);
        ui.p.push_opacity(alpha);
        item.ambient(ui, scope, primary);
        let slide = if ui.look.animations {
            14. * (1. - first) - lift * primary.h * 0.17
        } else {
            0.
        };
        let area = area.translate(Vec2::new(0., slide));
        let mut action = None;
        ui.p.fresh_lenses();
        let radius = style.card_radius.min(area.h * 0.30);
        let shadow = Shadow::new(0., 8., 24., 0., Color::BLACK.fade(0.19));
        ui.p.shadow(area, radius, shadow);
        ui.lens(
            area,
            radius,
            Color::rgb_hex(0x14141a).with_alpha(style.media_opacity),
        );
        // Hold neutral contrast when the supplied wallpaper has vivid
        // colours or the compositor saturates its optical sampling plane.
        ui.p.rect(area, radius, Paint::Solid(Color::BLACK.fade(0.18)));
        ui.p.stroke_rect(area, radius, 0.95, Color::WHITE.fade(0.18));

        let white = Color::WHITE;
        let compact_bar = area.h < 130.;
        let art = item.cover.filter(|_| ui.views.video.artwork);
        let header = area
            .inset_xy(17., 0.)
            .split_top(if compact_bar { 51. } else { 73. })
            .0;
        let small = header
            .split_left(48.)
            .0
            .center_box(45., 45.)
            .translate(Vec2::new(0., 3.));
        let size = style.clock_size.min(primary.w * 0.31).min(primary.h * 0.18);
        let gap_top = primary.y
            + (primary.h * style.media_top).max(if ui.touch { 56. } else { 16. })
            + 63.
            + size * 1.12
            + 16.;
        let large_side = (area.y - gap_top - 26.)
            .min(primary.w - 68.)
            .min(style.media_cover)
            .max(1.);
        let wide_art = art.is_some() && !compact_bar && large_side >= 132.;
        let expansion = ui
            .anim(
                id2(scope, 1),
                if wide_art && !self.compact { 1. } else { 0. },
                if ui.look.animations { style.motion } else { 0. },
                Ease::Settle,
            )
            .clamp(0., 1.);
        let zoom = if wide_art { expansion } else { 0. };
        let large = Rect::new(
            primary.center().x - large_side * 0.5,
            gap_top + (area.y - gap_top - large_side) * 0.46,
            large_side,
            large_side,
        );
        if wide_art {
            let hit = ui.interact(id2(scope, 2), if self.compact { small } else { large });
            if hit.hovered {
                ui.cursor = CursorKind::Hand;
            }
            if hit.clicked {
                self.compact = !self.compact;
                ui.anims.mark_active();
            }
        }
        if !compact_bar {
            let play = ui.anim(
                id2(scope, 3),
                if item.playing { 1. } else { 0. },
                if ui.look.animations { 0.27 } else { 0. },
                Ease::Soft,
            );
            let side = small.w + (large.w * (0.91 + play * 0.09) - small.w) * zoom;
            let center = small
                .center()
                .add(large.center().sub(small.center()).scale(zoom));
            let r = Rect::new(center.x - side * 0.5, center.y - side * 0.5, side, side);
            let corner = (side * 0.20).min(10. + 16. * zoom);
            if let Some(image) = art {
                if zoom > 0.02 {
                    ui.p.shadow(
                        r,
                        corner,
                        Shadow::new(0., 14., 33., 0., Color::BLACK.fade(0.32 * zoom)),
                    );
                }
                ui.p.bitmap_card(r, corner, Color::BLACK, || Some(image.clone()));
                ui.p.stroke_rect(r, corner, 0.92, white.fade(0.22));
            } else {
                ui.p.rect(r, corner, Paint::Solid(white.fade(0.13)));
                ui.icon(Icon::IVolume, r.inset(10.), white);
            }
        }
        let words = if compact_bar {
            header
        } else {
            header.split_left(58. * (1. - zoom)).1
        };
        let (_, indicator) = words.split_right(31.);
        let words = words.split_left(words.w - 35.).0;
        let y = words.center().y + 3.;
        let credit = if item.artist.is_empty() {
            item.album
        } else {
            item.artist
        };
        let tagged = !credit.is_empty() && !compact_bar;
        let title = ui.p.ellipsize(&text::TITLE_MD, item.title, words.w);
        let heading = Rect::new(words.x, y - if tagged { 23. } else { 13. }, words.w, 26.);
        ui.p.text_in(heading, &text::TITLE_MD, &title, white, 0.);
        if tagged {
            let by = ui.p.ellipsize(&text::BODY_SM, credit, words.w);
            ui.p.text_in(
                Rect::new(words.x, y + 2., words.w, 21.),
                &text::BODY_SM,
                &by,
                white.fade(0.78),
                0.,
            );
        }
        // Activity is derived from the same decoded samples that drive the
        // mixer, never from an unrelated wall-clock waveform.
        if item.loading {
            ui.activity(indicator.center_box(18., 18.), white);
        } else {
            let peak = if ui.look.animations && item.playing {
                item.level
            } else {
                0.
            };
            for (i, weight) in [0.34, 0.82, 0.59, 1., 0.41].into_iter().enumerate() {
                let h = 3. + weight * (6. + 15. * peak);
                let rect = Rect::new(indicator.x + 4. + i as f32 * 5., y - h * 0.5, 2.7, h);
                ui.p.rect(rect, 1.35, Paint::Solid(white.fade(0.87)));
            }
        }
        let show_seek = !compact_bar;
        if show_seek {
            action = progress(ui, scope, area, &item);
        }
        let row = Rect::new(area.x, area.bottom() - 63., area.w, 54.);
        for pos in [-1i32, 0, 1] {
            let slot = row
                .center_box(56., 50.)
                .translate(Vec2::new(pos as f32 * (area.w * 0.215).clamp(59., 98.), 0.));
            let key = id2(scope, (pos + 16) as u64);
            let hit = ui.interact(key, slot);
            let hover = ui.hover_t(key, hit.down || !ui.touch && hit.hovered);
            if hit.hovered {
                ui.cursor = CursorKind::Hand;
            }
            if hit.clicked {
                action = Some(if pos == 0 {
                    Button::Toggle
                } else {
                    Button::Seek(
                        ((item.elapsed + f64::from(pos) * 5.) / item.duration.max(0.001)) as f32,
                    )
                });
            }
            let size = if pos == 0 { 32. } else { 23. };
            let size = size * (1. - hover * 0.14);
            let figure = slot.center_box(size, size);
            if pos == 0 {
                transport_glyph(ui, key, figure, item.playing, white);
            } else {
                seek_glyph(ui, figure, pos > 0, white);
            }
        }
        // Blank space in the transport must not advance authentication.
        ui.interact(id2(scope, 23), area);
        ui.p.pop_opacity();
        if let Some(op) = action {
            op.apply(video);
            ui.anims.mark_active();
        }
        true
    }
}

fn panel(ui: &Ui, primary: Rect) -> Option<Rect> {
    let style = ui.accounts.design;
    let bottom = primary.bottom() - if ui.touch { 120. } else { 104. };
    let size = style.clock_size.min(primary.w * 0.31).min(primary.h * 0.18);
    let top = primary.y
        + (primary.h * style.media_top).max(if ui.touch { 56. } else { 16. })
        + 63.
        + size * 1.12
        + 8.;
    let height = if bottom - top >= 184. { 184. } else { 118. };
    let width = (primary.w - 38.).min(style.media_width);
    if width < 232. || bottom - top < height {
        return None;
    }
    Some(Rect::new(
        primary.center().x - width * 0.5,
        bottom - height,
        width,
        height,
    ))
}

enum Button {
    Toggle,
    Seek(f32),
}

impl Button {
    fn apply(self, video: &mut VideoApp) {
        match self {
            Self::Toggle => video.toggle_playback(),
            Self::Seek(part) => {
                video.seek_fraction(part);
            }
        }
    }
}

fn progress(ui: &mut Ui, scope: u64, panel: Rect, item: &Playback<'_>) -> Option<Button> {
    let slot = Rect::new(panel.x + 19., panel.y + 67., panel.w - 38., 44.);
    let key = id2(scope, 28);
    let hit = ui.interact(key, slot);
    if hit.hovered {
        ui.cursor = CursorKind::Hand;
    }
    let pressed = ui.hover_t(key, hit.down);
    let mut part = (item.elapsed / item.duration.max(0.001)).clamp(0., 1.) as f32;
    let mut seek = None;
    if hit.down || hit.clicked {
        part = ((ui.mouse.x - slot.x) / slot.w).clamp(0., 1.);
        if hit.clicked {
            seek = Some(Button::Seek(part));
        }
    }
    let y = slot.y + 13.;
    let height = 5. + 4. * pressed;
    let track = Rect::new(slot.x, y - height * 0.5, slot.w, height);
    ui.p.rect(track, height * 0.5, Paint::Solid(Color::WHITE.fade(0.26)));
    let (left, _) = track.split_left(track.w * part);
    if left.w >= 0.01 {
        ui.p.rect(left, height * 0.5, Paint::Solid(Color::WHITE.fade(0.90)));
    }
    let label = Rect::new(slot.x, y + 7., slot.w, 20.);
    let elapsed = (item.duration * f64::from(part) + 0.001) as u32;
    let remaining = ((item.duration + 0.5) as u32).saturating_sub(elapsed);
    let current = format!("{}:{:02}", elapsed / 60, elapsed % 60);
    let end = format!("−{}:{:02}", remaining / 60, remaining % 60);
    for (caption, align) in [(current, 0.), (end, 1.)] {
        ui.p.text_in(
            label,
            &text::LABEL_SM,
            &caption,
            Color::WHITE.fade(0.74),
            align,
        );
    }
    seek
}

impl Session {
    pub(super) fn read_media_preference(&self, ui: &mut Ui, sys: &mut dyn SystemPort) {
        ui.accounts.lock_media = self.current.is_some_and(|uid| enabled(sys, uid));
    }

    pub(super) fn write_media_preference(&self, d: &mut Desktop, allow: bool) {
        let Some(uid) = self.current else { return };
        let profile = preference(uid, allow);
        let saved = d.sys.write_file(PROFILE, &profile).is_ok()
            && d.sys.read_limited(PROFILE, 10).as_deref() == Some(&profile);
        d.ui.accounts.lock_media = saved && allow;
        if !saved {
            let l = d.settings.language;
            d.notify(Notice::new(
                l.text("Звук при блокировке", "Audio while locked"),
                l.text(
                    "Параметр не сохранён. В этом сеансе плеер скрыт.",
                    "Setting not saved. The player is hidden in this session.",
                ),
                Status::Warning,
            ));
        }
    }

    pub(super) fn can_present_media(&self, d: &Desktop) -> bool {
        let Some(locked) = self.locked.as_ref() else {
            return false;
        };
        Locked::allowed(d)
            && self.current == Some(locked.owner)
            && self.job.is_none()
            && self.gate.as_ref().is_some_and(|g| {
                g.page == Page::Cover
                    && g.mode == Mode::Unlock
                    && !g.choose
                    && self.selected() == Some(g.actor)
            })
            && panel(&d.ui, d.ui.primary_screen()).is_some()
    }

    pub(super) fn service_media(&mut self, d: &mut Desktop) {
        let Some(locked) = self.locked.as_ref() else {
            return;
        };
        let owner = locked.window;
        let permitted = self.can_present_media(d);
        if permitted
            && let Some(w) = d.windows.iter_mut().find(|w| w.id == owner && !w.closing)
            && let App::Video(v) = &mut w.app
            && let Some((active, change)) =
                v.service_locked_audio(d.sys.as_mut(), d.ui.now, d.settings.mixer.pcm)
        {
            if active {
                d.ui.anims.mark_active();
            }
            if let Some(track) = change {
                d.audio.video(crate::shell::win_key(owner, 0), track);
            }
            return;
        }
        self.locked = None;
        if let Some(w) = d.windows.iter_mut().find(|w| w.id == owner)
            && let App::Video(v) = &mut w.app
        {
            v.suspend(true);
        }
        d.audio.video(crate::shell::win_key(owner, 0), None);
    }
}
