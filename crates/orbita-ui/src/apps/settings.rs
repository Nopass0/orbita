//! Настройки (`Settings`, `FullscreenSettings`): разделы слева, справа —
//! группы строк «название, пояснение, контрол».

extern crate alloc;
mod sound;

use alloc::{format, string::String};
use orbita_abi::appearance::Language;
use crate::input::layout_shortcut::LayoutShortcut;

use super::{AppCx, Request};
use crate::color::Color;
use crate::geom::{Radii, Rect, Vec2};
use crate::gfx::Paint;
use crate::icons::Icon;
use crate::math;
use crate::shell::{Notice, Status, WIFI_LABEL, Wallpaper, status_color, wallpaper};
use crate::tokens::{AccentChoice, ThemeMode, noise, radius, text};
use crate::ui::{ButtonKind, ButtonSize, CursorKind, TextEdit, Ui, id2};

/// Раздел настроек.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    /// Экран и производительность.
    Display,
    /// Оформление.
    Appearance,
    /// Сеть.
    Network,
    /// Уведомления.
    Notifications,
    /// Безопасность.
    Security,
    /// Аккаунт.
    Account,
    /// О системе.
    About,
    /// Dock, launcher and pointer preferences.
    Desktop,
    /// Предпочтительный язык.
    Language,
    /// Available audio output and application mixer.
    Sound,
}

impl Section {
    const ALL: [Section; 10] = [
        Section::Display,
        Section::Appearance,
        Section::Network,
        Section::Notifications,
        Section::Security,
        Section::Account,
        Section::About,
        Section::Language,
        Section::Desktop,
        Section::Sound,
    ];

    fn title(self, language: Language) -> &'static str {
        match self {
            Section::Display => language.text("Экран", "Display"),
            Section::Appearance => language.text("Оформление", "Appearance"),
            Section::Network => language.text("Сеть", "Network"),
            Section::Notifications => language.text("Уведомления", "Notifications"),
            Section::Security => language.text("Безопасность", "Security"),
            Section::Account => language.text("Аккаунт", "Account"),
            Section::About => language.text("О системе", "About"),
            Section::Desktop => language.text("Рабочий стол", "Desktop"),
            Section::Language => language.text("Язык", "Language"),
            Section::Sound => language.text("Звук", "Sound"),
        }
    }

    fn icon(self) -> Icon {
        match self {
            Section::Display => Icon::IDisplay,
            Section::Appearance => Icon::IPalette,
            Section::Network => Icon::IWifi,
            Section::Notifications => Icon::IBell,
            Section::Security => Icon::ILock,
            Section::Account => Icon::IUser,
            Section::About => Icon::IOrbit,
            Section::Desktop => Icon::IGrid,
            Section::Language => Icon::ITune,
            Section::Sound => Icon::IVolume,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Section::Display => "display",
            Section::Appearance => "appearance",
            Section::Network => "network",
            Section::Notifications => "notifications",
            Section::Security => "security",
            Section::Account => "account",
            Section::About => "about",
            Section::Desktop => "desktop",
            Section::Language => "language",
            Section::Sound => "sound",
        }
    }
}

/// Состояние окна настроек.
pub struct SettingsApp {
    section: Section,
    search: TextEdit,
    layout_id: TextEdit,
    scroll: f32,
    wallpaper_previews: wallpaper::PreviewCache,
}

impl SettingsApp {
    /// Открывает настройки на разделе `arg` (`appearance`, `display`, …).
    pub fn new(arg: Option<&str>) -> SettingsApp {
        let section = arg
            .and_then(|a| Section::ALL.iter().copied().find(|s| s.key() == a))
            .unwrap_or(Section::Appearance);
        SettingsApp {
            section,
            search: TextEdit::default(),
            layout_id: TextEdit::default(),
            scroll: 0.0,
            wallpaper_previews: wallpaper::PreviewCache::default(),
        }
    }

