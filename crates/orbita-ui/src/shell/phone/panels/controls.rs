//! Adaptive glass controls with continuous level feedback and a separate compact layout.
use super::*;

mod deck;
mod geometry;
use geometry::Grid;
mod material;
use material::Reveal;

#[derive(Clone, Copy)]
struct Track<'a> {
    window: u64,
    title: &'a str,
    artist: Option<&'a str>,
    image: Option<&'a crate::system::Thumbnail>,
    playing: bool,
}

// Keep the live transport and the artwork distinct touch targets. A compact
// or legacy tile can collapse the cover without changing playback controls.
fn artwork(rect: Rect, badge: Rect, margin: f32, limit: f32) -> Option<Rect> {
    let room = rect.right() - margin - badge.right() - 14.;
    let size = limit.min(room).min(rect.bottom() - 70. - badge.y);
    if size < 36. {
        return None;
    }
    Some(Rect::new(rect.right() - margin - size, badge.y, size, size))
}

fn toggle(d: &mut Desktop, action: usize, rect: Rect, large: bool) {
    if action == 0 && large && rect.w >= 130. && rect.h >= 122. {
        deck::radios(d, rect);
        return;
    }
    let t = d.ui.theme;
    let lang = d.settings.language;
    let muted = !d.settings.output_enabled();
    let night = d.effective_warmth() > 0;
    let radio = d.stats.devices.radio;
    let cellular = radio.filter(|r| r.online());
    let linked = action == 0 && (cellular.is_some() || d.sys.wired_link());
    let transport = if action == 1 && large {
        d.windows.iter().rev().filter(|w| !w.closing).find_map(|w| {
            let App::Video(v) = &w.app else { return None };
            let (label, playing) = v.playing_item()?;
            Some(Track {
                window: w.id,
                title: label,
                artist: v.playing_artist(),
                image: v.playing_cover(),
                playing,
            })
        })
    } else {
        None
    };
    let wide = large && rect.h >= 146. && rect.w >= 130.;
    let network_label;
    let audio_label;
    let dark = d.settings.mode == ThemeMode::Dark;
    let on = lang.text("Вкл.", "On");
    let off = lang.text("Выкл.", "Off");
    let (icon, title, sub, enabled, color) = match action {
        0 => {
            let title = if wide {
                cellular.map(|r| r.access.label()).unwrap_or_else(|| {
                    if linked {
                        "Ethernet"
                    } else {
                        lang.text("Сеть", "Network")
                    }
                })
            } else {
                lang.text("Сеть", "Network")
            };
            let sub = if let Some(r) = &cellular {
                let name = r.operator.as_str();
                if let Some(dbm) = r.dbm.filter(|_| wide) {
                    network_label = format!(
                        "{}{}{} {}",
                        name,
                        if name.is_empty() { "" } else { "  ·  " },
                        dbm,
                        lang.text("дБм", "dBm")
                    );
                    &network_label
                } else if name.is_empty() {
                    if wide {
                        lang.text("Сотовая сеть", "Cellular")
                    } else {
                        r.access.label()
                    }
                } else {
                    name
                }
            } else if linked {
                if wide {
                    lang.text("Подключено", "Connected")
                } else {
                    "Ethernet"
                }
            } else {
                lang.text("Нет сети", "Offline")
            };
            (Icon::IGlobe, title, sub, linked, 0x117aff)
        }
        1 => {
            let title = match transport {
                Some(item) => item.title,
                None if !wide || !d.settings.mixer.available() => lang.text("Звук", "Sound"),
                None if muted => lang.text("Без звука", "Muted"),
                None if d.settings.mixer.pcm => {
                    audio_label = format!("{:.0}%", d.settings.volume * 100.);
                    &audio_label
                }
                None => lang.text("Звук", "Sound"),
            };
            let glyph = match transport {
                Some(Track { playing: true, .. }) => Icon::IPause,
                Some(_) => Icon::IPlay,
                None if muted || !d.settings.mixer.available() => Icon::IMute,
                None => Icon::IVolume,
            };
            (
                glyph,
                title,
                transport
                    .and_then(|a| a.artist)
                    .unwrap_or_else(|| d.settings.mixer.device(lang)),
                (!muted && d.settings.mixer.available()) || transport.is_some(),
                0xe94878,
            )
        }
        2 => (
            Icon::IContrast,
            lang.text("Тема", "Theme"),
            if dark {
                lang.text("Тёмная", "Dark")
            } else {
                lang.text("Светлая", "Light")
            },
            dark,
            0x4167ed,
        ),
        3 => (
            Icon::IFocus,
            lang.text("Не беспокоить", "Focus"),
            if d.settings.dnd { on } else { off },
            d.settings.dnd,
            0x8862e8,
        ),
        4 => (
            Icon::IMoon,
            lang.text("Ночной свет", "Night Light"),
            if night { on } else { off },
            night,
            0xef8417,
        ),
        5 => (
            Icon::IMotion,
            lang.text("Анимации", "Motion"),
            if d.settings.look.animations { on } else { off },
            d.settings.look.animations,
            0x109b8d,
        ),
        6 => (
            Icon::IDisplay,
            lang.text("Экран", "Display"),
            lang.text("Настройки", "Settings"),
            true,
            0x138adc,
        ),
        7 => (
            Icon::IMute,
            lang.text("Без звука", "Mute"),
            if muted { on } else { off },
            muted,
            0xe05251,
        ),
        8 => {
            let Some(r) = radio else { return };
            (
                Icon::IPlane,
                lang.text("Авиарежим", "Airplane"),
                if r.busy {
                    "…"
                } else if r.airplane {
                    on
                } else {
                    off
                },
                r.airplane,
                0xec861f,
            )
        }
        9 => {
            let locked = !d.ui.sensors.preferences.rotate;
            (
                Icon::IRotate,
                lang.text("Ориентация", "Rotation"),
                if locked {
                    lang.text("Заблокирована", "Locked")
                } else {
                    lang.text("Авто", "Auto")
                },
                locked,
                0xe55367,
            )
        }
        10 => (
            Icon::ICamera,
            lang.text("Камера", "Camera"),
            lang.text("Открыть", "Open"),
            false,
            0x478be7,
        ),
        _ => return,
    };
    let key = id2(id("controls-toggle"), action as u64);
    let side = if wide {
        (rect.h * 0.30).clamp(42., 56.)
    } else {
        (rect.h - 18.).clamp(26., if rect.w >= 184. { 46. } else { 35. })
    };
    let margin = if wide {
        (rect.w * 0.11).clamp(15., 24.)
    } else if large && rect.w >= 170. && rect.h >= 90. {
        19.
    } else if rect.h >= 68. {
        13.
    } else {
        7.
    };
    let badge = Rect::new(
        rect.x + margin,
        if wide {
            rect.y + margin.min(rect.h * 0.115)
        } else {
            rect.center().y - side / 2.
        },
        side,
        side,
    );
    let pressed = transport.map(|item| {
        let wid = item.window;
        // A release on another window's newly appeared track must never
        // consume the old pointer grab.
        let key = id2(id("shade-playback"), wid);
        let side = (badge.w + 8.).max(44.).min(rect.h);
        let touch = d.ui.interact(key, badge.center_box(side, side));
        (wid, touch.clicked, d.ui.hover_t(key, touch.down))
    });
    let art = transport.filter(|_| wide).and_then(|track| {
        let cover = track.image?;
        let r = artwork(rect, badge, margin, d.skin.style.phone_control_cover)?;
        Some((track.window, cover, r))
    });
    let opacity = d.skin.style.phone_control_opacity;
    let animated = Reveal::begin(
        &mut d.ui,
        d.phone.as_ref(),
        d.skin.style.phone_panel_flow,
        rect,
    );
    let ui = &mut d.ui;
    // Bind the grab to this track's window even if another player takes
    // ownership between pointer down and up.
    let action_key = transport.map_or(key, |a| id2(id("shade-player"), a.window));
    let response = ui.interact(action_key, rect);
    let press = ui.hover_t(key, response.down);
    let k = ui.anim(
        id2(key, 1),
        if enabled { 1. } else { 0. },
        motion::BASE,
        Ease::Soft,
    );
    let tint = Color::rgb_hex(color);
    if !large && rect.w < 142. && (rect.w < 110. || rect.h > 53.) {
        deck::compact(ui, rect, press, k, opacity, tint, icon, title, sub, action);
        animated.end(ui);
        if response.clicked {
            activate(d, action, enabled, dark, muted);
        }
        return;
    }
    let radius = d
        .skin
        .style
        .phone_control_radius
        .min(rect.h.min(rect.w) * 0.5);
    ui.p.push_transform(rect.center(), 1. - 0.045 * press, Vec2::ZERO);
    material::surface(
        ui,
        rect,
        radius,
        opacity,
        tint,
        if large { 0. } else { k },
        press,
    );
    let vertical = wide;
    let badge_press = pressed.map_or(0., |p| p.2);
    ui.p.push_transform(
        badge.center(),
        1. - 0.115 * badge_press + 0.04 * press,
        Vec2::ZERO,
    );
    ui.p.rect(
        badge,
        side / 2.,
        Paint::Solid(t.ink.fade(0.09).mix(tint, k)),
    );
    let size = side * 0.56;
    if let Some(track) = transport {
        let progress = ui.anim(
            id2(id("shade-playing"), track.window),
            if track.playing { 1. } else { 0. },
            motion::BASE,
            Ease::Soft,
        );
        for (glyph, mix) in [(Icon::IPlay, 1. - progress), (Icon::IPause, progress)] {
            if mix > 0. {
                let edge = size * (0.64 + 0.36 * mix);
                ui.icon_w(
                    glyph,
                    badge.center_box(edge, edge),
                    Color::WHITE.fade(mix),
                    1.16,
                );
            }
        }
    } else {
        ui.icon_w(
            icon,
            badge.center_box(size, size),
            t.ink_muted.mix(Color::WHITE, k),
            1.16,
        );
    }
    ui.p.pop_transform();
    if let Some((owner, cover, card)) = art {
        let grow = ui.anim(
            id2(id("shade-artwork"), owner),
            if transport.is_some_and(|a| a.playing) {
                1.
            } else {
                0.
            },
            motion::BASE,
            Ease::Soft,
        );
        let radius = card.w * 0.229;
        ui.p.push_transform(card.center(), 0.87 + 0.13 * grow, Vec2::ZERO);
        ui.p.bitmap_card(card, radius, t.surface_sunken, || Some(cover.clone()));
        ui.p.stroke_rect(card, radius, 1., Color::WHITE.fade(0.19));
        ui.p.pop_transform();
    }
    if vertical && action == 0 {
        if let Some(signal) = cellular.and_then(|r| r.bars()).filter(|_| rect.w >= 165.) {
            let left = badge.right() + 13.;
            for i in 0..4 {
                let h = 7. + 6. * i as f32;
                let level = ui.anim(
                    id2(key, 10 + i as u64),
                    if i < signal { 1. } else { 0. },
                    motion::BASE,
                    Ease::Soft,
                );
                let color = t.ink.fade(0.13).mix(t.ink, level);
                ui.p.rect(
                    Rect::new(left + 8. * i as f32, badge.center().y + 13. - h, 5.6, h),
                    2.8,
                    Paint::Solid(color),
                );
            }
        }
    }
    let x = if vertical {
        badge.x
    } else {
        badge.right() + if rect.w < 160. { 7. } else { 12. }
    };
    let room = (rect.right() - x - 8.).max(8.);
    let prominent = wide && rect.w >= 160. && rect.h >= 166. && transport.is_none();
    let primary = if prominent {
        text::TITLE_LG
    } else if vertical {
        text::TITLE_MD
    } else if room < 100. {
        text::LABEL_13
    } else {
        text::TITLE_SM
    };
    let secondary = if room < 110. {
        text::LABEL_SM
    } else {
        text::BODY_MD
    };
    let stacked = vertical || rect.h >= 53.;
    let y = if vertical {
        rect.bottom() - if prominent { 74. } else { 61. }
    } else if stacked {
        rect.center().y - 19.
    } else {
        rect.center().y - 10.
    };
    let short = match action {
        3 if ui.p.measure(&primary, title) > room => lang.text("Фокус", "Focus"),
        4 if room < 87. => lang.text("Ночь", "Night"),
        5 if room < 73. => lang.text("Эффекты", "Motion"),
        _ => title,
    };
    let line = if prominent { 32. } else { 21. };
    caption(ui, Rect::new(x, y, room, line), short, &primary, t.ink, 0.);
    if stacked {
        caption(
            ui,
            Rect::new(x, y + line, room, 18.),
            sub,
            &secondary,
            t.ink_muted,
            0.,
        );
    }
    if vertical && art.is_none() && matches!(action, 0 | 1 | 6) {
        ui.icon(
            Icon::IChevR,
            Rect::new(rect.right() - margin - 18., badge.center().y - 9., 18., 18.),
            t.ink_muted,
        );
    }
    ui.p.pop_transform();
    animated.end(ui);
    let owner = transport.map(|a| a.window);
    let origin = art.map_or(rect.center(), |(_, _, r)| r.center());
    if let Some((wid, true, _)) = pressed
        && let Some(w) = d.windows.iter_mut().find(|w| w.id == wid && !w.closing)
        && let App::Video(video) = &mut w.app
    {
        video.toggle_playback();
    } else if response.clicked
        && let Some(wid) = owner
    {
        d.center_open = false;
        let was_top = d.focused == Some(wid);
        d.set_minimized(wid, false);
        if !was_top && d.ui.look.animations {
            d.ui.anims
                .start(win_key(wid, 1), 0., 1., motion::WINDOW, Ease::Out, d.ui.now);
        }
        if let Some(phone) = d.phone.as_mut() {
            phone.keyboard = false;
            phone.search = false;
            phone.motion.launched(wid, origin);
        }
    } else if response.clicked {
        activate(d, action, enabled, dark, muted);
    }
}

