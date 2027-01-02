//! Настройки (`Settings`, `FullscreenSettings`): разделы слева, справа —
//! группы строк «название, пояснение, контрол».

extern crate alloc;
mod sound;
mod vpn;
mod developer;
mod design;
mod navigation;
mod monitors;
mod region;
mod preferences;
mod details;
mod account;
mod appearance;
pub(crate) use design::Design;

use alloc::format;
use orbita_abi::appearance::Language;
use crate::input::layout_shortcut::LayoutShortcut;

use super::{AppCx, Request};
use crate::color::Color;
use crate::geom::{Radii, Rect, Vec2};
use crate::gfx::Paint;
use crate::icons::Icon;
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
    /// Local developer tools and session-scoped USB diagnostics.
    Developer,
}

impl Section {
    const ALL: [Section; 11] = [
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
        Section::Developer,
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
            Section::Developer => language.text("Для разработчиков", "Developer"),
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
            Section::Developer => Icon::ICode,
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
            Section::Developer => "developer",
        }
    }
}

/// Состояние окна настроек.
pub struct SettingsApp {
    section: Section,
    search: TextEdit,
    index: bool,
    result:usize,
    nav_scroll:f32,
    layout_id: TextEdit,
    design_target: usize,
    icon_app: usize,
    icon_path: TextEdit,
    icon_choices: alloc::vec::Vec<alloc::string::String>,
    locale_id: TextEdit,
    language_choices: alloc::vec::Vec<alloc::string::String>,
    region: region::Picker,
    monitors: monitors::Panel,
    vpn: vpn::Panel,
    scroll: f32,
    wallpaper_previews: wallpaper::PreviewCache,
}

impl SettingsApp {
    /// Открывает настройки на разделе `arg` (`appearance`, `display`, …).
    pub fn new(arg: Option<&str>) -> SettingsApp {
        let section = arg.map(|arg| if arg == "vpn" { "security" } else { arg })
            .and_then(|a| Section::ALL.iter().copied().find(|s| s.key() == a))
            .unwrap_or(Section::Appearance);
        SettingsApp {
            section,
            search: TextEdit::default(),
            index:arg.is_none(),
            result:0,
            nav_scroll:0.,
            layout_id: TextEdit::default(),
            design_target:0,
            icon_app:0, icon_path:TextEdit::default(), icon_choices:alloc::vec::Vec::new(),
            locale_id: TextEdit::default(),
            language_choices: alloc::vec::Vec::new(),
            region: region::Picker::default(),
            monitors: monitors::Panel::default(),
            vpn: vpn::Panel::default(),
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
        let Some(content) = self.panel(cx,body) else {return;};
        let k = if cx.ui.look.animations {
            cx.ui.anims.get(cx.id("section-transition"), cx.ui.now).unwrap_or(1.)
        } else {1.};
        if k<1. {cx.ui.anims.mark_active();}
        let content_h = match self.section {
            Section::Appearance => appearance::height(cx.ui.settings_design,content.w-10.,cx.ui.touch),
            Section::Desktop | Section::Display => preferences::height(
                cx.ui.settings_design,content.w-10.,cx.ui.touch,self.section,cx.settings.night_hours.is_some(),
                monitors::Shape::new(cx.ui,&self.monitors),&cx.stats.devices),
            Section::Notifications => 906.,
            Section::Network => Self::network_height(cx),
            Section::Security if cx.sys.vpn(crate::system::vpn::Access(())).is_some() => {
                self.vpn.update(cx);
                418. + 2. * cx.ui.settings_design.spacing + self.vpn.height()
            },
            Section::Account => account::height(cx.ui, content.w - 10.),
            Section::Sound => sound::height(
                content.w - 10., cx.settings.mixer.pcm, cx.settings.mixer.clients().count(),
            ),
            Section::Developer => developer::height(cx.ui.settings_design),
            Section::Language => if content.w - 10. < 480. { 924. } else { 790. },
            _ => 520.0,
        };
        let sid = cx.id(self.section.key());
        let off = cx.ui.scroll(sid, content, content_h, &mut self.scroll);
        cx.ui.push_clip(content.inset_xy(-8.0, -4.0), 0.0);
        cx.ui.p.push_opacity(0.62+0.38*k);
        let area = Rect::new(content.x, content.y - off + (1.-k)*8., content.w - 10.0, content_h);
        match self.section {
            Section::Appearance => self.appearance(cx, area),
            Section::Display => self.display(cx, area),
            Section::Network => self.network(cx, area),
            Section::Notifications => self.notifications(cx, area),
            Section::Security => self.security(cx, area),
            Section::Account => account::page(cx, area),
            Section::About => super::about::about_page(cx, area),
            Section::Language => self.language(cx, area),
            Section::Desktop => self.desktop(cx, area),
            Section::Sound => sound::page(cx, area),
            Section::Developer => developer::page(cx,area),
        }
        cx.ui.p.pop_opacity();
        cx.ui.pop_clip();
    }

    fn language(&mut self, cx: &mut AppCx, a: Rect) {
        let language = cx.settings.language;
        let t = cx.ui.theme;
        cx.ui.p.text(Vec2::new(a.x, a.y), &text::TITLE_LG, cx.ui.locale.section("language", Section::Language.title(cx.settings.language)), t.ink);
        let narrow = a.w < 480.;
        let g = Rect::new(a.x, a.y + 46.0, a.w, if narrow { 108. } else { 72. });
        group(&mut cx.ui, g);
        row_label(&mut cx.ui, Rect {w: if narrow {g.w} else {g.w-244.}, ..g}, g.y + 4.0,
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
                  language.text("Смена раскладки", "Switch keyboard layout"), None);
        let mut selected = shortcuts.iter().position(|&preset| preset == cx.settings.layout_shortcut).unwrap_or(0);
        let selector = Rect::new(g.x + 14.0, g.y + 56.0, g.w - 28.0, 36.0);
        let labels = ["Alt+Shift", "Ctrl+Shift+Space", language.text("Выкл.", "Off")];
        if a.w < 430. {
            if let Some(index) = cx.ui.select(cx.id("layout-shortcut"), selector, &labels, selected) {
                cx.settings.layout_shortcut = shortcuts[index];
            }
        } else if cx.ui.segmented(cx.id("layout-shortcut"), selector, &labels, &mut selected) {
            cx.settings.layout_shortcut = shortcuts[selected];
        }
        let zone = Rect::new(a.x, g.bottom()+12., a.w, 114.);
        self.region.show(cx, zone);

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
        let locales=Rect::new(a.x,pack.bottom()+12.,a.w,if narrow {260.} else {210.});
        self.language_pack(cx,locales,narrow);
    }

}

/// Карточка группы строк (`ob-pane`).
pub fn group(ui: &mut Ui, r: Rect) {
    let t = ui.theme;
    let card = if t.mode == ThemeMode::Light { t.surface_base } else { t.surface_raised };
    ui.p.rect_ex(r, Radii::all(ui.settings_design.radius), Paint::Solid(card.percent(0.92)),1.,t.stroke_subtle);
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
            ui.p.text_in(Rect::new(g.x+16.,y+10.,g.w-32.,22.),&text::LABEL_MD,title,t.ink,0.);
            ui.p.text_in(Rect::new(g.x+16.,y+32.,g.w-32.,22.),&text::BODY_SM,s,t.ink_muted,0.);
        }
        None => {
            ui.p.text_in(Rect::new(g.x + 16.0, y, g.w - 32., 64.0), &text::LABEL_MD, title, t.ink, 0.0);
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