    /// Ключ текущего раздела (для сессии).
    pub fn section_key(&self) -> &'static str {
        self.section.key()
    }

    /// Рисует окно.
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        let t = cx.ui.theme;
        let compact = body.w < 720.;
        let (side, main) = body.split_left(if compact { 64. } else { 220. });
        cx.ui.p.rect(side, Radii { tl: 0.0, tr: 0.0, br: 0.0, bl: radius::XL }, Paint::Solid(t.surface_sunken.percent(0.26)));
        let language = cx.settings.language;
        let locale = cx.ui.locale.clone();
        let sx = side.x + 12.0;
        let sid = cx.id("search");
        if !compact { cx.ui.text_field(sid, Rect::new(sx, side.y + 8.0, side.w - 24.0, 36.0), &mut self.search, language.text("Поиск", "Search"), Some(Icon::ISearch)); }
        let q = if compact { String::new() } else { self.search.text.to_lowercase() };
        let mut y = side.y + if compact { 12. } else { 56. };
        for (i, s) in Section::ALL.iter().enumerate() {
            let title = locale.section(s.key(), s.title(language));
            if !q.is_empty() && !title.to_lowercase().contains(&q) && !s.key().contains(&q) {
                continue;
            }
            let r = Rect::new(sx, y, side.w - 24.0, 34.0);
            let key = id2(cx.id("sec"), i as u64);
            let response = if compact {
                let response = cx.ui.interact(key, r);
                if self.section == *s || response.hovered {
                    cx.ui.p.rect(r, radius::MD, Paint::Solid(t.glass_fill_accent));
                }
                cx.ui.icon(s.icon(), r.center_box(21.,21.), if self.section == *s { t.accent_text } else { t.ink });
                if response.hovered { cx.ui.show_tooltip(title, r); }
                response
            } else {
                cx.ui.nav_item(key, r, Some(s.icon()), title, self.section == *s)
            };
            if response.clicked {
                self.section = *s;
                self.scroll = 0.0;
            }
            y += if compact { 42. } else { 36. };
        }

        let content = main.inset_xy(if compact { 12. } else { 28. }, 16.);
        let content_h = match self.section {
            Section::Appearance => 1060.0,
            Section::Display => 740.0,
            Section::Notifications => 586.,
            Section::Desktop => 680.,
            Section::Sound => sound::height(content.w - 10., cx.settings.mixer.pcm),
            Section::Language => if content.w - 10. < 480. { 628. } else { 548. },
            _ => 520.0,
        };
        let sid = cx.id(self.section.key());
        let off = cx.ui.scroll(sid, content, content_h, &mut self.scroll);
        cx.ui.push_clip(content.inset_xy(-8.0, -4.0), 0.0);
        let area = Rect::new(content.x, content.y - off, content.w - 10.0, content_h);
        match self.section {
            Section::Appearance => self.appearance(cx, area),
            Section::Display => self.display(cx, area),
            Section::Network => self.network(cx, area),
            Section::Notifications => self.notifications(cx, area),
            Section::Security => self.security(cx, area),
            Section::Account => self.account(cx, area),
            Section::About => super::about::about_page(cx, area),
            Section::Language => self.language(cx, area),
            Section::Desktop => self.desktop(cx, area),
            Section::Sound => sound::page(cx, area),
        }
        cx.ui.pop_clip();
    }

    fn language(&mut self, cx: &mut AppCx, a: Rect) {
        let language = cx.settings.language;
        let t = cx.ui.theme;
        cx.ui.p.text(Vec2::new(a.x, a.y), &text::TITLE_LG, cx.ui.locale.section("language", Section::Language.title(cx.settings.language)), t.ink);
        let narrow = a.w < 480.;
        let g = Rect::new(a.x, a.y + 46.0, a.w, if narrow { 108. } else { 72. });
        group(&mut cx.ui, g);
        row_label(&mut cx.ui, g, g.y + 4.0,
                  language.text("Язык интерфейса", "Interface language"),
                  Some(language.text("Переводится не весь интерфейс", "Some screens are not translated yet")));
        let mut selected = usize::from(language == Language::English);
        let selector = if narrow {
            Rect::new(g.x + 14., g.y + 58., g.w - 28., 36.)
        } else {
            Rect::new(g.right() - 246., g.y + 18., 230., 36.)
        };
        if cx.ui.segmented(cx.id("language"), selector, &["Русский", "English"], &mut selected) {
            cx.settings.language = if selected == 1 { Language::English } else { Language::Russian };
        }
        let shortcuts = [LayoutShortcut::LeftAltShift, LayoutShortcut::CtrlShiftSpace, LayoutShortcut::Disabled];
        let g = Rect::new(a.x, g.bottom() + 12., a.w, 108.0);
        group(&mut cx.ui, g);
        row_label(&mut cx.ui, g, g.y + 4.0,
                  language.text("Переключение раскладки", "Switch keyboard layout"), None);
        let mut selected = shortcuts.iter().position(|&preset| preset == cx.settings.layout_shortcut).unwrap_or(0);
        let selector = Rect::new(g.x + 14.0, g.y + 56.0, g.w - 28.0, 36.0);
        if cx.ui.segmented(cx.id("layout-shortcut"), selector,
            &["Alt+Shift", "Ctrl+Shift+Space", language.text("Выкл.", "Off")], &mut selected)
        {
            cx.settings.layout_shortcut = shortcuts[selected];
        }
        let zone = Rect::new(a.x, g.bottom()+12., a.w, 114.);
        group(cx.ui, zone);
        cx.ui.p.text_in(Rect::new(zone.x + 16., zone.y + 1., zone.w - 32., 64.), &text::LABEL_MD,
            language.text("Регион · фиксированное смещение UTC", "Region · fixed UTC offset"), t.ink, 0.);
        let selected = REGIONS.iter().position(|&(minutes, _)| minutes == cx.settings.utc_offset);
        let mut names = REGIONS.map(|(_, name)| name).to_vec();
        let custom = format!("UTC {:+} min", cx.settings.utc_offset);
        if selected.is_none() { names.push(&custom); }
        let control = Rect::new(zone.x + 14., zone.y + 58., zone.w - 28., 36.);
        if let Some(index) = cx.ui.select(cx.id("region"), control, &names, selected.unwrap_or(REGIONS.len())) {
            if let Some(&(offset, _)) = REGIONS.get(index) { cx.settings.utc_offset = offset; }
        }

        let pack = Rect::new(a.x, zone.bottom() + 12., a.w, if narrow { 204. } else { 160. });
        group(cx.ui, pack);
        row_label(cx.ui, pack, pack.y + 1.,
            language.text("Свои раскладки", "Custom keyboard layouts"),
            Some(language.text("ID или полный путь для импорта", "Layout ID or full path to import")));
        let field = Rect::new(pack.x + 14., pack.y + 58., pack.w - 28., 36.);
        cx.ui.text_field(cx.id("layout-id"), field, &mut self.layout_id,
            "my-keys", None);
        let actions = [
            ("new", language.text("Создать", "Create")),
            ("edit", language.text("Изменить", "Edit")),
            ("import", language.text("Импорт", "Import")),
            ("load", language.text("Включить", "Activate")),
        ];
        let columns = if narrow { 2 } else { 4 };
        let width = (field.w + 8.) / columns as f32 - 8.;
        for (i, (verb, label)) in actions.into_iter().enumerate() {
            let rect = Rect::new(field.x + (i % columns) as f32 * (width + 8.),
                field.bottom() + 12. + (i / columns) as f32 * 44., width, 36.);
            let kind = if verb == "load" { ButtonKind::Primary } else { ButtonKind::Neutral };
            if cx.ui.button(id2(cx.id("layout-file"), i as u64), rect, label, kind, ButtonSize::Md, None).clicked {
                let arg = self.layout_id.text.trim();
                if arg.is_empty() {
                    let hint = if verb == "import" {
                        language.text("Укажите полный путь к файлу", "Enter the full file path")
                    } else {
                        language.text("Введите ID, например my-keys", "Enter an ID such as my-keys")
                    };
                    cx.notify(Notice::new(label, hint, Status::Info));
                } else {
                    cx.requests.push(Request::Layout(format!("{verb} {arg}")));
                }
            }
        }
    }

    fn desktop(&self, cx: &mut AppCx, a: Rect) {
        let language = cx.settings.language;
        let ink = cx.ui.theme.ink;
        cx.ui.p.text(Vec2::new(a.x, a.y), &text::TITLE_LG, cx.ui.locale.section("desktop", Section::Desktop.title(cx.settings.language)), ink);
        let g = Rect::new(a.x, a.y + 46., a.w, 9. * 64. + 8.);
        group(cx.ui, g);
        let labels = [
            language.text("Панель", "Panel"),
            language.text("Меню приложений", "Launcher"),
            language.text("Размер значков", "Dock icons"),
            language.text("Увеличивать при наведении", "Magnify on hover"),
            language.text("Скрывать док при развороте окна", "Hide dock for maximized windows"),
            language.text("Размер курсора", "Pointer size"),
            language.text("Цвет курсора", "Pointer color"),
            language.text("Системные звуки", "System sounds"),
            language.text("Значки приложений", "App icons"),
        ];
        for (i, label) in labels.iter().enumerate() {
            let y = g.y + 4. + i as f32 * 64.;
            if i != 0 { divider(cx.ui, g, y); }
            let key = id2(cx.id("desktop-pref"), i as u64);
            let segment = Rect::new(g.right() - 238., y + 14., 222., 36.);
            let switch = Rect::new(g.right() - 60., y + 19., 44., 26.);
            let value = match i {
                2 => Some(format!("{} px", cx.settings.dock_size)),
                5 => Some(format!("{} px", cx.settings.cursor_size as u8)),
                7 => Some(cx.settings.mixer.device(language).into()),
                _ => None,
            };
            row_label(cx.ui, g, y, label, value.as_deref());
            match i {
                8 => {
                    let mut selected = cx.settings.look.icon_style as usize;
                    let options = [language.text("Цвет", "Color"),language.text("Акцент", "Accent"),language.text("Свои", "Custom")];
                    if cx.ui.segmented(key, segment, &options, &mut selected) {
                        cx.settings.look.icon_style = selected as u8;
                    }
                    cx.ui.p.text_in(Rect::new(g.x+16.,g.bottom()+10.,g.w-32.,24.), &text::MONO_SM,
                        "icon editor /home/user/editor.png", cx.ui.theme.ink_muted,0.);
                }
                0 | 1 | 6 => {
                    let (current, options) = match i {
                        0 => (&mut cx.settings.bottom, [language.text("Док", "Dock"), language.text("Снизу", "Taskbar")]),
                        1 => (&mut cx.settings.list_launcher, [language.text("Сетка", "Grid"), language.text("Список", "List")]),
                        _ => (&mut cx.settings.look.accent_cursor, [language.text("Обычный", "Default"), language.text("Акцент", "Accent")]),
                    };
                    let mut index = *current as usize;
                    if cx.ui.segmented(key, segment, &options, &mut index) { *current = index == 1; }
                }
                2 | 5 => {
                    let (min, size) = if i == 2 { (32., f32::from(cx.settings.dock_size)) } else { (16., cx.settings.cursor_size) };
                    let mut fraction = (size - min) / (64. - min);
                    if cx.ui.slider(key, segment.center_box(214.,20.), &mut fraction) {
                        let pixels = libm::roundf(min + (64. - min) * fraction);
                        if i == 2 { cx.settings.dock_size = pixels as u8; } else { cx.settings.cursor_size = pixels; }
                    }
                }
                7 if !cx.settings.mixer.pcm => {
                    let mut on = cx.settings.output_enabled();
                    if cx.ui.toggle(key, switch, &mut on).clicked { cx.settings.set_output_enabled(on); }
                }
                _ => {
                    let value = match i {
                        3 => &mut cx.settings.magnify,
                        4 => &mut cx.settings.auto_hide,
                        _ => &mut cx.settings.sounds,
                    };
                    cx.ui.toggle(key, switch, value);
                }
            }
        }
    }

    fn appearance(&mut self, cx: &mut AppCx, a: Rect) {
        let t = cx.ui.theme;
        cx.ui.p.text(Vec2::new(a.x, a.y), &text::TITLE_LG, cx.ui.locale.section("appearance", Section::Appearance.title(cx.settings.language)), t.ink);
        // Превью обоев — те же обои, уменьшенные трансформацией.
        let y = a.y + 46.0;
        let n = 4usize;
        let tw = math::min(150.0, (a.w - (n as f32 - 1.0) * 12.0) / n as f32);
        let th = tw * 10.0 / 16.0;
        let screen = cx.ui.screen();
        let choices = Wallpaper::ALL;
        for (i, wp) in choices.iter().enumerate() {
            let r = Rect::new(a.x + (i%n) as f32 * (tw+12.), y + (i/n) as f32 * (th+12.), tw, th);
            let id = id2(cx.id("wp"), i as u64);
            let resp = cx.ui.interact(id, r);
            let on = !cx.settings.custom_wallpaper && cx.settings.wallpaper == *wp;
            let h = cx.ui.hover_t(id, resp.hovered);
            if wp.preview_png().is_some() {
                cx.ui.p.wallpaper_preview(r, radius::MD, t.accent, *wp, &mut self.wallpaper_previews);
            } else {
            cx.ui.push_clip(r, radius::MD);
            let k = tw / screen.w;
            cx.ui.p.push_transform(Vec2::ZERO, k, Vec2::new(r.x, r.y));
            let theme = cx.ui.theme;
            let full = Rect::new(0.0, 0.0, screen.w, screen.w * 10.0 / 16.0);
            wallpaper::draw(&mut cx.ui.p, &theme, *wp, full, false);
            cx.ui.p.pop_transform();
            cx.ui.pop_clip();
            }
            if on {
                cx.ui.p.stroke_rect(r.inset(-4.0), radius::MD + 4.0, 2.0, t.accent_line);
            } else if h > 0.01 {
                cx.ui.p.stroke_rect(r.inset(-4.0), radius::MD + 4.0, 2.0, t.stroke_default.fade(h));
            }
            if resp.clicked {
                cx.settings.custom_wallpaper = false;
                cx.settings.wallpaper = *wp;
            }
            if resp.hovered {
                cx.ui.cursor = CursorKind::Hand;
            }
            if resp.hovered { cx.ui.show_tooltip(wp.title(), r); }
        }
        // Группа 1: тема, акцент, обои.
        let g1 = Rect::new(a.x, y + choices.len().div_ceil(n) as f32*(th+12.) + 12., a.w, 3.0 * 64.0 + 8.0);
        group(&mut cx.ui, g1);
        let mut ry = g1.y + 4.0;
        row_label(cx.ui, g1, ry, "Тема", Some("Цвет окон и элементов"));
        let mut sel = if cx.settings.mode == ThemeMode::Dark { 0 } else { 1 };
        let seg = Rect::new(g1.right() - 16.0 - 230.0, ry + 14.0, 230.0, 36.0);
        if cx.ui.segmented(cx.id("theme"), seg, &["Тёмная", "Светлая"], &mut sel) {
            cx.settings.mode = if sel == 0 { ThemeMode::Dark } else { ThemeMode::Light };
        }
        ry += 64.0;
        divider(&mut cx.ui, g1, ry);
        row_label(&mut cx.ui, g1, ry, "Акцентный цвет", Some("Кнопки, выбор, фокус"));
        let mut sxp = g1.right() - 16.0 - AccentChoice::ALL.len() as f32 * 38.0 + 12.0;
        for (i, ac) in AccentChoice::ALL.iter().enumerate() {
            let base = crate::tokens::Theme::for_mode(cx.settings.mode);
            let c = ac.swatch(&base);
            let r = Rect::new(sxp, ry + 19.0, 26.0, 26.0);
            let id = id2(cx.id("swatch"), i as u64);
            let resp = cx.ui.interact(id, r.inset(-4.0));
            cx.ui.p.rect(r, 13.0, Paint::Solid(c));
            if cx.settings.accent == *ac {
                cx.ui.p.stroke_rect(r.inset(-4.0), 17.0, 2.0, t.accent_line);
            }
            if resp.clicked {
                cx.settings.accent = *ac;
            }
            if resp.hovered {
                cx.ui.cursor = CursorKind::Hand;
            }
            sxp += 38.0;
        }
        ry += 64.0;
        divider(&mut cx.ui, g1, ry);
        row_label(&mut cx.ui, g1, ry, "Фон рабочего стола", None);
        let mut names = Wallpaper::ALL.map(Wallpaper::title).to_vec();
        if cx.settings.custom_wallpaper { names.push("Мои обои"); }
        let sr = Rect::new(g1.right() - 16.0 - 200.0, ry + 14.0, 200.0, 36.0);
        let selected = cx.settings.wallpaper;
        if !cx.settings.custom_wallpaper && g1.w >= 470.0 && selected.preview_png().is_some() {
            let thumbnail = Rect::new(sr.x - 84.0, ry + 10.0, 72.0, 45.0);
            cx.ui.p.wallpaper_preview(thumbnail, 6.0, t.accent.with_alpha(0.25),
                selected, &mut self.wallpaper_previews);
        }
        if let Some(i) = cx.ui.select(cx.id("wp-select"), sr, &names, if cx.settings.custom_wallpaper { Wallpaper::ALL.len() } else { cx.settings.wallpaper.index() }).filter(|i| *i < Wallpaper::ALL.len()) {
            cx.settings.custom_wallpaper = false;
            cx.settings.wallpaper = Wallpaper::from_index(i);
        }

        let choose = Rect::new(a.x, g1.bottom()+10., a.w, 36.);
        if cx.ui.button(cx.id("choose-background"), choose,
            cx.settings.language.text("Мои обои · Выбрать в Проводнике", "Choose wallpaper in Files"),
            ButtonKind::Neutral, ButtonSize::Md, Some(Icon::IImage)).clicked {
            cx.requests.push(super::Request::Open(super::AppKind::Files, Some("/home/user".into())));
            cx.notify(Notice::new("Мои обои", "Правый клик по PNG или JPEG → Сделать фоном", Status::Info));
        }
        // Группа 2: блюр, шум, анимации, курсор.
        let g2 = Rect::new(a.x, g1.bottom() + 58.0, a.w, 4.0 * 64.0 + 8.0);
        group(&mut cx.ui, g2);
        let mut ry = g2.y + 4.0;
        row_label(&mut cx.ui, g2, ry, "Блюр стекла", Some(&format!("{}%", (cx.settings.look.blur * 100.0) as u32)));
        let mut v = cx.settings.look.blur / 1.5;
        if cx.ui.slider(cx.id("blur"), Rect::new(g2.right() - 16.0 - 220.0, ry + 22.0, 220.0, 20.0), &mut v) {
            cx.settings.look.blur = v * 1.5;
        }
        ry += 64.0;
        divider(&mut cx.ui, g2, ry);
        row_label(&mut cx.ui, g2, ry, "Шум на стекле", Some("Зерно поверх блюра"));
        let mut on = cx.settings.look.noise;
        cx.ui.toggle(cx.id("noise"), Rect::new(g2.right() - 16.0 - 44.0, ry + 19.0, 44.0, 26.0), &mut on);
        cx.settings.look.noise = on;
        ry += 64.0;
        divider(&mut cx.ui, g2, ry);
        row_label(&mut cx.ui, g2, ry, "Анимации окон", Some("Плавное открытие и перенос"));
        let mut on = cx.settings.look.animations;
        cx.ui.toggle(cx.id("anim"), Rect::new(g2.right() - 16.0 - 44.0, ry + 19.0, 44.0, 26.0), &mut on);
        cx.settings.look.animations = on;
        ry += 64.0;
        divider(&mut cx.ui, g2, ry);
        row_label(&mut cx.ui, g2, ry, "Курсор", Some("Основной или акцентный набор"));
        let mut cur = cx.settings.look.accent_cursor as usize;
        if cx.ui.segmented(cx.id("cursor"), Rect::new(g2.right() - 16.0 - 230.0, ry + 14.0, 230.0, 36.0), &["Основной", "Акцентный"], &mut cur) {
            cx.settings.look.accent_cursor = cur == 1;
        }
    }

    fn display(&mut self, cx: &mut AppCx, a: Rect) {
        let t = cx.ui.theme;
        cx.ui.p.text(Vec2::new(a.x, a.y), &text::TITLE_LG, cx.ui.locale.section("display", Section::Display.title(cx.settings.language)), t.ink);
        let attn = Rect::new(a.x, a.y + 46.0, a.w, 112.0);
        let fps = format!("{:.0} обн/с", cx.stats.fps);
        let sub = format!("Кадр: CPU {:.2} мс · рендер {:.2} мс · {} примитивов", cx.stats.cpu_ms, cx.stats.gpu_ms, cx.stats.instances);
        attention(&mut cx.ui, attn, &fps, &sub);
        let g = Rect::new(a.x, attn.bottom() + 16.0, a.w, 2.0 * 64.0 + 8.0);
        group(&mut cx.ui, g);
        let mut ry = g.y + 4.0;
        row_label(&mut cx.ui, g, ry, "Показывать обновления", Some("Счётчик кадров на стороне гостя"));
        let mut on = cx.settings.show_fps;
        cx.ui.toggle(cx.id("fps"), Rect::new(g.right() - 60.0, ry + 19.0, 44.0, 26.0), &mut on);
        cx.settings.show_fps = on;
        ry += 64.0;
        divider(&mut cx.ui, g, ry);
        let lang = cx.settings.language;
        row_label(cx.ui, g, ry, lang.text("Частота анимаций", "Animation rate"), Some(lang.text("Ввод без ограничения", "Input stays immediate")));
        let rates = [30, 60, 90, 120];
        let mut selected = rates.iter().position(|&hz| hz == cx.settings.animation_hz).unwrap_or(1);
        if cx.ui.segmented(cx.id("rate"), Rect::new(g.right()-256., ry+14., 240., 36.), &["30", "60", "90", "120"], &mut selected) {
            cx.settings.animation_hz = rates[selected];
        }
        let info = cx.sys.info();
        let screen = cx.ui.screen();
        let scale = cx.ui.p.scale;
        let g2 = Rect::new(a.x, g.bottom() + 16.0, a.w, 4.0 * 48.0 + 8.0);
        group(&mut cx.ui, g2);
        let rows = [
            ("Разрешение", format!("{}×{} (×{:.2})", (screen.w * scale) as u32, (screen.h * scale) as u32, scale)),
            ("Видеоадаптер", info.gpu.clone()),
            ("Рендерер", info.renderer.clone()),
            ("Платформа", info.machine.clone()),
        ];
        for (i, (k, v)) in rows.iter().enumerate() {
            let y = g2.y + 4.0 + i as f32 * 48.0;
            if i > 0 {
                cx.ui.p.rect(Rect::new(g2.x + 16.0, y, g2.w - 32.0, 1.0), 0.0, Paint::Solid(t.stroke_subtle));
            }
            cx.ui.p.text_in(Rect::new(g2.x + 16.0, y, 200.0, 48.0), &text::BODY_MD, k, t.ink, 0.0);
            cx.ui.p.text_in(Rect::new(g2.x + 220.0, y, g2.w - 236.0, 48.0), &text::MONO_SM, v, t.ink_muted, 1.0);
        }
        let night = Rect::new(g.x, g2.bottom()+16., g.w, 72.);
        group(cx.ui, night);
        let mut level = cx.settings.warmth as f32 / 100.;
        row_label(cx.ui, night, night.y+4., lang.text("Ночной свет", "Night light"), Some(&format!("{}%", cx.settings.warmth)));
        if cx.ui.slider(cx.id("warmth"), Rect::new(g.right()-238., night.y+26., 222., 20.), &mut level) {
            cx.settings.warmth = libm::roundf(level * 100.) as u8;
        }
        let panel = Rect::new(g.x,night.bottom()+12.,g.w,72.);
        group(cx.ui,panel);
        let label = lang.text("Масштаб интерфейса", "UI scale");
        let current = format!("{:.0}%", scale*100.);
        row_label(cx.ui,panel,panel.y+4.,label,Some(&current));
        let steps = [0,100,125,150,175,200];
        let choices = [lang.text("Авто","Auto"),"100%","125%","150%","175%","200%"];
        let n = steps.iter().take_while(|&&n| crate::shell::fits_scale(cx.ui.input.width,cx.ui.input.height,n)).count();
        if n > 1 {
            let selected = steps[..n].iter().position(|&n| n == cx.settings.ui_percent).unwrap_or(0);
            if let Some(i) = cx.ui.select(cx.id("scale"),Rect::new(g.right()-158.,panel.y+18.,142.,36.),&choices[..n],selected) {
                cx.requests.push(Request::DisplayScale(steps[i]));
            }
        }
    }

    fn network(&mut self, cx: &mut AppCx, a: Rect) {
        let t = cx.ui.theme;
        cx.ui.p.text(Vec2::new(a.x, a.y), &text::TITLE_LG, cx.ui.locale.section("network", Section::Network.title(cx.settings.language)), t.ink);
        let g = Rect::new(a.x, a.y + 46.0, a.w, 3.0 * 64.0 + 8.0);
        group(&mut cx.ui, g);
        let mut ry = g.y + 4.0;
        let lang = cx.settings.language;
        row_label(cx.ui, g, ry, lang.text("Сетевой интерфейс", "Network interface"), Some(&cx.sys.network()));
        for label in [WIFI_LABEL, "Bluetooth"] {
            ry += 64.;
            divider(cx.ui, g, ry);
            row_label(cx.ui, g, ry, label, Some(lang.text("Драйвер не подключён", "No driver attached")));
        }
    }

    fn notifications(&mut self, cx: &mut AppCx, a: Rect) {
        let t = cx.ui.theme;
        let lang = cx.settings.language;
        cx.ui.p.text(Vec2::new(a.x, a.y), &text::TITLE_LG, lang.text("Уведомления", "Notifications"), t.ink);
        let g = Rect::new(a.x, a.y + 46., a.w, 136.);
        group(cx.ui, g);
        let mut ry = g.y+4.;
        row_label(cx.ui, g, ry, lang.text("Не беспокоить", "Do not disturb"),
            Some(lang.text("Уведомления остаются в истории", "Keep messages in history")));
        cx.ui.toggle(cx.id("dnd"), Rect::new(g.right()-60.,ry+19.,44.,26.),&mut cx.settings.dnd);
        ry+=64.;
        divider(cx.ui,g,ry);
        row_label(cx.ui,g,ry,lang.text("Проверить уведомления","Test notifications"),None);
        let title=lang.text("Показать","Preview");
        if cx.ui.button(cx.id("notify"),Rect::new(g.right()-130.,ry+14.,114.,36.),title,ButtonKind::Neutral,ButtonSize::Md,None).clicked {
            cx.notify(Notice::new(lang.text("Тест уведомлений", "Notification test"),
                lang.text("Сообщение появилось в центре управления", "Message added to control center"),Status::Info));
        }
        cx.ui.p.text(Vec2::new(a.x+4.,g.bottom()+22.), &text::TITLE_SM,lang.text("Баннеры и звуки приложений", "App banners and sounds"),t.ink);
        let list = Rect::new(a.x,g.bottom()+58.,a.w,328.);
        group(cx.ui,list);
        for (i,source) in crate::shell::sound::Source::ALL.iter().skip(1).enumerate(){
            let y=list.y+4.+i as f32*64.;
            if i>0 {divider(cx.ui,list,y);}
            row_label(cx.ui,list,y,source.title(lang),None);
            let mask=1u8<<i;
            let mut on=cx.settings.quiet_apps & mask == 0;
            cx.ui.toggle(id2(cx.id("alert"),i as u64),Rect::new(list.right()-60.,y+19.,44.,26.), &mut on);
            if on {cx.settings.quiet_apps &= !mask;} else {cx.settings.quiet_apps |= mask;}
        }
    }

    fn security(&mut self, cx: &mut AppCx, a: Rect) {
        let t = cx.ui.theme;
        cx.ui.p.text(Vec2::new(a.x, a.y), &text::TITLE_LG, cx.ui.locale.section("security", Section::Security.title(cx.settings.language)), t.ink);
        attention(&mut cx.ui, Rect::new(a.x, a.y + 46.0, a.w, 104.0), "Безопасность приложений", "Перед запуском проверяйте источник пакета");
        let g = Rect::new(a.x, a.y + 166.0, a.w, 3.0 * 64.0 + 8.0);
        group(&mut cx.ui, g);
        let rows = [
            ("Изоляция приложений", "Приложения работают в ring 3", Status::Success, "ok"),
            ("Обновления", "Установка из каталога /pkg", Status::Info, "Вручную"),
            ("Подпись пакетов", "Ещё не реализовано", Status::Danger, "error"),
        ];
        for (i, (title, sub, st, word)) in rows.iter().enumerate() {
            let ry = g.y + 4.0 + i as f32 * 64.0;
            if i > 0 {
                divider(&mut cx.ui, g, ry);
            }
            row_label(&mut cx.ui, g, ry, title, Some(sub));
            status_word(&mut cx.ui, Rect::new(g.right() - 220.0, ry, 204.0, 64.0), *st, word);
        }
    }

    fn account(&mut self, cx: &mut AppCx, a: Rect) {
        let t = cx.ui.theme;
        cx.ui.p.text(Vec2::new(a.x, a.y), &text::TITLE_LG, cx.ui.locale.section("account", Section::Account.title(cx.settings.language)), t.ink);
        let g = Rect::new(a.x, a.y + 46.0, a.w, 96.0);
        group(&mut cx.ui, g);
        let av = Rect::new(g.x + 20.0, g.y + 20.0, 56.0, 56.0);
        cx.ui.p.rect(av, 28.0, Paint::linear(145.0, t.amb_cyan, t.amb_indigo));
        cx.ui.p.text_in(av, &text::TITLE_MD, "ОР", Color::WHITE, 0.5);
        cx.ui.p.text(Vec2::new(av.right() + 16.0, g.y + 26.0), &text::TITLE_MD, "Пользователь Orbita", t.ink);
        cx.ui.p.text(Vec2::new(av.right() + 16.0, g.y + 52.0), &text::MONO_SM, "orbita@node · /home/user", t.ink_muted);
        let label = cx.settings.language.text("Открыть домашнюю папку", "Open home folder");
        if cx.ui.button(cx.id("home"), Rect::new(g.x, g.bottom()+16., g.w, 36.), label,
            ButtonKind::Neutral, ButtonSize::Md, Some(Icon::IHome)).clicked {
            cx.requests.push(super::Request::Open(super::AppKind::Files, Some("/home/user".into())));
        }
    }
}