fn activate(d: &mut Desktop, action: usize, enabled: bool, dark: bool, muted: bool) {
    match action {
        0 | 1 | 6 => {
            let page = match action {
                0 => "network",
                1 => "sound",
                _ => "display",
            };
            d.center_open = false;
            d.open(AppKind::Settings, Some(page));
        }
        2 => {
            d.settings.mode = if dark {
                ThemeMode::Light
            } else {
                ThemeMode::Dark
            }
        }
        3 => d.settings.dnd = !d.settings.dnd,
        4 => d.toggle_night_light(),
        5 => d.settings.look.animations = !d.settings.look.animations,
        7 => d.settings.set_output_enabled(muted),
        8 => {
            d.mobile_action(orbita_mobile::Action::Airplane(!enabled));
        }
        9 => d.sensor_command(
            None,
            if enabled {
                "rotation auto"
            } else {
                "rotation lock"
            },
        ),
        10 => {
            d.center_open = false;
            d.open(AppKind::Photos, Some("camera"));
        }
        _ => {}
    }
}

fn auxiliary(d: &mut Desktop, r: Rect, gap: f32) {
    if r.h < 1. {
        return;
    }
    let n = d.skin.phone_buttons.len();
    if n == 0 {
        return;
    }
    let cols = if r.h > r.w * 1.6 && n <= 2 {
        1
    } else if r.w >= n as f32 * 58. && r.h < 135. {
        n
    } else {
        n.min(2)
    };
    let lines = n.div_ceil(cols);
    let side = (r.h / lines as f32).min(r.w / cols as f32).min(102.);
    let glyph_size = (side * 0.34).clamp(19., 32.);
    for i in 0..n {
        let badge = d.skin.phone_buttons[i];
        let h = r.h / lines as f32;
        let line = Rect::new(r.x, r.y + (i / cols) as f32 * h, r.w, h);
        let cell = Grid::cell(line, gap * 0.55, cols, i % cols);
        let key = id2(id("phone-aux"), badge as u64);
        let animated = Reveal::begin(
            &mut d.ui,
            d.phone.as_ref(),
            d.skin.style.phone_panel_flow,
            cell,
        );
        let hit = d.ui.interact(key, cell);
        let press = d.ui.hover_t(key, hit.down);
        let t = d.ui.theme;
        let muted = !d.settings.output_enabled();
        let active = badge == 2 && muted;
        let k = d.ui.anim(
            id2(key, 1),
            if active { 1. } else { 0. },
            motion::BASE,
            Ease::Soft,
        );
        let (glyph, enabled) = match badge {
            0 => (Icon::IBell, true),
            1 => (Icon::IDisplay, true),
            2 => (Icon::IMute, true),
            3 => (Icon::IClock, true),
            4 => (Icon::IRestore, d.windows.iter().any(|w| !w.closing)),
            6 => (Icon::ILock, d.ui.accounts.current().is_some()),
            _ => (Icon::ISearch, true),
        };
        let diameter =
            (side - gap * 0.78).clamp(35., 88.).min(cell.w).min(cell.h) * (1. - 0.08 * press);
        let circle = cell
            .center_box(diameter, diameter)
            .translate(Vec2::new(0., gap * 0.27));
        material::surface(
            &mut d.ui,
            circle,
            diameter / 2.,
            d.skin.style.phone_control_opacity,
            t.danger,
            k,
            press,
        );
        let ink = if enabled { t.ink } else { t.ink_faint };
        d.ui.icon_w(glyph, circle.center_box(glyph_size, glyph_size), ink, 1.21);
        if badge == 0 && !d.notices.is_empty() {
            let point = circle
                .center()
                .add(Vec2::new(glyph_size * 0.33, -glyph_size * 0.32));
            d.ui.p.rect(
                Rect::new(point.x - 4., point.y - 4., 9., 9.),
                4.5,
                Paint::Solid(t.danger),
            );
        }
        animated.end(&mut d.ui);
        if enabled && hit.clicked {
            match badge {
                0 => d.show_center(false),
                1 | 3 => {
                    d.center_open = false;
                    d.open(
                        AppKind::Settings,
                        Some(if badge == 1 { "display" } else { "language" }),
                    );
                }
                2 => d.settings.set_output_enabled(muted),
                4 => {
                    d.center_open = false;
                    d.focused = None;
                    d.ui.focus = None;
                    let phone = d.phone.as_mut().unwrap();
                    phone.recent = true;
                    phone.keyboard = false;
                    phone.search = false;
                }
                6 => {
                    if d.lock_session() {
                        d.center_open = false;
                    }
                }
                _ => d.toggle_launcher(),
            }
        }
    }
}

