//! Browser toolbar. The address and progress indicator are outside the
//! document clip. Only native SDK actions can manipulate the library or file IO.
mod geometry;
use super::{Panel, Tab, location};
use crate::{
    anim::Ease,
    apps::AppCx,
    geom::{Rect, Vec2},
    gfx::{Paint, Shadow},
    icons::Icon,
    tokens::motion,
    ui::{CursorKind, MenuItem, Ui, id2},
};
use orbita_abi::{appearance::Language, shell_actions as sdk};

pub(super) fn label(l: Language, action: &str) -> (&'static str, Icon, &'static str) {
    match action {
        "back" => (l.text("Назад", "Back"), Icon::IBack, "Alt ←"),
        "forward" => (l.text("Вперёд", "Forward"), Icon::IForward, "Alt →"),
        "refresh" => (l.text("Обновить", "Reload"), Icon::IRefresh, "Ctrl R"),
        "stop" => (l.text("Остановить", "Stop"), Icon::IClose, "Esc"),
        "home" => (l.text("Домой", "Home"), Icon::IHome, ""),
        "new" => (l.text("Новая вкладка", "New tab"), Icon::IPlus, "Ctrl T"),
        "private" => (
            l.text("Инкогнито", "New private tab"),
            Icon::IShield,
            "Ctrl Shift N",
        ),
        "tabs" => (
            l.text("Все вкладки", "All tabs"),
            Icon::ITabs,
            "Ctrl Shift A",
        ),
        "find" => (
            l.text("Найти на странице", "Find in page"),
            Icon::ISearch,
            "Ctrl F",
        ),
        "save" => (
            l.text("Сохранить копию", "Save a copy"),
            Icon::IDownload,
            "Ctrl S",
        ),
        "copy" => (l.text("Скопировать адрес", "Copy address"), Icon::ICopy, ""),
        "bookmark" => (l.text("В закладки", "Add bookmark"), Icon::IStar, "Ctrl D"),
        "unpin" => (
            l.text("Убрать закладку", "Remove bookmark"),
            Icon::IStarSolid,
            "Ctrl D",
        ),
        "bookmarks" => (l.text("Закладки", "Bookmarks"), Icon::IBook, "Ctrl Shift O"),
        "history" => (l.text("История", "History"), Icon::IHistory, "Ctrl H"),
        "downloads" => (l.text("Загрузки", "Downloads"), Icon::IDownload, "Ctrl J"),
        "inspect" => (
            l.text("Инструменты разработчика", "Developer tools"),
            Icon::ICode,
            "F12",
        ),
        "extensions" => (l.text("Расширения", "Extensions"), Icon::IArchive, ""),
        "settings" => (l.text("Настройки", "Settings"), Icon::ITune, "Ctrl ,"),
        "style" => (l.text("Изменить дизайн", "Edit design"), Icon::IPalette, ""),
        "files" => (l.text("Файлы", "Files"), Icon::IFolder, ""),
        "readme" => (l.text("Об Orbita", "About Orbita"), Icon::IInfo, ""),
        "go" => (l.text("Перейти", "Go"), Icon::IForward, "Enter"),
        _ => (l.text("Меню", "More"), Icon::IMore, ""),
    }
}

pub(super) fn panel_for(action: &str) -> Option<Panel> {
    Some(match action {
        "bookmarks" => Panel::Bookmarks,
        "history" => Panel::History,
        "downloads" => Panel::Downloads,
        "settings" => Panel::Settings,
        "extensions" => Panel::Extensions,
        _ => return None,
    })
}

/// Bound the tint against the sampled edge. The actual backdrop is captured
/// once, after page painting, and shared by the three trusted controls.
fn tint(opacity: f32, strength: f32, edge: f32, ink: f32) -> f32 {
    let opposition = if ink > 0.5 { edge } else { 1. - edge };
    let floor = ((opposition - 0.24) / opposition.max(0.01)).clamp(0., 1.);
    1. - (1. - opacity.max(floor)) * strength.clamp(0., 1.)
}