/// Карточка группы строк (`ob-pane`).
pub fn group(ui: &mut Ui, r: Rect) {
    let t = ui.theme;
    ui.p.rect(r, radius::LG, Paint::Solid(t.stroke_subtle));
}

fn divider(ui: &mut Ui, g: Rect, y: f32) {
    let t = ui.theme;
    ui.p.rect(Rect::new(g.x + 16.0, y, g.w - 32.0, 1.0), 0.0, Paint::Solid(t.stroke_subtle));
}

/// Левая часть строки настроек: название и пояснение.
pub fn row_label(ui: &mut Ui, g: Rect, y: f32, title: &str, sub: Option<&str>) {
    let t = ui.theme;
    match sub {
        Some(s) => {
            ui.p.text(Vec2::new(g.x + 16.0, y + 12.0), &text::LABEL_MD, title, t.ink);
            ui.p.text(Vec2::new(g.x + 16.0, y + 33.0), &text::BODY_SM, s, t.ink_muted);
        }
        None => {
            ui.p.text_in(Rect::new(g.x + 16.0, y, g.w * 0.5, 64.0), &text::LABEL_MD, title, t.ink, 0.0);
        }
    }
}

/// Статус словом с точкой цвета (цвет никогда не единственный признак).
pub fn status_word(ui: &mut Ui, r: Rect, s: Status, word: &str) {
    let t = ui.theme;
    let c = status_color(&t, s);
    let w = ui.p.measure(&text::LABEL_MD, word);
    let x = r.right() - w;
    ui.p.rect(Rect::new(x - 16.0, r.y + r.h * 0.5 - 4.0, 8.0, 8.0), 4.0, Paint::Solid(c));
    ui.p.text_in(Rect::new(x, r.y, w + 1.0, r.h), &text::LABEL_MD, word, c, 0.0);
}