fn level(d: &mut Desktop, r: Rect, volume: bool) {
    let lang = d.settings.language;
    let t = d.ui.theme;
    let animated = Reveal::begin(
        &mut d.ui,
        d.phone.as_ref(),
        d.skin.style.phone_panel_flow,
        r,
    );
    let key = id2(id("phone-level"), volume as u64);
    let slider = !volume || d.settings.mixer.volume_supported();
    let hit = d.ui.interact(key, r);
    if slider && (hit.down || hit.clicked) {
        let v = ((r.bottom() - d.ui.mouse.y) / r.h).clamp(0., 1.);
        if volume {
            d.settings.volume = v;
            d.settings.mixer.muted = false;
        } else {
            d.settings.brightness = libm::roundf(v * 100.) as u8;
        }
    }
    if !slider && hit.clicked {
        d.settings.set_output_enabled(!d.settings.output_enabled());
    }
    let sound = d.settings.output_enabled();
    let value = if volume {
        if !sound {
            0.
        } else if slider {
            d.settings.volume
        } else {
            1.
        }
    } else {
        f32::from(d.settings.brightness.min(100)) / 100.
    };
    let v = d.ui.anim(
        id2(key, 2),
        value,
        if hit.down { 0. } else { motion::FAST },
        Ease::Out,
    );
    let icon = if !volume {
        Icon::ISun
    } else if !sound {
        Icon::IMute
    } else {
        Icon::IVolume
    };
    let label = if slider {
        format!("{:.0}%", value * 100.)
    } else if sound {
        String::from(lang.text("Вкл.", "On"))
    } else {
        String::from(lang.text("Выкл.", "Off"))
    };
    let ui = &mut d.ui;
    let press = ui.hover_t(key, hit.down);
    let rail = r.inset_xy((r.w * 0.085).max(2.), 0.);
    let radius = (rail.w / 2.)
        .min(d.skin.style.phone_panel_radius + 14.)
        .min(r.h / 2.);
    let base = Color::rgb_hex(0x18203a).with_alpha(if t.mode == ThemeMode::Dark {
        0.82
    } else {
        0.45
    });
    let bright = Color::rgb_hex(0xfcfdff);
    let dark = Color::rgb_hex(0x192339);
    let glyph = if !volume {
        Color::rgb_hex(0xe78a14)
    } else {
        dark
    };
    ui.p.push_transform(rail.center(), 1. + 0.035 * press, Vec2::ZERO);
    if v < 1. {
        ui.lens(rail, radius, base);
    }
    let size = (rail.w * 0.42).clamp(19., 34.);
    let mark = Rect::new(
        rail.center().x - size / 2.,
        rail.bottom() - size - rail.w * 0.28,
        size,
        size,
    );
    let text_rect = Rect::new(rail.x, rail.y + rail.w * 0.29, rail.w, 24.);
    let font = if rail.w >= 68. {
        text::TITLE_SM
    } else {
        text::LABEL_SM
    };
    ui.icon_w(icon, mark, bright, 1.13);
    ui.p.text_in(text_rect, &font, &label, bright, 0.5);
    if v > 0.001 {
        // Paint the same foreground through the moving clip so the value and
        // icon always retain contrast, including at partially filled levels.
        ui.p.push_clip(
            Rect::new(rail.x, rail.bottom() - rail.h * v, rail.w, rail.h * v),
            0.,
        );
        ui.lens(
            rail,
            radius,
            bright.with_alpha(1. - ui.app_icons.depth * 0.12),
        );
        ui.icon_w(icon, mark, glyph, 1.13);
        ui.p.text_in(text_rect, &font, &label, dark, 0.5);
        ui.p.pop_clip();
    }
    ui.p.pop_transform();
    animated.end(ui);
}

