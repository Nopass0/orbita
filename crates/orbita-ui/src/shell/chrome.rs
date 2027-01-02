//! Хром оболочки: верхняя панель, док, лаунчер, центр управления, тосты,
//! иконки рабочего стола и курсор — по макетам `TopBar`, `Dock`,
//! `Launcher`, `Notifications`, `Selection`, `Cursors`.

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::{Desktop, Notice, Status, TOPBAR_H, panel, status_badge, win_key};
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
const MONTHS_EN: [&str;12] = ["Jan","Feb","Mar","Apr","May","Jun","Jul","Aug","Sep","Oct","Nov","Dec"];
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

/// Choose ink from the actual image below the caption, including user wallpapers.
pub(super) fn wallpaper_ink(ui: &crate::ui::Ui, r: Rect) -> (Color,Color) {
    let (light, _) = wallpaper_light(ui, r);
    caption_colors(light)
}

fn wallpaper_light(ui: &crate::ui::Ui, r: Rect) -> (bool, u8) {
    if let Some(image) = &ui.p.frame().bitmap_background {
        let (mean, range) = image.label_luma(ui.screen(), r);
        (mean > 148, range)
    } else {
        (ui.theme.mode == ThemeMode::Light, 0)
    }
}

fn caption_colors(light: bool) -> (Color, Color) {
    if light {
        (Color::rgb_hex(0x061736), Color::hex(0xFFFFFF88))
    } else {
        (Color::WHITE, Color::hex(0x000723C9))
    }
}

pub(super) fn wallpaper_label(ui: &mut crate::ui::Ui, r: Rect, style: &crate::tokens::TextStyle, value: &str) {
    let (light, range) = wallpaper_light(ui, r);
    label_on(ui, r, style, value, light, range);
}

pub(super) fn uniform_label(ui: &mut crate::ui::Ui, r: Rect, style: &crate::tokens::TextStyle, value: &str, light: bool) {
    // Keep one ink across the grid. Give glyphs a local keyline if the
    // opposite end of a diagonal wallpaper is too dark for that ink.
    let (sample,range) = wallpaper_light(ui,r);
    label_on(ui,r,style,value,light,if sample != light { 255 } else { range });
}

fn label_on(ui: &mut crate::ui::Ui, r: Rect, style: &crate::tokens::TextStyle, value: &str, light: bool, range: u8) {
    let (foreground, shadow) = caption_colors(light);
    // A thin outline only when a sharp wallpaper edge crosses the caption.
    if range >= 68 {
        for (x, y) in [(-1., 0.), (0., -1.), (1., 0.)] {
            ui.p.text_in(r.translate(Vec2::new(x, y)), style, value, shadow.fade(0.78), 0.5);
        }
    }
    ui.p.text_in(r.translate(Vec2::new(0., 1.)), style, value, shadow, 0.5);
    ui.p.text_in(r, style, value, foreground, 0.5);
}

