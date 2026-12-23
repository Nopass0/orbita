//! Хром оболочки: верхняя панель, док, лаунчер, центр управления, тосты,
//! иконки рабочего стола и курсор — по макетам `TopBar`, `Dock`,
//! `Launcher`, `Notifications`, `Selection`, `Cursors`.

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::{Desktop, Notice, Status, WIFI_LABEL, design::LaunchEntry, status_badge, win_key};
use crate::anim::Ease;
use crate::apps::AppKind;
use crate::color::Color;
use crate::geom::{Radii, Rect, Vec2};
use crate::gfx::{GlassStyle, Paint, Shadow};
use crate::icons::Icon;
use crate::input::{Key, MouseButtons, layout_shortcut::KeyboardLayout};
use crate::math;
use crate::system::WallClock;
use crate::tokens::{ThemeMode, blur, motion, radius, text};
use crate::ui::{CursorKind, MenuItem, id, id2};

// A minute-resolution panel and calendar share the last consistent UTC
// reading. On real hardware the register pair is slow. Under virtualization
// every port access may leave the guest. Never poll it per animation frame.
#[derive(Default)]
pub(super) struct PanelClock {
    cached: Option<WallClock>,
    checked: Option<f64>,
    refresh: f64,
    expires: f64,
}

impl PanelClock {
    fn sample(&mut self, now: f64, read: impl FnOnce() -> Option<WallClock>) -> Option<WallClock> {
        if !now.is_finite() { return read(); }
        if let Some(last) = self.checked {
            if now < last {
                *self = Self::default();
            } else if now < self.refresh {
                return self.cached;
            }
        }
        self.checked = Some(now);
        if let Some(clock) = read() {
            // Refresh before the earliest possible minute rollover, bounded
            // to four seconds to notice external clock changes promptly.
            let left = 59u8.saturating_sub(clock.second);
            self.refresh = now + f64::from(left).clamp(0.125, 4.);
            self.expires = self.refresh + 1.;
            self.cached = Some(clock);
        } else {
            // UIP might be active. A short retry is preferable to waiting
            // inside an animation frame or keeping a broken clock forever.
            self.refresh = now + 0.125;
            if now >= self.expires { self.cached = None; }
        }
        self.cached
    }
}

fn panel_clock(d: &mut Desktop) -> Option<WallClock> {
    d.panel_clock.sample(d.stats.uptime, || d.sys.clock())
}

