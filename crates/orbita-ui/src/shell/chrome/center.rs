//! System controls share the same settings and volume model as the app.
use super::*;
use crate::{
    tokens::TextStyle,
    ui::{ButtonKind, ButtonSize},
};

/// Logical geometry for both input and paint. Leave room for one complete
/// two-action notification even when a short display has six quick settings.
struct Panel {
    bounds: Rect,
    heading: Rect,
    step: f32,
    audio: Rect,
    notifications: Rect,
    history: Rect,
    phone: bool,
}

impl Panel {
    fn new(d: &Desktop, content: f32) -> Self {
        let screen = d.ui.primary_screen();
        let phone = d.ui.touch;
        let gap = if phone { 12. } else { 10. };
        let inset = if phone { 18. } else { 16. };
        let edge = if phone { 50. } else { TOPBAR_H };
        let max_h = (screen.h - edge - 2. * gap - if phone { 54. } else { 0. }).min(if phone {
            screen.h
        } else {
            772.
        });
        let rows = d.skin.quick.len().div_ceil(2) as f32;
        let w = if phone {
            screen.w - 2. * gap
        } else {
            d.skin.style.center_width.min(screen.w - 24.)
        };
        let step = ((max_h - 276.) / rows).clamp(48., if phone { 84. } else { 70. });
        let head = if phone { 54. } else { 44. };
        let audio_h = if phone { 66. } else { 58. };
        let sub = if phone { 52. } else { 42. };
        let list_y = inset + head + rows * step + audio_h + sub;
        let h = (list_y + content.max(50.) + 8.).min(max_h);
        let bottom = d.settings.bottom && !phone;
        let top = if bottom {
            screen.h - edge - h - gap
        } else {
            edge + gap
        };
        let bounds = Rect::new(screen.right() - w - 12., screen.y+top, w, h);
        let card = bounds.inset(inset);
        let heading = Rect::new(card.x, card.y, card.w, head);
        let audio = Rect::new(card.x, heading.bottom() + step * rows, card.w, audio_h);
        let notifications = Rect::new(card.x, audio.bottom(), card.w, sub);
        let history = Rect::new(
            card.x,
            notifications.bottom(),
            card.w + 9.,
            (h - list_y - 8.).max(0.),
        );
        Self {
            bounds,
            heading,
            step,
            audio,
            notifications,
            history,
            phone,
        }
    }

    fn tile(&self, i: usize, count: usize) -> Rect {
        let gap = 10.;
        let half = (self.heading.w - gap) / 2.;
        Rect::new(
            self.heading.x + (i % 2) as f32 * (half + gap),
            self.heading.bottom() + (i / 2) as f32 * self.step,
            if i + 1 == count && count % 2 == 1 {
                self.heading.w
            } else {
                half
            },
            self.step - 9.,
        )
    }
}

fn settings(d: &mut Desktop, page: &str) {
    d.center_open = false;
    d.open(AppKind::Settings, Some(page));
}

fn action(d: &mut Desktop, item: usize) {
    match item {
        0 => settings(d, "network"),
        1 => d.settings.dnd = !d.settings.dnd,
        2 => d.toggle_night_light(),
        3 => {
            d.settings.mode = if d.settings.mode == ThemeMode::Dark {
                ThemeMode::Light
            } else {
                ThemeMode::Dark
            }
        }
        4 => settings(d, "display"),
        5 => settings(d, "sound"),
        _ => {}
    }
}

