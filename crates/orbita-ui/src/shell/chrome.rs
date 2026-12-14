//! Хром оболочки: верхняя панель, док, лаунчер, центр управления, тосты,
//! иконки рабочего стола и курсор — по макетам `TopBar`, `Dock`,
//! `Launcher`, `Notifications`, `Selection`, `Cursors`.

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::{Desktop, Notice, Status, TOPBAR_H, WIFI_LABEL, status_badge, win_key};
use crate::anim::Ease;
use crate::apps::AppKind;
use crate::color::Color;
use crate::geom::{Radii, Rect, Vec2};
use crate::gfx::{GlassStyle, Paint, Shadow};
use crate::icons::Icon;
use crate::input::{MouseButtons, layout_shortcut::KeyboardLayout};
use crate::math;
use crate::system::WallClock;
use crate::tokens::{ThemeMode, blur, motion, radius, text};
use crate::ui::{CursorKind, MenuItem, id, id2};

const WEEKDAYS: [&str; 7] = ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"];
const MONTHS: [&str; 12] = ["янв", "фев", "мар", "апр", "мая", "июн", "июл", "авг", "сен", "окт", "ноя", "дек"];

/// Текст часов «Чт 19 ноя  19:32». Без RTC — время с момента загрузки.
///
/// ```
/// use orbita_ui::system::WallClock;
/// let s = orbita_ui::shell::chrome::clock_text(Some(WallClock { hour: 9, minute: 5, weekday: 3, day: 19, month: 11 }), 0.0);
/// assert_eq!(s, "Чт 19 ноя  09:05");
/// ```
pub fn clock_text(c: Option<WallClock>, uptime: f64) -> String {
    match c {
        Some(c) => format!(
            "{} {} {}  {:02}:{:02}",
            WEEKDAYS[(c.weekday % 7) as usize],
            c.day,
            MONTHS[((c.month.max(1) - 1) % 12) as usize],
            c.hour,
            c.minute
        ),
        None => {
            let s = uptime as u64;
            format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
        }
    }
}

// ------------------------------------------------------------------ рабочий стол

/// Иконки рабочего стола со скруглённым выделением и рамкой-маркизой.
pub fn desktop_icons(d: &mut Desktop) {
    let t = d.ui.theme;
    let screen = d.ui.screen();
    let mut y = TOPBAR_H + 16.0;
    let mut open: Option<(String, bool)> = None;
    let marquee_rect = d.marquee.map(|start| Rect::from_min_max(start, d.ui.mouse));
    for i in 0..d.icons.len() {
        let r = Rect::new(18.0, y, 92.0, 98.0);
        let rid = id2(id("dicon"), i as u64);
        let resp = d.ui.interact(rid, r);
        if let Some(m) = marquee_rect {
            d.icons[i].selected = !m.intersect(&r).is_empty();
        }
        if resp.pressed {
            for (j, ic) in d.icons.iter_mut().enumerate() {
                ic.selected = j == i;
            }
            if resp.double_clicked {
                open = Some((d.icons[i].path.clone(), d.icons[i].is_dir));
            }
        }
        let sel = d.icons[i].selected;
        let h = d.ui.hover_t(rid, resp.hovered);
        let s = d.ui.anim(id2(rid, 1), if sel { 1.0 } else { 0.0 }, motion::FAST, Ease::Soft);
        if s > 0.01 {
            // `.ob-dicon.is-selected`: тонированное стекло, акцентная рамка.
            d.ui.p.shadow(r, radius::XL, Shadow::new(0.0, 8.0, 24.0, -8.0, Color::hex(0x00000066).fade(s)));
            d.ui.p.backdrop(r, radius::XL, blur::MD * d.ui.look.blur, 1.4);
            d.ui.p.rect_ex(r, Radii::all(radius::XL), Paint::Solid(t.glass_fill_accent.fade(s)), 1.5, t.accent_line.fade(s));
        } else if h > 0.01 {
            d.ui.p.rect(r, radius::XL, Paint::Solid(t.glass_fill_strong.percent(0.7).fade(h)));
        }
        let icon_r = Rect::new(r.x + 18.0, r.y + 10.0, 56.0, 56.0);
        d.ui.icon(d.icons[i].icon, icon_r, t.ink);
        let name = d.icons[i].name.clone();
        let nw = math::min(d.ui.p.measure(&text::LABEL_SM, &name) + 16.0, 88.0);
        let nr = Rect::new(r.center().x - nw * 0.5, icon_r.bottom() + 6.0, nw, 16.0);
        if s > 0.5 {
            d.ui.p.rect(nr, radius::PILL, Paint::Solid(t.accent));
            d.ui.p.text_in(nr, &text::LABEL_SM, &name, t.on_accent, 0.5);
        } else {
            // Лёгкая тень текста для читаемости на обоях.
            d.ui.p.text_in(nr.translate(Vec2::new(0.0, 1.0)), &text::LABEL_SM, &name, t.surface_base.percent(0.55), 0.5);
            d.ui.p.text_in(nr, &text::LABEL_SM, &name, t.ink, 0.5);
        }
        y += 104.0;
    }
    if let Some((path, is_dir)) = open {
        if is_dir {
            d.open(AppKind::Files, Some(&path));
        } else {
            d.open(AppKind::Editor, Some(&path));
        }
    }

    // Пустое место рабочего стола: маркиза и контекстное меню.
    let bg = id("desktop-bg");
    let resp = d.ui.interact(bg, screen);
    if resp.pressed && d.ui.hot == Some(bg) {
        d.marquee = Some(d.ui.mouse);
        for ic in d.icons.iter_mut() {
            ic.selected = false;
        }
        d.center_open = false;
    }
    if let Some(start) = d.marquee {
        if d.ui.input.buttons.has(MouseButtons::LEFT) {
            let m = Rect::from_min_max(start, d.ui.mouse);
            if m.w > 2.0 || m.h > 2.0 {
                // `.ob-marquee`: скруглённая рамка 1.5px + заливка accent 22%.
                d.ui.p.rect_ex(m, Radii::all(math::min(radius::XL, math::min(m.w, m.h) * 0.5)), Paint::Solid(t.accent.percent(0.22)), 1.5, t.accent_line);
            }
        } else {
            d.marquee = None;
        }
    }
    if resp.right_clicked {
        let items = alloc::vec![
            MenuItem::new("Открыть терминал", Some(Icon::ITerminal)).kbd("Ctrl Alt T"),
            MenuItem::new("Открыть проводник", Some(Icon::IFolder)),
            MenuItem::new("Новая папка", Some(Icon::IPlus)),
            MenuItem::sep(),
            MenuItem::new("Обои и оформление", Some(Icon::IPalette)),
            MenuItem::new("Сменить тему", Some(Icon::IDisplay)),
        ];
        let m = d.ui.mouse;
        d.ui.open_popup(bg, m, 240.0, items);
    }
    if let Some(i) = d.ui.take_popup_result(bg) {
        match i {
            0 => {
                d.open(AppKind::Terminal, None);
            }
            1 => {
                d.open(AppKind::Files, None);
            }
            2 => {
                let mut n = 1;
                let path = loop {
                    let p = format!("/home/user/Новая папка {n}");
                    if d.sys.list_dir(&p).is_err() {
                        break p;
                    }
                    n += 1;
                };
                match d.sys.mkdir(&path) {
                    Ok(()) => d.notify(Notice::new("Папка создана", &path, Status::Success)),
                    Err(e) => d.notify(Notice::new("Ошибка", &e, Status::Danger)),
                }
            }
            4 => {
                d.open(AppKind::Settings, Some("appearance"));
            }
            5 => {
                d.settings.mode = if d.settings.mode == ThemeMode::Dark { ThemeMode::Light } else { ThemeMode::Dark };
            }
            _ => {}
        }
    }
}