#[test]
fn panel_and_calendar_reuse_one_read_and_retry_a_busy_clock_without_waiting() {
    let mut panel = PanelClock::default();
    let first = WallClock { minute: 54, second: 57, ..Default::default() };
    let last = WallClock { second: 59, ..first };
    let next = WallClock { minute: 55, second: 0, ..last };
    assert_eq!(panel.sample(1., || Some(first)), Some(first));
    for i in 0..200 {
        assert_eq!(panel.sample(1. + i as f64 / 100., || panic!()), Some(first));
    }
    assert_eq!(panel.sample(3., || Some(last)), Some(last));
    assert_eq!(panel.sample(3.125, || None), Some(last));
    assert_eq!(panel.sample(3.16, || panic!()), Some(last));
    assert_eq!(panel.sample(3.25, || Some(next)), Some(next));
    assert_eq!(panel.sample(7.24, || panic!()), Some(next));
    assert_eq!(panel.sample(8.26, || None), None);
    assert_eq!(panel.sample(0., || Some(first)), Some(first));
    assert_eq!(panel.sample(f64::NAN, || None), None);
}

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
    let home = super::transfer::HOME;
    if d.ui.input.pressed(Key::F(5)) { d.refresh_icons(); }
    let (rows, capacity) = d.grid();
    if d.icon_positions.values().any(|&slot| slot >= capacity) { d.icon_positions.clear(); }
    if d.design.icons { d.ui.drop_folder(screen, home, None); }
    let mut open: Option<(String, bool)> = None;
    let marquee_rect = d.marquee.map(|start| Rect::from_min_max(start, d.ui.mouse));
    let count = if d.design.icons { d.icons.len().min(capacity) } else { 0 };
    let mut free = 0;
    for i in 0..count {
        let slot = if let Some(&slot) = d.icon_positions.get(&d.icons[i].path) { slot } else {
            while d.icon_positions.values().any(|&slot| slot == free) { free += 1; }
            d.icon_positions.insert(d.icons[i].path.clone(), free);
            free
        };
        let r = d.icon_rect(slot, rows);
        if d.ui.drag_hover(r) {
            if d.icons[i].is_dir {
                d.ui.drop_folder(r, &d.icons[i].path, None);
            } else {
                d.ui.files.reject();
            }
        }
        let rid = id2(id("dicon"), i as u64);
        let resp = d.ui.interact(rid, r);
        if let Some(m) = marquee_rect {
            d.icons[i].selected = !m.intersect(&r).is_empty();
        }
        if resp.pressed {
            if d.ui.input.mods.ctrl {
                d.icons[i].selected ^= true;
            } else if !d.icons[i].selected {
                for (j, ic) in d.icons.iter_mut().enumerate() {
                    ic.selected = j == i;
                }
            }
            if resp.double_clicked && !d.ui.input.mods.ctrl {
                open = Some((d.icons[i].path.clone(), d.icons[i].is_dir));
            } else if d.icons[i].selected {
                let names = d.icons.iter().filter(|i| i.selected).map(|i| i.name.clone()).collect();
                d.ui.files.arm(d.ui.mouse, None, home, names);
            }
        }
        if resp.right_clicked {
            let icon = &d.icons[i];
            let target = Target::entry(icon.path.clone(), &crate::system::DirEntry {
                name: icon.name.clone(), is_dir:icon.is_dir, size:0,
            });
            d.file_tags = tags::Tags::decode(&d.sys.read_file(tags::FILE).unwrap_or_default());
            d.ui.open_popup(menu, d.ui.mouse, 254., target.items(&d.file_tags, d.settings.language));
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
            d.ui.p.rect(nr, radius::PILL, Paint::Solid(d.design.label_background));
            d.ui.p.text_in(nr, &text::LABEL_SM, &name, d.design.label_ink, 0.5);
        }
    }
    if let Some(index) = d.ui.take_popup_result(menu) {
        if let Some(target) = d.file_menu.take() {
            if let Some(path) = target.path() {
                let directory = matches!(target,Target::Directory(_));
                match target.choice(index) {
                    Some(Action::Open) => open=Some((path.into(),directory)),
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
                        Ok(()) => d.refresh_icons(),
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
        } else if explorer::image_path(&path) {
            d.open(AppKind::Images, Some(&path));
        } else if explorer::video_path(&path) {
            d.open(AppKind::Video, Some(&path));
        } else {
            d.open(AppKind::Editor, Some(&path));
        }
    }

    // Пустое место рабочего стола: маркиза и контекстное меню.
    let bg = id("desktop-bg");
    let resp = d.ui.interact(bg, screen);
    if resp.pressed && d.ui.hot == Some(bg) {
        d.marquee = d.design.icons.then_some(d.ui.mouse);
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
                d.launch(AppKind::Files, None);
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
                    Ok(()) => {
                        d.refresh_icons();
                        d.notify(Notice::new("Папка создана", &path, Status::Success));
                    }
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

pub(crate) fn panel_tint(theme: &crate::tokens::Theme) -> Color {
    theme.surface_base.with_alpha(if theme.mode == ThemeMode::Dark { 0.70 } else { 0.86 })
}

/// Верхняя или нижняя панель оболочки.
pub fn topbar(d: &mut Desktop) {
    let screen = d.ui.screen();
    let t = d.ui.theme;
    let bottom = d.settings.bottom;
    let height = d.design.panel_height;
    let bar = Rect::new(0.0, if bottom { screen.h - height } else { 0. }, screen.w, height);
    d.ui.layer(10_000, bar);
    let k = d.ui.anim(id("topbar-in"), 1.0, 0.6, Ease::Soft);
    let fi = d.focused_index();
    let attached = fi.is_some_and(|i| d.windows[i].maximized);
    let style = GlassStyle {
        blur: if attached { 0. } else { blur::LG * d.ui.look.blur },
        saturate: 1.,
        fill: if attached { d.design.panel_surface.color(&t) } else { panel_tint(&t) },
        border: Color::TRANSPARENT,
        highlight: Color::TRANSPARENT,
        noise: if !attached && d.ui.look.noise { 0.03 } else { 0.0 },
    };
    d.ui.p.push_opacity(k);
    d.ui.p.glass(bar, 0.0, &style, &[]);
    d.ui.p.rect(Rect::new(0.0, if bottom { bar.y } else { bar.bottom() - 1.0 }, screen.w, 1.0), 0.0, Paint::Solid(t.stroke_subtle));

    let mut x = 12.0;
    let cy = bar.y + (bar.h - 30.) * 0.5;
    // Логотип — открывает лаунчер.
    let logo_r = Rect::new(x, cy, 34.0, 30.0);
    if chip(d, id("tb-logo"), logo_r, d.launcher.open).clicked {
        d.toggle_launcher();
    }
    let theme = d.ui.theme;
    super::logo::draw(&mut d.ui.p, logo_r.center(), 28.0, &theme, super::logo::START, 0.0);
    x += 36.0;

    // Имя активного приложения (полужирное) и меню.
    let language = d.settings.language;
    if bottom {
        let mut kinds = d.dock.pins().to_vec();
        for window in &d.windows {
            if !kinds.contains(&window.kind()) { kinds.push(window.kind()); }
        }
        for kind in kinds {
            if x + 38. > screen.w * 0.5 - 80. { break; }
            let r = Rect::new(x, cy, 34., 30.);
            let active = fi.is_some_and(|i| d.windows[i].kind() == kind);
            let resp = chip(d, id2(id("task"), id(kind.key())), r, active);
            crate::apps::draw_app_icon(&mut d.ui, kind, r.center_box(25.,25.), false);
            if let Some(window) = d.windows.iter().rev().find(|w| !w.closing && w.kind() == kind) {
                let wid = window.id;
                d.ui.p.rect(Rect::new(x+9.,bar.bottom()-3.,16.,2.),1.,Paint::Solid(t.accent));
                if resp.clicked {
                    if active && !window.minimized { d.set_minimized(wid,true); }
                    else { d.set_minimized(wid,false); d.focus(wid); }
                }
            } else if resp.clicked && kind != AppKind::Native { d.launch(kind,None); }
            x += 38.;
        }
    } else {
    let document = fi.filter(|_| attached && !d.design.fullscreen_caption)
        .map(|i| d.windows[i].app.title_in(language));
    let app_name = document.as_deref().or_else(|| fi.map(|i| d.windows[i].kind().title_in(language)))
        .unwrap_or_else(|| language.text("Рабочий стол", "Desktop"));
    let st_app = crate::tokens::TextStyle { face: crate::gfx::text::Face::Sans700, size: 14.0, line: 20.0, tracking: 0.1 };
    let w = (d.ui.p.measure(&st_app, app_name) + 20.0).min((screen.w * 0.17).clamp(76., 280.));
    let r = Rect::new(x, cy, w, 30.0);
    chip(d, id("tb-app"), r, false);
    d.ui.p.text_in(r, &st_app, app_name, t.ink, 0.5);
    x += w + 2.0;
    let menu_names = [language.text("Файл", "File"), language.text("Правка", "Edit"), language.text("Вид", "View")];
    for (mi, name) in menu_names.iter().enumerate() {
        let w = d.ui.p.measure(&text::LABEL_MD, name) + 20.0;
        let r = Rect::new(x, cy, w, 30.0);
        let key = id2(id("tb-menu"), mi as u64);
        let open = d.ui.popup_open_for(key);
        let resp = chip(d, key, r, open);
        d.ui.p.text_in(r, &text::LABEL_MD, name, t.ink, 0.5);
        if resp.clicked {
            let items = match fi {
                Some(i) => window_menu(&d.windows[i], mi),
                None => alloc::vec![
                    MenuItem::new("Терминал", Some(Icon::ITerminal)),
                    MenuItem::new("Проводник", Some(Icon::IFolder)),
                    MenuItem::new("Настройки", Some(Icon::ITune)),
                ],
            };
            d.ui.open_popup(key, Vec2::new(r.x, bar.bottom() + 4.0), 220.0, items);
        }
        if let Some(choice) = d.ui.take_popup_result(key) {
            topbar_menu_action(d, mi, choice, fi.is_some());
        }
        x += w + 2.0;
    }

    }
    // Часы по центру.
    let clock = clock_text(panel_clock(d).map(|c| local_time(c,d.settings.utc_offset)), d.stats.uptime);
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
            if super::window_controls::button(&mut d.ui, d.design.controls, id2(base, 1), b0, Icon::IMinus).clicked {
                d.set_minimized(wid, true);
            }
            if super::window_controls::button(&mut d.ui, d.design.controls, id2(base, 2), b0.translate(Vec2::new(40.0, 0.0)), Icon::IRestore).clicked {
                d.toggle_maximize(wid);
            }
            if super::window_controls::button(&mut d.ui, d.design.controls, id2(base, 3), b0.translate(Vec2::new(80.0, 0.0)), Icon::IClose).clicked {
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
        d.ui.open_keyboard_popup(layout_id, Vec2::new(layout_rect.x, if bottom { bar.y - 180. } else { bar.bottom() + 4.0 }), 220.0, entries);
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
            d.launch(AppKind::Monitor, None);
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
fn local_time(mut c: WallClock, offset: i16) -> WallClock {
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
    let Some(c) = panel_clock(d) else { return };
    let c = local_time(c, d.settings.utc_offset);
    let screen = d.ui.screen();
    let work = d.work_area();
    let r = Rect::new(screen.w * 0.5 - 154., if d.settings.bottom { work.bottom() - 314. } else { work.y + 10. }, 308., 304.);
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

fn window_menu(window: &super::Window, menu: usize) -> Vec<MenuItem> {
    let mut menus = window.app.menus();
    // Keep the action indices stable. Generic SDK windows have no launcher key.
    if window.kind() == AppKind::Native {
        menus[0].1[0].disabled = true;
    }
    core::mem::take(&mut menus[menu].1)
}

#[cfg(all(test, feature = "system"))]
#[test]
fn file_menu_only_enables_new_window_for_launchable_packages() {
    let mut d = Desktop::new(crate::system::DemoSystem::boxed());
    d.open_native("custom-app");
    let file = window_menu(d.windows.last().unwrap(), 0);
    assert!(file[0].disabled);
    assert!(!file[1].disabled && !file[3].disabled);
    d.open_native("calculator");
    assert!(!window_menu(d.windows.last().unwrap(), 0)[0].disabled);
}

fn topbar_menu_action(d: &mut Desktop, menu: usize, choice: usize, has_window: bool) {
    let focused = d.focused;
    if !has_window {
        match choice {
            0 => {
                d.open(AppKind::Terminal, None);
            }
            1 => {
                d.launch(AppKind::Files, None);
            }
            _ => {
                d.launch(AppKind::Settings, None);
            }
        }
        return;
    }
    match (menu, choice) {
        (0, 0) => {
            if let Some(i) = d.focused_index() {
                let k = d.windows[i].kind();
                d.launch(k, None);
            }
        }
        (0, 1) => {
            d.launch(AppKind::Files, None);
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

fn launch_icon(ui: &mut crate::ui::Ui, e: &LaunchEntry, r: Rect) {
    if e.kind == AppKind::About {
        crate::apps::draw_app_icon(ui, e.kind, r, false);
        return;
    }
    let t = ui.theme;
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
    ui.p.shadow(r, rad, Shadow::new(0.0, 4.0, 12.0, 0.0, Color::hex(0x00000040)));
    ui.p.rect(r, rad, paint);
    // Small flat shapes avoid a full noise pass and stay sharp in list mode.
    let unit = r.w / 32.;
    let mut tile = |x:f32,y:f32,w:f32,h:f32,color| {
        ui.p.rect(Rect::new(r.x+x*unit,r.y+y*unit,w*unit,h*unit),unit,Paint::Solid(color));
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
    ui.icon_w(e.glyph, r.center_box(g, g), Color::WHITE, 2.0 / 1.75);
}

/// Лаунчер с поиском и прокруткой списка или сетки.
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
    let work = d.work_area();
    let limit = if list { d.design.launcher_width.min(640.) } else { d.design.launcher_width };
    let panel_w = (screen.w - 32.).min(limit).max(1.);
    let sw = (panel_w - 134.).clamp(1., 420.);
    let panel = Rect::new((screen.w-panel_w)*0.5, work.y + 16., panel_w, (work.h - 52.).clamp(1., 532.));
    d.ui.p.rect_ex(panel, Radii::all(d.design.launcher_radius), Paint::Solid(t.surface_base), 1., t.stroke_subtle);
    let toggle = Rect::new(panel.right()-56.,panel.y+24.,40.,42.);
    if chip(d,id("launcher-variant"),toggle,list).clicked { d.settings.list_launcher = !list; }
    d.ui.icon(if list { Icon::IGrid } else { Icon::IList }, toggle.center_box(18.,18.), t.ink);
    let sr = Rect::new((screen.w - sw) * 0.5, panel.y + 24., sw, 42.0);
    let sid = id("launcher-search");
    d.ui.p.rect(sr, radius::PILL, Paint::Solid(t.glass_fill_strong));
    d.ui.p.stroke_rect(sr, radius::PILL, 1.0, t.stroke_subtle);
    let mut search = core::mem::take(&mut d.launcher.search);
    if d.launcher.open {
        d.ui.focus = Some(sid);
    } else if d.ui.focus == Some(sid) {
        d.ui.focus = None;
    }
    let language = d.settings.language;
    let resp = d.ui.text_field(sid, sr.inset_xy(8.0, 3.0), &mut search,
                              language.text("Поиск приложений и файлов", "Search apps and files"), Some(Icon::ISearch));
    let q = search.text.to_lowercase();
    d.launcher.search = search;

    let cols = if list { 2 } else { ((panel.w-36.) / 114.).clamp(1.,6.) as usize };
    let cell_w = (panel.w-36.).max(1.) / cols as f32;
    let cell_h = if list { 55. } else { 116. };
    let gx = (screen.w - cols as f32 * cell_w) * 0.5;
    let top = sr.bottom() + 28.0;
    let viewport = Rect::new(panel.x, top, panel.w, (panel.bottom() - top - 12.).max(0.));
    let count = d.design.shortcuts.iter().filter(|s| s.matches(&q)).count();
    let max_scroll = (count.div_ceil(cols) as f32 * cell_h - viewport.h).max(0.);
    if d.launcher.open {
        let input = &d.ui.input;
        if !input.text.is_empty() || input.pressed(crate::Key::Backspace) {
            d.launcher_scroll = 0.;
        }
        if input.pressed(crate::Key::PageDown) { d.launcher_scroll += viewport.h; }
        if input.pressed(crate::Key::PageUp) { d.launcher_scroll -= viewport.h; }
        if viewport.contains(d.ui.mouse) { d.launcher_scroll += input.wheel.y; }
    }
    d.launcher_scroll = d.launcher_scroll.clamp(0., max_scroll);
    let gy = top - d.launcher_scroll;
    let mut launched: Option<(AppKind, Option<&'static str>)> = None;
    let mut shown = 0usize;
    let mut first: Option<(AppKind, Option<&'static str>)> = None;
    d.ui.push_clip(viewport, 0.);
    for (i, shortcut) in d.design.shortcuts.iter().enumerate() {
        if !shortcut.matches(&q) { continue; }
        let e = shortcut.action;
        if first.is_none() {
            first = Some((e.kind, e.arg));
        }
        let col = shown % cols;
        let row = shown / cols;
        shown += 1;
        let cell = Rect::new(gx + col as f32 * cell_w, gy + row as f32 * cell_h, cell_w - 8.0, cell_h - 8.0);
        if cell.intersect(&viewport).is_empty() { continue; }
        let key = id2(id("launch"), id(e.name));
        let r = d.ui.interact(key, cell);
        let h = d.ui.hover_t(key, r.hovered);
        // Появление «лесенкой», как `ob-rise` с задержкой.
        let stagger = d.ui.anim(id2(key, 1), if d.launcher.open { 1.0 } else { 0.0 }, motion::SLOW + i as f32 * 0.02, Ease::Out);
        d.ui.p.push_transform(cell.center(), 0.9 + 0.1 * stagger, Vec2::new(0.0, 12.0 * (1.0 - stagger)));
        if h > 0.01 {
            d.ui.p.rect_ex(cell, Radii::all(radius::LG), Paint::Solid(t.glass_fill_accent.fade(h)), 1.5, t.accent_line.fade(h));
        }
        let ir = if list { Rect::new(cell.x+10.,cell.y+7.,32.,32.) }
            else { Rect::new(cell.center().x - 28.0, cell.y + 14.0, 56.0, 56.0) };
        launch_icon(&mut d.ui, e, ir);
        let lr = if list { Rect::new(ir.right()+13.,cell.y,cell.w-56.,cell.h) }
            else { Rect::new(cell.x, ir.bottom() + 10.0, cell.w, 18.0) };
        d.ui.p.text_in(lr, &text::LABEL_SM, shortcut.localized(language), t.ink, if list {0.} else {0.5});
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
    d.ui.pop_clip();
    if d.launcher.open && resp.clicked && d.ui.input.pressed(crate::Key::Enter) {
        launched = first;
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
        d.launch(kind, arg);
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
    let r = Rect::new(screen.w - w - 12.0, d.work_area().y + 10.0, w, h);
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
    // A hidden panel keeps restore/close inside the maximized window.
    // Popups must not capture clicks over those controls.
    let keep_title = !d.design.panel && d.focused_index().is_some_and(|i| d.windows[i].maximized);
    let mut y = d.work_area().y + 12.0 + if keep_title { d.design.title_height } else { 0. };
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
pub const INTRO_HOLD: f64 = 0.18;
/// Длительность растворения заставки в рабочий стол.
pub const INTRO_FADE: f64 = 0.28;

/// The boot planet continues its orbit while the desktop fades in.
///
/// Рисуется поверх всего (кроме курсора) в первые
/// `INTRO_HOLD + INTRO_FADE` секунд после первого кадра. Первый кадр
/// совпадает с ранней заставкой ядра (UEFI GOP), поэтому переход незаметен.
pub fn intro(d: &mut Desktop) {
    let Some(t0) = d.intro_start else { return };
    let t = d.ui.now - t0;
    if t >= INTRO_HOLD + INTRO_FADE || !d.ui.look.animations ||
        d.ui.input.buttons.0 != 0 || !d.ui.input.keys.is_empty() {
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
    d.ui.p.rect(screen, 0.0, Paint::Solid(super::logo::GROUND));
    let size = super::logo::SIZE / d.ui.p.scale * (1. + 0.08 * (1. - fade));
    let angle = super::logo::START + t as f32 * core::f32::consts::TAU;
    super::logo::draw(&mut d.ui.p, screen.center(), size, &th, angle, 1.0);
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
        d.ui.anims.start(key, 0., 1., if d.ui.look.animations { 0.125 } else { 0. }, Ease::Soft, d.ui.now);
    }
    // Preserve pointer alignment. A small ease-in/out pulse replaces the
    // abrupt size jump on each transition between text, links, and arrows.
    let t = d.ui.anims.get(key, d.ui.now).unwrap_or(1.);
    let size = d.settings.cursor_size * (1. - 0.24 * t * (1. - t));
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
        CursorKind::Forbidden => (if accent { Icon::CNoA } else { Icon::CNo }, Vec2::new(16., 16.)),
        CursorKind::ResizeH | CursorKind::ResizeV | CursorKind::ResizeDown | CursorKind::ResizeUp => unreachable!(),
        CursorKind::Busy => (if accent { Icon::CBusyA } else { Icon::CBusy }, Vec2::new(16.0, 16.0)),
    };
    let k = size / 32.0;
    let r = Rect::new(m.x - hot.x * k, m.y - hot.y * k, size, size);
    d.ui.layer(u32::MAX, Rect::ZERO);
    let theme = d.ui.theme;
    d.ui.p.icon(icon, r, theme.cursor_fill, &theme, 1.0);
}
