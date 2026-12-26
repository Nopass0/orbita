//! Full system preferences. The host owns settings and services. The SDK
//! owns the control tree, input bindings, sidebar and scrollable content.
use super::{AppCx, hosted::Panel};
use crate::{
    geom::Rect,
    icons::Icon,
    shell::wallpaper,
    ui::TextEdit,
};
use orbita_abi::appearance::Language;

mod controls;
mod remote;
#[cfg(test)]
mod tests;
use controls::{Control, State};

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
    /// Предпочтительный язык.
    Language,
}

impl Section {
    const ALL: [Section; 8] = [
        Section::Display,
        Section::Appearance,
        Section::Network,
        Section::Notifications,
        Section::Security,
        Section::Account,
        Section::About,
        Section::Language,
    ];

    fn title(self, language: Language) -> &'static str {
        match self {
            Section::Display => language.text("Экран", "Display"),
            Section::Appearance => language.text("Оформление", "Appearance"),
            Section::Network => language.text("Сеть", "Network"),
            Section::Notifications => language.text("Уведомления", "Notifications"),
            Section::Security => language.text("Безопасность", "Security"),
            Section::Account => language.text("Профиль", "Profile"),
            Section::About => language.text("О системе", "About"),
            Section::Language => language.text("Язык и время", "Language and time"),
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
            Section::Language => "language",
        }
    }
}



#[derive(Clone, Copy)]
pub(super) enum Action {
    Open(Section),
    Field(Section, Control),
}

const BINDINGS: &[(&str, Action)] = {
    use Action::{Open, Field};
    use Section::*;
    &[
        ("display", Open(Display)), ("appearance", Open(Appearance)),
        ("network", Open(Network)), ("notifications", Open(Notifications)),
        ("security", Open(Security)), ("account", Open(Account)),
        ("about", Open(About)), ("language", Open(Language)),
        ("wallpapers", Field(Appearance, Control::Gallery)),
        ("theme", Field(Appearance, Control::Theme)),
        ("icons", Field(Appearance, Control::Icons)),
        ("swatches", Field(Appearance, Control::Accent)),
        ("wallpaper", Field(Appearance, Control::Wallpaper)),
        ("blur", Field(Appearance, Control::Blur)),
        ("noise", Field(Appearance, Control::Noise)),
        ("anim", Field(Appearance, Control::Animations)),
        ("cursor", Field(Appearance, Control::Cursor)),
        ("pointer-size", Field(Appearance, Control::PointerSize)),
        ("panel", Field(Appearance, Control::Panel)),
        ("launcher", Field(Appearance, Control::Launcher)),
        ("sounds", Field(Appearance, Control::Sounds)),
        ("volume", Field(Appearance, Control::Volume)),
        ("frames", Field(Display, Control::FrameStats)),
        ("fps", Field(Display, Control::Fps)),
        ("vsync", Field(Display, Control::Vsync)),
        ("hardware", Field(Display, Control::Hardware)),
        ("wifi", Field(Network, Control::Wifi)),
        ("wired", Field(Network, Control::Wired)),
        ("refresh-net", Field(Network, Control::RefreshNetwork)),
        ("dnd", Field(Notifications, Control::Dnd)),
        ("notify", Field(Notifications, Control::Notify)),
        ("redact", Field(Security, Control::Redact)),
        ("camera-requests", Field(Security, Control::CameraRequests)),
        ("microphone-requests", Field(Security, Control::MicrophoneRequests)),
        ("protection", Field(Security, Control::Security)),
        ("profile", Field(Account, Control::Profile)),
        ("open-home", Field(Account, Control::OpenHome)),
        ("facts", Field(About, Control::About)),
        ("locale", Field(Language, Control::Language)),
        ("timezone", Field(Language, Control::Timezone)),
        ("shortcut", Field(Language, Control::Shortcut)),
    ]
};

/// A live, independently scrollable preferences window.
pub struct SettingsApp {
    pub(super) remote: Option<super::workspace::Endpoint>,
    filter: Option<(Language, alloc::string::String)>,
    visible: u8,
    fields: u64,
    pub(super) panel: Panel<Action>,
    section: Section,
    search: TextEdit,
    scroll: f32,
    state: State,
    last_page: Option<(Section, Language)>,
}