/// Иконки рабочего стола со скруглённым выделением и рамкой-маркизой.
pub fn desktop_icons(d: &mut Desktop) {
    let t = d.ui.theme;
    let screen = d.ui.primary_screen();
    use crate::apps::explorer::{self, actions::{Target,Action,script_command},tags};
    use crate::apps::Request;
    use crate::system::parent_path;
    let menu = id("desktop-file");
    let style = d.skin.style;
    let size = style.desktop_icon;
    let width = (size + 36.).max(82.);
    let home = d.desktop_drop_dir();
    if d.ui.input.pressed(Key::F(5)) { d.refresh_icons(); }
    let (rows, capacity) = d.grid();
    if d.icon_positions.values().any(|&slot| slot >= capacity) { d.icon_positions.clear(); }
    if d.design.icons && !matches!(style.desktop_files, super::skin::DesktopFiles::Hidden) { d.ui.drop_folder(screen, home, None); }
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
        let rid = id2(id("dicon"), id(&d.icons[i].path));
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
                let source = &d.icons[i];
                let parent = parent_path(&source.path);
                let names = d.icons.iter().filter(|item| item.selected && parent_path(&item.path) == parent)
                    .map(|item| item.name.clone()).collect();
                let photo = d.desktop_files.previews.get(i);
                d.ui.files.arm(d.ui.mouse, None, &parent, names, (&source.name, source.icon, photo));
            }
        }
        if resp.right_clicked {
            let icon = &d.icons[i];
            let target = Target::entry(icon.path.clone(), &crate::system::DirEntry {
                name: icon.name.clone(), is_dir:icon.is_dir, size:0,
            }, d.sys.nearby().is_some_and(|l| l.status().online), d.ui.has_file_recipients());
            d.file_tags = tags::Tags::load(&mut *d.sys);
            d.ui.open_popup(menu, d.ui.mouse, 254., target.items_in(&d.file_tags,d.settings.language));
            d.file_menu = Some(target);
        }
        let sel = d.icons[i].selected;
        let h = d.ui.hover_t(rid, resp.hovered);
        let s = d.ui.anim(id2(rid, 1), if sel { 1.0 } else { 0.0 }, motion::FAST, Ease::Soft);
        // Use the same thin refracting rim as the dock. Keep the layout,
        // the marquee and the double-click target anchored to the cell.
        let k = s + h * (1. - s) * 0.44;
        if k > 0.01 {
            let corner = radius::XL;
            let card = r.inset((1. - k) * 1.8);
            if s > 0.01 {
                d.ui.p.shadow(card, corner, Shadow::new(0., 6., 18., -7., Color::hex(0x00081c4a).fade(s)));
            }
            let depth = d.ui.app_icons.depth * k;
            let fill = t.glass_fill_strong.mix(t.glass_fill_accent, s).fade(k);
            let light = Color::WHITE.with_alpha(fill.a);
            d.ui.p.lens(card, corner, [fill.mix(light, 0.15 * depth), fill], depth);
            if s > 0.01 {
                d.ui.p.rect_ex(card, Radii::all(corner), Paint::Solid(Color::TRANSPARENT), 1., t.accent_line.fade(s));
            }
        }
        let original = Rect::new(r.center().x-size*0.5, r.y + 10.0, size, size);
        let raised = original.inset(-0.022 * size * h);
        let icon_r = crate::apps::icon_pack::pressed(&mut d.ui, rid, raised, resp.down);
        if let Some(photo) = d.desktop_files.previews.get(i) {
            d.ui.p.bitmap_card(icon_r,10.,t.surface_sunken,||Some(photo.clone()));
        } else {
            let file=&d.icons[i];
            crate::apps::icon_pack::documents::file(&mut d.ui,&file.name,file.is_dir,icon_r,t.ink);
        }
        let name = d.ui.p.ellipsize(&text::LABEL_13, &d.icons[i].name, width-4.);
        let nw = math::min(d.ui.p.measure(&text::LABEL_13, &name) + 14.0, width+6.);
        let nr = Rect::new(r.center().x - nw * 0.5, original.bottom() + 4.0, nw, 20.0);
        if s < 0.999 {
            d.ui.p.push_opacity(1. - s);
            if d.design.workspace {
                d.ui.p.rect(nr,6.,Paint::Solid(d.design.label_background));
                d.ui.p.text_in(nr,&text::LABEL_13,&name,d.design.label_ink,0.5);
            } else {wallpaper_label(&mut d.ui,nr,&text::LABEL_13,&name);}
            d.ui.p.pop_opacity();
        }
        if s > 0.001 {
            d.ui.p.rect(nr, 6., Paint::Solid(t.accent.fade(s)));
            d.ui.p.text_in(nr, &text::LABEL_13, &name, t.on_accent.fade(s), 0.5);
        }
    }
    #[cfg(feature = "test-kit")]
    if d.design.icons && style.desktop_files != super::skin::DesktopFiles::Hidden {
        super::hardware_shortcut::paint(d,rows,capacity);
    }
    if let Some((index, child)) = d.ui.take_popup_path(menu) {
        if let Some(target) = d.file_menu.take() {
            if let Some(path) = target.path() {
                let directory = matches!(target,Target::Directory(_));
                match target.select(index, child) {
                    Some(Action::OpenIn(app)) => { d.open(app, Some(path)); }
                    Some(Action::Open) => open=Some((path.into(),directory)),
                    Some(Action::ShareWithApp) => d.requests.push(Request::ShareWithApp(path.into())),
                    Some(Action::Share) => d.requests.push(Request::Nearby(Some(path.into()))),
                    Some(Action::InstallIcon) => d.requests.push(Request::InstallIcon(path.into())),
                    Some(Action::Wallpaper) => d.requests.push(Request::Wallpaper(path.into())),
                    Some(Action::Terminal) => { d.open(AppKind::Terminal,Some(path)); }
                    Some(Action::Copy) => { let _ = d.ui.clipboard.set_text(path); }
                    Some(Action::Run) => if let Some(line) = script_command(path) {
                        d.requests.push(Request::RunInTerminal {cwd:parent_path(path),line});
                    }
                    Some(Action::Tag(tag)) => {
                        if let Some(text) = tags::Tags::load(&mut *d.sys).toggle_serialized(tag,path) {
                            if let Err(e) = d.sys.write_file(tags::FILE,text.as_bytes()) {
                                d.notify(Notice::new("Метки",&e,Status::Danger));
                            } else {
                                d.requests.push(Request::RefreshTags);
                            }
                        } else {
                            d.notify(Notice::new("Метки","Проверьте файл меток и путь",Status::Danger));
                        }
                    }
                    Some(Action::Delete) => match d.sys.remove(path) {
                        Ok(()) => d.desktop_files.refresh(&mut *d.sys,&mut d.icons,style.desktop_files),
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
        } else {
            explorer::open_document(path, &mut d.requests);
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
        let l=d.settings.language;
        let items = alloc::vec![
            MenuItem::new(l.text("Открыть терминал","Open Terminal"), Some(Icon::ITerminal)).kbd("Ctrl Alt T"),
            MenuItem::new(l.text("Папка рабочего стола","Desktop folder"), Some(Icon::IFolder)),
            MenuItem::new(l.text("Новая папка","New folder"), Some(Icon::IPlus)),
            MenuItem::sep(),
            MenuItem::new(l.text("Обои и оформление","Wallpaper and style"), Some(Icon::IPalette)),
            MenuItem::new(l.text("Сменить тему","Switch theme"), Some(Icon::IDisplay)),
            MenuItem::new(l.text("Изменить макет","Edit layout"), Some(Icon::IPencil)),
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
                let path=super::desktop_files::FOLDER;
                if let Err(e)=d.sys.mkdir(path) {
                    d.notify(Notice::new("Ошибка",&e,Status::Danger));
                } else {
                    d.open(AppKind::Files, Some(path));
                }
            }
            2 => {
                let lang=d.settings.language;
                match d.desktop_files.create_folder(&mut *d.sys,lang.text("Новая папка","New folder")) {
                    Ok(path) => d.notify(Notice::new(lang.text("Папка создана","Folder created"), &path, Status::Success)),
                    Err(e) => d.notify(Notice::new(lang.text("Ошибка","Error"), &e, Status::Danger)),
                }
            }
            6 => d.requests.push(Request::ShellDesign(crate::apps::ShellDesign::Edit)),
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
    let m = super::window_controls::motion(&mut d.ui, key, resp, on, d.design.panel_duration);
    if m.hover > 0.001 {
        let t = d.ui.theme;
        let tint = t.accent_soft.mix(t.accent_line, m.press * 0.12);
        d.ui.p.rect(r.inset(1.5 * m.press), radius::SM, Paint::Solid(tint.fade(m.hover)));
    }
    resp
}

pub(crate) fn panel_tint(theme: &crate::tokens::Theme) -> Color {
    theme.surface_base.with_alpha(if theme.mode == ThemeMode::Dark { 0.70 } else { 0.86 })
}

/// Верхняя или нижняя панель оболочки.
pub fn topbar(d: &mut Desktop, panel_window: Option<u64>) {
    let screen = d.ui.primary_screen();
    let t = d.ui.theme;
    let bottom = d.settings.bottom;
    let height=d.design.panel_height;
    let bar = Rect::new(screen.x, if bottom { screen.bottom() - height } else { screen.y }, screen.w, height);
    d.ui.layer(10_000, bar);
    let k = d.ui.anim(id("topbar-in"), 1.0, 0.6, Ease::Soft);
    let fi = d.focused_index();
    let owner = fi.filter(|&i| panel_window == Some(d.windows[i].id));
    let attached = owner.is_some();
    let style = GlassStyle {
        blur: if attached { 0. } else { blur::LG * d.ui.look.blur },
        saturate: 1.12,
        fill: if attached {d.design.panel_surface.color(&t)}
            else {t.surface_base.with_alpha(if bottom { d.skin.style.panel_opacity.max(0.79) } else { d.skin.style.panel_opacity })},
        border: Color::TRANSPARENT,
        highlight: Color::TRANSPARENT,
        noise: if d.ui.look.noise { 0.014 } else { 0.0 },
    };
    d.ui.p.push_opacity(k);
    d.ui.p.glass(bar, 0.0, &style, &[]);
    d.ui.p.rect(Rect::new(screen.x, if bottom { bar.y } else { bar.bottom() - 1.0 }, screen.w, 1.0), 0.0, Paint::Solid(t.stroke_subtle));

    let cy = bar.center().y - 15.;
    let language = d.settings.language;
    let mut lx = screen.x + 12.;
    let mut rx = screen.right() - 12.;
    if let Some(i) = owner {
        let wid = d.windows[i].id;
        let gap = if d.skin.style.dots {25.} else {38.};
        let width = d.skin.window.len() as f32 * gap;
        let (slot, separator) = if d.skin.style.left {
            let x = lx;
            lx += width + 16.;
            (x, lx - 8.)
        } else {
            rx -= width + 16.;
            (rx + 16., rx + 8.)
        };
        if let Some(action) = super::window_controls::group(&mut d.ui, d.design.controls,win_key(wid,20),&d.skin.window,
            Rect::new(slot,cy,gap,30.),d.skin.style.dots,true) {
            match action {
                0 => d.set_minimized(wid,true),
                1 => d.toggle_maximize(wid),
                _ => d.close(wid),
            }
        }
        d.ui.p.rect(Rect::new(separator,cy+6.,1.,18.),0.,Paint::Solid(t.stroke_default));
    }

    // Read from the right, leaving the order in layout.html left-to-right.
    let tray_w = if screen.w < 850. {34.} else {48.};
    for i in (0..d.skin.panel.len()).rev() {
        let action = d.skin.panel[i];
        if (action==1 && !d.design.show_network) || (action==2 && !d.design.show_volume) {continue;}
        if action >= 5 {
            super::indicators::tray(d, action, &mut rx, cy, lx + 123.);
            continue;
        }
        if rx < lx + 70. + tray_w { continue; }
        rx -= tray_w;
        let r = Rect::new(rx+2.,cy,tray_w-4.,30.);
        if action == 0 {
            layout_switch(d,r,bar,bottom);
            continue;
        }
        let (glyph,title) = match action {
            1 => (Icon::IGlobe, language.text("Сеть","Network")),
            2 => (Icon::IVolume, language.text("Звук","Sound")),
            3 => (Icon::ITune, language.text("Центр управления","Control Center")),
            _ => (Icon::IBell, language.text("Уведомления","Notifications")),
        };
        let response = chip(d, id2(id("tray-button"),action as u64),r, action == 4 && d.center_open);
        if response.clicked {
            match action {
                1 => { d.open(AppKind::Settings,Some("network")); }
                2 => { d.open(AppKind::Settings,Some("sound")); }
                _ => { d.center_open = !d.center_open; d.launcher.open = false; d.calendar = false; }
            }
        }
        if response.hovered { d.ui.show_tooltip(title,r); }
        let muted = (action == 2 && !d.settings.output_enabled()) || (action == 4 && d.settings.dnd);
        let icon = r.center_box(18.,18.);
        d.ui.icon(glyph,icon,if muted {t.ink_muted} else {t.ink});
        if muted {
            d.ui.p.rect(Rect::new(icon.x+3.,icon.bottom()+1.,12.,2.),1.,Paint::Solid(t.ink_muted));
        }
        if action == 4 && !d.notices.is_empty() && !d.settings.dnd {
            d.ui.p.rect_ex(Rect::new(icon.right()-5.,icon.y-2.,8.,8.),Radii::all(4.),Paint::Solid(t.accent_line),1.,t.surface_base);
        }
    }
    if d.design.show_activity && d.settings.show_fps && rx > lx+328. {
        let fps = format!("{:>4.0} FPS",d.stats.fps);
        let w = d.ui.p.measure(&text::MONO_SM,&fps)+24.;
        rx -= w;
        let r = Rect::new(rx,cy,w,30.);
        if chip(d,id("tb-fps"),r,false).clicked { d.open(AppKind::Monitor,None); }
        d.ui.p.text_in(r,&text::MONO_SM,&fps,t.accent_text,0.5);
    }
    let rtc = panel_clock(d).map(|c| d.settings.local_clock(c));
    let clock = match rtc {
        Some(c) if bottom || screen.w < 870. => format!("{:02}:{:02}",c.hour,c.minute),
        Some(c) if language == orbita_abi::appearance::Language::English =>
            format!("{} {}  {:02}:{:02}",MONTHS_EN[c.month.clamp(1,12) as usize-1],c.day,c.hour,c.minute),
        _ => clock_text(rtc,d.stats.uptime),
    };
    let cw = d.ui.p.measure(&text::LABEL_MD,&clock)+18.;
    let clock_x = if bottom { rx-cw } else { (screen.x+(screen.w-cw)*0.5).min(rx-cw) };
    if clock_x >= lx+103. && (bottom || !d.ui.root_active()) {
        let cr = Rect::new(clock_x,cy,cw,30.);
        if chip(d,id("tb-clock"),cr,d.calendar).clicked {
            d.calendar = rtc.is_some() && !d.calendar;
            d.center_open = false;
        }
        d.ui.p.text_in(cr,&text::LABEL_MD,&clock,t.ink,0.5);
        rx = cr.x-4.;
    }

    if bottom {
        let kinds = d.dock.entries(&d.windows);
        let step = ((rx-screen.x) / kinds.len() as f32).clamp(19.,46.);
        let width = step * kinds.len() as f32;
        let start = (screen.x + (screen.w - width) * 0.5).min(rx-width).max(screen.x);
        for (i,entry) in kinds.iter().copied().enumerate() {
            let kind = entry.kind;
            let x = start + step * i as f32;
            if x + step > rx+1. { break; }
            let bounds = Rect::new(x,cy-2.,step-2.,34.);
            let active = fi.is_some_and(|i| entry.owns(&d.windows[i]));
            let key = entry.key(id("task"));
            let resp = chip(d,key,bounds,active);
            let side = (step - 5.).min(29.);
            entry.paint(d, bounds.center_box(side,side), None);
            let recent = d.windows.iter().rev().find(|w| entry.owns(w)).map(|w|w.id);
            if recent.is_some() {
                let focus = d.ui.anim(id2(key, 3), if active { 1. } else { 0. }, d.design.panel_duration, Ease::Out);
                let w = 6. + 10. * focus;
                d.ui.p.rect(Rect::new(bounds.center().x-w*0.5,bar.bottom()-3.,w,3.),1.5,
                    Paint::Solid(t.ink_muted.mix(t.accent_line, focus)));
            }
            if resp.hovered {
                if recent.is_some() && d.design.dock_preview {
                    super::dock::hover(d, entry);
                } else {
                    d.ui.show_tooltip(d.ui.locale.clone().app(kind,language),bounds);
                }
            }
            if resp.clicked { super::dock::open_or_toggle(d,entry); }
            if resp.right_clicked { super::dock::launch_menu(d,kind,recent,key); }
        }
        let track = Rect::new(start - 14., bar.y, width + 28., bar.h);
        super::dock::thumbnails(d, track, screen, &kinds, step, 0.);
    } else {
    let mut x = lx;
    let logo_r = Rect::new(x, cy, 34., 30.);
    if chip(d, id("tb-logo"), logo_r, d.launcher.open).clicked { d.toggle_launcher(); }
    super::logo::draw(&mut d.ui.p,logo_r.center(),28.,&t,-0.45,0.);
    x += 36.;
    let locale = d.ui.locale.clone();
    let app_name = fi.map(|i| locale.app(d.windows[i].app.kind(), language))
        .unwrap_or_else(|| locale.section("desktop", language.text("Рабочий стол", "Desktop")));
    let st_app = crate::tokens::TextStyle { face: crate::gfx::text::Face::Sans700, size: 14.0, line: 20.0, tracking: 0.1 };
    let app_name = d.ui.p.ellipsize(&st_app,app_name,(rx-x-20.).clamp(0.,176.));
    let app_name = app_name.as_str();
    let w = (d.ui.p.measure(&st_app, app_name) + 20.0).min(196.);
    let r = Rect::new(x, cy, w, 30.0);
    if chip(d, id("tb-app"), r, d.ui.popup_open_for(panel::key(5))).clicked {
        panel::open(d, None, Vec2::new(r.x, bar.bottom() + 4.));
    }
    d.ui.p.text_in(r, &st_app, app_name, t.ink, 0.5);
    x += w + 2.0;
    let owner = fi.map(|i| d.windows[i].id).unwrap_or_default();
    if d.design.workspace {
        for index in 0..d.design.menus.len() {
            let m=&d.design.menus[index];
            if !m.visible(d) {continue;}
            let name=m.title(language);
            let w=d.ui.p.measure(&text::LABEL_MD,name)+2.*d.design.menu_padding;
            let r=Rect::new(x,cy,w,30.);
            if r.right()>rx {break;}
            let key=panel::key(index);
            let on=d.ui.popup_open_for(key);
            d.ui.p.text_in(r,&text::LABEL_MD,name,t.ink,0.5);
            if chip(d,key,r,on).clicked {panel::open(d,Some(index),Vec2::new(x,bar.bottom()+4.));}
            x+=w+2.;
        }
    } else {
    let menu_names = [language.text("Файл", "File"), language.text("Правка", "Edit"), language.text("Вид", "View")];
    for (mi, name) in menu_names.iter().enumerate() {
        if mi == 1 && fi.is_none_or(|i| d.windows[i].app.edit_keys().is_empty()) {continue;}
        let w = d.ui.p.measure(&text::LABEL_MD, name) + 20.0;
        let r = Rect::new(x, cy, w, 30.0);
        if r.right() > rx { break; }
        let key = id2(id2(id("tb-menu"), owner), mi as u64);
        let open = d.ui.popup_open_for(key);
        let resp = chip(d, key, r, open);
        let name = d.design.menus.get(mi).map_or(*name, |m| m.title(language));
        d.ui.p.text_in(r, &text::LABEL_MD, name, t.ink, 0.5);
        if resp.clicked {
            let items = if let Some(i) = fi {
                d.windows[i].app.menu_items(mi, language)
            } else if mi==2 {
                alloc::vec![
                    MenuItem::new(language.text("Оформление…", "Appearance…"),Some(Icon::IPalette)),
                    MenuItem::new(language.text("Рабочий стол…", "Desktop…"),Some(Icon::ITune)),
                ]
            } else {
                alloc::vec![
                    MenuItem::new(language.text("Терминал","Terminal"),Some(Icon::ITerminal)),
                    MenuItem::new(language.text("Проводник","Files"),Some(Icon::IFolder)),
                    MenuItem::new(language.text("Настройки","Settings"),Some(Icon::ITune)),
                ]
            };
            d.ui.open_popup(key, Vec2::new(r.x, bar.bottom() + 4.0), 256.0, items);
        }
        if let Some(choice) = d.ui.take_popup_result(key) {
            topbar_menu_action(d, mi, choice, fi.is_some());
        }
        x += w + 2.0;
    }
    }
    }
    d.ui.p.pop_opacity();
}

fn layout_switch(d: &mut Desktop, layout_rect: Rect, bar: Rect, bottom: bool) {
    let t = d.ui.theme;
    let language = d.settings.language;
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
}

pub(super) fn month_days(year: i32, month: u8) -> u8 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28, 4 | 6 | 9 | 11 => 30, _ => 31,
    }
}

// RTC is UTC. The allowed offsets cross at most one day boundary.
pub(super) fn localized_date(c: WallClock, language: orbita_abi::appearance::Language) -> String {
    let i = (c.weekday % 7) as usize;
    let m = (c.month.clamp(1,12)-1) as usize;
    if language == orbita_abi::appearance::Language::English {
        let weekdays = ["Monday","Tuesday","Wednesday","Thursday","Friday","Saturday","Sunday"];
        let months = ["January","February","March","April","May","June","July","August","September","October","November","December"];
        format!("{}, {} {}",weekdays[i],months[m],c.day)
    } else {
        let weekdays = ["Понедельник","Вторник","Среда","Четверг","Пятница","Суббота","Воскресенье"];
        let months = ["января","февраля","марта","апреля","мая","июня","июля","августа","сентября","октября","ноября","декабря"];
        format!("{}, {} {}",weekdays[i],c.day,months[m])
    }
}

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
    let Some(c) = panel_clock(d) else { return };
    let offset = d.settings.offset_at(c);
    let c = local_time(c, offset);
    let screen = d.ui.primary_screen();
    let r = Rect::new(screen.x+if d.settings.bottom { (screen.w - 322.).max(2.) } else { screen.w*0.5 - 154. }, screen.y+if d.settings.bottom { screen.h - 354. } else { 50. }, 308., 304.);
    if d.ui.left_pressed() && !r.contains(d.ui.mouse) { d.calendar = false; return; }
    d.ui.layer(60000, r);
    let t = d.ui.theme;
    let style = d.ui.menu_style();
    let shadows = d.ui.menu_shadow();
    d.ui.p.glass(r, 20., &style, &shadows);
    let title = format!("{:02}:{:02}:{:02}   UTC{}{:02}:{:02}", c.hour, c.minute, c.second,
        if offset < 0 { "−" } else { "+" }, offset.abs()/60, offset.abs()%60);
    d.ui.p.text_in(Rect::new(r.x,r.y+10.,r.w,32.),&text::TITLE_SM,&title,t.ink,0.5);
    let en = d.settings.language == orbita_abi::appearance::Language::English;
    let months = if en { MONTHS_EN } else { MONTHS };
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
        if menu==2 {
            d.open(AppKind::Settings,Some(if choice==0 {"appearance"}else{"desktop"}));
            return;
        }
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
        (1, index) => {
            if let Some(i)=d.focused_index() {
                let win=&d.windows[i];
                if let Some(&ch)=win.app.edit_keys().get(index) {
                    d.menu_key=Some((win.id,ch));
                    d.ui.anims.mark_active();
                }
            }
        }
        (2, 4) => {
            if let Some(i)=d.focused_index() {
                let kind=d.windows[i].app.kind();
                if kind==AppKind::Settings {
                    d.settings_design(crate::apps::ShellDesign::Edit);
                }else{
                    d.app_design(kind,crate::apps::ShellDesign::Edit);
                }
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

#[derive(Clone, Copy)]
pub(super) struct LaunchEntry {
    title: &'static str,
    pub(super) kind: AppKind,
    pub(super) arg: Option<&'static str>,
    glyph: Icon,
}

impl LaunchEntry {
    /// Section links remain searchable without filling the application grid.
    fn in_grid(&self, compact: bool) -> bool {
        !compact || self.kind != AppKind::Settings || self.arg.is_none()
    }
    fn matches(&self, q: &str, compact: bool, language: orbita_abi::appearance::Language, locale: &super::locale::Locale) -> bool {
        if q.is_empty() { return self.in_grid(compact); }
        #[cfg(feature = "test-kit")]
        if self.kind == AppKind::Hardware && ["hardware","devices","диагностика","устройства","оборудование","usb","pci","gpu"].iter().any(|word|word.contains(q)) {
            return true;
        }
        self.key().contains(q) || self.arg.is_none() && self.kind.media_alias(q) ||
            self.localized(language, locale).to_lowercase().contains(q) ||
            self.title.to_lowercase().contains(q)
    }

    pub(super) fn key(&self) -> &'static str {
        match self.arg {
            Some("/home/user/Загрузки") => "downloads",
            Some(section) => section,
            None => self.kind.key(),
        }
    }

    /// Localize a launcher shortcut without changing its stable destination.
    pub(super) fn localized<'a>(&self, language: orbita_abi::appearance::Language, locale: &'a super::locale::Locale) -> &'a str {
        let english = match self.arg {
            Some("/home/user/Загрузки") => "Downloads",
            Some("network") => "Network",
            Some("camera") => "Camera",
            Some("contacts") => "Contacts",
            Some("office") => "Office",
            Some("paint") => "Paint",
            Some("telegram") => "Telegram",
            Some("desktop") => "Desktop",
            Some("sound") => "Sound",
            Some("display") => "Display",
            Some("appearance") => "Appearance",
            Some("security") => "Security",
            _ => self.kind.title_in(orbita_abi::appearance::Language::English),
        };
        let base = language.text(self.title, english);
        match self.arg {
            Some("/home/user/Загрузки") => locale.get("launcher.downloads", base),
            Some("camera") => locale.get("launcher.camera", base),
            Some("contacts") => locale.get("launcher.contacts", base),
            Some("office") => locale.get("launcher.office", base),
            Some("paint") => locale.get("launcher.paint", base),
            Some("telegram") => locale.get("launcher.telegram", base),
            Some(section) => locale.section(section, base),
            None => locale.app(self.kind, language),
        }
    }
}

pub(super) const LAUNCH: [LaunchEntry; 24 + cfg!(feature = "test-kit") as usize] = [
    LaunchEntry { title: "Orbita", kind: AppKind::About, arg: None, glyph: Icon::IOrbit },
    LaunchEntry { title: "Проводник", kind: AppKind::Files, arg: None, glyph: Icon::IFolder },
    LaunchEntry { title: "Терминал", kind: AppKind::Terminal, arg: None, glyph: Icon::ITerminal },
    LaunchEntry { title: "Монитор", kind: AppKind::Monitor, arg: None, glyph: Icon::IDisplay },
    LaunchEntry { title: "Настройки", kind: AppKind::Settings, arg: None, glyph: Icon::ITune },
    LaunchEntry { title: "Редактор", kind: AppKind::Editor, arg: None, glyph: Icon::ICode },
    LaunchEntry { title: "Калькулятор", kind: AppKind::Calculator, arg: None, glyph: Icon::IPlus },
    LaunchEntry { title: "Браузер", kind: AppKind::Browser, arg: None, glyph: Icon::IGlobe },
    LaunchEntry { title: "Медиа", kind: AppKind::Photos, arg: None, glyph: Icon::IImage },
    LaunchEntry { title: "Видео", kind: AppKind::Video, arg: None, glyph: Icon::IDisplay },
    LaunchEntry { title: "Приложения", kind: AppKind::Packages, arg: None, glyph: Icon::IArchive },
    LaunchEntry { title: "Загрузки", kind: AppKind::Files, arg: Some("/home/user/Загрузки"), glyph: Icon::IDownload },
    LaunchEntry { title: "Сеть", kind: AppKind::Settings, arg: Some("network"), glyph: Icon::IWifi },
    LaunchEntry { title: "Экран", kind: AppKind::Settings, arg: Some("display"), glyph: Icon::IDisplay },
    LaunchEntry { title: "Оформление", kind: AppKind::Settings, arg: Some("appearance"), glyph: Icon::IPalette },
    LaunchEntry { title: "Рабочий стол", kind: AppKind::Settings, arg: Some("desktop"), glyph: Icon::IGrid },
    LaunchEntry { title: "Звук", kind: AppKind::Settings, arg: Some("sound"), glyph: Icon::IVolume },
    LaunchEntry { title: "Защита", kind: AppKind::Settings, arg: Some("security"), glyph: Icon::ILock },
    LaunchEntry { title: "Телефон", kind: AppKind::Phone, arg: None, glyph: Icon::IPhone },
    LaunchEntry { title: "Камера", kind: AppKind::Photos, arg: Some("camera"), glyph: Icon::ICamera },
    LaunchEntry { title: "Контакты", kind: AppKind::Phone, arg: Some("contacts"), glyph: Icon::IUser },
    LaunchEntry { title: "Рисование", kind: AppKind::Native, arg: Some("paint"), glyph: Icon::IPalette },
    LaunchEntry { title: "Офис", kind: AppKind::Native, arg: Some("office"), glyph: Icon::IFile },
    LaunchEntry { title: "Telegram", kind: AppKind::Native, arg: Some("telegram"), glyph: Icon::IPlane },
    #[cfg(feature = "test-kit")]
    LaunchEntry { title: "Устройства", kind: AppKind::Hardware, arg: None, glyph: Icon::ISpeed },
];

pub(super) fn launch_icon(d: &mut Desktop, e: &LaunchEntry, r: Rect, rest: f32) {
    use crate::apps::icon_pack;
    if e.arg.is_none() {
        icon_pack::animated(&mut d.ui, e.kind, r, rest);
    } else if !icon_pack::shortcut(&mut d.ui, e.key(), r, rest) {
        icon_pack::accent(&mut d.ui, r, e.glyph);
    }
}

/// Unit displacement remaining in the staggered cascade. Progress comes
/// from the sheet, so reversing the gesture needs no extra animation IDs.
fn entry_motion(progress: f32, row: usize, column: usize) -> f32 {
    let lag = row.min(4) as f32 * 0.071 + column.min(6) as f32 * 0.015;
    let u = ((progress - lag) / (1. - lag)).clamp(0., 1.);
    (1. - u) * (1. - u) * (1. - 2.28 * u)
}

/// The two layouts share their sheet, search, switch and clip. Collapse
/// the old cells before expanding the new ones so labels cannot cross.
fn layout_mix(progress: f32) -> (bool, f32) {
    let t = ((progress - 0.5).abs() * 2.).min(1.);
    (progress >= 0.5, t * (2. - t))
}

#[test]
fn launcher_hides_stock_settings_sections_until_search() {
    let l = orbita_abi::appearance::Language::Russian;
    let locale = super::locale::Locale::default();
    assert_eq!(LAUNCH.iter().filter(|app|app.kind==AppKind::Settings && app.matches("",true,l,&locale)).count(),1);
    for entry in LAUNCH.iter().filter(|app|app.kind==AppKind::Settings && app.arg.is_some()) {
        assert!(entry.matches(entry.key(),true,l,&locale));
        assert!(entry.matches("",false,l,&locale));
    }
    assert!(LAUNCH.iter().any(|e|e.matches("монитор",true,l,&locale)));
}

#[test]
fn launcher_cascade_reverses_and_changes_layout_between_frames() {
    assert_eq!(layout_mix(0.), (false, 1.));
    assert_eq!(layout_mix(0.5), (true, 0.));
    assert_eq!(layout_mix(1.), (true, 1.));
    assert!(entry_motion(0.24, 3, 2) > entry_motion(0.24, 0, 0));
    for (row, col) in [(0, 0), (1, 2), (5, 8), (usize::MAX, usize::MAX)] {
        assert_eq!(entry_motion(0., row, col), 1.);
        assert!(entry_motion(1., row, col).abs() < 0.0001);
        for ti in 0..=240 {
            let t = ti as f32 / 240.;
            assert!((-0.07..=1.).contains(&entry_motion(t, row, col)));
            assert!((layout_mix(t).1 - layout_mix(1. - t).1).abs() < 0.00001);
        }
    }
}

fn workspace_icon(ui: &mut crate::ui::Ui, e: &super::design::LaunchEntry, r: Rect) {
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
    if e.kind == AppKind::Calculator && e.glyph == e.kind.glyph() {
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

/// Floating app picker, sized for the current shell design and viewport.
pub fn launcher(d: &mut Desktop) {
    let mut style = d.skin.style;
    let workspace=d.design.workspace;
    if workspace {
        style.launcher_width=d.design.launcher_width;
        style.launcher_radius=d.design.launcher_radius;
    }
    let flow = style.desktop_flow && d.ui.look.animations;
    let duration = if flow { style.desktop_duration } else { motion::BASE + 0.06 };
    let k = d.ui.anim(id("launcher"), if d.launcher.open { 1.0 } else { 0.0 }, duration, Ease::Out);
    if k < 0.003 {
        return;
    }
    let screen = d.ui.primary_screen();
    let t = d.ui.theme;
    d.ui.layer(50_000, screen);
    d.ui.p.push_opacity(k);

    let dim = if t.mode == ThemeMode::Dark { Color::hex(0x03091765) } else { Color::hex(0x14274b33) };
    d.ui.p.rect(screen, 0., Paint::Solid(dim));
    let requested = d.settings.list_launcher;
    let mode = d.ui.anim(id("launcher-layout"), requested as u8 as f32,
        if flow { style.desktop_duration } else { 0. }, Ease::Soft);
    let (list, visibility) = layout_mix(mode);
    let locale = d.ui.locale.clone();
    let language = d.settings.language;
    let width = (screen.w - 28.).min(style.launcher_width).max(130.);
    let panel_w = math::lerp(width, width.min(728.), mode);
    let inset = if panel_w < 480. {14.} else {26.};
    let inner = panel_w - inset * 2.;
    let wide = width - inset * 2.;
    let grid_cols = ((wide / 108.) as usize).clamp(1,style.launcher_columns);
    let list_cols = if width.min(728.) - inset * 2. < 480. { 1 } else { 2 };
    let cols = if list { list_cols } else { grid_cols };
    let cell_w = inner / cols as f32;
    let top = if d.settings.bottom { 18. } else { TOPBAR_H + 12. };
    let foot = if d.settings.bottom { TOPBAR_H + 14. } else { f32::from(d.settings.dock_size)+46. };
    let max_h = (screen.h-top-foot).max(176.);
    d.prepare_android_menu();
    use crate::system::DesktopProgram;
    let registered = d.sys.desktop_program("telegram");
    let telegram = registered != DesktopProgram::Missing;
    let visible = |arg: Option<&str>| telegram || arg != Some("telegram");
    let total = if workspace {
        d.design.shortcuts.iter().filter(|s| visible(s.action.arg)).count()
    } else {
        d.skin.launcher.iter().filter(|&&i| visible(LAUNCH[i].arg)
            && LAUNCH[i].in_grid(d.skin.compact_launcher)).count() + d.android_menu.len()
    };
    let rows = total.div_ceil(grid_cols).max(1) as f32;
    let list_rows = total.div_ceil(list_cols) as f32;
    let tile = (style.launcher_icon * d.ui.app_icons.scale.unwrap_or(1.))
        .min(wide / grid_cols as f32 - 24.).min(((max_h-150.)/rows-58.).max(42.));
    let icon = if list { 38. } else { tile.min(cell_w - 24.) };
    let cell_h = if list { 62. } else { tile + 58. };
    let panel_h = math::lerp(max_h.min(150. + rows*(tile+58.)), max_h.min(150. + list_rows*62.), mode);
    let y = ((screen.h-panel_h)*0.5).min(screen.h-foot-panel_h).max(top);
    let panel = Rect::new(screen.x+(screen.w-panel_w)*0.5,screen.y+y,panel_w,panel_h);
    let travel = if flow { entry_motion(k, 0, 0) } else { 1. - k };
    d.ui.p.push_transform(panel.center(), 1. - 0.054 * travel, Vec2::new(0., 28. * travel));
    let mut surface = d.ui.menu_style();
    surface.fill = t.surface_base.with_alpha(style.launcher_opacity);
    let shadows = d.ui.menu_shadow();
    d.ui.sheet(panel,style.launcher_radius,&surface,&shadows);
    let sr = Rect::new(panel.x+inset, panel.y+inset, inner, 46.);
    let sid = id("launcher-search");
    let mut search = core::mem::take(&mut d.launcher.search);
    if d.launcher.open { d.ui.focus = Some(sid); }
    let resp = d.ui.text_field(sid, sr, &mut search,
        locale.get("launcher.search",language.text("Найти приложение", "Search apps")), Some(Icon::ISearch));
    if search.text.is_empty() && sr.w > 350. {
        let hint = Rect::new(sr.right()-59.,sr.y+10.,42.,26.);
        d.ui.p.rect_ex(hint,Radii::all(7.),Paint::Solid(t.surface_base),1.,t.stroke_subtle);
        d.ui.p.text_in(hint,&text::LABEL_SM,"Esc",t.ink_muted,0.5);
    }
    let q = search.text.to_lowercase();
    d.launcher.search = search;
    let head = Rect::new(sr.x+8.,sr.bottom()+10.,(inner-104.).max(1.),40.);
    let title = if q.is_empty() { locale.get("launcher.title",language.text("Приложения","Applications")) }
        else { language.text("Результаты", "Results") };
    let switch = Rect::new(sr.right()-87.,head.y+2.,86.,36.);
    if d.ui.controls.liquid {
        let mut selected = requested as usize;
        if d.ui.icon_segments(id("launcher-view"), switch, &[Icon::IGrid, Icon::IList], &mut selected) && d.launcher.open {
            d.settings.list_launcher = selected == 1;
            d.launcher.scroll = 0.;
            d.launcher.selected = 0;
        }
    } else {
        d.ui.p.rect(switch,radius::PILL,Paint::Solid(t.surface_sunken.percent(0.72)));
        let slide = d.ui.anim(id("launcher-variant"),if requested {1.} else {0.},motion::FAST,Ease::Soft);
        let thumb = Rect::new(switch.x+3.+40.*slide,switch.y+3.,40.,30.);
        d.ui.p.rect_ex(thumb,Radii::all(15.),Paint::Solid(t.surface_raised),1.,t.stroke_subtle);
        for (i,glyph) in [Icon::IGrid,Icon::IList].into_iter().enumerate() {
            let r = Rect::new(switch.x+3.+40.*i as f32,switch.y+3.,40.,30.);
            let response = d.ui.interact(id2(id("launcher-view"),i as u64),r);
            if response.clicked {
                d.settings.list_launcher = i == 1;
                d.launcher.scroll = 0.;
                d.launcher.selected = 0;
            }
            d.ui.icon(glyph,r.center_box(17.,17.),if (i==1)==requested { t.accent_text } else { t.ink_muted });
            if response.hovered { d.ui.cursor = CursorKind::Hand; }
        }
    }
    let gx = panel.x+inset+4.;
    let gy = head.bottom()+8.;
    let viewport = Rect::new(panel.x+8., gy, panel.w-16., (panel.bottom()-gy-16.).max(1.));
    let mut launched = None;
    let mut entries = [0usize; super::android_menu::CAPACITY];
    let mut shown = 0;
    if workspace {
        for (index,shortcut) in d.design.shortcuts.iter().enumerate() {
            if visible(shortcut.action.arg) && shortcut.matches(&q) {
                entries[shown]=index;
                shown+=1;
            }
        }
    } else {
    for &i in &d.skin.launcher {
        let e = &LAUNCH[i];
        if visible(e.arg) && e.matches(&q, d.skin.compact_launcher, language, &locale) {
            entries[shown] = i;
            shown += 1;
        }
    }
    d.android_menu.append(&mut entries, &mut shown, &q);
    }
    // A translated label or an APK called Telegram cannot opt in on behalf
    // of another app. Only the single registered result has this action.
    let mut online = false;
    let mut caption = head;
    if registered == DesktopProgram::Ready && q == "telegram" && shown == 1
        && (if workspace {
            let action = d.design.shortcuts[entries[0]].action;
            (action.kind, action.arg) == (AppKind::Native, Some("telegram"))
        } else {
            LAUNCH.get(entries[0]).is_some_and(|e|
                (e.kind, e.arg) == (AppKind::Native, Some("telegram")))
        })
        && head.w >= 196.
    {
        use crate::ui::{ButtonKind, ButtonSize};
        let w = d.design.online_width.min(head.w);
        let r = Rect::new(head.right()-w-8., head.y+2., w, 36.);
        caption.w = (r.x - head.x - 12.).max(0.);
        let button = d.ui.button(id("launcher-telegram-network"), r,
            language.text("Открыть с сетью", "Open with network"),
            ButtonKind::Neutral, ButtonSize::Md, Some(Icon::IGlobe));
        if button.hovered {
            d.ui.show_tooltip(language.text(
                "На один запуск · исходящий TCP 80, 443, 5222",
                "Once · outbound TCP 80, 443, 5222"), r);
        }
        online = button.clicked && !resp.clicked && d.launcher.open && k >= 0.99
            && list == requested && visibility >= 0.99;
        if online { launched = Some(entries[0]); }
    }
    if caption.w >= 60. {
        let title = d.ui.p.ellipsize(&text::TITLE_MD,title,caption.w);
        d.ui.p.text_in(caption,&text::TITLE_MD,&title,t.ink,0.);
    }
    let l = &mut d.launcher;
    if l.query != q {
        l.navigated = !q.is_empty();
        l.query = q;
        l.selected = 0;
        l.scroll = 0.;
    }
    let last = shown.saturating_sub(1);
    l.selected = l.selected.min(last);
    if l.open && shown > 0 {
        use crate::input::Key;
        for event in d.ui.input.keys.iter().filter(|e| e.down) {
            let page = ((viewport.h / cell_h) as usize).max(1)*cols;
            l.selected = match event.key {
                Key::PageDown => (l.selected+page).min(last),
                Key::PageUp => l.selected.saturating_sub(page),
                Key::Up => l.selected.saturating_sub(cols),
                Key::Down => (l.selected+cols).min(last),
                Key::Left if l.query.is_empty() => l.selected.saturating_sub(1),
                Key::Right if l.query.is_empty() => (l.selected+1).min(last),
                Key::Tab if event.mods.shift => (l.selected+last)%shown,
                Key::Tab => (l.selected+1)%shown,
                _ => continue,
            };
            l.navigated = true;
            let top = (l.selected / cols) as f32 * cell_h;
            l.scroll = l.scroll.min(top).max(top+cell_h-viewport.h);
        }
        if resp.clicked {
            launched = Some(entries[l.selected]);
        }
    }
    let offset = d.ui.scroll(id("launcher-scroll"), viewport, shown.div_ceil(cols) as f32 * cell_h, &mut l.scroll);
    d.launcher_scroll=l.scroll;
    d.ui.push_clip(viewport, 0.);
    d.ui.p.push_opacity(visibility);
    for (position,&i) in entries[..shown].iter().enumerate() {
        let entry=if workspace {Some(&d.design.shortcuts[i])}else{None};
        let col = position % cols;
        let row = position / cols;
        let cell = Rect::new(gx + col as f32 * cell_w, gy + row as f32 * cell_h - offset, cell_w - 8.0, cell_h - 8.0);
        if cell.intersect(&viewport).is_empty() { continue; }
        let key = d.android_menu.key(id("launch"), i);
        let r = if d.launcher.open && list == requested && visibility > 0.50 {
            d.ui.interact(key, cell)
        } else { Default::default() };
        let selected = d.launcher.navigated && d.launcher.selected == position;
        let h = d.ui.hover_t(key, r.hovered || selected);
        // Offset each row without spawning animation tracks for invisible cells.
        let lead = (row.min(4) as f32) * 0.075;
        let stagger = ((k-lead)/(1.-lead)).clamp(0.,1.);
        let phase = if flow { entry_motion(k, row, col) } else { 1. - stagger };
        let morph = 1. - visibility;
        let dy = if list { -9. } else { 9. };
        let slide = (panel.center().x - cell.center().x) * 0.055;
        d.ui.p.push_transform(cell.center(), 1. - 0.12*phase - 0.18*morph,
            Vec2::new(slide * (phase + morph), 18.*phase + dy*morph));
        if h > 0.01 {
            d.ui.p.rect_ex(cell, Radii::all(17.), Paint::Solid(t.accent_soft.fade(h*0.7)), 1.,
                if selected { t.accent_line.fade(h) } else { t.stroke_subtle.fade(h) });
        }
        let ir = if list { Rect::new(cell.x+12.,cell.center().y-icon*0.5,icon,icon) }
            else { Rect::new(cell.center().x-icon*0.5,cell.y+10.-h*2.,icon,icon) };
        let face = crate::apps::icon_pack::pressed(&mut d.ui, key, ir, r.down);
        let program = if let Some(e) = entry {
            e.action.arg
        } else {
            LAUNCH.get(i).and_then(|e| e.arg)
        };
        if program == Some("telegram") && let Some(art) = d.sys.desktop_icon("telegram") {
            crate::apps::icon_pack::custom(&mut d.ui, face, art.0);
        } else if let Some(shortcut)=entry {
            let e=&shortcut.action;
            if let Some(tile)=d.design.tile(d.settings.icon_style) {tile.draw(&mut d.ui,e.glyph,face);}
            else {workspace_icon(&mut d.ui,e,face);}
        } else {d.draw_menu_icon(i, face, icon);}
        let title=if workspace {d.design.shortcuts[i].localized(language)}
            else {d.android_menu.title(i, language, &locale)};
        let lr = if list { Rect::new(ir.right()+14.,cell.y,cell.w-76.,cell.h) }
            else { Rect::new(cell.x,ir.bottom()+10.,cell.w,20.) };
        let label = d.ui.p.ellipsize(&text::LABEL_MD,title,lr.w);
        d.ui.p.text_in(lr,&text::LABEL_MD,&label,t.ink,if list {0.} else {0.5});
        d.ui.p.pop_transform();
        if r.clicked {
            launched = Some(i);
        }
        if r.hovered {
            d.ui.cursor = CursorKind::Hand;
        }
    }
    d.ui.p.pop_opacity();
    d.ui.pop_clip();
    if shown == 0 {
        let r = Rect::new(screen.x, gy + 40.0, screen.w, 24.0);
        d.ui.p.text_in(r, &text::BODY_LG, language.text("Ничего не найдено", "No results"), t.ink_muted, 0.5);
    }
    d.ui.p.pop_transform();
    d.ui.p.pop_opacity();
    // Клик мимо иконок закрывает лаунчер.
    let bg = d.ui.interact(id("launcher-bg"), screen);
    if bg.clicked && !panel.contains(d.ui.mouse) {
        d.launcher.open = false;
    }
    if let Some(item) = launched.filter(|_| d.launcher.open) {
        d.launcher.open = false;
        d.ui.focus = None;
        // Retarget now, with the same timestamp as window creation/reveal.
        // On a slow frame the next layout may already be past both transitions.
        // Waiting for that layout to start the fade costs a full extra frame.
        d.ui.anim(id("launcher"), 0., duration, Ease::Out);
        let (kind,arg) = if workspace {
            let action=d.design.shortcuts[item].action;
            (action.kind,action.arg)
        } else if let Some(entry)=LAUNCH.get(item) {
            (entry.kind,entry.arg)
        } else {
            d.open_android_review(item);
            return;
        };
        if online {
            if (kind, arg) == (AppKind::Native, Some("telegram"))
                && d.sys.desktop_program("telegram") == DesktopProgram::Ready
            {
                let result = d.sys.start_telegram_online(d.next_id);
                d.attach_surface("telegram", result);
            }
            return;
        }
        let package = match (kind,arg) {
            (AppKind::About,None) => Some("about"),
            (AppKind::Monitor,None) => Some("monitor"),
            (AppKind::Calculator,None) => Some("calculator"),
            // The full settings surface exposes more options than the standalone package.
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
pub(super) fn screenshot_notice_actions(d: &Desktop, notice_id: u64) -> (bool, bool) {
    (d.center_open && d.screenshot_notice_open && d.screenshot_preview_for_notice(notice_id).is_some(),
     d.center_open && d.screenshot_notice_save && d.screenshot_png_for_notice(notice_id).is_some())
}

/// A notice with both actions keeps a separate lane so neither labels nor text are shortened.
const PAIRED_NOTICE_EXTRA: f32 = 32.0;

/// Центр управления `ob-center`: быстрые настройки, громкость, уведомления.
pub fn control_center(d: &mut Desktop) {
    center::show(d);
}

pub(super) mod center;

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

pub(super) fn ago_text(dt: f64,lang:orbita_abi::appearance::Language) -> String {
    let s = dt as u64;
    if s < 60 {
        String::from(lang.text("сейчас","now"))
    } else if s < 3600 {
        format!("{} {}", s / 60,lang.text("мин","min"))
    } else {
        format!("{} {}", s / 3600,lang.text("ч","h"))
    }
}

// ------------------------------------------------------------------ тосты

pub(super) fn progress_bar(ui: &mut crate::ui::Ui, key: u64, track: Rect, percent: u8, indeterminate: bool) {
    let bar = if indeterminate {
        if ui.look.animations { ui.anims.mark_active(); }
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

// Both the compact phone hit area and the actual banner use this cutoff.
// A progress notification stays until the associated operation is done.
fn toast_leave(d: &Desktop, n: &Notice) -> f32 {
    let elapsed = d.ui.now - n.time - TOAST_LIFE;
    if n.progress.is_some() || elapsed < 0. {
        return 0.;
    }
    if !d.ui.look.animations || n.toast_factor <= 0. {
        return 1.;
    }
    math::clamp((elapsed / (0.3 * f64::from(n.toast_factor))) as f32, 0., 1.)
}

pub(super) fn toast_start(d: &Desktop, width: f32) -> f32 {
    let screen = d.ui.primary_screen();
    if let Some(r) = d.confirmation_rect()
        && screen.right() - width - 16. < r.right() + 12.
    {
        return r.bottom() + 12.;
    }
    screen.y + if d.ui.touch { 58. } else { TOPBAR_H + 12. }
}

pub(super) const TOAST_LAYER: u32 = 70_000;
mod phone_alert;
pub(super) use phone_alert::visible as phone_banner_visible;

/// Тосты `ob-toast`: справа сверху, въезжают справа, гаснут через 6 с.
pub fn toasts(d: &mut Desktop) {
    if d.center_open || d.settings.dnd {
        // History remains available; existing popups cannot obscure the center
        // or reappear after leaving Do Not Disturb.
        d.clear_toasts();
        return;
    }
    let screen = d.ui.primary_screen();
    let t = d.ui.theme;
    let now = d.ui.now;
    let w = if d.ui.touch { screen.w - 32. } else { d.skin.style.toast_width.min(screen.w-32.) };
    let mut y = toast_start(d, w);
    let compact=phone_banner_visible(d);
    let mut drawn=false;
    let ids: Vec<u64> = d.toasts.clone();
    let mut expired = Vec::new();
    let mut options=d.center_layout.notices();
    options.preview &= !d.settings.redact;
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
        let leave = toast_leave(d, &n);
        if leave >= 1.0 {
            expired.push(n.id);
            continue;
        }
        if n.progress.is_none() && d.ui.look.animations {
            d.ui.anims.mark_active();
        }
        let a = enter * (1.0 - leave);
        if compact {
            if !drawn {
                drawn=true;
                if phone_alert::render(d,&n,key,a) {
                    activate_toast(d,&n);
                    expired.push(n.id);
                }
            }
            continue;
        }
        let h = 72.0;
        if y + h > screen.bottom() - 8. { continue; }
        let r = Rect::new(screen.right() - w - 16.0, y, w, h);
        d.ui.layer(TOAST_LAYER, r);
        d.ui.p.push_opacity(a);
        let translation = (1.-enter+leave)*32.;
        let shift = if d.ui.touch {Vec2::new(0.,-translation)} else {Vec2::new(translation,0.)};
        d.ui.p.push_transform(r.center(), 0.98 + 0.02 * enter, shift);
        let style = d.ui.menu_style();
        let sh = d.ui.menu_shadow();
        d.ui.p.glass(r, radius::XL, &style, &sh);
        let tx = if options.badges {
            let icon = Rect::new(r.x + 12.0, r.y + 16.0, 40.0, 40.0);
            if let Some(sender) = &n.android {
                sender.draw(&mut d.ui, &d.windows, icon);
            } else if let Some(ticket) = n.origin {
                ticket.channel.draw(&mut d.ui, icon);
            } else if let Some(kind)=n.sender {
                crate::apps::draw_app_icon(&mut d.ui,kind,icon,false);
            } else {status_badge(&mut d.ui, icon, n.status, n.icon);}
            r.x+64.
        } else {r.x+15.};
        d.ui.p.text_in(Rect::new(tx,r.y + 14.0, r.right()-tx-56., 20.0), &text::TITLE_SM.with_face(crate::gfx::text::Face::Sans600), options.title(&n,d.settings.language), t.ink, 0.0);
        let badge = n.progress.map(|percent| if n.indeterminate { String::from("…") } else { format!("{percent}%") });
        d.ui.p.text(Vec2::new(r.right() - 56.0, r.y + 16.0), &text::LABEL_SM, badge.as_deref().unwrap_or(if options.time {d.settings.language.text("сейчас","now")} else {""}), t.ink_muted);
        d.ui.p.text_in(Rect::new(tx, r.y + 36.0, r.right()-tx-16., 18.0), &text::BODY_SM, options.message(&n,d.settings.language), t.ink_muted, 0.0);
        // Полоса оставшегося времени.
        let left = 1.0 - math::clamp((age / TOAST_LIFE) as f32, 0.0, 1.0);
        if let Some(percent) = n.progress {
            progress_bar(&mut d.ui, key, Rect::new(tx, r.bottom()-10., r.w-80., 3.), percent, n.indeterminate);
        } else if d.ui.look.animations {
            d.ui.p.rect(Rect::new(tx, r.bottom() - 10.0, (r.w - 80.0) * left, 3.0), 1.5, Paint::Solid(t.accent_text.percent(0.6)));
        }
        let resp = d.ui.interact(key, r);
        if resp.clicked {
            activate_toast(d,&n);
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

fn activate_toast(d: &mut Desktop,n:&Notice){
    if n.progress.is_some() || n.capture.is_some() { d.show_center(false); }
    else if let Some(path)=&n.file { d.open_file(path); }
    else if n.android.is_some() {d.focus_android_notice(n.id);}
    else if let Some(ticket) = n.origin {super::native_notices::focus(d, ticket);}
    else if let Some(sender)=n.sender {center::focus_sender(d,sender);}
}

// ------------------------------------------------------------------ загрузчик

/// Длительность анимации загрузки: заставка + растворение.
pub const INTRO_HOLD: f64 = 0.18;
/// Длительность растворения заставки в рабочий стол.
pub const INTRO_FADE: f64 = 0.28;

/// The boot planet continues its orbit while the desktop fades in.
///
/// Рисуется поверх всего (кроме курсора) в первые
/// `INTRO_HOLD + INTRO_FADE` секунд при обычном темпе. Первый кадр
/// совпадает с ранней заставкой ядра (UEFI GOP), поэтому переход незаметен.
pub fn intro(d: &mut Desktop) {
    let Some(t0) = d.intro_start else { return };
    let factor = f64::from(d.ui.look.motion_factor());
    let t = d.ui.now - t0;
    if t >= (INTRO_HOLD + INTRO_FADE) * factor || factor <= 0. ||
        d.ui.input.buttons.0 != 0 || !d.ui.input.keys.is_empty() {
        d.intro_start = None;
        return;
    }
    d.ui.anims.mark_active();
    let screen = d.ui.primary_screen();
    let th = crate::tokens::DARK;
    // Растворение: 1 → 0 по кривой --ob-ease-soft.
    let t = t / factor;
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

#[cfg(all(test, feature="system"))]
mod action_tests {
    use super::*;
    use crate::{FrameInput,system::DemoSystem};

    #[test]
    fn launcher_starts_closing_on_the_same_event_as_a_normal_launch() {
        for animations in [false, true] {
            let mut d = Desktop::new(DemoSystem::boxed());
            d.settings.look.animations = animations;
            let mut f = FrameInput {
                width: 1280, height: 900, scale: 1., time: 1., ..Default::default()
            };
            d.frame_without_cursor(&f);
            d.toggle_launcher();
            f.time += 0.4;
            d.frame_without_cursor(&f);
            f.time += 0.6;
            f.text = "terminal".into();
            d.frame_without_cursor(&f);
            f.time += 0.6;
            f.text.clear();
            f.keys.push(crate::input::KeyEvent {
                key: Key::Enter, down: true, mods: Default::default(),
            });
            d.frame_without_cursor(&f);
            assert!(!d.launcher.open);
            let overlay = id("launcher");
            let during = d.ui.anims.get(overlay, f.time + 0.04).unwrap();
            assert!(during < 1.);
            assert_eq!(during > 0., animations);
            assert_eq!(d.ui.anims.get(overlay, f.time + 1.), Some(0.));
        }
    }

    #[test]
    fn only_a_registered_process_may_reuse_the_telegram_entry() {
        use crate::system::DesktopProgram;
        let mut d = Desktop::new(DemoSystem::boxed());
        let f = FrameInput { width: 1024, height: 768, scale: 1., ..Default::default() };
        d.frame_without_cursor(&f);
        let id = d.open_native_view("telegram", true);
        d.windows.last_mut().unwrap().owner = Some(81);
        d.set_minimized(id, true);
        let other = d.open_native_view("telegram", true);
        d.windows.last_mut().unwrap().owner = Some(82);
        let count = d.windows.len();
        assert_eq!(d.open(AppKind::Native, Some("telegram")), 0);
        assert_eq!(d.open_registered("telegram", DesktopProgram::Running(88)), 0);
        assert_eq!(d.windows.last().unwrap().id, other);
        assert_eq!(d.open_registered("telegram", DesktopProgram::Running(81)), id);
        assert_eq!(d.windows.last().unwrap().id, id);
        assert!(!d.windows.last().unwrap().minimized);
        assert_eq!(d.windows.len(), count);
        d.windows.last_mut().unwrap().closing = true;
        assert_eq!(d.open_registered("telegram", DesktopProgram::Running(81)), 0);
    }

    #[test]
    fn menu_edit_reaches_only_the_original_focused_window_once() {
        let mut d=Desktop::new(DemoSystem::boxed());
        let mut f=FrameInput{width:1024,height:768,scale:1.,..Default::default()};
        d.frame_without_cursor(&f);
        d.open(AppKind::Calculator,None);
        f.time=2.;
        d.frame_without_cursor(&f);
        d.ui.clipboard.set_text("2+3").unwrap();
        topbar_menu_action(&mut d,1,1,true);
        f.time+=0.1;
        d.frame_without_cursor(&f);
        assert!(d.menu_key.is_none());
        f.time+=0.1;
        d.frame_without_cursor(&f);
        d.ui.clipboard.set_text("unchanged").unwrap();
        topbar_menu_action(&mut d,1,0,true);
        f.time+=0.1;
        d.frame_without_cursor(&f);
        assert_eq!(d.ui.clipboard.text(),"2+3");
        topbar_menu_action(&mut d,1,0,true);
        d.ui.clipboard.set_text("another window").unwrap();
        d.open(AppKind::Calculator,None);
        d.frame_without_cursor(&f);
        assert!(d.menu_key.is_none());
        assert_eq!(d.ui.clipboard.text(),"another window");
        topbar_menu_action(&mut d,2,4,true);
        assert!(d.windows.iter().any(|w| w.app.kind()==AppKind::Editor));
    }
}