// ------------------------------------------------------------------ верхняя панель

fn chip(d: &mut Desktop, key: u64, r: Rect, on: bool) -> crate::ui::Resp {
    let resp = d.ui.interact(key, r);
    let h = d.ui.hover_t(key, resp.hovered || on);
    let t = d.ui.theme;
    d.ui.p.rect(r, radius::SM, Paint::Solid(t.accent_soft.fade(h)));
    resp
}

/// Верхняя панель `ob-topbar` (v3): во всю ширину, 40px, плотное стекло.
pub fn topbar(d: &mut Desktop) {
    let screen = d.ui.screen();
    let t = d.ui.theme;
    let bar = Rect::new(0.0, 0.0, screen.w, TOPBAR_H);
    d.ui.layer(10_000, bar);
    let k = d.ui.anim(id("topbar-in"), 1.0, 0.6, Ease::Soft);
    let style = GlassStyle {
        blur: blur::LG * d.ui.look.blur,
        saturate: 1.8,
        fill: t.glass_fill_strong.percent(0.8),
        border: Color::TRANSPARENT,
        highlight: Color::TRANSPARENT,
        noise: if d.ui.look.noise { 0.05 } else { 0.0 },
    };
    d.ui.p.push_opacity(k);
    d.ui.p.glass(bar, 0.0, &style, &[]);
    d.ui.p.rect(Rect::new(0.0, TOPBAR_H - 1.0, screen.w, 1.0), 0.0, Paint::Solid(t.stroke_subtle));

    let mut x = 12.0;
    let cy = 5.0;
    // Логотип — открывает лаунчер.
    let logo_r = Rect::new(x, cy, 34.0, 30.0);
    if chip(d, id("tb-logo"), logo_r, d.launcher.open).clicked {
        d.toggle_launcher();
    }
    let theme = d.ui.theme;
    super::logo::draw(&mut d.ui.p, logo_r.center(), 28.0, &theme, -0.45, 0.0);
    x += 36.0;

    // Имя активного приложения (полужирное) и меню.
    let fi = d.focused_index();
    let language = d.settings.language;
    let app_name = fi.map(|i| d.windows[i].app.kind().title_in(language))
        .unwrap_or_else(|| language.text("Рабочий стол", "Desktop"));
    let st_app = crate::tokens::TextStyle { face: crate::gfx::text::Face::Sans700, size: 14.0, line: 20.0, tracking: 0.1 };
    let w = d.ui.p.measure(&st_app, app_name) + 20.0;
    let r = Rect::new(x, cy, w, 30.0);
    chip(d, id("tb-app"), r, false);
    d.ui.p.text_in(r, &st_app, app_name, t.ink, 0.5);
    x += w + 2.0;
    let menus = fi.map(|i| d.windows[i].app.menus());
    let menu_names = [language.text("Файл", "File"), language.text("Правка", "Edit"), language.text("Вид", "View")];
    for (mi, name) in menu_names.iter().enumerate() {
        let w = d.ui.p.measure(&text::LABEL_MD, name) + 20.0;
        let r = Rect::new(x, cy, w, 30.0);
        let key = id2(id("tb-menu"), mi as u64);
        let open = d.ui.popup_open_for(key);
        let resp = chip(d, key, r, open);
        d.ui.p.text_in(r, &text::LABEL_MD, name, t.ink, 0.5);
        if resp.clicked {
            let items = match &menus {
                Some(m) => m[mi].1.clone(),
                None => alloc::vec![
                    MenuItem::new("Терминал", Some(Icon::ITerminal)),
                    MenuItem::new("Проводник", Some(Icon::IFolder)),
                    MenuItem::new("Настройки", Some(Icon::ITune)),
                ],
            };
            d.ui.open_popup(key, Vec2::new(r.x, TOPBAR_H + 4.0), 220.0, items);
        }
        if let Some(choice) = d.ui.take_popup_result(key) {
            topbar_menu_action(d, mi, choice, menus.is_some());
        }
        x += w + 2.0;
    }

    // Часы по центру.
    let clock = clock_text(d.sys.clock(), d.stats.uptime);
    let cw = d.ui.p.measure(&text::LABEL_MD, &clock) + 20.0;
    let cr = Rect::new((screen.w - cw) * 0.5, cy, cw, 30.0);
    if chip(d, id("tb-clock"), cr, d.center_open).clicked {
        d.center_open = !d.center_open;
    }
    d.ui.p.text_in(cr, &text::LABEL_MD, &clock, t.ink, 0.5);

    // Трей справа.
    let mut rx = screen.w - 12.0;
    // Кнопки окна, если активное окно развёрнуто (полноэкранный режим).
    if let Some(i) = fi {
        if d.windows[i].maximized {
            let wid = d.windows[i].id;
            let kind = d.windows[i].app.kind();
            use super::design_materials::TitleControl;
            rx -= 3.0 * 40.0;
            let base = win_key(wid, 20);
            let b0 = Rect::new(rx, cy, 38.0, 30.0);
            if d.stock_designs.window_button(kind, TitleControl::Minimize)
                && super::window_controls::button(&mut d.ui, id2(base, 1), b0, Icon::IMinus).clicked
            {
                d.set_minimized(wid, true);
            }
            if d.stock_designs.window_button(kind, TitleControl::Maximize)
                && super::window_controls::button(&mut d.ui, id2(base, 2), b0.translate(Vec2::new(40.0, 0.0)), Icon::IRestore).clicked
            {
                d.toggle_maximize(wid);
            }
            if d.stock_designs.window_button(kind, TitleControl::Close)
                && super::window_controls::button(&mut d.ui, id2(base, 3), b0.translate(Vec2::new(80.0, 0.0)), Icon::IClose).clicked
            {
                d.close(wid);
            }
            rx -= 10.0;
            d.ui.p.rect(Rect::new(rx, 10.0, 1.0, 20.0), 0.0, Paint::Solid(t.stroke_default));
            rx -= 10.0;
        }
    }
    let has_unread = !d.notices.is_empty();
    let bell = Rect::new(rx - 38.0, cy, 38.0, 30.0);
    if chip(d, id("tb-bell"), bell, d.center_open).clicked {
        d.center_open = !d.center_open;
        d.launcher.open = false;
    }
    d.ui.icon(Icon::IBell, bell.center_box(18.0, 18.0), t.ink);
    if has_unread {
        d.ui.p.rect(Rect::new(bell.right() - 13.0, bell.y + 3.0, 7.0, 7.0), 3.5, Paint::Solid(t.accent_text));
    }
    rx = bell.x - 2.0;
    let bat_text = "87%";
    let bw = 18.0 + 8.0 + d.ui.p.measure(&text::LABEL_MD, bat_text) + 20.0;
    let bat = Rect::new(rx - bw, cy, bw, 30.0);
    chip(d, id("tb-bat"), bat, false);
    d.ui.icon(Icon::IBattery, Rect::new(bat.x + 10.0, bat.y + 6.0, 18.0, 18.0), t.ink);
    d.ui.p.text_in(Rect::new(bat.x + 36.0, bat.y, bw - 36.0, 30.0), &text::LABEL_MD, bat_text, t.ink, 0.0);
    rx = bat.x - 2.0;
    for (n, icon) in [(1u64, Icon::IVolume), (2, Icon::IWifi)] {
        let r = Rect::new(rx - 38.0, cy, 38.0, 30.0);
        if chip(d, id2(id("tb-tray"), n), r, false).clicked {
            d.center_open = !d.center_open;
        }
        let c = if n == 2 && !d.settings.wifi { t.ink_faint } else { t.ink };
        d.ui.icon(icon, r.center_box(18.0, 18.0), c);
        rx = r.x - 2.0;
    }
    // The language of the shell is not the keyboard layout.
    let layout_rect = Rect::new(rx - 38.0, cy, 38.0, 30.0);
    let layout_id = id("tb-input-layout");
    let layout = chip(d, layout_id, layout_rect, d.ui.popup_open_for(layout_id));
    let external_selected = d.session_keyboard_layout.active().is_some();
    let can_save_layout = d.installed_layout_persistence && !d.session_keyboard_layout.entries().is_empty();
    let save_layout_row = 4 + d.session_keyboard_layout.entries().len();
    if layout.clicked {
        let mut entries = alloc::vec![
            MenuItem::new("English (US)", None).checked(!external_selected && d.settings.keyboard_layout == KeyboardLayout::English),
            MenuItem::new("Русская (ЙЦУКЕН)", None).checked(!external_selected && d.settings.keyboard_layout == KeyboardLayout::Russian),
            MenuItem::sep(),
            MenuItem::new(language.text("Настройки языка", "Language settings"), Some(Icon::ITune)),
        ];
        for external in d.session_keyboard_layout.entries() {
            entries.push(MenuItem::new(external.label(), None).checked(external.selected()));
        }
        if can_save_layout {
            entries.push(MenuItem::new(language.text("Запомнить раскладку", "Remember layout"), None));
        }
        d.ui.open_keyboard_popup(layout_id, Vec2::new(layout_rect.x, TOPBAR_H + 4.0), 220.0, entries);
    }
    match d.ui.take_popup_result(layout_id) {
        Some(index @ (0 | 1)) => {
            d.session_keyboard_layout.use_builtin();
            d.settings.keyboard_layout = if index == 0 { KeyboardLayout::English } else { KeyboardLayout::Russian };
        }
        Some(3) => { d.open(AppKind::Settings, Some("language")); }
        Some(index) if can_save_layout && index == save_layout_row => {
            d.wanted_installed_preference =
                orbita_abi::keyboard_layout::preference::InstalledPreference::new(
                    d.session_keyboard_layout.active().map(|layout| layout.id()),
                );
        }
        Some(index) if index >= 4 => {
            let _ = d.session_keyboard_layout.select_position(index - 4);
        }
        _ => {}
    }
    if layout.hovered {
        d.ui.cursor = CursorKind::Hand;
    }
    let label = if d.session_keyboard_layout.active().is_some() {
        "EXT"
    } else {
        d.settings.keyboard_layout.label()
    };
    d.ui.p.text_in(layout_rect, &text::LABEL_MD, label, t.ink, 0.5);
    rx = layout_rect.x - 2.0;

    // Счётчик обновлений гостя (моноширинный, как числа в дизайн-системе).
    if d.settings.show_fps {
        let s = format!("{:>4.0} обн/с", d.stats.fps);
        let w = d.ui.p.measure(&text::MONO_SM, &s) + 20.0;
        let r = Rect::new(rx - w, cy, w, 30.0);
        if chip(d, id("tb-fps"), r, false).clicked {
            d.open(AppKind::Monitor, None);
        }
        let c = t.accent_text;
        d.ui.p.rect(Rect::new(r.x + 9.0, r.y + 12.0, 6.0, 6.0), 3.0, Paint::Solid(c));
        d.ui.p.text_in(Rect::new(r.x + 18.0, r.y, w - 18.0, 30.0), &text::MONO_SM, &s, t.ink_muted, 0.0);
    }
    d.ui.p.pop_opacity();
}

