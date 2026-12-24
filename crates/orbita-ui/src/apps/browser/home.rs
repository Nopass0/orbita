//! Local start surface. Tiles consult only the installed design and profile.
//! Neither typing here nor drawing recent sites contacts a search provider.
use super::{Tab, chrome, location, profile};
use crate::{
    anim::Ease,
    apps::{AppCx, AppKind, Request},
    color::Color,
    geom::Rect,
    gfx::{Paint, Shadow},
    icons::Icon,
    shell::{Notice, Status, logo},
    tokens::{motion, text},
    ui::{CursorKind, TextEdit, id2},
};
use orbita_abi::shell_actions as sdk;

impl Tab {
    pub(super) fn home(&mut self, cx: &mut AppCx, area: Rect) {
        let scope = id2(cx.id("new-tab"), self.slot);
        let search = id2(cx.id("browser"), 3);
        let l = self.language;
        let ui = &mut *cx.ui;
        let d = ui.views.browser;
        let t = ui.theme;
        let narrow = area.w < 550.;
        let inset = d.inset + if narrow { 4. } else { 18. };
        let content = area.inset_xy(inset, 0.);
        let width = d.home_width.min(content.w);
        let paper = d.paper.color(t);
        match d.background {
            0 => {
                ui.p.rect(
                    area,
                    0.,
                    Paint::Linear {
                        angle: 152.,
                        c0: paper.mix(t.amb_cyan, 0.20),
                        c1: paper.mix(t.amb_blue, 0.09),
                        c2: paper.mix(t.amb_indigo, 0.13),
                        mid: 0.49,
                    },
                );
                let sky = area.split_top(area.h * 0.76).0;
                ui.p.rect(
                    sky,
                    0.,
                    Paint::blob(0.98, 0., 0.73, 1., t.amb_rose.with_alpha(0.19), 1.),
                );
            }
            2 => ui.p.rect(
                area,
                0.,
                Paint::linear(170., paper.mix(t.accent, 0.18), paper),
            ),
            _ => {}
        }
        ui.push_clip(area, 0.);
        let quick = d.links && self.prefs.shortcuts && d.home.iter().len() > 0;
        let favorite_count = d.favorites.min(self.bookmarks.len());
        let columns = ((width / 152.) as usize)
            .clamp(1, 4)
            .min(favorite_count.max(1));
        let favorites = if favorite_count > 0 {
            52. + favorite_count.div_ceil(columns) as f32 * 62.
        } else {
            0.
        };
        let recent = d.recent && self.prefs.record && !self.visited.is_empty();
        let cols = ((width / 78.) as usize)
            .clamp(1, 6)
            .min(d.home.iter().len().max(1));
        let rows = if quick {
            d.home.iter().len().div_ceil(cols)
        } else {
            0
        };
        let top = if area.h < 320. {
            10.
        } else if narrow {
            44.
        } else {
            22.
        };
        let brand = if area.h < 290. { 0. } else { 86. };
        let tools = if quick { rows as f32 * 96. + 20. } else { 0. };
        let recent_count = if recent {
            self.visited.len().min(if narrow { 4 } else { 3 })
        } else {
            0
        };
        let history = if recent {
            50. + recent_count as f32 * 52.
        } else {
            0.
        };
        let height = top + brand + 54. + tools + favorites + history + 32.;
        let bias = ((area.h - height) * 0.37).max(0.);
        let scroll = ui.scroll(id2(scope, 4), area, height, &mut self.scroll);
        let origin = area.y + bias + top - scroll;
        let line =
            |y: f32, h: f32| Rect::new(content.center().x - width * 0.5, origin + y, width, h);
        if brand > 0. {
            let logo_text = if width < 210. {
                text::TITLE_LG
            } else {
                text::DISPLAY_LG
            };
            let size = if width < 210. { 42. } else { 66. };
            let w = ui.p.measure(&logo_text, "Orbita");
            let brand = line(0., size).center_box(size + w + 5., size);
            let (mark, word) = brand.split_left(size + 5.);
            logo::draw(&mut ui.p, mark.center(), size, &t, -0.45, 0.15);
            ui.p.text_in(word, &logo_text, "Orbita", t.ink, 0.);
        }
        let field = line(brand, 54.);
        let radius = (d.address_radius + 3.).min(27.);
        let focus = ui.focus == Some(search);
        let hover = ui.hover_t(id2(scope, 3), ui.hovering(field) || focus);
        ui.p.shadow(
            field,
            radius,
            Shadow::new(
                0.,
                5.,
                18. + 4. * hover,
                -5.,
                Color::BLACK.with_alpha(0.14 + hover * 0.07),
            ),
        );
        if d.toolbar_glass {
            ui.p.fresh_lenses();
            ui.lens(field, radius, d.address.color(t).fade(0.74 + 0.09 * hover));
        } else {
            ui.p.rect(field, radius, Paint::Solid(d.address.color(t)));
        }
        ui.p.stroke_rect(
            field,
            radius,
            if focus { 1.7 } else { 1. },
            if focus { t.focus_ring } else { t.stroke_subtle },
        );
        let (lead, edit) = field.split_left(if width > 240. { 50. } else { 36. });
        ui.icon(Icon::ISearch, lead.center_box(20., 20.), t.ink_muted);
        let typed = !self.query.text.is_empty();
        let (edit, send) = edit.split_right(if typed { 51. } else { 8. });
        let hint = if self.prefs.engine >= profile::ENGINES.len() {
            l.text("Адрес или путь к файлу", "Address or file path")
        } else {
            l.text("Поиск или адрес сайта", "Search or enter website")
        };
        let mut go = ui.inline_field(search, edit, &mut self.query, hint).clicked;
        if typed {
            let r = send.center_box(38., 38.);
            let hit = ui.interact(id2(scope, 5), r);
            ui.p.rect(
                r,
                19.,
                Paint::Solid(if hit.hovered {
                    t.accent_hover
                } else {
                    t.accent
                }),
            );
            ui.icon(Icon::IForward, r.center_box(19., 19.), t.on_accent);
            if hit.hovered {
                ui.cursor = CursorKind::Hand;
            }
            go |= hit.clicked;
        }
        let mut selected = None;
        if quick {
            let row = line(brand + 79., 96.);
            let step = (width / cols as f32).min(110.);
            for (i, key) in d.home.iter().enumerate() {
                let cmd = sdk::BROWSER_HOME[key];
                let (name, glyph, _) = chrome::label(l, cmd);
                let key = id2(scope, key as u64 + 20);
                let count = (d.home.iter().len() - (i / cols) * cols).min(cols);
                let x = row.center().x + ((i % cols) as f32 - count as f32 / 2.) * step;
                let y = row.y + (i / cols) as f32 * 96.;
                let cell = Rect::new(x, y, step, 87.);
                let hit = ui.interact(key, cell);
                let k = ui.hover_t(key, hit.hovered);
                let (a, b) = match cmd {
                    "bookmarks" => (0x7398FF, 0x315BEC),
                    "history" => (0xC78AFF, 0x8044D9),
                    "downloads" => (0x28D5B1, 0x008767),
                    "settings" => (0x95A5BC, 0x475569),
                    "files" => (0xFFCA64, 0xF17A13),
                    _ => (0x39BEFF, 0x1573DD),
                };
                let pressed = ui.anim(
                    id2(key, 0x260),
                    if hit.down { 1. } else { 0. },
                    motion::FAST,
                    Ease::Soft,
                );
                let size = 47. + k * 2. - pressed * 4.;
                let tile = cell.split_top(57.).0.center_box(size, size);
                let radius = d.home_radius.min(size * 0.34);
                let c = Color::rgb_hex(b);
                ui.p.shadow(
                    tile,
                    radius,
                    Shadow::new(0., 4., 10., -3., c.with_alpha(0.25 + 0.18 * k)),
                );
                if d.toolbar_glass {
                    ui.p.lens(
                        tile,
                        radius,
                        [Color::rgb_hex(a).fade(0.9), c.fade(0.94)],
                        ui.app_icons.depth,
                    );
                } else {
                    ui.p.rect(tile, radius, Paint::linear(151., Color::rgb_hex(a), c));
                }
                ui.p.stroke_rect(tile, radius, 1., Color::WHITE.with_alpha(0.21));
                ui.icon_w(glyph, tile.inset(size * 0.239), Color::WHITE, 1.15);
                let label = if step < 85. {
                    text::LABEL_SM
                } else {
                    text::LABEL_13
                };
                ui.p.text_in(cell.split_bottom(27.).1, &label, name, t.ink, 0.5);
                if hit.hovered {
                    ui.cursor = CursorKind::Hand;
                }
                if hit.clicked {
                    selected = Some(cmd);
                }
            }
        }
        let mut open = None;
        if favorite_count > 0 {
            let y = brand + 54. + tools;
            let head = line(y, 36.);
            ui.p.text_in(
                head,
                &text::TITLE_SM,
                l.text("Избранное", "Favorites"),
                t.ink,
                0.,
            );
            let all = head.split_right(85.).1;
            ui.p.text_in(
                all,
                &text::LABEL_13,
                l.text("Все", "See all"),
                t.accent_text,
                1.,
            );
            let hit = ui.interact(id2(scope, 13), all);
            if hit.hovered {
                ui.cursor = CursorKind::Hand;
            }
            if hit.clicked {
                selected = Some("bookmarks");
            }
            let step = (width + 8.) / columns as f32;
            for (i, url) in self.bookmarks.iter().rev().take(favorite_count).enumerate() {
                let key = id2(scope, 180 + i as u64);
                let row = line(y + 44. + (i / columns) as f32 * 62., 54.);
                let cell = Rect::new(
                    row.x + step * (i % columns) as f32,
                    row.y,
                    (step - 8.).max(1.),
                    row.h,
                );
                let hit = ui.interact(key, cell);
                let k = ui.hover_t(key, hit.hovered);
                let pressed = ui.anim(
                    id2(key, 0x262),
                    if hit.down { 1. } else { 0. },
                    motion::FAST,
                    Ease::Soft,
                );
                let rect = cell.inset(pressed * 1.5);
                let radius = d.home_radius.min(18.);
                let fill = d.address.color(t).mix(t.accent, 0.035 + 0.11 * k);
                if d.toolbar_glass {
                    ui.lens(rect, radius, fill.fade(0.65 + 0.17 * k));
                } else {
                    ui.p.rect(rect, radius, Paint::Solid(fill));
                }
                ui.p.stroke_rect(rect, radius, 1., t.stroke_subtle);
                let (badge, body) = rect.split_left(44.);
                let circle = badge.center_box(30., 30.);
                ui.p.rect(circle, 15., Paint::Solid(t.accent_soft));
                ui.icon(
                    if url.starts_with('/') {
                        Icon::IFile
                    } else {
                        Icon::IGlobe
                    },
                    circle.inset(6.),
                    t.accent_text,
                );
                ui.p.text_in(
                    body.split_right(10.).0,
                    &text::LABEL_13,
                    profile::short_title(url),
                    t.ink,
                    0.,
                );
                if hit.hovered {
                    ui.cursor = CursorKind::Hand;
                    if !ui.touch {
                        ui.show_tooltip(url, cell);
                    }
                }
                if hit.clicked {
                    open = Some(url.clone());
                }
            }
        }
        if recent {
            let y = brand + 54. + tools + favorites;
            let head = line(y + 6., 36.);
            ui.p.text_in(
                head,
                &text::TITLE_SM,
                l.text("Недавние", "Recently visited"),
                t.ink,
                0.,
            );
            let all = head.split_right(85.).1;
            ui.p.text_in(
                all,
                &text::LABEL_13,
                l.text("Все", "See all"),
                t.accent_text,
                1.,
            );
            let hit = ui.interact(id2(scope, 12), all);
            if hit.hovered {
                ui.cursor = CursorKind::Hand;
            }
            if hit.clicked {
                selected = Some("history");
            }
            for (i, url) in self.visited.iter().rev().take(recent_count).enumerate() {
                let key = id2(scope, 100 + i as u64);
                let r = line(y + 50. + i as f32 * 52., 48.);
                let hit = ui.interact(key, r);
                let k = ui.hover_t(key, hit.hovered);
                ui.p.rect(
                    r,
                    d.home_radius.min(14.),
                    Paint::Solid(d.address.color(t).with_alpha(0.67 + 0.33 * k)),
                );
                let (lead, body) = r.split_left(45.);
                let (name, end) = body.split_right(36.);
                ui.icon(
                    if url.starts_with('/') {
                        Icon::IFile
                    } else {
                        Icon::IGlobe
                    },
                    lead.center_box(18., 18.),
                    t.ink_muted,
                );
                ui.p.text_in(name, &text::LABEL_MD, profile::short_title(url), t.ink, 0.);
                ui.icon(Icon::IChevR, end.center_box(14., 14.), t.ink_faint);
                if hit.hovered {
                    ui.show_tooltip(url, r);
                    ui.cursor = CursorKind::Hand;
                }
                if hit.clicked {
                    open = Some(url.clone());
                }
            }
        }
        ui.pop_clip();
        if self.query.text.len() > location::LIMIT {
            self.query = TextEdit::default();
            cx.notify(Notice::new(
                "Orbita",
                l.text("Слишком длинный запрос", "Query too long"),
                Status::Warning,
            ));
        } else if go && !self.query.text.trim().is_empty() {
            ui.focus = None;
            ui.hide_keyboard = true;
            self.navigate(&self.prefs.submission(&self.query.text), cx.sys);
        } else if let Some(url) = open {
            self.navigate(&url, cx.sys);
        } else if let Some(cmd) = selected {
            if let Some(panel) = chrome::panel_for(cmd) {
                self.show_panel(cx, panel);
            } else if cmd == "files" {
                cx.requests.push(Request::Open(AppKind::Files, None));
            } else if cmd == "readme" {
                self.navigate(location::HELP, cx.sys);
            }
        }
    }
}
