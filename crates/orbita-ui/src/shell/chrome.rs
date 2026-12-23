//! Хром оболочки: верхняя панель, док, лаунчер, центр управления, тосты,
//! иконки рабочего стола и курсор — по макетам `TopBar`, `Dock`,
//! `Launcher`, `Notifications`, `Selection`, `Cursors`.

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::{Desktop, Notice, Status, TOPBAR_H, status_badge, win_key};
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
/// let s = orbita_ui::shell::chrome::clock_text(Some(WallClock { hour: 9, minute: 5, weekday: 3, day: 19, month: 11, ..Default::default() }), 0.0);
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
    use crate::apps::explorer::{self, actions::{Target,Action,script_command},tags};
    use crate::apps::Request;
    use crate::system::parent_path;
    let menu = id("desktop-file");
    let mut x = 18.;
    let mut y = TOPBAR_H + 16.0;
    let mut open: Option<(String, bool)> = None;
    let marquee_rect = d.marquee.map(|start| Rect::from_min_max(start, d.ui.mouse));
    for i in 0..d.icons.len() {
        if y+98. > screen.h-80. { x+=100.; y=TOPBAR_H+16.; }
        let r = Rect::new(x, y, 92.0, 98.0);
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
        if resp.right_clicked {
            let icon = &d.icons[i];
            let target = Target::entry(icon.path.clone(), &crate::system::DirEntry {
                name: icon.name.clone(), is_dir:icon.is_dir, size:0,
            });
            d.file_tags = tags::Tags::decode(&d.sys.read_file(tags::FILE).unwrap_or_default());
            d.ui.open_popup(menu, d.ui.mouse, 254., target.items(&d.file_tags));
            d.file_menu = Some(target);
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
        if let Some((_,photo)) = d.photos.iter().find(|(p,_)| *p == d.icons[i].path) {
            d.ui.p.bitmap_card(icon_r,10.,t.surface_sunken,||Some(photo.clone()));
        } else { d.ui.icon(d.icons[i].icon, icon_r, t.ink); }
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
    if let Some(index) = d.ui.take_popup_result(menu) {
        if let Some(target) = d.file_menu.take() {
            if let Some(path) = target.path() {
                let directory = matches!(target,Target::Directory(_));
                match target.choice(index) {
                    Some(Action::Open) => open=Some((path.into(),directory)),
                    Some(Action::Wallpaper) => d.requests.push(Request::Wallpaper(path.into())),
                    Some(Action::Terminal) => { d.open(AppKind::Terminal,Some(path)); }
                    Some(Action::Copy) => { let _ = d.ui.clipboard.set_text(path); }
                    Some(Action::Run) => if let Some(line) = script_command(path) {
                        d.requests.push(Request::RunInTerminal {cwd:parent_path(path),line});
                    }
                    Some(Action::Tag(tag)) => {
                        if let Some(text) = core::mem::take(&mut d.file_tags).toggle_serialized(tag,path) {
                            if let Err(e) = d.sys.write_file(tags::FILE,text.as_bytes()) {
                                d.notify(Notice::new("Метки",&e,Status::Danger));
                            }
                        }
                    }
                    Some(Action::Delete) => match d.sys.remove(path) {
                        Ok(()) => d.icons.retain(|i| i.path != path),
                        Err(e) => d.notify(Notice::new("Удаление",&e,Status::Danger)),
                    },
                    _ => {}
                }
            }
        }
    }
    if let Some((path, is_dir)) = open {
        if is_dir {
            d.open(AppKind::Files, Some(&path));
        } else if explorer::wave_path(&path) {
            d.requests.push(Request::Play(super::sound::Source::Files, Some(path)));
        } else if explorer::image_path(&path) {
            explorer::launch_image(d.sys.as_mut(),&path,&mut d.requests);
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
    if resp.right_clicked && !d.ui.popup_open_for(menu) {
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
    let bottom = d.settings.bottom;
    let bar = Rect::new(0.0, if bottom { screen.h - TOPBAR_H } else { 0. }, screen.w, TOPBAR_H);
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
    d.ui.p.rect(Rect::new(0.0, if bottom { bar.y } else { TOPBAR_H - 1.0 }, screen.w, 1.0), 0.0, Paint::Solid(t.stroke_subtle));

    let mut x = 12.0;
    let cy = bar.y + 5.0;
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
    if bottom {
        let mut kinds = AppKind::DOCK.to_vec();
        for window in &d.windows {
            if !kinds.contains(&window.app.kind()) { kinds.push(window.app.kind()); }
        }
        for kind in kinds {
            if x + 38. > screen.w * 0.5 - 80. { break; }
            let r = Rect::new(x, cy, 34., 30.);
            let active = fi.is_some_and(|i| d.windows[i].app.kind() == kind);
            let resp = chip(d, id2(id("task"), id(kind.key())), r, active);
            crate::apps::draw_app_icon(&mut d.ui, kind, r.center_box(25.,25.), false);
            if let Some(window) = d.windows.iter().rev().find(|w| !w.closing && w.app.kind() == kind) {
                let wid = window.id;
                d.ui.p.rect(Rect::new(x+9.,bar.bottom()-3.,16.,2.),1.,Paint::Solid(t.accent));
                if resp.clicked {
                    if active && !window.minimized { d.set_minimized(wid,true); }
                    else { d.set_minimized(wid,false); d.focus(wid); }
                }
            } else if resp.clicked && kind != AppKind::Native { d.open(kind,None); }
            x += 38.;
        }
    } else {
    let locale = d.ui.locale.clone();
    let app_name = fi.map(|i| locale.app(d.windows[i].app.kind(), language))
        .unwrap_or_else(|| locale.section("desktop", language.text("Рабочий стол", "Desktop")));
    let st_app = crate::tokens::TextStyle { face: crate::gfx::text::Face::Sans700, size: 14.0, line: 20.0, tracking: 0.1 };
    let w = (d.ui.p.measure(&st_app, app_name) + 20.0).min(196.);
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

    }
    // Часы по центру.
    let clock = clock_text(d.sys.clock().map(|c| local_time(c,d.settings.utc_offset)), d.stats.uptime);
    let cw = d.ui.p.measure(&text::LABEL_MD, &clock) + 20.0;
    let cr = Rect::new((screen.w - cw) * 0.5, cy, cw, 30.0);
    if chip(d, id("tb-clock"), cr, d.calendar).clicked {
        d.calendar = !d.calendar;
        d.center_open = false;
    }
    d.ui.p.text_in(cr, &text::LABEL_MD, &clock, t.ink, 0.5);

    // Трей справа.
    let mut rx = screen.w - 12.0;
    // Кнопки окна, если активное окно развёрнуто (полноэкранный режим).
    if let Some(i) = fi {
        if d.windows[i].maximized {
            let wid = d.windows[i].id;
            rx -= 3.0 * 40.0;
            let base = win_key(wid, 20);
            let b0 = Rect::new(rx, cy, 38.0, 30.0);
            if super::window_controls::button(&mut d.ui, id2(base, 1), b0, Icon::IMinus).clicked {
                d.set_minimized(wid, true);
            }
            if super::window_controls::button(&mut d.ui, id2(base, 2), b0.translate(Vec2::new(40.0, 0.0)), Icon::IRestore).clicked {
                d.toggle_maximize(wid);
            }
            if super::window_controls::button(&mut d.ui, id2(base, 3), b0.translate(Vec2::new(80.0, 0.0)), Icon::IClose).clicked {
                d.close(wid);
            }
            rx -= 10.0;
            d.ui.p.rect(Rect::new(rx, cy + 5.0, 1.0, 20.0), 0.0, Paint::Solid(t.stroke_default));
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
    let bat_text = if d.settings.dnd { "DND" } else { d.settings.language.text("Стол", "Desk") };
    let bw = 18.0 + 8.0 + d.ui.p.measure(&text::LABEL_MD, bat_text) + 20.0;
    let bat = Rect::new(rx - bw, cy, bw, 30.0);
    if chip(d, id("tb-desktop"), bat, false).clicked { d.open(AppKind::Settings, Some("desktop")); }
    d.ui.icon(Icon::ITune, Rect::new(bat.x + 10.0, bat.y + 6.0, 18.0, 18.0), t.ink);
    d.ui.p.text_in(Rect::new(bat.x + 36.0, bat.y, bw - 36.0, 30.0), &text::LABEL_MD, bat_text, t.ink, 0.0);
    rx = bat.x - 2.0;
    for (n, icon) in [(1u64, Icon::IVolume), (2, Icon::IGlobe)] {
        let r = Rect::new(rx - 38.0, cy, 38.0, 30.0);
        if chip(d, id2(id("tb-tray"), n), r, false).clicked {
            d.center_open = !d.center_open;
        }
        let c = if n == 1 && !d.settings.output_enabled() { t.ink_faint } else { t.ink };
        d.ui.icon(icon, r.center_box(18.0, 18.0), c);
        rx = r.x - 2.0;
    }
    // The language of the shell is not the keyboard layout.
    let layout_rect = Rect::new(rx - 38.0, cy, 38.0, 30.0);
    let layout_id = id("tb-input-layout");
    let layout = chip(d, layout_id, layout_rect, d.ui.popup_open_for(layout_id));
    let external_selected = d.session_keyboard_layout.active().is_some();
    let can_save_layout = d.installed_layout_persistence && d.session_keyboard_layout.can_persist();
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
        d.ui.open_keyboard_popup(layout_id, Vec2::new(layout_rect.x, if bottom { bar.y - 180. } else { TOPBAR_H + 4.0 }), 220.0, entries);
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

fn month_days(year: i32, month: u8) -> u8 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28, 4 | 6 | 9 | 11 => 30, _ => 31,
    }
}

// RTC is UTC. The allowed offsets cross at most one day boundary.
pub(super) fn local_time(mut c: WallClock, offset: i16) -> WallClock {
    let minutes = i32::from(c.hour)*60 + i32::from(c.minute) + i32::from(offset);
    c.hour = (minutes.rem_euclid(1440) / 60) as u8;
    c.minute = minutes.rem_euclid(60) as u8;
    if minutes < 0 {
        c.weekday = (c.weekday + 6) % 7;
        if c.day <= 1 {
            if c.month <= 1 { c.month = 12; c.year -= 1; } else { c.month -= 1; }
            c.day = month_days(c.year,c.month);
        } else { c.day -= 1; }
    } else if minutes >= 1440 {
        c.weekday = (c.weekday + 1) % 7;
        c.day += 1;
        if c.day > month_days(c.year,c.month) {
            c.day = 1;
            if c.month == 12 { c.month = 1; c.year += 1; } else { c.month += 1; }
        }
    }
    c
}

#[test]
fn timezone_rolls_date_and_weekday() {
    let c = WallClock { year: 2024, month: 3, day: 1, weekday: 4, ..Default::default() };
    let prev = local_time(c,-30);
    assert_eq!((prev.day,prev.month,prev.weekday,prev.hour,prev.minute),(29,2,3,23,30));
    let next = local_time(WallClock { month:12,day:31,..prev },60);
    assert_eq!((next.year,next.month,next.day,next.hour),(2025,1,1,0));
}

pub(super) fn calendar(d: &mut Desktop) {
    if !d.calendar { return; }
    let Some(c) = d.sys.clock() else { return };
    let c = local_time(c, d.settings.utc_offset);
    let screen = d.ui.screen();
    let r = Rect::new(screen.w * 0.5 - 154., if d.settings.bottom { screen.h - 354. } else { 50. }, 308., 304.);
    if d.ui.left_pressed() && !r.contains(d.ui.mouse) { d.calendar = false; return; }
    d.ui.layer(60000, r);
    let t = d.ui.theme;
    let style = d.ui.menu_style();
    let shadows = d.ui.menu_shadow();
    d.ui.p.glass(r, 20., &style, &shadows);
    let offset = d.settings.utc_offset;
    let title = format!("{:02}:{:02}:{:02}   UTC{}{:02}:{:02}", c.hour, c.minute, c.second,
        if offset < 0 { "−" } else { "+" }, offset.abs()/60, offset.abs()%60);
    d.ui.p.text_in(Rect::new(r.x,r.y+10.,r.w,32.),&text::TITLE_SM,&title,t.ink,0.5);
    let en = d.settings.language == orbita_abi::appearance::Language::English;
    let months = if en { ["Jan","Feb","Mar","Apr","May","Jun","Jul","Aug","Sep","Oct","Nov","Dec"] } else { MONTHS };
    let days = if en { ["Mo","Tu","We","Th","Fr","Sa","Su"] } else { WEEKDAYS };
    let month = format!("{} {}", months[c.month.clamp(1,12) as usize - 1], c.year);
    d.ui.p.text_in(Rect::new(r.x,r.y+40.,r.w,24.),&text::LABEL_MD,&month,t.ink_muted,0.5);
    let cell = |i:usize| Rect::new(r.x+14.+(i%7) as f32*40.,r.y+69.+(i/7) as f32*31.,40.,30.);
    for (i,day) in days.iter().enumerate() { d.ui.p.text_in(cell(i),&text::LABEL_SM,day,t.ink_muted,0.5); }
    let start = (c.weekday as i32 + 1 - c.day as i32).rem_euclid(7) as usize;
    for day in 1..=month_days(c.year,c.month) {
        let rect = cell(6 + start + day as usize);
        if day == c.day { d.ui.p.rect(rect.center_box(29.,29.),14.,Paint::Solid(t.accent)); }
        d.ui.p.text_in(rect,&text::LABEL_MD,&format!("{day}"),if day == c.day {t.on_accent} else {t.ink},0.5);
    }
}

#[test]
fn calendar_handles_centuries() {
    assert_eq!([month_days(1900,2),month_days(2000,2),month_days(2026,4)],[28,29,30]);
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
    fn localized<'a>(&self, language: orbita_abi::appearance::Language, locale: &'a super::locale::Locale) -> &'a str {
        let english = match self.arg {
            Some("/home/user/Изображения") => "Photos",
            Some("/home/user/Загрузки") => "Downloads",
            Some("network") => "Network",
            Some("desktop") => "Desktop",
            Some("sound") => "Sound",
            Some("display") => "Display",
            Some("appearance") => "Appearance",
            Some("security") => "Security",
            _ => self.kind.title_in(orbita_abi::appearance::Language::English),
        };
        let base = language.text(self.title, english);
        match self.arg {
            Some("/home/user/Изображения") => locale.get("launcher.photos", base),
            Some("/home/user/Загрузки") => locale.get("launcher.downloads", base),
            Some(section) => locale.section(section, base),
            None => locale.app(self.kind, language),
        }
    }
}

const LAUNCH: [LaunchEntry; 18] = [
    LaunchEntry { title: "Orbita", kind: AppKind::About, arg: None, glyph: Icon::IOrbit, style: 0 },
    LaunchEntry { title: "Проводник", kind: AppKind::Files, arg: None, glyph: Icon::IFolder, style: 1 },
    LaunchEntry { title: "Терминал", kind: AppKind::Terminal, arg: None, glyph: Icon::ITerminal, style: 2 },
    LaunchEntry { title: "Монитор", kind: AppKind::Monitor, arg: None, glyph: Icon::IDisplay, style: 3 },
    LaunchEntry { title: "Настройки", kind: AppKind::Settings, arg: None, glyph: Icon::ITune, style: 4 },
    LaunchEntry { title: "Редактор", kind: AppKind::Editor, arg: None, glyph: Icon::ICode, style: 5 },
    LaunchEntry { title: "Калькулятор", kind: AppKind::Calculator, arg: None, glyph: Icon::IPlus, style: 6 },
    LaunchEntry { title: "Браузер", kind: AppKind::Browser, arg: None, glyph: Icon::IGlobe, style: 3 },
    LaunchEntry { title: "Фото", kind: AppKind::Files, arg: Some("/home/user/Изображения"), glyph: Icon::IImage, style: 6 },
    LaunchEntry { title: "Видео", kind: AppKind::Video, arg: None, glyph: Icon::IDisplay, style: 6 },
    LaunchEntry { title: "Приложения", kind: AppKind::Packages, arg: None, glyph: Icon::IArchive, style: 3 },
    LaunchEntry { title: "Загрузки", kind: AppKind::Files, arg: Some("/home/user/Загрузки"), glyph: Icon::IDownload, style: 1 },
    LaunchEntry { title: "Сеть", kind: AppKind::Settings, arg: Some("network"), glyph: Icon::IWifi, style: 1 },
    LaunchEntry { title: "Экран", kind: AppKind::Settings, arg: Some("display"), glyph: Icon::IDisplay, style: 5 },
    LaunchEntry { title: "Оформление", kind: AppKind::Settings, arg: Some("appearance"), glyph: Icon::IPalette, style: 6 },
    LaunchEntry { title: "Рабочий стол", kind: AppKind::Settings, arg: Some("desktop"), glyph: Icon::IGrid, style: 3 },
    LaunchEntry { title: "Звук", kind: AppKind::Settings, arg: Some("sound"), glyph: Icon::IVolume, style: 5 },
    LaunchEntry { title: "Защита", kind: AppKind::Settings, arg: Some("security"), glyph: Icon::ILock, style: 4 },
];

fn launch_icon(d: &mut Desktop, e: &LaunchEntry, r: Rect) {
    let t = d.ui.theme;
    if e.arg.is_none() && crate::apps::icon_pack::paint(&mut d.ui, e.kind, r, e.glyph) { return; }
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
    // Small flat shapes avoid a full noise pass and stay sharp in list mode.
    let unit = r.w / 32.;
    let mut tile = |x:f32,y:f32,w:f32,h:f32,color| {
        d.ui.p.rect(Rect::new(r.x+x*unit,r.y+y*unit,w*unit,h*unit),unit,Paint::Solid(color));
    };
    if e.kind == AppKind::Calculator {
        tile(8.,6.,16.,4.,Color::WHITE);
        for col in [8.,14.,20.] {
            for row in [13.,18.,23.] {
                if col == 20. && row == 23. { continue; }
                let tall = col == 20. && row == 18.;
                tile(col,row,4.,if tall {8.} else {3.},if tall {t.amb_amber} else {Color::WHITE});
            }
        }
        return;
    }
    if e.kind == AppKind::Monitor {
        for (i,height) in [7.,14.,10.,18.].iter().copied().enumerate() {
            tile(7.+5.*i as f32,25.-height,3.,height,Color::WHITE);
        }
        return;
    }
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

    let dim = match t.mode {
        ThemeMode::Dark => Color::hex(0x0b0f1c99),
        ThemeMode::Light => Color::hex(0xffffff59),
    };
    d.ui.p.rect(screen, 0.0, Paint::Solid(dim));

    d.ui.p.push_transform(screen.center(), 1.04 - 0.04 * k, Vec2::ZERO);

    // Поиск.
    let list = d.settings.list_launcher;
    let locale = d.ui.locale.clone();
    let language = d.settings.language;
    let panel_w = (screen.w - 32.).min(if list { 640. } else { 814. });
    let panel = Rect::new((screen.w-panel_w)*0.5, TOPBAR_H + 16., panel_w, (screen.h - 92.).min(if list { 604. } else { 486. }));
    d.ui.p.shadow(panel, 26., Shadow::new(0., 12., 30., 0., Color::hex(0x00000036)));
    d.ui.p.rect_ex(panel, Radii::all(26.), Paint::Solid(t.surface_base), 1., t.stroke_default);
    let head = if panel_w >= 540. { 166. } else { 16. };
    if head > 16. {
        d.ui.p.text_in(Rect::new(panel.x+26., panel.y+24., head-28., 42.), &text::TITLE_SM,
            locale.get("launcher.title", language.text("Приложения", "Applications")), t.ink, 0.);
    }
    let toggle = Rect::new(panel.right()-56.,panel.y+24.,40.,42.);
    if chip(d,id("launcher-variant"),toggle,list).clicked { d.settings.list_launcher = !list; }
    d.ui.icon(if list { Icon::IGrid } else { Icon::IList }, toggle.center_box(18.,18.), t.ink);
    let sw = (panel_w - head - 72.).min(420.).max(80.);
    let sr = Rect::new(((screen.w - sw) * 0.5).max(panel.x+head), panel.y+24., sw, 42.);
    let sid = id("launcher-search");
    d.ui.p.rect(sr, radius::PILL, Paint::Solid(t.glass_fill_strong));
    d.ui.p.stroke_rect(sr, radius::PILL, 1.0, t.stroke_subtle);
    let mut search = core::mem::take(&mut d.launcher.search);
    if d.launcher.open { d.ui.focus = Some(sid); }
    let resp = d.ui.text_field(sid, sr.inset_xy(8.0, 3.0), &mut search,
                              locale.get("launcher.search", language.text("Найти приложение", "Search apps")), Some(Icon::ISearch));
    let q = search.text.to_lowercase();
    d.launcher.search = search;

    let cols = if list { if panel.w < 480. { 1 } else { 2 } } else { ((panel.w-36.) / 114.).clamp(2.,6.) as usize };
    let cell_w = (panel.w-36.) / cols as f32;
    let cell_h = if list { 55. } else { 116. };
    let gx = panel.x + 22.;
    let gy = sr.bottom() + 24.;
    let viewport = Rect::new(panel.x+10., gy, panel.w-20., (panel.bottom()-gy-14.).max(1.));
    let mut launched = None;
    let mut entries = [0usize; LAUNCH.len()];
    let mut shown = 0;
    for (i,e) in LAUNCH.iter().enumerate() {
        if q.is_empty() || e.kind.key().contains(&q) || e.localized(language, &locale).to_lowercase().contains(&q)
            || e.title.to_lowercase().contains(&q) {
            entries[shown] = i;
            shown += 1;
        }
    }
    let l = &mut d.launcher;
    if l.query != q {
        l.query = q;
        l.selected = 0;
        l.scroll = 0.;
    }
    let last = shown.saturating_sub(1);
    l.selected = l.selected.min(last);
    if l.open && shown > 0 {
        use crate::input::Key;
        for event in d.ui.input.keys.iter().filter(|e| e.down) {
            l.selected = match event.key {
                Key::Up => l.selected.saturating_sub(cols),
                Key::Down => (l.selected+cols).min(last),
                Key::Left if l.query.is_empty() => l.selected.saturating_sub(1),
                Key::Right if l.query.is_empty() => (l.selected+1).min(last),
                Key::Tab if event.mods.shift => (l.selected+last)%shown,
                Key::Tab => (l.selected+1)%shown,
                _ => continue,
            };
            let top = (l.selected / cols) as f32 * cell_h;
            l.scroll = l.scroll.min(top).max(top+cell_h-viewport.h);
        }
        if resp.clicked {
            let e = &LAUNCH[entries[l.selected]];
            launched = Some((e.kind, e.arg));
        }
    }
    let offset = d.ui.scroll(id("launcher-scroll"), viewport, shown.div_ceil(cols) as f32 * cell_h, &mut l.scroll);
    d.ui.push_clip(viewport, 0.);
    for (position,&i) in entries[..shown].iter().enumerate() {
        let e = &LAUNCH[i];
        let title = e.localized(language, &locale);
        let col = position % cols;
        let row = position / cols;
        let cell = Rect::new(gx + col as f32 * cell_w, gy + row as f32 * cell_h - offset, cell_w - 8.0, cell_h - 8.0);
        if cell.intersect(&viewport).is_empty() { continue; }
        let key = id2(id("launch"), i as u64);
        let r = d.ui.interact(key, cell);
        let h = d.ui.hover_t(key, r.hovered || d.launcher.selected == position);
        // Появление «лесенкой», как `ob-rise` с задержкой.
        let stagger = d.ui.anim(id2(key, 1), if d.launcher.open { 1.0 } else { 0.0 }, motion::SLOW + i as f32 * 0.02, Ease::Out);
        d.ui.p.push_transform(cell.center(), 0.9 + 0.1 * stagger, Vec2::new(0.0, 12.0 * (1.0 - stagger)));
        if h > 0.01 {
            d.ui.p.rect_ex(cell, Radii::all(radius::LG), Paint::Solid(t.glass_fill_accent.fade(h)), 1.5, t.accent_line.fade(h));
        }
        let ir = if list { Rect::new(cell.x+10.,cell.y+7.,32.,32.) }
            else { Rect::new(cell.center().x - 28.0, cell.y + 14.0, 56.0, 56.0) };
        launch_icon(d, e, ir);
        let lr = if list { Rect::new(ir.right()+13.,cell.y,cell.w-56.,cell.h) }
            else { Rect::new(cell.x, ir.bottom() + 10.0, cell.w, 18.0) };
        d.ui.p.text_in(lr, &text::LABEL_SM, title, t.ink, if list {0.} else {0.5});
        d.ui.p.pop_transform();
        if r.clicked {
            launched = Some((e.kind, e.arg));
        }
        if r.hovered {
            d.ui.cursor = CursorKind::Hand;
        }
    }
    d.ui.pop_clip();
    if shown == 0 {
        let r = Rect::new(0.0, gy + 40.0, screen.w, 24.0);
        d.ui.p.text_in(r, &text::BODY_LG, language.text("Ничего не найдено", "No results"), t.ink_muted, 0.5);
    }
    d.ui.p.pop_transform();
    d.ui.p.pop_opacity();
    // Клик мимо иконок закрывает лаунчер.
    let bg = d.ui.interact(id("launcher-bg"), screen);
    if bg.clicked && !panel.contains(d.ui.mouse) {
        d.launcher.open = false;
    }
    if let Some((kind, arg)) = launched.filter(|_| d.launcher.open) {
        d.launcher.open = false;
        d.ui.focus = None;
        let package = match (kind,arg) {
            (AppKind::About,None) => Some("about"),
            (AppKind::Monitor,None) => Some("monitor"),
            (AppKind::Calculator,None) => Some("calculator"),
            // The full settings surface exposes more options than the standalone package.
            (AppKind::Files,Some("/home/user/Изображения")) => Some("images"),
            _ => None,
        };
        if let Some(name) = package {
            let output = d.sys.exec(&format!("bg {name}"));
            if output.status == 0 { return; }
        }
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
    let list_n = d.notices.len();
    let paired = d.notices.iter().take(list_n)
        .filter(|n| n.file.is_some() || screenshot_notice_actions(d, n.id) == (true, true)).count();
    let h = 16.0 + 28.0 + 12.0 + 112.0 + 12.0 + 28.0 + 12.0 + list_n as f32 * 72.0 + paired as f32 * PAIRED_NOTICE_EXTRA + if list_n == 0 { 40.0 } else { 0.0 } + 4.0;
    let h = h.min((screen.h - TOPBAR_H - 24.).max(240.)).min(650.);
    let top = if d.settings.bottom { screen.h - TOPBAR_H - h - 10. } else { TOPBAR_H + 10. };
    let r = Rect::new(screen.w - w - 12.0, top, w, h);
    d.ui.layer(60_000, r);
    d.ui.p.push_opacity(k);
    d.ui.p.push_transform(Vec2::new(r.right(), r.y), 0.97 + 0.03 * k, Vec2::new(0.0, -6.0 * (1.0 - k)));
    let style = d.ui.menu_style();
    let sh = d.ui.menu_shadow();
    d.ui.p.glass(r, radius::XL, &style, &sh);
    let inner = r.inset(16.0);
    let mut y = inner.y;
    let lang = d.settings.language;
    let locale = d.ui.locale.clone();
    let clear = locale.get("center.clear", lang.text("Очистить","Clear"));
    let cw = d.ui.button_width(clear, crate::ui::ButtonSize::Sm, false);
    let max_clear = inner.w * 0.45;
    let short = (cw > max_clear).then(|| d.ui.p.ellipsize(&text::LABEL_SM, clear, max_clear - 24.));
    let clear = short.as_deref().unwrap_or(clear);
    let cw = cw.min(max_clear);
    d.ui.p.text_in(Rect::new(inner.x, y, (inner.w - cw - 6.).max(0.), 28.), &text::TITLE_SM,
        locale.get("center.title", lang.text("Центр управления","Control center")), t.ink, 0.);
    if d.ui
        .button(id("center-clear"), Rect::new(inner.right() - cw, y, cw, 28.0), clear, crate::ui::ButtonKind::Ghost, crate::ui::ButtonSize::Sm, None)
        .clicked
    {
        d.notices.retain(|n| n.progress.is_some());
        d.clear_toasts();
    }
    y += 40.0;
    // Плитки 2×2.
    let tw = (inner.w - 8.0) * 0.5;
    let dark = d.settings.mode == ThemeMode::Dark;
    let state = |on| if on { lang.text("Вкл","On") } else { lang.text("Выкл","Off") };
    let tiles: [(Icon, &str, &str, bool); 4] = [
        (Icon::IGlobe, lang.text("Сеть","Network"), lang.text("Настройки","Settings"), false),
        (Icon::IBell, lang.text("Не беспокоить","Do not disturb"), state(d.settings.dnd), d.settings.dnd),
        (Icon::IClock, lang.text("Ночной свет","Night light"), state(d.settings.warmth > 0), d.settings.warmth > 0),
        (Icon::IDisplay, lang.text("Тема","Theme"), if dark { lang.text("Тёмная","Dark") } else { lang.text("Светлая","Light") }, false),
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
                0 => { d.center_open = false; d.open(AppKind::Settings, Some("network")); }
                1 => d.settings.dnd = !d.settings.dnd,
                2 => {
                    d.settings.warmth = if d.settings.warmth == 0 { 45 } else { 0 };
                }
                _ => d.settings.mode = if dark { ThemeMode::Light } else { ThemeMode::Dark },
            }
        }
    }
    y += 120.0;
    // Click the speaker to reach the full output/mixer page.
    if d.ui.icon_button(id("center-audio"), Rect::new(inner.x - 5., y, 28., 28.), Icon::IVolume, false).clicked {
        d.center_open = false;
        d.open(AppKind::Settings, Some("sound"));
    }
    if d.settings.mixer.pcm {
        let mut vol = d.settings.volume;
        if d.ui.slider(id("center-vol"), Rect::new(inner.x+34., y+4., inner.w-102., 20.), &mut vol) {
            d.settings.volume = vol;
            d.settings.mixer.muted = false;
        }
    } else {
        let language = d.settings.language;
        d.ui.p.text_in(Rect::new(inner.x+30., y, inner.w-94., 28.), &text::LABEL_MD,
            d.settings.mixer.device(language), t.ink_muted, 0.);
    }
    let mut on = d.settings.output_enabled();
    if d.ui.toggle(id("center-audible"), Rect::new(inner.right()-48., y+1., 44., 26.), &mut on).clicked {
        d.settings.set_output_enabled(on);
    }
    y += 40.0;
    // Уведомления.
    if d.notices.is_empty() {
        d.ui.p.text_in(Rect::new(inner.x, y, inner.w, 32.0), &text::BODY_SM, lang.text("Новых уведомлений нет","No new notifications"), t.ink_muted, 0.5);
    }
    let now = d.ui.now;
    let mut dismiss = None;
    let mut file_action = None;
    let mut cancel_transfer = None;
    let viewport = Rect::new(inner.x, y, inner.w + 9., (r.bottom() - y - 8.).max(0.));
    let total = list_n as f32 * 72. + paired as f32 * PAIRED_NOTICE_EXTRA;
    let offset = d.ui.scroll(id("center-scroll"), viewport, total, &mut d.notice_scroll);
    y -= offset;
    d.ui.push_clip(viewport, 0.);
    for (i, n) in d.notices.iter().enumerate() {
        let (can_open, can_save) = screenshot_notice_actions(d, n.id);
        let file = n.file.as_deref();
        let can_cancel = n.progress.is_some();
        let can_open = can_open || file.is_some();
        let can_save = can_save || file.is_some() || can_cancel;
        let paired = can_open && can_save;
        let extra = if paired { PAIRED_NOTICE_EXTRA } else { 0.0 };
        let geometry = NoticeRow::new(Rect::new(inner.x, y, inner.w, 64.0 + extra), paired);
        let nr = geometry.bounds;
        if nr.intersect(&viewport).is_empty() {
            y += 72. + extra;
            continue;
        }
        let key = id2(id("notif"), n.id);
        let save = can_save
            .then(|| {
                let size = crate::ui::ButtonSize::Sm;
                let label = if file.is_some() { d.settings.language.text("В папке", "Show in Files") }
                    else if can_cancel { d.settings.language.text("Отмена", "Cancel") }
                    else { d.settings.language.text("Сохранить", "Save") };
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
                if let Some(path) = file { file_action = Some((String::from(path), false)); }
                else { d.pending_screenshot_open = Some(n.id); }
            }
        }
        if let Some((label, size, rect)) = save {
            if d.ui.button(id2(id("screenshot-notice-save"), n.id), rect, label,
                crate::ui::ButtonKind::Ghost, size, None).clicked
            {
                if let Some(path) = file { file_action = Some((String::from(path), true)); }
                else if let Some(transfer) = n.transfer { cancel_transfer = Some(transfer); }
                else if let Some(job) = d.install.as_mut().filter(|job| job.notice == n.id) { job.cancel = true; }
                else { d.pending_screenshot_save = Some(n.id); }
            }
        } else if open.is_none() {
            d.ui.p.text(Vec2::new(nr.right() - aw - 12.0, nr.y + 14.0), &text::LABEL_SM, &ago, t.ink_muted);
        }
        d.ui.p.text_in(Rect::new(tx, nr.y + 32.0, nr.right() - tx - 12.0, 18.0), &text::BODY_SM, &n.text, t.ink_muted, 0.0);
        if let Some(percent) = n.progress {
            progress_bar(&mut d.ui, key, Rect::new(tx, nr.bottom()-9., nr.right()-tx-12., 3.), percent, n.indeterminate);
        } else if resp.clicked {
            dismiss = Some(i);
        }
        y += 72.0 + extra;
    }
    d.ui.pop_clip();
    if let Some(transfer) = cancel_transfer { d.cancel_transfer(transfer); }
    if let Some((path, reveal)) = file_action {
        d.center_open = false;
        if reveal {
            let parent = crate::system::parent_path(&path);
            let id = d.open(AppKind::Files, Some(&parent));
            if let Some(super::Window { app: crate::apps::App::Files(files), .. }) = d.windows.iter_mut().find(|w| w.id == id) {
                files.reveal(&path);
            }
        } else {
            d.open_file(&path);
        }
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

fn progress_bar(ui: &mut crate::ui::Ui, key: u64, track: Rect, percent: u8, indeterminate: bool) {
    let bar = if indeterminate {
        let phase = if ui.look.animations { ((ui.now % 1.6) as f32 / 0.8 - 1.).abs() } else { 0.5 };
        Rect { x: track.x + track.w * 0.72 * phase, w: track.w * 0.28, ..track }
    } else {
        let fraction = ui.anim(id2(key, 42), f32::from(percent) / 100., motion::FAST, Ease::Out);
        Rect { w: track.w * fraction, ..track }
    };
    ui.p.rect(track, 1.5, Paint::Solid(ui.theme.stroke_default));
    ui.p.rect(bar, 1.5, Paint::Solid(ui.theme.accent_text));
}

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
        let leave = if n.progress.is_none() && age > TOAST_LIFE { math::clamp(((age - TOAST_LIFE) / 0.3) as f32, 0.0, 1.0) } else { 0.0 };
        if leave >= 1.0 {
            expired.push(n.id);
            continue;
        }
        if n.progress.is_none() && age <= TOAST_LIFE + 0.4 && d.ui.look.animations {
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
        let badge = n.progress.map(|percent| if n.indeterminate { String::from("…") } else { format!("{percent}%") });
        d.ui.p.text(Vec2::new(r.right() - 56.0, r.y + 16.0), &text::LABEL_SM, badge.as_deref().unwrap_or("сейчас"), t.ink_muted);
        d.ui.p.text_in(Rect::new(tx, r.y + 36.0, r.w - 80.0, 18.0), &text::BODY_SM, &n.text, t.ink_muted, 0.0);
        // Полоса оставшегося времени.
        let left = 1.0 - math::clamp((age / TOAST_LIFE) as f32, 0.0, 1.0);
        if let Some(percent) = n.progress {
            progress_bar(&mut d.ui, key, Rect::new(tx, r.bottom()-10., r.w-80., 3.), percent, n.indeterminate);
        } else if d.ui.look.animations {
            d.ui.p.rect(Rect::new(tx, r.bottom() - 10.0, (r.w - 80.0) * left, 3.0), 1.5, Paint::Solid(t.accent_text.percent(0.6)));
        }
        let resp = d.ui.interact(key, r);
        if resp.clicked {
            if let Some(path) = n.file { d.open_file(&path); }
            if n.progress.is_some() { d.center_open = true; }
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
pub const INTRO_HOLD: f64 = 0.18;
/// Длительность растворения заставки в рабочий стол.
pub const INTRO_FADE: f64 = 0.28;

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
    let ph = t as f32;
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
    let key = id("cursor-transition");
    if d.last_cursor != d.ui.cursor {
        d.last_cursor = d.ui.cursor;
        d.ui.anims.start(key, 0.76, 1., 0.115, Ease::Out, d.ui.now);
    }
    let size = d.settings.cursor_size * d.ui.anims.get(key,d.ui.now).unwrap_or(1.);
    if !d.ui.anims.finished(key, d.ui.now) { d.ui.anims.mark_active(); }
    let m = d.ui.mouse;
    d.ui.layer(u32::MAX, Rect::ZERO);
    if matches!(d.ui.cursor, CursorKind::ResizeV | CursorKind::ResizeH | CursorKind::ResizeDown | CursorKind::ResizeUp) {
        let axis = match d.ui.cursor {
            CursorKind::ResizeV => Vec2::new(0.,1.), CursorKind::ResizeH => Vec2::new(1.,0.),
            CursorKind::ResizeDown => Vec2::new(0.707,0.707), _ => Vec2::new(0.707,-0.707),
        };
        let normal = Vec2::new(-axis.y,axis.x);
        let pt = |x:f32,y:f32| m.add(axis.scale(size*x)).add(normal.scale(size*y));
        let points = [pt(-0.18,-0.16),pt(-0.36,0.),pt(-0.18,0.16),pt(-0.36,0.),pt(0.36,0.),pt(0.18,-0.16),pt(0.36,0.),pt(0.18,0.16)];
        for (width,c) in [(4.5,Color::BLACK),(2.2,if accent {d.ui.theme.accent} else {Color::WHITE})] {
            d.ui.p.polyline(&points,false,width,0.,Paint::Solid(c),Rect::new(m.x-size,m.y-size,size*2.,size*2.));
        }
        return;
    }
    let (icon, hot) = match d.ui.cursor {
        CursorKind::Arrow => (if accent { Icon::CArrowA } else { Icon::CArrow }, Vec2::new(7.0, 4.0)),
        CursorKind::Hand => (if accent { Icon::CHandA } else { Icon::CHand }, Vec2::new(14.0, 4.0)),
        CursorKind::Text => (if accent { Icon::CTextA } else { Icon::CText }, Vec2::new(16.0, 16.0)),
        CursorKind::Move => (if accent { Icon::CMoveA } else { Icon::CMove }, Vec2::new(16.0, 16.0)),
        CursorKind::ResizeH | CursorKind::ResizeV | CursorKind::ResizeDown | CursorKind::ResizeUp => unreachable!(),
        CursorKind::Busy => (if accent { Icon::CBusyA } else { Icon::CBusy }, Vec2::new(16.0, 16.0)),
    };
    let k = size / 32.0;
    let r = Rect::new(m.x - hot.x * k, m.y - hot.y * k, size, size);
    d.ui.layer(u32::MAX, Rect::ZERO);
    let theme = d.ui.theme;
    d.ui.p.icon(icon, r, theme.cursor_fill, &theme, 1.0);
}