fn quick_actions(d: &mut Desktop, p: &Panel, progress: f32) {
    let t = d.ui.theme;
    let l = d.settings.language;
    let heading = p.heading;
    let setting_button = Rect::new(heading.right() - 40., heading.y - 5., 40., 40.);
    let reserved = if d.center_can_edit(false) {
        let edit = setting_button.translate(Vec2::new(-41., 0.));
        if d.ui.icon_button(id("center-adjust"),edit,Icon::IPencil,false).clicked {
            d.edit_center(false);
        }
        86.
    } else {44.};
    let heading_text =
        d.ui.locale
            .get("center.title", l.text("Центр управления", "Control Center"));
    let label =
        d.ui.p
            .ellipsize(&text::TITLE_MD, heading_text, (heading.w - reserved).max(1.));
    d.ui.p.text_in(
        Rect::new(heading.x, heading.y, heading.w - reserved, 30.),
        &text::TITLE_MD,
        &label,
        t.ink,
        0.,
    );
    if d.ui
        .icon_button(id("center-preferences"), setting_button, Icon::ITune, false)
        .clicked
    {
        settings(d, "notifications");
    }
    let state = |on| {
        if on {
            l.text("Вкл", "On")
        } else {
            l.text("Выкл", "Off")
        }
    };
    let dark = d.settings.mode == ThemeMode::Dark;
    let warmth = d.effective_warmth();
    let strength = format!("{warmth}%");
    let settings_label = l.text("Настройки", "Settings");
    let controls = [
        (
            Icon::IGlobe,
            l.text("Сеть", "Network"),
            settings_label,
            false,
            0x258cf8,
        ),
        (
            Icon::IBell,
            l.text("Не беспокоить", "Do not disturb"),
            state(d.settings.dnd),
            d.settings.dnd,
            0x9161f9,
        ),
        (
            Icon::IClock,
            l.text("Ночной свет", "Night light"),
            if warmth > 0 { &strength } else { state(false) },
            warmth > 0,
            0xef842e,
        ),
        (
            Icon::IPalette,
            l.text("Тема", "Theme"),
            if dark {
                l.text("Тёмная", "Dark")
            } else {
                l.text("Светлая", "Light")
            },
            false,
            0xe05495,
        ),
        (
            Icon::IDisplay,
            l.text("Экран", "Display"),
            settings_label,
            false,
            0x4275fe,
        ),
        (
            Icon::IVolume,
            l.text("Звук", "Sound"),
            settings_label,
            false,
            0xee4364,
        ),
    ];
    let mut choice = None;
    let count = d.skin.quick.len();
    for (i, &item) in d.skin.quick.iter().enumerate() {
        let (icon, title, sub, enabled, tint) = controls[item];
        let rect = p.tile(i, count);
        let key = id2(id("qtile"), item as u64);
        let resp = d.ui.interact(key, rect);
        if resp.clicked {
            choice = Some(item);
        }
        if resp.hovered {
            d.ui.cursor = CursorKind::Hand;
        }
        let h =
            d.ui.hover_t(key, if p.phone { resp.down } else { resp.hovered });
        let s =
            d.ui.anim(id2(key, 1), enabled as u8 as f32, motion::BASE, Ease::Soft);
        let skin = d.skin.style;
        let flow = skin.desktop_flow && d.ui.look.animations;
        if flow {
            let phase = super::entry_motion(progress, i / 2, i % 2);
            let press = d.ui.hover_t(id2(key, 2), resp.down);
            d.ui.p.push_transform(
                rect.center(), 1. - 0.13 * phase - 0.033 * press,
                Vec2::new((p.bounds.center().x - rect.center().x) * 0.10 * phase, -16. * phase),
            );
        }
        let bg = t
            .surface_raised
            .mix(
                t.surface_sunken,
                if t.mode == ThemeMode::Light {
                    0.52
                } else {
                    0.12
                },
            )
            .mix(t.ink, 0.07 * h)
            .mix(t.accent, s);
        let rim = t.stroke_subtle.mix(t.accent_line, s);
        let rad = d.skin.style.center_radius.min((rect.h * 0.32).max(10.));
        let glass = (1. - skin.center_tile_opacity) * d.ui.app_icons.depth;
        if glass > 0.002 {
            let alpha = 1. - glass * (1. - 0.88 * s);
            d.ui.lens(rect, skin.center_radius.min(rect.h * 0.5), bg.with_alpha(alpha));
        } else {
            d.ui.p.rect_ex(rect, rad.into(), Paint::Solid(bg), 1., rim);
        }
        let dot = if rect.w < 150. {
            26.
        } else if p.phone {
            40.
        } else {
            34.
        };
        let disc = Rect::new(
            rect.x + if dot < 30. { 7. } else { 10. },
            rect.center().y - dot / 2.,
            dot,
            dot,
        );
        let color = Color::rgb_hex(tint);
        d.ui.p
            .rect(disc, dot / 2., Paint::Solid(color.mix(t.on_accent, s)));
        d.ui.icon(icon, disc.inset(dot * 0.22), Color::WHITE.mix(t.accent, s));
        let x = disc.right() + if rect.w < 150. { 6. } else { 10. };
        let width = (rect.right() - x - 6.).max(2.);
        let style = if width >= 120. {
            text::TITLE_SM
        } else {
            text::LABEL_13
        };
        let show_sub = rect.h >= 46.;
        let name = d.ui.p.ellipsize(&style, title, width);
        let y = rect.center().y;
        d.ui.p.text_in(
            Rect::new(x, y - if show_sub { 19. } else { 10. }, width, 20.),
            &style,
            &name,
            t.ink.mix(t.on_accent, s),
            0.,
        );
        if show_sub {
            let style = TextStyle {
                line: 16.,
                ..text::LABEL_SM
            };
            let value = d.ui.p.ellipsize(&style, sub, width);
            d.ui.p.text_in(
                Rect::new(x, y + 1., width, 17.),
                &style,
                &value,
                t.ink_muted.mix(t.on_accent, s),
                0.,
            );
        }
        if flow { d.ui.p.pop_transform(); }
        if name != title && resp.hovered {
            d.ui.show_tooltip(title, rect);
        }
    }
    if let Some(i) = choice {
        action(d, i);
    }
}