fn topbar_menu_action(d: &mut Desktop, menu: usize, choice: usize, has_window: bool) {
    let focused = d.focused;
    if !has_window {
        match choice {
            0 => {
                d.open(AppKind::Terminal, None);
            }
            1 => {
                d.open(AppKind::Files, None);
            }
            _ => {
                d.open(AppKind::Settings, None);
            }
        }
        return;
    }
    match (menu, choice) {
        (0, 0) => {
            if let Some(i) = d.focused_index() {
                let k = d.windows[i].app.kind();
                d.open(k, None);
            }
        }
        (0, 1) => {
            d.open(AppKind::Files, None);
        }
        (0, 3) => {
            if let Some(f) = focused {
                d.close(f);
            }
        }
        (2, 0) => {
            if let Some(f) = focused {
                d.toggle_maximize(f);
            }
        }
        (2, 1) => {
            if let Some(f) = focused {
                d.set_minimized(f, true);
            }
        }
        (2, 3) => {
            d.open(AppKind::Settings, Some("appearance"));
        }
        _ => {}
    }
}

/// Draws the dock from the real window inventory and saved favorites.
pub fn dock(d: &mut Desktop) {
    super::dock::draw(d);
}

// ------------------------------------------------------------------ лаунчер

struct LaunchEntry {
    title: &'static str,
    kind: AppKind,
    arg: Option<&'static str>,
    glyph: Icon,
    style: u8,
}