/// Блок внимания `ob-attn`: стекло с синим оттенком, переплетённые
/// ambient-пятна под сильным блюром и шум `noise-strong`.
pub fn attention(ui: &mut Ui, r: Rect, title: &str, body: &str) {
    let t = ui.theme;
    let sh = ui.glass_shadow();
    for s in &sh {
        ui.p.shadow(r, radius::XL, *s);
    }
    ui.p.backdrop(r, radius::XL, crate::tokens::blur::LG * ui.look.blur, 1.8);
    ui.push_clip(r, radius::XL);
    let k = if t.mode == ThemeMode::Light { 0.7 } else { 1.0 };
    let big = r.inset(-r.w * 0.3);
    ui.p.rect(r, 0.0, Paint::Solid(t.glass_fill_accent));
    for (cx, cy, rx, ry, c, p) in [
        (0.15, 0.25, 0.40, 0.50, t.amb_blue, 0.9),
        (0.85, 0.20, 0.35, 0.45, t.amb_cyan, 0.7),
        (0.70, 0.90, 0.40, 0.50, t.amb_indigo, 0.85),
        (0.20, 0.95, 0.30, 0.40, t.amb_teal, 0.55),
        (0.55, 0.45, 0.22, 0.30, t.amb_rose, 0.3),
    ] {
        // Пятна задаются в координатах увеличенного на 30% слоя (`inset:-30%`).
        let bx = (r.x - big.x + cx * r.w) / big.w;
        let by = (r.y - big.y + cy * r.h) / big.h;
        ui.p.rect(big, 0.0, Paint::blob(bx, by, rx * r.w / big.w * 1.4, ry * r.h / big.h * 1.4, c.percent(p * k), 0.7));
    }
    ui.p.noise(r, 0.0, if ui.look.noise { noise::STRONG } else { 0.0 });
    ui.pop_clip();
    ui.p.stroke_rect(r, radius::XL, 1.0, t.glass_border);
    ui.p.inset_highlight(r, radius::XL, t.glass_highlight);
    let ink = if t.mode == ThemeMode::Dark { Color::rgb_hex(0xe1e5ee) } else { t.ink_muted };
    ui.p.text(Vec2::new(r.x + 24.0, r.y + 24.0), &text::TITLE_MD, title, t.ink);
    ui.p.text_in(Rect::new(r.x + 24.0, r.y + 52.0, r.w - 48.0, 20.0), &text::BODY_MD, body, ink, 0.0);
}