fn shell_button(ui: &mut Ui, r: Rect, radius: f32, fill: crate::Color, glass: Option<f32>) {
    let Some(alpha) = glass else {
        ui.p.rect(r, radius, Paint::Solid(fill));
        return;
    };
    let t = ui.theme;
    let shade = fill.mix(t.ink, (1. - alpha) * 0.28);
    ui.p.shadow(
        r,
        radius,
        Shadow::new(0., 2., 7., -2., crate::Color::BLACK.fade(0.11)),
    );
    let color = shade.with_alpha(alpha);
    if ui.touch && ui.views.browser.bottom && alpha < 0.995 {
        ui.lens(r, radius, color);
    } else {
        ui.p.rect(r, radius, Paint::Solid(color));
    }
    ui.p.inset_highlight(r, radius, t.glass_highlight.fade(0.52));
}

impl Tab {
    fn description(&self, action: &str) -> (&'static str, Icon, &'static str, bool) {
        if self.private && action == "private" {
            return (
                self.language.text("Обычная вкладка", "New regular tab"),
                Icon::IGlobe,
                "",
                true,
            );
        }
        let back = self.panel != Panel::Page || self.current > 0;
        let enabled = match action {
            "back" => back,
            "forward" => self.current + 1 < self.history.len(),
            "save" => self.source.is_some(),
            "bookmark" | "copy" => {
                self.url() != location::HOME
                    && !matches!(self.problem, Some(super::Problem::Invalid))
            }
            "inspect" => self.inspectable(),
            "find" => !self.document.spans.is_empty() && self.url() != location::HOME,
            _ => true,
        };
        let key = match action {
            "bookmark" if self.bookmarks.iter().any(|v| v == self.url()) => "unpin",
            "refresh" if self.is_loading() => "stop",
            _ => action,
        };
        let (title, glyph, key) = label(self.language, key);
        (title, glyph, key, enabled)
    }

    fn menu(&self, ui: &mut Ui, owner: u64, r: Rect) {
        let d = ui.views.browser;
        let items = d
            .menu
            .iter()
            .map(|i| {
                let name = sdk::BROWSER_MENU[i];
                let (caption, icon, key, enabled) = self.description(name);
                let mut item = MenuItem::new(caption, Some(icon));
                if !ui.touch && !key.is_empty() {
                    item.kbd = Some(key);
                }
                item.disabled = !enabled;
                item
            })
            .collect();
        let width = if ui.touch { 246. } else { 268. };
        let at = Vec2::new(
            (r.right() - width).max(8.),
            if ui.touch && d.bottom {
                r.y
            } else {
                r.bottom() + 4.
            },
        );
        ui.open_keyboard_popup(owner, at, width, items);
    }

    /// A press on the caption activates editing and selects the entire draft.
    /// Its held frames still point at the old bar while the keyboard rises.
    /// Keep this gesture separate from a later press inside the editor.
    fn activate_address(&mut self, ui: &mut Ui, id: u64, phone: bool) {
        ui.capture_gesture(id2(id, 102));
        ui.focus = Some(id);
        self.address.anchor = 0;
        self.address.cursor = self.address.text.chars().count();
        ui.show_keyboard |= phone;
        ui.anims.mark_active();
    }