pub(super) fn show(d: &mut Desktop, area: Rect, gap: f32) {
    let mut controls = [0; orbita_abi::shell_actions::PHONE_CONTROLS.len()];
    let mut count = 0;
    for &action in &d.skin.controls {
        if action != 8 || d.stats.devices.radio.is_some() {
            controls[count] = action;
            count += 1;
        }
    }
    if d.skin.shortcuts.is_empty() && area.w >= 282. && area.h >= area.w * 1.25 && area.h >= 426. {
        deck::show(d, area, gap, &controls[..count]);
        return;
    }
    let g = Grid::new(
        area,
        gap,
        count,
        d.skin.phone_buttons.len(),
        !d.skin.shortcuts.is_empty(),
    );
    for i in 0..count.min(2) {
        toggle(d, controls[i], g.hero(count.min(2), i), true);
    }
    if count > 2 {
        let count = count - 2;
        let rows = count as f32;
        let spacing = g.gap.min((g.switches.h / rows * 0.15).max(5.));
        let total = (g.switches.h - spacing * (rows - 1.)).max(0.);
        let row_height = (total / rows).clamp(44., 132.);
        let step = row_height + spacing;
        let content = rows * step - spacing;
        let scroll = if content > g.switches.h {
            let scroll = &mut d.phone.as_mut().unwrap().control_scroll;
            d.ui.scroll(id("control-list"), g.switches, content, scroll)
        } else {
            0.
        };
        d.ui.push_clip(g.switches, 0.);
        for i in 0..count {
            let rect = Rect::new(
                g.switches.x,
                g.switches.y + i as f32 * step - scroll,
                g.switches.w,
                row_height,
            );
            if !g.switches.intersect(&rect).is_empty() {
                toggle(d, controls[i + 2], rect, false);
            }
        }
        d.ui.pop_clip();
    }
    for i in 0..d.skin.levels.len() {
        let r = Grid::cell(g.levels, g.gap * 0.55, d.skin.levels.len(), i);
        let rail = r.center_box(r.w.min(114.), r.h);
        level(d, rail, d.skin.levels[i] == 1);
    }
    auxiliary(d, g.buttons, g.gap);
    for i in 0..d.skin.shortcuts.len() {
        let item = d.skin.shortcuts[i];
        let entry = &chrome::LAUNCH[item];
        let key = id2(id("phone-shortcut"), item as u64);
        let cell = Grid::cell(g.shortcuts, g.gap * 0.55, d.skin.shortcuts.len(), i);
        let animated = Reveal::begin(
            &mut d.ui,
            d.phone.as_ref(),
            d.skin.style.phone_panel_flow,
            cell,
        );
        let hit = d.ui.interact(key, cell);
        let side = (cell.w.min(cell.h) * 0.75).clamp(36., 68.);
        let icon =
            crate::apps::icon_pack::pressed(&mut d.ui, key, cell.center_box(side, side), hit.down);
        chrome::launch_icon(d, entry, icon, side);
        animated.end(&mut d.ui);
        if hit.clicked {
            d.center_open = false;
            let mut phone = d.phone.take().unwrap();
            d.phone_open(&mut phone, item, icon.center());
            d.phone = Some(phone);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_controls_have_independent_sliders_and_shortcuts() {
        for (w, h) in [
            (280., 316.),
            (320., 385.),
            (360., 576.),
            (480., 848.),
            (600., 900.),
        ] {
            for count in 1..=8 {
                let g = Grid::new(Rect::new(0., 0., w, h), 14., count, 4, true);
                let plain = Grid::new(Rect::new(0., 0., w, h), 14., count, 4, false);
                assert_eq!(plain.shortcuts.h, 0.);
                assert!(plain.levels.bottom() <= h + 0.01);
                assert!(plain.buttons.bottom() <= h + 0.01);
                assert_eq!(plain.buttons.x, 0.);
                assert_eq!(plain.buttons.w, w);
                assert!(plain.buttons.y > plain.levels.bottom());
                assert_eq!(plain.switches.bottom(), plain.levels.bottom());
                assert!(g.upper.bottom() < g.levels.y);
                assert!(g.buttons.bottom() < g.shortcuts.y);
                assert!((g.levels.bottom() - g.buttons.y).abs() < 0.1);
                assert!(g.shortcuts.bottom() <= h + 0.01);
                let left = Grid::cell(g.levels, g.gap, 2, 0);
                let right = Grid::cell(g.levels, g.gap, 2, 1);
                assert!(left.right() < right.x && left.w > 44. && left.h > 68.);
            }
        }
    }
}

#[cfg(test)]
mod artwork_tests {
    use super::*;
    #[test]
    fn media_artwork_respects_legacy_themes_playback_hit_and_title() {
        for w in [130., 145., 168., 192., 224., 280.] {
            for h in [146., 179., 209., 275.] {
                let surface = Rect::new(32., 83., w, h);
                let m = (w * 0.11).clamp(15., 24.);
                let d = (h * 0.3).clamp(42., 56.);
                let badge = Rect::new(surface.x + m, surface.y + m.min(h * 0.115), d, d);
                assert!(artwork(surface, badge, m, 0.).is_none());
                let a = artwork(surface, badge, m, 88.);
                if w >= 168. {
                    assert!(a.is_some());
                }
                if let Some(a) = a {
                    assert!(a.x >= badge.right() + 13.9);
                    assert!(a.right() <= surface.right() - m + 0.1);
                    assert!(a.bottom() <= surface.bottom() - 69.9);
                    assert_eq!(a.w, a.h);
                }
            }
        }
    }
}