fn sound(d: &mut Desktop, p: &Panel) {
    let t = d.ui.theme;
    let l = d.settings.language;
    let r = p.audio;
    let y = r.center().y;
    let bg = if t.mode == ThemeMode::Light {
        t.surface_sunken.with_alpha(0.68)
    } else {
        t.surface_raised
    };
    d.ui.p.rect_ex(
        r.inset_xy(0., 3.),
        (d.skin.style.center_radius.min(20.)).into(),
        Paint::Solid(bg),
        1.,
        t.stroke_subtle,
    );
    let btn = Rect::new(r.x + 5., y - 21., 42., 42.);
    let pcm = d.settings.mixer.volume_supported();
    let label = d.settings.mixer.device(l);
    let hit = if pcm {
        btn
    } else {
        Rect::new(btn.x, btn.y, r.w - 78., btn.h)
    };
    let resp = d.ui.interact(id("center-audio"), hit);
    if resp.hovered {
        d.ui.cursor = CursorKind::Hand;
        d.ui.show_tooltip(
            &format!("{} · {label}", l.text("Настройки звука", "Sound settings")),
            hit,
        );
    }
    d.ui.icon(
        if d.settings.mixer.available() && d.settings.output_enabled() {
            Icon::IVolume
        } else {
            Icon::IMute
        },
        btn.inset(10.),
        if resp.hovered { t.accent_text } else { t.ink },
    );
    if resp.clicked {
        settings(d, "sound");
    }
    if pcm {
        let slider = Rect::new(btn.right() + 6., y - 12., r.w - 166., 24.);
        if d.ui
            .slider(id("center-vol"), slider, &mut d.settings.volume)
        {
            d.settings.mixer.muted = false;
        }
        let v = format!("{:.0}%", d.settings.volume * 100.);
        d.ui.p.text_in(
            Rect::new(slider.right() + 5., y - 10., 46., 20.),
            &text::LABEL_13,
            &v,
            t.ink_muted,
            0.5,
        );
    } else {
        let name = d.ui.p.ellipsize(&text::LABEL_MD, label, hit.w - 58.);
        d.ui.p.text_in(
            Rect::new(btn.right() + 4., y - 11., hit.w - 50., 22.),
            &text::LABEL_MD,
            &name,
            t.ink,
            0.,
        );
    }
    let mut on = d.settings.output_enabled();
    if d.ui
        .toggle(
            id("center-audible"),
            Rect::new(r.right() - 58., y - 13., 44., 26.),
            &mut on,
        )
        .clicked
    {
        d.settings.set_output_enabled(on);
    }
}

fn history_heading(d: &mut Desktop, r: Rect) {
    let t = d.ui.theme;
    let l = d.settings.language;
    let clear = d.ui.locale.get("center.clear", l.text("Очистить", "Clear"));
    let cw =
        d.ui.button_width(clear, ButtonSize::Sm, false)
            .min(r.w * 0.4);
    let label = d.ui.p.ellipsize(&text::LABEL_SM, clear, cw - 18.);
    let hit = Rect::new(r.right() - cw, r.center().y - 16., cw, 32.);
    let name = l.text("Уведомления", "Notifications");
    let title = d.ui.p.ellipsize(&text::TITLE_SM, name, r.w - cw - 9.);
    d.ui.p.text_in(r, &text::TITLE_SM, &title, t.ink, 0.);
    if d.notices.iter().any(|n| n.progress.is_none())
        && d.ui
            .button(
                id("center-clear"),
                hit,
                &label,
                ButtonKind::Ghost,
                ButtonSize::Sm,
                None,
            )
            .clicked
    {
        d.notices.retain(|n| n.progress.is_some());
        d.clear_toasts();
        d.notice_drag = None;
    }
}