    fn address_bar(&mut self, ui: &mut Ui, id: u64, r: Rect, phone: bool) -> bool {
        let t = ui.theme;
        let d = ui.views.browser;
        let focused = ui.focus == Some(id);
        let f = ui.anim(
            id2(id, 101),
            if focused { 1. } else { 0. },
            motion::FAST,
            Ease::Soft,
        );
        let radius = d.address_radius.min(r.h / 2.);
        let mut line = r;
        if !phone {
            ui.p.rect(r, radius, Paint::Solid(d.address.color(t)));
            ui.p.stroke_rect(r, radius, 1. + f, t.stroke_default.mix(t.focus_ring, f));
            line = r.inset_xy(10., 0.);
        }
        if self.private && line.w > 115. {
            let (badge, edit) = line.split_left(24.);
            ui.icon(Icon::IShield, badge.center_box(17., 17.), t.accent_text);
            if ui.hovering(badge) {
                ui.show_tooltip(self.language.text("Инкогнито", "Private tab"), badge);
            }
            line = edit;
        }
        if (!phone || (!focused && self.url().starts_with("https://"))) && line.w > 142. {
            let (glyph, edit) = line.split_left(if phone { 22. } else { 26. });
            let verified = !focused
                && self.address.text == self.url()
                && self.url().starts_with("https://")
                && self.problem.is_none()
                && self.source.is_some();
            let icon = if focused || self.url() == location::HOME {
                Icon::ISearch
            } else if self.panel != Panel::Page {
                self.panel.visual(self.language).1
            } else if self.url().starts_with('/') {
                Icon::IFile
            } else if verified {
                Icon::ILock
            } else {
                Icon::IGlobe
            };
            let size = if verified { 15. } else { 17. };
            ui.icon(icon, glyph.center_box(size, size), t.ink_muted);
            if verified && ui.hovering(glyph) {
                ui.show_tooltip(
                    self.language
                        .text("Соединение защищено", "Secure connection"),
                    glyph,
                );
            }
            line = edit;
        }
        let l = self.language;
        if !focused && self.session.waiting_for_memory() && line.w > 115. {
            let (remaining, badge) = line.split_right(24.);
            ui.activity(badge.center_box(14., 14.), t.accent_text);
            if ui.hovering(badge) {
                ui.show_tooltip(
                    l.text(
                        "Закройте лишние вкладки, чтобы освободить память",
                        "Close unused tabs to free memory",
                    ),
                    badge,
                );
            }
            line = remaining;
        }
        if !focused
            && let Some(fault) = self.session.fault
            && line.w > 115.
        {
            use super::script::Fault;
            let (remaining, notice) = line.split_right(24.);
            ui.icon(Icon::IInfo, notice.center_box(16., 16.), t.ink_muted);
            if ui.hovering(notice) {
                let status = match fault {
                    Fault::Entropy => l.text(
                        "Для JavaScript нужен системный источник случайных чисел",
                        "JavaScript needs system entropy",
                    ),
                    Fault::Capacity => l.text(
                        "Достигнут предел памяти для JavaScript",
                        "JavaScript memory limit reached",
                    ),
                    Fault::Timeout => {
                        l.text("Долгий сценарий остановлен", "Long-running script stopped")
                    }
                    Fault::Engine | Fault::Message => {
                        l.text("Сценарий остановлен", "Page script stopped")
                    }
                };
                ui.show_tooltip(status, notice);
            }
            line = remaining;
        }
        // Never display a stale, unsubmitted draft as the current web origin.
        // Show the complete unabridged URL for editing.
        if !focused && self.url() != location::HOME {
            let hit = ui.interact(id, line);
            if hit.hovered {
                ui.cursor = CursorKind::Text;
            }
            if hit.pressed {
                self.activate_address(ui, id, phone);
            }
            let caption = if phone {
                super::profile::short_title(self.url())
            } else {
                self.url()
            };
            ui.p.text_in(
                line,
                &crate::tokens::text::BODY_MD,
                caption,
                t.ink,
                if phone { 0.5 } else { 0. },
            );
            return false;
        }
        // The central field on a new tab already names the selected engine.
        if phone
            && !focused
            && self.url() == location::HOME
            && self.address.text.is_empty()
            && d.home_engine
        {
            let hit = ui.interact(id, line);
            if hit.hovered {
                ui.cursor = CursorKind::Text;
            }
            if hit.pressed {
                ui.focus = Some(id);
                ui.show_keyboard = true;
                ui.anims.mark_active();
            }
            ui.p.text_in(
                line,
                &crate::tokens::text::BODY_MD,
                l.text("Новая вкладка", "New tab"),
                t.ink_muted,
                0.5,
            );
            return false;
        }
        let hint = if line.w < 165. {
            l.text("Адрес", "Address")
        } else if self.prefs.engine >= super::profile::ENGINES.len() {
            l.text("Адрес или путь к файлу", "Address or file path")
        } else {
            l.text("Поиск или адрес сайта", "Search or enter website")
        };
        let hit = ui.inline_field(id, line, &mut self.address, hint);
        if ui.focus == Some(id) {
            self.suggestions.anchor = r;
        }
        if hit.pressed && !focused {
            self.activate_address(ui, id, phone);
        }
        hit.clicked
    }