impl SettingsApp {
    /// Open a section by its stable key. The default is appearance.
    pub fn new(arg: Option<&str>) -> Self {
        let section = arg
            .and_then(|a| Section::ALL.iter().copied().find(|s| s.key() == a))
            .unwrap_or(Section::Appearance);
        Self {
            remote: None,
            filter: None,
            visible: u8::MAX,
            fields: u64::MAX,
            panel: Panel::new(
                include_str!("../../../../assets/ui/settings/layout.html"),
                include_str!("../../../../assets/ui/settings/style.css"),
                BINDINGS,
            ),
            section, search: TextEdit::default(), scroll: 0., last_page: None,
            state: State { gallery: wallpaper::PreviewCache::default(), network: None },
        }
    }

    /// Key for session restore and SDK deep links.
    pub fn section_key(&self) -> &'static str { self.section.key() }

    /// Draw the registered controls selected by the current section and search.
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        if let Some((request, reply)) = self.remote.as_mut().and_then(|r| r.received()) {
            self.apply_reply(cx, &request, &reply);
        }
        let language = cx.settings.language;
        if self.last_page != Some((self.section, language)) {
            self.last_page = Some((self.section, language));
            self.panel.text("title", self.section.title(language).into());
        }
        let query = self.remote.is_none().then(|| self.search.text.to_lowercase()).unwrap_or_default();
        for (i, page) in Section::ALL.into_iter().enumerate() {
            self.panel.active(page.key(), self.section == page);
            let hidden = if self.remote.is_some() { self.visible & (1 << i) == 0 }
                else { !query.is_empty() && !page.key().contains(&query)
                    && !page.title(language).to_lowercase().contains(&query) };
            self.panel.filtered(page.key(), hidden);
        }
        let work = self.panel.draw_panel(cx, body);
        if let Some(rect) = work.search.filter(|r| r.h >= 16.) {
            let response = cx.ui.text_field(cx.id("search"), rect, &mut self.search,
                language.text("Поиск", "Search"), Some(Icon::ISearch));
            if let Some(remote) = &mut self.remote {
                if self.filter.as_ref().is_none_or(|(l, text)| *l != language || *text != self.search.text) {
                    if self.search.text.is_empty() {
                        self.visible = u8::MAX;
                        self.filter = Some((language, self.search.text.clone()));
                    } else if remote.latest("query\n", alloc::format!("query\n{}\n{}", language.key(), self.search.text)) {
                        self.filter = Some((language, self.search.text.clone()));
                    }
                }
                if response.clicked && !self.search.text.is_empty() {
                    remote.post(alloc::format!("find\n{}\n{}", language.key(), self.search.text));
                }
            } else if response.clicked && !self.search.text.is_empty() {
                let query = self.search.text.to_lowercase();
                if let Some(s) = Section::ALL.into_iter().find(|s| s.key().contains(&query)
                    || s.title(language).to_lowercase().contains(&query)) {
                    self.section = s;
                    self.scroll = 0.;
                }
            }
        }
        while let Some(action) = self.panel.take() {
            if let Action::Open(section) = action {
                if let Some(remote) = &mut self.remote {
                    remote.post(alloc::format!("page\n{}", section.key()));
                } else {
                    self.section = section;
                    self.scroll = 0.;
                }
            }
        }
        let before = *cx.settings;
        let (view, bindings) = self.panel.parts();
        let current = self.section;
        let fields = self.fields;
        view.draw_widgets(cx, work.rect, &mut self.scroll, bindings,
            |action| matches!(action, Action::Field(s, c) if s == current && fields & (1 << c as u32) != 0),
            |cx, action, widget| {
                if let Action::Field(_, control) = action {
                    self.state.draw(cx, widget, control, self.remote.as_mut());
                }
            });
        if let Some(remote) = self.remote.as_mut() {
            remote::send_changes(remote, before, cx.settings);
        }
    }
}

use crate::{Color, geom::Vec2, gfx::Paint, shell::{Status, status_color}, tokens::{ThemeMode, noise, radius, text}, ui::Ui};

/// Карточка группы строк (`ob-pane`).
pub fn group(ui: &mut Ui, r: Rect) {
    let t = ui.theme;
    ui.p.rect(r, radius::LG, Paint::Solid(t.stroke_subtle));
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

#[cfg(test)]
mod wifi_label_tests {
    use crate::shell::WIFI_LABEL;
    use ab_glyph::{Font, FontRef};

    #[test]
    fn wifi_label_has_no_missing_glyphs_in_bundled_ui_font() {
        let font = FontRef::try_from_slice(crate::gfx::text::ONEST_TTF).unwrap();
        assert!(WIFI_LABEL.chars().all(|ch| font.glyph_id(ch).0 != 0));
    }
}