pub(in crate::shell) fn open_notice_file(d: &mut Desktop, path: String, reveal: bool) {
    d.center_open = false;
    if reveal {
        let parent = crate::system::parent_path(&path);
        let id = d.open(AppKind::Files, Some(&parent));
        if let Some(crate::shell::Window {
            app: crate::apps::App::Files(files),
            ..
        }) = d.windows.iter_mut().find(|w| w.id == id)
        {
            files.reveal(&path);
        }
    } else {
        d.open_file(&path);
    }
}

pub(in crate::shell) fn focus_sender(d: &mut Desktop, kind: AppKind) {
    if kind == AppKind::Phone {
        d.open(kind, Some("history"));
    } else if let Some(wid) = d
        .windows
        .iter()
        .rev()
        .find(|w| !w.closing && w.app.kind() == kind)
        .map(|w| w.id)
    {
        d.set_minimized(wid, false);
    } else if !matches!(kind, AppKind::Native) {
        d.open(kind, None);
    }
    d.center_open = false;
}

pub(super) fn show(d: &mut Desktop) {
    let k = d.ui.anim(
        id("center"),
        if d.center_open { 1. } else { 0. },
        if d.skin.style.desktop_flow { d.skin.style.desktop_duration } else { motion::BASE },
        Ease::Out,
    );
    if k < 0.003 {
        d.notice_drag = None;
        return;
    }
    let screen = d.ui.primary_screen();
    let t = d.ui.theme;
    let lang = d.settings.language;
    let options = d.center_layout.notices();
    let list_n = d.notices.len();
    let shrink = if options.compact { 10. } else { 0. };
    let paired = d
        .notices
        .iter()
        .filter(|n| n.file.is_some() || screenshot_notice_actions(d, n.id) == (true, true))
        .count();
    let regular = d.notices.iter().filter(|n|n.progress.is_none() && n.file.is_none() && screenshot_notice_actions(d, n.id)!=(true,true)).count();
    let total = list_n as f32 * 72. - regular as f32 * shrink + paired as f32 * PAIRED_NOTICE_EXTRA;
    let panel = Panel::new(d, total);
    let r = panel.bounds;
    let skin = d.skin.style;
    d.ui.layer(60_000, if panel.phone { screen } else { r });
    d.ui.p.push_opacity(k);
    if panel.phone {
        d.ui.p
            .rect(screen, 0., Paint::Solid(Color::hex(0x03091870)));
    }
    let rise = if panel.phone {
        -60.
    } else if d.settings.bottom {
        18.
    } else {
        -18.
    };
    d.ui.p.push_transform(
        r.center(),
        0.975 + 0.025 * k,
        Vec2::new(0., rise * (1. - k)),
    );
    let mut style = d.ui.menu_style();
    style.fill = t.surface_base.with_alpha(skin.center_opacity);
    let shadows = d.ui.menu_shadow();
    d.ui.sheet(r, skin.center_radius, &style, &shadows);
    d.ui.push_clip(r, skin.center_radius);
    quick_actions(d, &panel, k);
    sound(d, &panel);
    history_heading(d, panel.notifications);
    let viewport = panel.history;
    let inner = panel.heading;
    if d.notices.is_empty() {
        d.ui.p.text_in(
            viewport,
            &text::BODY_SM,
            lang.text("Новых уведомлений нет", "No new notifications"),
            t.ink_muted,
            0.5,
        );
    }
    let now = d.ui.now;
    let mut dismiss = None;
    let mut focus = None;
    let mut file_action = None;
    let mut cancel_transfer = None;
    let mut cancel_background = false;
    let offset =
        d.ui.scroll(id("center-scroll"), viewport, total, &mut d.notice_scroll);
    let mut y = viewport.y - offset;
    d.ui.push_clip(viewport, 0.);
    for (i, n) in d.notices.iter().enumerate() {
        let (can_open, can_save) = screenshot_notice_actions(d, n.id);
        let keyboard_capture = can_open && n.capture.is_some() && n.file.is_none()
            && n.progress.is_none();
        let keyboard_save = can_save;
        let file = n.file.as_deref();
        let can_cancel = n.progress.is_some();
        let can_open = can_open || file.is_some();
        let can_save = can_save || file.is_some() || can_cancel;
        let paired = can_open && can_save;
        let extra = if paired { PAIRED_NOTICE_EXTRA } else { 0.0 };
        let reduction = if !paired && !can_cancel {shrink} else {0.};
        let geometry = NoticeRow::new(Rect::new(inner.x, y, inner.w, 64.0 + extra - reduction), paired);
        let nr = geometry.bounds;
        if nr.intersect(&viewport).is_empty() {
            y += 72. + extra - reduction;
            continue;
        }
        let key = id2(id("notif"), n.id);
        let save = can_save.then(|| {
            let size = crate::ui::ButtonSize::Sm;
            let label = if file.is_some() {
                d.settings.language.text("В папке", "Show in Files")
            } else if can_cancel {
                d.settings.language.text("Отмена", "Cancel")
            } else {
                d.settings.language.text("Сохранить", "Save")
            };
            let width = d.ui.button_width(label, size, false);
            (label, size, geometry.action(nr.right() - 8.0, width))
        });
        let action_right = save.map_or(nr.right() - 8.0, |(_, _, rect)| rect.x - 4.0);
        let open = can_open.then(|| {
            let size = crate::ui::ButtonSize::Sm;
            let label = d.settings.language.text("Открыть", "Open");
            let width = d.ui.button_width(label, size, false);
            (label, size, geometry.action(action_right, width))
        });
        let action_left = open.or(save).map(|(_, _, rect)| rect.x);
        let resp = d.ui.interact(key, geometry.dismiss(action_left));
        if resp.pressed && n.progress.is_none() {
            d.notice_drag = Some((n.id, d.ui.mouse));
        }
        let delta = d
            .notice_drag
            .filter(|(id, _)| *id == n.id)
            .map(|(_, at)| d.ui.mouse.sub(at))
            .unwrap_or(Vec2::ZERO);
        let moving = delta.x.abs() > 8. && delta.x.abs() > delta.y.abs() * 1.4 && !d.ui.panning();
        let shift = if moving {
            delta.x.clamp(-nr.w, nr.w)
        } else {
            0.
        };
        let offset = d.ui.anim(
            id2(key, 2),
            shift,
            if moving { 0. } else { motion::BASE },
            Ease::Out,
        );
        d.ui.p.push_transform(Vec2::ZERO, 1., Vec2::new(offset, 0.));
        d.ui.p
            .push_opacity(1. - 0.72 * (offset.abs() / nr.w).min(1.));
        if moving && d.ui.left_released() && shift.abs() > nr.w * 0.35 {
            dismiss = Some(i);
        }
        let h =
            d.ui.hover_t(key, if panel.phone { resp.down } else { resp.hovered });
        let bg = if t.mode == ThemeMode::Light {
            t.surface_sunken.with_alpha(0.58)
        } else {
            t.surface_raised
        };
        d.ui.p.rect_ex(
            nr,
            skin.center_radius.min(18.).into(),
            Paint::Solid(bg.mix(t.ink, h * 0.055)),
            1.,
            t.stroke_subtle,
        );
        let tx = if options.badges {
            let glyph=Rect::new(nr.x + 12.0, nr.y + 16.0 - reduction * 0.5, 32.0, 32.0);
            if let Some(kind)=n.sender {
                crate::apps::draw_app_icon(&mut d.ui, kind, glyph, false);
            } else {
                status_badge(&mut d.ui, glyph, n.status, n.icon);
            }
            nr.x + 56.0
        } else {nr.x+14.};
        let ago = if options.time {ago_text(now - n.time, lang)} else {String::new()};
        let aw = d.ui.p.measure(&text::LABEL_SM, &ago);
        let title_right = geometry.title_right(action_left, aw);
        let title =
            d.ui.p
                .ellipsize(&text::TITLE_SM, options.title(n,lang), (title_right - tx).max(1.));
        d.ui.p.text_in(
            Rect::new(tx, nr.y + 12.0 - reduction*0.5, title_right - tx, 20.0),
            &text::TITLE_SM,
            &title,
            t.ink,
            0.0,
        );
        let fully_visible = |rect: Rect| rect.w > 0. && rect.h > 0.
            && rect.x >= viewport.x && rect.y >= viewport.y
            && rect.right() <= viewport.right() && rect.bottom() <= viewport.bottom();
        let keyboard_visible = keyboard_capture && k >= 0.995 && offset.abs() <= 0.5
            && open.is_some_and(|(_, _, rect)| fully_visible(rect));
        let save_visible = keyboard_visible && keyboard_save
            && save.is_some_and(|(_, _, rect)| fully_visible(rect));
        if keyboard_visible {
            d.notice_keyboard.observe(n.id, save_visible);
        }
        if let Some((label, size, rect)) = open {
            if keyboard_visible && d.notice_keyboard.focused == Some((n.id, super::super::notice_keyboard::Action::Open)) {
                d.ui.p.stroke_rect(rect, radius::SM, 2., t.accent);
            }
            if d.ui
                .button(
                    id2(id("screenshot-notice-open"), n.id),
                    rect,
                    label,
                    crate::ui::ButtonKind::Ghost,
                    size,
                    None,
                )
                .clicked
            {
                if let Some(path) = file {
                    file_action = Some((String::from(path), false));
                } else {
                    d.pending_screenshot_open = Some(n.id);
                }
            }
        }
        if let Some((label, size, rect)) = save {
            if save_visible && d.notice_keyboard.focused == Some((n.id, super::super::notice_keyboard::Action::Save)) {
                d.ui.p.stroke_rect(rect, radius::SM, 2., t.accent);
            }
            if d.ui
                .button(
                    id2(id("screenshot-notice-save"), n.id),
                    rect,
                    label,
                    crate::ui::ButtonKind::Ghost,
                    size,
                    None,
                )
                .clicked
            {
                if let Some(path) = file {
                    file_action = Some((String::from(path), true));
                } else if let Some(transfer) = n.transfer {
                    cancel_transfer = Some(transfer);
                } else if let Some(job) = d.install.as_mut().filter(|job| job.notice == n.id) {
                    job.cancel = true;
                } else if d.background.as_ref().is_some_and(|job| job.notice == Some(n.id)) {
                    cancel_background = true;
                } else {
                    d.pending_screenshot_save = Some(n.id);
                }
            }
        } else if open.is_none() {
            d.ui.p.text(
                Vec2::new(nr.right() - aw - 12.0, nr.y + 14.0 - reduction*0.5),
                &text::LABEL_SM,
                &ago,
                t.ink_muted,
            );
        }
        d.ui.p.text_in(
            Rect::new(tx, nr.y + 32.0 - reduction*0.5, nr.right() - tx - 12.0, 18.0),
            &text::BODY_SM,
            options.message(n,lang),
            t.ink_muted,
            0.0,
        );
        if let Some(percent) = n.progress {
            progress_bar(
                &mut d.ui,
                key,
                Rect::new(tx, nr.bottom() - 9., nr.right() - tx - 12., 3.),
                percent,
                n.indeterminate,
            );
        } else if resp.clicked && delta.length() < 12. && !d.ui.panning() {
            if let Some(path) = file {
                file_action = Some((String::from(path), false));
            } else if let Some(sender) = n.sender {
                focus = Some(sender);
            } else {
                dismiss = Some(i);
            }
        }
        d.ui.p.pop_opacity();
        d.ui.p.pop_transform();
        y += 72.0 + extra - reduction;
    }
    d.ui.pop_clip();
    if cancel_background { d.cancel_background(); }
    if let Some(transfer) = cancel_transfer {
        d.cancel_transfer(transfer);
    }
    if let Some((path, reveal)) = file_action {
        open_notice_file(d, path, reveal);
    }
    if let Some(i) = dismiss {
        d.notices.remove(i);
    }

    if let Some(sender) = focus {
        focus_sender(d, sender);
    }
    if d.ui.left_released() {
        d.notice_drag = None;
    }
    d.ui.pop_clip();
    d.ui.p.pop_transform();
    d.ui.p.pop_opacity();
    if d.ui.left_pressed()
        && !r.contains(d.ui.mouse)
        && (panel.phone || d.ui.hover_layer() < 10_000)
    {
        d.center_open = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FrameInput, system::DemoSystem};

    fn step(d: &mut Desktop, x: f32, y: f32, down: bool) {
        let (width, height) = if d.ui.touch {
            (600, 1024)
        } else {
            (1920, 1080)
        };
        let input = FrameInput {
            width,
            height,
            scale: 1.,
            time: d.ui.now + 0.1,
            mouse: Some(Vec2::new(x, y)),
            buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
            ..Default::default()
        };
        d.frame(&input);
    }
    fn tap(d: &mut Desktop, p: Vec2) {
        for down in [false, true, false] {
            step(d, p.x, p.y, down);
        }
    }
    fn setup(phone: bool) -> Desktop {
        let mut d = Desktop::new(DemoSystem::boxed());
        if phone {
            d.enable_phone();
        }
        d.welcomed = true;
        d.settings.look.animations = false;
        d.center_open = true;
        step(&mut d, 0., 0., false);
        d
    }

    #[test]
    fn tiles_use_registry_order_keep_night_strength_and_link_to_settings() {
        for phone in [true, false] {
            let mut d = setup(phone);
            d.settings.warmth = 73;
            let (light,quiet,network) = if phone {
                d.skin.controls=alloc::vec![0,4,3,2];
                d.show_center(true);
                step(&mut d, 0., 0., false);
                (Vec2::new(467.,230.),Vec2::new(111.,380.),Vec2::new(135.,240.))
            } else {
                d.skin.quick.swap(2, 1);
                let p = Panel::new(&d, 0.);
                (p.tile(1,4).center(),p.tile(2,4).center(),p.tile(0,4).center())
            };
            tap(&mut d, light);
            assert_eq!(d.settings.warmth, 0);
            tap(&mut d, light);
            assert_eq!(d.settings.warmth, 73);
            tap(&mut d, quiet);
            assert!(d.settings.dnd);
            tap(&mut d, network);
            assert!(!d.center_open);
            assert_eq!(
                d.windows.last().unwrap().app.session_arg().as_deref(),
                Some("network")
            );
        }
    }

    #[test]
    fn swiping_a_completed_notice_does_not_open_it_or_cancel_a_live_transfer() {
        let mut d = setup(true);
        let mut job = Notice::new("job", "download", Status::Info);
        job.progress = Some(47);
        d.notify(job);
        d.notify(Notice::new("test", "done", Status::Success).from_app(AppKind::Browser));
        let y = 234.; // First card in the phone notification sheet.
        for _ in 0..2 {
            step(&mut d, 100., y, false);
            step(&mut d, 100., y, true);
            step(&mut d, 355., y + 8., true);
            step(&mut d, 385., y + 10., false);
            assert!(d.windows.is_empty());
            assert_eq!(d.notices.len(), 1);
            assert_eq!(d.notices[0].progress, Some(47));
        }
        d.notify(Notice::new("test", "new", Status::Success));
        tap(
            &mut d,
            Vec2::new(477.,158.),
        );
        assert_eq!(d.notices.len(), 1);
        assert_eq!(d.notices[0].progress, Some(47));
    }

    #[test]
    fn tapping_the_sender_restores_the_existing_window() {
        let mut d = setup(false);
        let wid = d.open(AppKind::Terminal, None);
        d.set_minimized(wid, true);
        d.center_open = true;
        d.notify(Notice::new("terminal", "test", Status::Info).from_app(AppKind::Terminal));
        let p = Panel::new(&d, 72.);
        tap(&mut d, p.history.center());
        assert_eq!(d.focused, Some(wid));
        assert_eq!(d.windows.len(), 1);
        assert!(!d.windows[0].minimized && !d.center_open);
    }

    #[test]
    fn full_height_fits_six_actions_one_paired_row_and_long_history() {
        for (w, h) in [(800, 600), (1280, 720), (1920, 1080)] {
            let mut d = setup(false);
            d.ui.p.screen = Rect::new(0., 0., w as f32, h as f32);
            d.skin.quick = (0..6).collect();
            let p = Panel::new(&d, 3000.);
            assert!(p.bounds.right() <= w as f32 && p.bounds.bottom() <= h as f32);
            assert!(p.history.h >= 96.);
            assert!(p.tile(5, 6).bottom() < p.audio.y);
        }
    }
}