#[cfg(all(test, feature = "system"))]
#[test]
fn keyboard_layout_field_and_create_button_open_the_user_file() {
    use crate::apps::AppKind;
    use crate::input::{FrameInput, MouseButtons};
    use crate::shell::{Desktop, WINDOW_BAR_H};

    let mut desktop = Desktop::new(crate::system::DemoSystem::boxed());
    desktop.settings.look.animations = false;
    let window = Rect::new(80., 60., 900., 664.);
    desktop.open_at(AppKind::Settings, Some("language"), window, false);
    let events = [
        (452., 0, ""), (452., 1, ""), (452., 0, "my-keys"),
        (500., 1, ""), (500., 0, ""),
    ];
    for (i, (y, buttons, text)) in events.into_iter().enumerate() {
        desktop.frame(&FrameInput {
            width: 1280, height: 800, scale: 1., time: i as f64 + 1.,
            mouse: Some(Vec2::new(window.x + 322., window.y + WINDOW_BAR_H + 16. + y)),
            buttons: MouseButtons(buttons), text: text.into(), ..Default::default()
        });
    }
    assert_eq!(desktop.windows.len(), 2);
    assert_eq!(desktop.windows[1].app.kind(), AppKind::Editor);
    assert_eq!(desktop.windows[1].app.session_arg().as_deref(), Some("/home/user/Layouts/my-keys.orblayout"));
    assert!(desktop.session_keyboard_layout.active().is_none());
}