    pub(super) fn toolbar(&mut self, cx: &mut AppCx, body: Rect) -> (Rect, Option<&'static str>) {
        let scope = cx.id("browser");
        let address = id2(scope, 1);
        let owner = id2(scope, 84);
        let file_choice = self.file_menu_choice(cx, scope);
        let ui = &mut *cx.ui;
        let d = ui.views.browser;
        let phone = ui.touch || body.w < 430.;
        let t = ui.theme;
        let h = if phone { d.phone_height } else { d.height };
        let bottom = phone && d.bottom;
        let (bar, area) = if bottom {
            let (a, b) = body.split_bottom(h);
            (b, a)
        } else {
            body.split_top(h)
        };
        let floating = phone && d.toolbar_glass;
        let glass = if floating {
            // The bottom controls float over the live document. The top
            // layout and narrow desktop windows retain a dedicated strip.
            let (top, bottom_edge) = self.phone_colors(ui);
            let edge = if bottom { bottom_edge } else { top };
            if !bottom || !ui.touch {
                ui.p.rect(bar, 0., Paint::Solid(edge));
            }
            let strength = ui.look.glass as f32 * 0.01 * ui.look.blur.min(1.);
            Some(tint(d.phone_tint, strength, edge.luma(), t.ink.luma()))
        } else {
            // The desktop captured this band together with the tab strip.
            // An additional lens here would blur the controls and hide the
            // wallpaper. Standalone and solid skins retain their own fill.
            let alpha = if d.toolbar_glass && ui.window_glass && !phone {
                0.09
            } else {
                1.
            };
            ui.p.rect(bar, 0., Paint::Solid(d.bar.color(t).fade(alpha)));
            let edge = if bottom { bar.y } else { bar.bottom() - 1. };
            ui.p.rect(
                Rect::new(bar.x, edge, bar.w, 1.),
                0.,
                Paint::Solid(t.stroke_subtle),
            );
            None
        };
        let mut selected = ui
            .take_popup_result(owner)
            .and_then(|i| d.menu.iter().nth(i))
            .map(|i| sdk::BROWSER_MENU[i])
            .or(file_choice);
        let editing = ui.focus == Some(address);
        let mut retain_edit = false;
        let mut commands = [""; 14];
        let mut len = 0;
        if phone {
            for i in d.phone.iter() {
                let name = sdk::BROWSER_PHONE[i];
                if bar.w < 262. && !matches!(name, "address" | "menu" | "tabs") {
                    continue;
                }
                commands[len] = name;
                len += 1;
            }
        } else {
            for i in d.tools.iter() {
                commands[len] = sdk::BROWSER_TOOLS[i];
                len += 1;
            }
        }
        let inset = d.inset.min(bar.w * 0.04);
        let line = bar.inset_xy(inset, 0.);
        let size = if phone {
            (h - 18.).clamp(40., 50.)
        } else {
            (h - 14.).clamp(32., 40.)
        };
        let max = if floating {
            size + 9.
        } else if phone {
            size + 5.
        } else {
            size + 1.
        };
        let focus = if phone && ui.look.animations && d.toolbar_motion > 0. {
            ui.anim(
                id2(address, 0x260),
                if editing { 1. } else { 0. },
                d.toolbar_motion,
                Ease::Soft,
            )
        } else {
            if editing { 1. } else { 0. }
        };
        let row = if phone {
            geometry::Row::touch(&commands[..len], line, size, max, editing, focus)
        } else {
            geometry::Row::normal(&commands[..len], line, size, max)
        };
        if phone {
            let r = row.surface.inset_xy(2., 0.);
            let radius = if floating { r.h * 0.5 } else { d.address_radius.min(size * 0.5) };
            let fill = d.address.color(t);
            shell_button(
                ui,
                r,
                radius,
                fill,
                glass.map(|a| a + (1. - a) * 0.48 * focus),
            );
            ui.p.stroke_rect(
                r,
                radius,
                1. + focus * 0.6,
                t.stroke_default.mix(t.focus_ring, focus),
            );
        }
        for (i, slot) in row.iter().enumerate() {
            let name = slot.name;
            let r = slot.rect;
            if slot.alpha <= 0.01 {
                continue;
            }
            if name == "address" {
                if self.address_bar(
                    ui,
                    address,
                    r.inset_xy(if phone { 3. } else { 5. }, 0.),
                    phone,
                ) {
                    selected = Some("go");
                }
                continue;
            }
            let (title, icon, _, enabled) = self.description(name);
            let index = if phone {
                sdk::BROWSER_PHONE
                    .iter()
                    .position(|&action| action == name)
                    .unwrap_or(sdk::BROWSER_PHONE.len())
            } else {
                i
            };
            let id = id2(scope, 200 + index as u64);
            let button = r.center_box(r.w.min(size), size);
            let pressed = ui.anim(
                id2(id, 0x26a),
                if enabled && ui.active == Some(id) {
                    1.
                } else {
                    0.
                },
                motion::FAST,
                Ease::Soft,
            );
            let hover = enabled && ui.hovering(button);
            let k = ui.hover_t(id, hover);
            let selected_panel = panel_for(name) == Some(self.panel);
            let circle = phone && !slot.joined;
            ui.p.push_opacity(slot.alpha);
            if circle || k > 0.001 || selected_panel {
                let bounds = if circle {
                    button.center_box(button.w.min(size), button.w.min(size))
                } else {
                    button.inset(1.)
                };
                let bounds = bounds.inset(1.65 * pressed);
                let radius = if phone { size / 2. } else { 9. };
                let fill = if selected_panel {
                    t.accent_soft
                } else if circle || slot.joined && phone {
                    d.address.color(t)
                } else {
                    d.bar.color(t)
                };
                shell_button(
                    ui,
                    bounds,
                    radius,
                    fill.mix(t.ink, 0.075 * k + 0.1 * pressed),
                    glass.filter(|_| circle),
                );
                if circle {
                    ui.p.stroke_rect(bounds, radius, 1., t.stroke_default);
                }
            }
            let glyph = if phone && name == "back" {
                Icon::IChevL
            } else {
                icon
            };
            let sz = (d.icon + if phone { 2. } else { 0. }).min(r.w - 3.) * (1. - 0.115 * pressed);
            let color = if !enabled {
                t.ink_faint.fade(0.57)
            } else if glyph == Icon::IStarSolid || selected_panel || name == "go" {
                t.accent_text
            } else {
                t.ink
            };
            let files = name == "downloads" && !phone && self.download_button(ui, scope, button);
            if !files {
                ui.icon(glyph, button.center_box(sz, sz), color);
            }
            ui.p.pop_opacity();
            if !enabled || slot.alpha < 0.55 {
                continue;
            }
            let hit = ui.interact(id, button);
            retain_edit |= phone && editing && (hit.pressed || hit.down);
            if hit.hovered {
                ui.cursor = CursorKind::Hand;
                if !ui.touch {
                    ui.show_tooltip(title, button);
                }
            }
            if hit.clicked {
                if name == "menu" {
                    self.menu(ui, owner, r);
                } else if !files || !self.file_menu(ui, scope, button) {
                    selected = Some(name);
                }
            }
        }
        if retain_edit {
            ui.focus = Some(address);
        }
        if self.is_loading() {
            let (x, w) = if let Some((_, n, Some(total))) =
                self.transfer().filter(|(_, _, v)| v.is_some_and(|n| n > 0))
            {
                (0., (n as f32 / total as f32).clamp(0.02, 1.))
            } else {
                let p = if ui.look.animations {
                    ui.anims.mark_active();
                    0.5 + 0.5 * libm::sinf(ui.now as f32 * 4.)
                } else {
                    0.5
                };
                (0.7 * p, 0.3)
            };
            let track = if floating && bottom && ui.touch {
                // Keep progress inside the address pill, away from the document.
                let r = row.surface.inset_xy((size * 0.38).min(row.surface.w * 0.2), 0.);
                Rect::new(r.x, r.bottom() - d.progress_height - 2., r.w, d.progress_height)
            } else {
                Rect::new(bar.x, if bottom { bar.y } else { bar.bottom() - d.progress_height },
                    bar.w, d.progress_height)
            };
            ui.p.rect(
                Rect::new(track.x + track.w * x, track.y, track.w * w, track.h),
                1.,
                Paint::Solid(t.accent_line),
            );
        }
        (area, selected)
    }
}