impl LaunchEntry {
    /// Localize a launcher shortcut without changing its stable destination.
    fn localized(&self, language: orbita_abi::appearance::Language) -> &'static str {
        let english = match self.arg {
            Some("/home/user/Изображения") => "Photos",
            Some("/home/user/Загрузки") => "Archives",
            Some("network") => "Network",
            Some("display") => "Display",
            Some("appearance") => "Appearance",
            Some("security") => "Security",
            _ => self.kind.title_in(orbita_abi::appearance::Language::English),
        };
        language.text(self.title, english)
    }
}

const LAUNCH: [LaunchEntry; 13] = [
    LaunchEntry { title: "Orbita", kind: AppKind::About, arg: None, glyph: Icon::IOrbit, style: 0 },
    LaunchEntry { title: "Проводник", kind: AppKind::Files, arg: None, glyph: Icon::IFolder, style: 1 },
    LaunchEntry { title: "Терминал", kind: AppKind::Terminal, arg: None, glyph: Icon::ITerminal, style: 2 },
    LaunchEntry { title: "Монитор", kind: AppKind::Monitor, arg: None, glyph: Icon::IDisplay, style: 3 },
    LaunchEntry { title: "Настройки", kind: AppKind::Settings, arg: None, glyph: Icon::ITune, style: 4 },
    LaunchEntry { title: "Редактор", kind: AppKind::Editor, arg: None, glyph: Icon::ICode, style: 5 },
    LaunchEntry { title: "Калькулятор", kind: AppKind::Calculator, arg: None, glyph: Icon::IPlus, style: 6 },
    LaunchEntry { title: "Фото", kind: AppKind::Files, arg: Some("/home/user/Изображения"), glyph: Icon::IImage, style: 6 },
    LaunchEntry { title: "Архивы", kind: AppKind::Files, arg: Some("/home/user/Загрузки"), glyph: Icon::IArchive, style: 1 },
    LaunchEntry { title: "Сеть", kind: AppKind::Settings, arg: Some("network"), glyph: Icon::IWifi, style: 1 },
    LaunchEntry { title: "Экран", kind: AppKind::Settings, arg: Some("display"), glyph: Icon::IDisplay, style: 5 },
    LaunchEntry { title: "Оформление", kind: AppKind::Settings, arg: Some("appearance"), glyph: Icon::IPalette, style: 6 },
    LaunchEntry { title: "Защита", kind: AppKind::Settings, arg: Some("security"), glyph: Icon::ILock, style: 4 },
];

fn launch_icon(d: &mut Desktop, e: &LaunchEntry, r: Rect) {
    let t = d.ui.theme;
    let paint = match e.style {
        0 => Paint::Radial { cx: 0.3, cy: 0.2, rx: 0.8, ry: 0.8, c0: t.amb_cyan, c1: t.amb_blue, c2: t.accent_deep, mid: 0.55, end: 1.0 },
        1 => Paint::linear(145.0, t.amb_cyan, t.amb_blue),
        2 => Paint::linear(145.0, Color::rgb_hex(0x2a2d38), Color::rgb_hex(0x0d0e12)),
        3 => Paint::Linear { angle: 145.0, c0: t.amb_teal, c1: t.amb_blue, c2: t.accent_deep, mid: 0.7 },
        4 => Paint::linear(145.0, Color::rgb_hex(0x6b7385), Color::rgb_hex(0x2c303b)),
        5 => Paint::linear(145.0, t.amb_indigo, t.accent_deep),
        _ => Paint::Linear { angle: 145.0, c0: t.amb_amber, c1: t.amb_rose, c2: t.amb_indigo, mid: 0.6 },
    };
    let rad = r.w * 0.3;
    d.ui.p.shadow(r, rad, Shadow::new(0.0, 4.0, 12.0, 0.0, Color::hex(0x00000040)));
    d.ui.p.rect(r, rad, paint);
    d.ui.p.noise(r, rad, 0.14);
    let g = r.w * 0.5;
    d.ui.icon_w(e.glyph, r.center_box(g, g), Color::WHITE, 2.0 / 1.75);
}