#[cfg(test)]
mod wifi_label_tests {
    use super::WIFI_LABEL;
    use ab_glyph::{Font, FontRef};

    #[test]
    fn wifi_label_has_no_missing_glyphs_in_bundled_ui_font() {
        let font = FontRef::try_from_slice(crate::gfx::text::ONEST_TTF).unwrap();
        assert!(WIFI_LABEL.chars().all(|ch| font.glyph_id(ch).0 != 0));
    }
}

// These are fixed offsets from the guest RTC. No automatic DST changes.
const REGIONS: [(i16, &str); 32] = [
    (-720, "UTC−12 · Бейкер"), (-660, "UTC−11 · Паго-Паго"), (-600, "UTC−10 · Гонолулу"),
    (-540, "UTC−09 · Анкоридж"), (-480, "UTC−08 · Лос-Анджелес"), (-420, "UTC−07 · Финикс"),
    (-360, "UTC−06 · Мехико"), (-300, "UTC−05 · Нью-Йорк"), (-240, "UTC−04 · Каракас"),
    (-180, "UTC−03 · Сан-Паулу"), (-120, "UTC−02 · Норонья"), (-60, "UTC−01 · Кабо-Верде"),
    (0, "UTC · Рейкьявик"), (60, "UTC+01 · Берлин"), (120, "UTC+02 · Калининград"),
    (180, "UTC+03 · Москва"), (210, "UTC+03:30 · Тегеран"), (240, "UTC+04 · Самара"),
    (300, "UTC+05 · Екатеринбург"), (330, "UTC+05:30 · Дели"), (345, "UTC+05:45 · Катманду"),
    (360, "UTC+06 · Омск"), (390, "UTC+06:30 · Янгон"), (420, "UTC+07 · Новосибирск"),
    (480, "UTC+08 · Иркутск"), (540, "UTC+09 · Якутск"), (570, "UTC+09:30 · Дарвин"),
    (600, "UTC+10 · Владивосток"), (660, "UTC+11 · Магадан"), (720, "UTC+12 · Петропавловск-Камчатский"),
    (780, "UTC+13 · Апиа"), (840, "UTC+14 · Киритимати"),
];