#[cfg(test)]
mod glass_tests {
    use super::*;

    #[test]
    fn activating_the_address_selects_the_whole_url_until_release() {
        use crate::{FrameInput, MouseButtons};

        for phone in [true, false] {
            for draft in [false, true] {
                let url = "http://10.0.2.2:43265/coast";
                let mut t = Tab::blank(1);
                if !draft {
                    t.history[0] = url.into();
                }
                t.address.set(url);
                let mut ui = Ui::new();
                ui.touch = phone;
                let field = 73;
                let idle = Rect::new(76., 929., 326., 48.);
                let editing = if phone {
                    Rect::new(16., 686., 448., 48.)
                } else {
                    idle
                };
                let press = Vec2::new(241., 950.);
                let mut draw = |t: &mut Tab, rect, mouse, down: bool, text: &str| {
                    ui.begin(&FrameInput {
                        time: ui.now + 0.03,
                        width: 480,
                        height: 1040,
                        scale: 1.,
                        mouse: Some(mouse),
                        buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
                        text: text.into(),
                        ..Default::default()
                    });
                    assert!(!t.address_bar(&mut ui, field, rect, phone));
                    ui.end();
                    ui.p.end_frame();
                };
                draw(&mut t, idle, press, true, "");
                for down in [true, true, false] {
                    draw(&mut t, editing, press, down, "");
                    assert_eq!(
                        (t.address.anchor, t.address.cursor),
                        (0, url.chars().count()),
                        "phone={phone}, draft={draft}"
                    );
                }
                draw(&mut t, editing, press, false, "https://example.test/");
                assert_eq!(t.address.text, "https://example.test/");

                // Once focused, a second press places the caret. A real
                // horizontal drag must still select a part of the text.
                let start = Vec2::new(editing.x + 60., editing.center().y);
                let end = Vec2::new(start.x + 48., start.y);
                draw(&mut t, editing, start, true, "");
                assert_eq!(t.address.anchor, t.address.cursor);
                draw(&mut t, editing, end, true, "");
                draw(&mut t, editing, end, false, "");
                assert!(
                    t.address.cursor > t.address.anchor && t.address.cursor < t.address.text.len()
                );
            }
        }
    }

    #[test]
    fn phone_bar_adapts_to_page_edges_and_solid_preferences() {
        for ink in [0., 1.] {
            let a = tint(0.35, 1., 1. - ink, ink);
            assert!((0.34..0.36).contains(&a));
            assert!(tint(0.35, 1., ink, ink) >= 0.75);
            assert_eq!(tint(0.35, 0., 0.5, ink), 1.);
            assert_eq!(tint(1., 1., 0.5, ink), 1.);
        }
    }
}