/// Лаунчер на весь экран: размытый фон, поиск-капсула, сетка 6×2.
pub fn launcher(d: &mut Desktop) {
    let k = d.ui.anim(id("launcher"), if d.launcher.open { 1.0 } else { 0.0 }, motion::BASE + 0.06, Ease::Out);
    if k < 0.003 {
        return;
    }
    let screen = d.ui.screen();
    let t = d.ui.theme;
    d.ui.layer(50_000, screen);
    d.ui.p.push_opacity(k);
    d.ui.p.backdrop(screen, 0.0, blur::XL * math::max(d.ui.look.blur, 0.4), 1.5);
    let dim = match t.mode {
        ThemeMode::Dark => Color::hex(0x0b0f1c99),
        ThemeMode::Light => Color::hex(0xffffff59),
    };
    d.ui.p.rect(screen, 0.0, Paint::Solid(dim));
    d.ui.p.noise(screen, 0.0, 0.05);
    d.ui.p.push_transform(screen.center(), 1.04 - 0.04 * k, Vec2::ZERO);

    // Поиск.
    let sw = 420.0;
    let sr = Rect::new((screen.w - sw) * 0.5, TOPBAR_H + 40.0, sw, 42.0);
    let sid = id("launcher-search");
    d.ui.p.rect(sr, radius::PILL, Paint::Solid(t.glass_fill_strong));
    d.ui.p.stroke_rect(sr, radius::PILL, 1.0, t.stroke_subtle);
    let mut search = core::mem::take(&mut d.launcher.search);
    d.ui.focus = Some(sid);
    let language = d.settings.language;
    let resp = d.ui.text_field(sid, sr.inset_xy(8.0, 3.0), &mut search,
                              language.text("Поиск приложений и файлов", "Search apps and files"), Some(Icon::ISearch));
    let q = search.text.to_lowercase();
    d.launcher.search = search;

    // Сетка 6×2.
    let cols = 6usize;
    let cell_w = 128.0;
    let cell_h = 120.0;
    let gx = (screen.w - cols as f32 * cell_w) * 0.5;
    let gy = sr.bottom() + 56.0;
    let mut launched: Option<(AppKind, Option<&'static str>)> = None;
    let mut shown = 0usize;
    let mut first: Option<(AppKind, Option<&'static str>)> = None;
    for (i, e) in LAUNCH.iter().enumerate() {
        let title = e.localized(language);
        if !q.is_empty() && !title.to_lowercase().contains(&q)
            && !e.title.to_lowercase().contains(&q) && !e.kind.key().contains(&q) {
            continue;
        }
        if first.is_none() {
            first = Some((e.kind, e.arg));
        }
        let col = shown % cols;
        let row = shown / cols;
        shown += 1;
        let cell = Rect::new(gx + col as f32 * cell_w, gy + row as f32 * cell_h, cell_w - 8.0, cell_h - 8.0);
        let key = id2(id("launch"), i as u64);
        let r = d.ui.interact(key, cell);
        let h = d.ui.hover_t(key, r.hovered);
        // Появление «лесенкой», как `ob-rise` с задержкой.
        let stagger = d.ui.anim(id2(key, 1), if d.launcher.open { 1.0 } else { 0.0 }, motion::SLOW + i as f32 * 0.02, Ease::Out);
        d.ui.p.push_transform(cell.center(), 0.9 + 0.1 * stagger, Vec2::new(0.0, 12.0 * (1.0 - stagger)));
        if h > 0.01 {
            d.ui.p.rect_ex(cell, Radii::all(radius::LG), Paint::Solid(t.glass_fill_accent.fade(h)), 1.5, t.accent_line.fade(h));
        }
        let ir = Rect::new(cell.center().x - 28.0, cell.y + 14.0, 56.0, 56.0);
        launch_icon(d, e, ir);
        let lr = Rect::new(cell.x, ir.bottom() + 10.0, cell.w, 18.0);
        d.ui.p.text_in(lr, &text::LABEL_SM, title, t.ink, 0.5);
        d.ui.p.pop_transform();
        if r.clicked {
            launched = Some((e.kind, e.arg));
        }
        if r.hovered {
            d.ui.cursor = CursorKind::Hand;
        }
    }
    if shown == 0 {
        let r = Rect::new(0.0, gy + 40.0, screen.w, 24.0);
        d.ui.p.text_in(r, &text::BODY_LG, language.text("Ничего не найдено", "No results"), t.ink_muted, 0.5);
    }
    if resp.clicked {
        launched = first;
    }
    // Индикатор страниц.
    let py = gy + shown.div_ceil(cols).max(2) as f32 * cell_h + 24.0;
    for i in 0..3 {
        let w = if i == 0 { 18.0 } else { 6.0 };
        let x = screen.w * 0.5 - 22.0 + i as f32 * 14.0 + if i > 0 { 12.0 } else { 0.0 };
        let c = if i == 0 { t.ink } else { t.ink_faint };
        d.ui.p.rect(Rect::new(x, py, w, 6.0), 3.0, Paint::Solid(c));
    }
    d.ui.p.pop_transform();
    d.ui.p.pop_opacity();
    // Клик мимо иконок закрывает лаунчер.
    let bg = d.ui.interact(id("launcher-bg"), screen);
    if bg.clicked && d.ui.hot == Some(id("launcher-bg")) {
        d.launcher.open = false;
    }
    if let Some((kind, arg)) = launched {
        d.launcher.open = false;
        d.ui.focus = None;
        d.open(kind, arg);
    }
}

// ------------------------------------------------------------------ центр управления

/// Actions belong to this notice only and are inactive while the center fades away.
fn screenshot_notice_actions(d: &Desktop, notice_id: u64) -> (bool, bool) {
    (d.center_open && d.screenshot_notice_open && d.screenshot_preview_for_notice(notice_id).is_some(),
     d.center_open && d.screenshot_notice_save && d.screenshot_png_for_notice(notice_id).is_some())
}

/// A notice with both actions keeps a separate lane so neither labels nor text are shortened.
const PAIRED_NOTICE_EXTRA: f32 = 32.0;

/// Центр управления `ob-center`: быстрые настройки, громкость, уведомления.
pub fn control_center(d: &mut Desktop) {
    let k = d.ui.anim(id("center"), if d.center_open { 1.0 } else { 0.0 }, motion::BASE, Ease::Out);
    if k < 0.003 {
        return;
    }
    let screen = d.ui.screen();
    let t = d.ui.theme;
    let w = 340.0;
    let list_n = d.notices.len().min(4);
    let paired = d.notices.iter().take(list_n)
        .filter(|n| screenshot_notice_actions(d, n.id) == (true, true)).count();
    let h = 16.0 + 28.0 + 12.0 + 112.0 + 12.0 + 28.0 + 12.0 + list_n as f32 * 72.0 + paired as f32 * PAIRED_NOTICE_EXTRA + if list_n == 0 { 40.0 } else { 0.0 } + 4.0;
    let r = Rect::new(screen.w - w - 12.0, TOPBAR_H + 10.0, w, h);
    d.ui.layer(60_000, r);
    d.ui.p.push_opacity(k);
    d.ui.p.push_transform(Vec2::new(r.right(), r.y), 0.97 + 0.03 * k, Vec2::new(0.0, -6.0 * (1.0 - k)));
    let style = d.ui.menu_style();
    let sh = d.ui.menu_shadow();
    d.ui.p.glass(r, radius::XL, &style, &sh);
    let inner = r.inset(16.0);
    let mut y = inner.y;
    d.ui.p.text(Vec2::new(inner.x, y + 4.0), &text::TITLE_SM, "Центр управления", t.ink);
    let cw = d.ui.button_width("Очистить", crate::ui::ButtonSize::Sm, false);
    if d.ui
        .button(id("center-clear"), Rect::new(inner.right() - cw, y, cw, 28.0), "Очистить", crate::ui::ButtonKind::Ghost, crate::ui::ButtonSize::Sm, None)
        .clicked
    {
        d.notices.clear();
        d.clear_toasts();
    }
    y += 40.0;
    // Плитки 2×2.
    let tw = (inner.w - 8.0) * 0.5;
    let dark = d.settings.mode == ThemeMode::Dark;
    let tiles: [(Icon, &str, &str, bool); 4] = [
        (Icon::IWifi, WIFI_LABEL, if d.settings.wifi { "orbita-net" } else { "Выкл" }, d.settings.wifi),
        (Icon::IBell, "Не беспокоить", if d.settings.dnd { "Вкл" } else { "Выкл" }, d.settings.dnd),
        (Icon::ILock, "Защита", "Активна", true),
        (Icon::IDisplay, "Тема", if dark { "Тёмная" } else { "Светлая" }, false),
    ];
    for (i, (icon, title, sub, on)) in tiles.iter().enumerate() {
        let tr = Rect::new(inner.x + (i % 2) as f32 * (tw + 8.0), y + (i / 2) as f32 * 60.0, tw, 52.0);
        let key = id2(id("qtile"), i as u64);
        let resp = d.ui.interact(key, tr);
        let h = d.ui.hover_t(key, resp.hovered);
        let s = d.ui.anim(id2(key, 1), if *on { 1.0 } else { 0.0 }, motion::BASE, Ease::Soft);
        let bg = t.stroke_subtle.mix(t.stroke_default, h * (1.0 - s)).mix(t.accent, s);
        d.ui.p.rect(tr, radius::LG, Paint::Solid(bg));
        let fg = t.ink.mix(t.on_accent, s);
        d.ui.icon(*icon, Rect::new(tr.x + 12.0, tr.y + 17.0, 18.0, 18.0), fg);
        let st = crate::tokens::TextStyle { face: crate::gfx::text::Face::Sans500, size: 13.0, line: 16.0, tracking: 0.0 };
        d.ui.p.text(Vec2::new(tr.x + 40.0, tr.y + 9.0), &st, title, fg);
        let sm = crate::tokens::TextStyle { face: crate::gfx::text::Face::Sans400, size: 11.0, line: 14.0, tracking: 0.0 };
        d.ui.p.text(Vec2::new(tr.x + 40.0, tr.y + 27.0), &sm, sub, t.ink_muted.mix(t.on_accent, s));
        if resp.clicked {
            match i {
                0 => d.settings.wifi = !d.settings.wifi,
                1 => d.settings.dnd = !d.settings.dnd,
                2 => {
                    d.open(AppKind::Settings, Some("security"));
                }
                _ => d.settings.mode = if dark { ThemeMode::Light } else { ThemeMode::Dark },
            }
        }
    }
    y += 120.0;
    // Громкость.
    d.ui.icon(Icon::IVolume, Rect::new(inner.x, y + 5.0, 18.0, 18.0), t.ink_muted);
    let mut vol = d.settings.volume;
    d.ui.slider(id("center-vol"), Rect::new(inner.x + 30.0, y + 4.0, inner.w - 34.0, 20.0), &mut vol);
    d.settings.volume = vol;
    y += 40.0;
    // Уведомления.
    if d.notices.is_empty() {
        d.ui.p.text_in(Rect::new(inner.x, y, inner.w, 32.0), &text::BODY_SM, "Новых уведомлений нет", t.ink_muted, 0.5);
    }
    let now = d.ui.now;
    let mut dismiss = None;
    for (i, n) in d.notices.iter().take(4).enumerate() {
        let (can_open, can_save) = screenshot_notice_actions(d, n.id);
        let paired = can_open && can_save;
        let extra = if paired { PAIRED_NOTICE_EXTRA } else { 0.0 };
        let geometry = NoticeRow::new(Rect::new(inner.x, y, inner.w, 64.0 + extra), paired);
        let nr = geometry.bounds;
        let key = id2(id("notif"), n.id);
        let save = can_save
            .then(|| {
                let size = crate::ui::ButtonSize::Sm;
                let label = d.settings.language.text("Сохранить", "Save");
                let width = d.ui.button_width(label, size, false);
                (label, size, geometry.action(nr.right() - 8.0, width))
            });
        let action_right = save.map_or(nr.right() - 8.0, |(_, _, rect)| rect.x - 4.0);
        let open = can_open
            .then(|| {
                let size = crate::ui::ButtonSize::Sm;
                let label = d.settings.language.text("Открыть", "Open");
                let width = d.ui.button_width(label, size, false);
                (label, size, geometry.action(action_right, width))
            });
        let action_left = open.or(save).map(|(_, _, rect)| rect.x);
        let resp = d.ui.interact(key, geometry.dismiss(action_left));
        let h = d.ui.hover_t(key, resp.hovered);
        d.ui.p.rect(nr, radius::LG, Paint::Solid(t.stroke_subtle.mix(t.stroke_default, h)));
        status_badge(&mut d.ui, Rect::new(nr.x + 12.0, nr.y + 16.0, 32.0, 32.0), n.status, n.icon);
        let tx = nr.x + 56.0;
        let ago = ago_text(now - n.time);
        let aw = d.ui.p.measure(&text::LABEL_SM, &ago);
        let title_right = geometry.title_right(action_left, aw);
        d.ui.p.text_in(Rect::new(tx, nr.y + 12.0, title_right - tx, 20.0), &text::LABEL_MD, &n.title, t.ink, 0.0);
        if let Some((label, size, rect)) = open {
            if d.ui.button(id2(id("screenshot-notice-open"), n.id), rect, label,
                crate::ui::ButtonKind::Ghost, size, None).clicked
            {
                d.pending_screenshot_open = Some(n.id);
            }
        }
        if let Some((label, size, rect)) = save {
            if d.ui.button(id2(id("screenshot-notice-save"), n.id), rect, label,
                crate::ui::ButtonKind::Ghost, size, None).clicked
            {
                d.pending_screenshot_save = Some(n.id);
            }
        } else if open.is_none() {
            d.ui.p.text(Vec2::new(nr.right() - aw - 12.0, nr.y + 14.0), &text::LABEL_SM, &ago, t.ink_muted);
        }
        d.ui.p.text_in(Rect::new(tx, nr.y + 32.0, nr.right() - tx - 12.0, 18.0), &text::BODY_SM, &n.text, t.ink_muted, 0.0);
        if resp.clicked {
            dismiss = Some(i);
        }
        y += 72.0 + extra;
    }
    if let Some(i) = dismiss {
        d.notices.remove(i);
    }
    d.ui.p.pop_transform();
    d.ui.p.pop_opacity();
    if d.ui.left_pressed() && !r.contains(d.ui.mouse) && d.ui.hover_layer() < 10_000 {
        d.center_open = false;
    }
}

/// Notification geometry shared by painting and pointer targets.
struct NoticeRow {
    bounds: Rect,
    paired: bool,
}

impl NoticeRow {
    fn new(bounds: Rect, paired: bool) -> Self { Self { bounds, paired } }

    /// Right-aligned action position; paired actions take a separate bottom lane.
    fn action(&self, right: f32, width: f32) -> Rect {
        Rect::new(right - width, self.bounds.y + if self.paired { 58.0 } else { 5.0 }, width, 28.0)
    }

    /// The dismissal target never occupies either action button's lane.
    fn dismiss(&self, action_left: Option<f32>) -> Rect {
        let r = self.bounds;
        if self.paired {
            Rect::new(r.x, r.y, r.w, 56.0)
        } else {
            Rect::new(r.x, r.y, action_left.map_or(r.w, |left| left - r.x), r.h)
        }
    }

    /// Reserve room for the timestamp or single inline action where it is actually drawn.
    fn title_right(&self, action_left: Option<f32>, age_width: f32) -> f32 {
        if self.paired { self.bounds.right() - 12.0 }
        else { action_left.map_or(self.bounds.right() - age_width - 18.0, |left| left - 4.0) }
    }
}

#[cfg(test)]
mod notice_row_tests {
    use super::*;

    #[test]
    fn paired_actions_leave_full_title_and_distinct_click_targets() {
        let row = NoticeRow::new(Rect::new(20.0, 100.0, 308.0, 96.0), true);
        let save = row.action(320.0, 82.0);
        let open = row.action(save.x - 4.0, 72.0);
        let dismiss = row.dismiss(Some(open.x));
        assert_eq!(row.title_right(Some(open.x), 42.0), 316.0);
        assert!(open.right() < save.x && save.bottom() < row.bounds.bottom());
        assert!(dismiss.intersect(&save).is_empty());
        assert!(dismiss.intersect(&open).is_empty());
        assert!(dismiss.contains(Vec2::new(row.bounds.right() - 16.0, row.bounds.y + 16.0)));
    }

    #[test]
    fn single_action_keeps_compact_row_and_title_stops_before_button() {
        let row = NoticeRow::new(Rect::new(20.0, 100.0, 308.0, 64.0), false);
        let save = row.action(320.0, 82.0);
        assert_eq!(save.y, 105.0);
        assert_eq!(row.title_right(Some(save.x), 42.0), save.x - 4.0);
        assert_eq!(row.title_right(None, 42.0), 268.0);
        assert!(row.dismiss(Some(save.x)).intersect(&save).is_empty());
    }
}

fn ago_text(dt: f64) -> String {
    let s = dt as u64;
    if s < 60 {
        String::from("сейчас")
    } else if s < 3600 {
        format!("{} мин", s / 60)
    } else {
        format!("{} ч", s / 3600)
    }
}

// ------------------------------------------------------------------ тосты

/// Время жизни тоста, сек.
const TOAST_LIFE: f64 = 6.0;

/// Тосты `ob-toast`: справа сверху, въезжают справа, гаснут через 6 с.
pub fn toasts(d: &mut Desktop) {
    if d.center_open || d.settings.dnd {
        // History remains available; existing popups cannot obscure the center
        // or reappear after leaving Do Not Disturb.
        d.clear_toasts();
        return;
    }
    let screen = d.ui.screen();
    let t = d.ui.theme;
    let now = d.ui.now;
    let mut y = TOPBAR_H + 12.0;
    let ids: Vec<u64> = d.toasts.clone();
    let mut expired = Vec::new();
    for tid in ids.iter().rev() {
        let Some(n) = d.notices.iter().find(|n| n.id == *tid).cloned() else {
            expired.push(*tid);
            continue;
        };
        let age = now - n.time;
        let key = id2(id("toast"), n.id);
        let enter = d.ui.anims.get(key, now).unwrap_or(1.0);
        if !d.ui.anims.finished(key, now) {
            d.ui.anims.mark_active();
        }
        let leave = if age > TOAST_LIFE { math::clamp(((age - TOAST_LIFE) / 0.3) as f32, 0.0, 1.0) } else { 0.0 };
        if leave >= 1.0 {
            expired.push(n.id);
            continue;
        }
        if age <= TOAST_LIFE + 0.4 {
            d.ui.anims.mark_active();
        }
        let a = enter * (1.0 - leave);
        let w = 340.0;
        let h = 72.0;
        let r = Rect::new(screen.w - w - 16.0, y, w, h);
        d.ui.layer(70_000, r);
        d.ui.p.push_opacity(a);
        d.ui.p.push_transform(r.center(), 0.98 + 0.02 * enter, Vec2::new(28.0 * (1.0 - enter) + 28.0 * leave, 0.0));
        let style = d.ui.menu_style();
        let sh = d.ui.menu_shadow();
        d.ui.p.glass(r, radius::XL, &style, &sh);
        status_badge(&mut d.ui, Rect::new(r.x + 12.0, r.y + 16.0, 40.0, 40.0), n.status, n.icon);
        let tx = r.x + 64.0;
        d.ui.p.text_in(Rect::new(tx, r.y + 14.0, r.w - 120.0, 20.0), &text::TITLE_SM.with_face(crate::gfx::text::Face::Sans600), &n.title, t.ink, 0.0);
        d.ui.p.text(Vec2::new(r.right() - 56.0, r.y + 16.0), &text::LABEL_SM, "сейчас", t.ink_muted);
        d.ui.p.text_in(Rect::new(tx, r.y + 36.0, r.w - 80.0, 18.0), &text::BODY_SM, &n.text, t.ink_muted, 0.0);
        // Полоса оставшегося времени.
        let left = 1.0 - math::clamp((age / TOAST_LIFE) as f32, 0.0, 1.0);
        d.ui.p.rect(Rect::new(tx, r.bottom() - 10.0, (r.w - 80.0) * left, 3.0), 1.5, Paint::Solid(t.accent_text.percent(0.6)));
        let resp = d.ui.interact(key, r);
        if resp.clicked {
            expired.push(n.id);
        }
        d.ui.p.pop_transform();
        d.ui.p.pop_opacity();
        y += (h + 10.0) * a;
    }
    for tid in expired {
        d.dismiss_toast(tid);
    }
}

// ------------------------------------------------------------------ загрузчик

/// Длительность анимации загрузки: заставка + растворение.
pub const INTRO_HOLD: f64 = 1.4;
/// Длительность растворения заставки в рабочий стол.
pub const INTRO_FADE: f64 = 0.8;

/// Анимированный загрузчик: логотип Orbita на плавно переплетающихся
/// ambient-градиентах, затем растворение в рабочий стол.
///
/// Рисуется поверх всего (кроме курсора) в первые
/// `INTRO_HOLD + INTRO_FADE` секунд после первого кадра. Первый кадр
/// совпадает с ранней заставкой ядра (UEFI GOP), поэтому переход незаметен.
pub fn intro(d: &mut Desktop) {
    let Some(t0) = d.intro_start else { return };
    let t = d.ui.now - t0;
    if t >= INTRO_HOLD + INTRO_FADE {
        d.intro_start = None;
        return;
    }
    d.ui.anims.mark_active();
    let screen = d.ui.screen();
    let th = crate::tokens::DARK;
    // Растворение: 1 → 0 по кривой --ob-ease-soft.
    let fade = if t < INTRO_HOLD { 1.0 } else { 1.0 - crate::anim::Ease::Soft.apply(((t - INTRO_HOLD) / INTRO_FADE) as f32) };
    d.ui.layer(90_000, if fade > 0.5 { screen } else { Rect::ZERO });
    d.ui.p.push_opacity(fade);
    d.ui.p.rect(screen, 0.0, Paint::Solid(th.surface_base));
    // Четыре пятна медленно движутся по эллипсам с разными периодами.
    let ph = t as f32;
    let blob = |p: &mut crate::gfx::Painter, cx: f32, cy: f32, r: f32, c: Color, k: f32| {
        p.rect(screen, 0.0, Paint::blob(cx, cy, r, r * 1.2, c.percent(k), 0.75));
    };
    blob(&mut d.ui.p, 0.5 + 0.18 * math::sin(ph * 0.9), 1.05 + 0.06 * math::cos(ph * 0.7), 0.7, th.amb_blue, 0.6);
    blob(&mut d.ui.p, 0.15 + 0.08 * math::cos(ph * 0.6), -0.05 + 0.08 * math::sin(ph * 0.8), 0.45, th.amb_indigo, 0.4);
    blob(&mut d.ui.p, 0.9 + 0.07 * math::sin(ph * 0.75 + 1.0), 0.25 + 0.1 * math::cos(ph * 0.5), 0.4, th.amb_cyan, 0.28 * math::min(1.0, ph));
    blob(&mut d.ui.p, 0.1 + 0.06 * math::sin(ph * 0.55 + 2.0), 0.9 + 0.05 * math::cos(ph * 0.65), 0.35, th.amb_teal, 0.22 * math::min(1.0, ph));
    d.ui.p.noise(screen, 0.0, 0.05);
    // Логотип: лёгкое «дыхание», при растворении — увеличение.
    let c = screen.center();
    let breathe = 1.0 + 0.03 * math::sin(ph * 2.4);
    let grow = 1.0 + 0.25 * (1.0 - fade);
    // Спутник облетает планету — индикатор загрузки (≈1.6 с на круг).
    let angle = -0.45 + ph * 3.9;
    super::logo::draw(&mut d.ui.p, c, 128.0 * breathe * grow, &th, angle, 1.0);
    d.ui.p.pop_opacity();
}

// ------------------------------------------------------------------ курсор

/// Рисует курсор дизайн-системы (основной или акцентный набор).
pub fn cursor(d: &mut Desktop) {
    if d.ui.input.mouse.is_none() {
        return;
    }
    let accent = d.ui.look.accent_cursor;
    let (icon, hot) = match d.ui.cursor {
        CursorKind::Arrow => (if accent { Icon::CArrowA } else { Icon::CArrow }, Vec2::new(7.0, 4.0)),
        CursorKind::Hand => (if accent { Icon::CHandA } else { Icon::CHand }, Vec2::new(14.0, 4.0)),
        CursorKind::Text => (if accent { Icon::CTextA } else { Icon::CText }, Vec2::new(16.0, 16.0)),
        CursorKind::Move => (if accent { Icon::CMoveA } else { Icon::CMove }, Vec2::new(16.0, 16.0)),
        CursorKind::ResizeH => (if accent { Icon::CRszA } else { Icon::CRsz }, Vec2::new(16.0, 16.0)),
        CursorKind::Busy => (if accent { Icon::CBusyA } else { Icon::CBusy }, Vec2::new(16.0, 16.0)),
    };
    let size = 28.0;
    let k = size / 32.0;
    let m = d.ui.mouse;
    let r = Rect::new(m.x - hot.x * k, m.y - hot.y * k, size, size);
    d.ui.layer(u32::MAX, Rect::ZERO);
    let theme = d.ui.theme;
    d.ui.p.icon(icon, r, theme.cursor_fill, &theme, 1.0);
}
