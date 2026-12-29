//! The shell's fixed actions and its bounded, versioned HTML/CSS resources.
//! Parse into an independent candidate. Rendering uses only the accepted data.
use super::{AppKind, Desktop, Icon, Language, id, id2};
use crate::color::Color;
use alloc::{format, string::String, vec::Vec};

const LAYOUT: &str = include_str!("../../../../assets/ui/shell/layout.html");
const STYLE: &str = include_str!("../../../../assets/ui/shell/style.css");

/// Neither the package identifier nor a path can be supplied by the markup.
#[derive(Clone, Copy)]
pub(super) struct LaunchEntry {
    pub name: &'static str,
    pub kind: AppKind,
    pub arg: Option<&'static str>,
    pub glyph: Icon,
    pub style: u8,
}

const ACTIONS: &[LaunchEntry] = &[
    LaunchEntry {
        name: "about",
        kind: AppKind::Settings,
        arg: Some("about"),
        glyph: Icon::IOrbit,
        style: 0,
    },
    LaunchEntry {
        name: "files",
        kind: AppKind::Files,
        arg: None,
        glyph: Icon::IFolder,
        style: 1,
    },
    LaunchEntry {
        name: "terminal",
        kind: AppKind::Terminal,
        arg: None,
        glyph: Icon::ITerminal,
        style: 2,
    },
    LaunchEntry {
        name: "monitor",
        kind: AppKind::Settings,
        arg: Some("display"),
        glyph: Icon::IDisplay,
        style: 3,
    },
    LaunchEntry {
        name: "settings",
        kind: AppKind::Settings,
        arg: None,
        glyph: Icon::ITune,
        style: 4,
    },
    LaunchEntry {
        name: "editor",
        kind: AppKind::Editor,
        arg: None,
        glyph: Icon::ICode,
        style: 5,
    },
    LaunchEntry {
        name: "calculator",
        kind: AppKind::Calculator,
        arg: None,
        glyph: Icon::IPlus,
        style: 6,
    },
    LaunchEntry {
        name: "photos",
        kind: AppKind::Images,
        arg: None,
        glyph: Icon::IImage,
        style: 6,
    },
    LaunchEntry {
        name: "camera",
        kind: AppKind::Photos,
        arg: Some("camera"),
        glyph: Icon::ICamera,
        style: 6,
    },
    LaunchEntry {
        name: "contacts",
        kind: AppKind::Phone,
        arg: Some("contacts"),
        glyph: Icon::IUser,
        style: 6,
    },
    LaunchEntry {
        name: "paint",
        kind: AppKind::Native,
        arg: Some("paint"),
        glyph: Icon::IPalette,
        style: 1,
    },
    LaunchEntry {
        name: "office",
        kind: AppKind::Native,
        arg: Some("office"),
        glyph: Icon::IFile,
        style: 1,
    },
    LaunchEntry {
        name: "telegram",
        kind: AppKind::Native,
        arg: Some("telegram"),
        glyph: Icon::IPlane,
        style: 1,
    },
    LaunchEntry {
        name: "video",
        kind: AppKind::Video,
        arg: None,
        glyph: Icon::IDisplay,
        style: 5,
    },
    LaunchEntry {
        name: "browser",
        kind: AppKind::Browser,
        arg: None,
        glyph: Icon::IGlobe,
        style: 1,
    },
    LaunchEntry {
        name: "archives",
        kind: AppKind::Files,
        arg: Some("/home/user/Загрузки"),
        glyph: Icon::IArchive,
        style: 1,
    },
    LaunchEntry {
        name: "network",
        kind: AppKind::Settings,
        arg: Some("network"),
        glyph: Icon::IWifi,
        style: 1,
    },
    LaunchEntry {
        name: "display",
        kind: AppKind::Settings,
        arg: Some("display"),
        glyph: Icon::IDisplay,
        style: 5,
    },
    LaunchEntry {
        name: "appearance",
        kind: AppKind::Settings,
        arg: Some("appearance"),
        glyph: Icon::IPalette,
        style: 6,
    },
    LaunchEntry {
        name: "security",
        kind: AppKind::Settings,
        arg: Some("security"),
        glyph: Icon::ILock,
        style: 4,
    },
];

pub(super) struct Shortcut {
    pub action: LaunchEntry,
    ru: String,
    en: String,
    search: String,
}

impl Shortcut {
    pub fn localized(&self, language: Language) -> &str {
        if language == Language::English {
            &self.en
        } else {
            &self.ru
        }
    }

    pub fn matches(&self, query: &str) -> bool {
        query.is_empty()
            || self.search.contains(query)
            // A shortcut with an argument is a distinct view of the app. Do
            // not make the gallery aliases also match the camera tile.
            || self.action.arg.is_none() && self.action.kind.media_alias(query)
    }
}

/// One control style for title bars and maximized panel buttons. Insets
/// affect the painting only. The hit targets remain stable while pressing.
#[derive(Clone, Copy)]
pub(super) struct ControlStyle {
    pub padding: f32,
    pub pressed: f32,
    pub radius: f32,
    pub duration: f32,
}

/// The system panel uses trusted, fully opaque theme surfaces when attached.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum PanelSurface {
    Base,
    Raised,
    Overlay,
}

impl PanelSurface {
    pub fn color(self, theme: &crate::tokens::Theme) -> Color {
        match self {
            Self::Base => theme.surface_base,
            Self::Raised => theme.surface_raised,
            Self::Overlay => theme.surface_overlay,
        }
    }
}

pub(super) struct ShellDesign {
    /// Prefer an edited workspace layout over its unedited v1 counterpart.
    pub workspace: bool,
    pub icons: bool,
    pub tinted_tile: super::icon_style::Tile,
    pub mono_tile: super::icon_style::Tile,
    pub label_ink: Color,
    pub label_background: Color,
    pub popup_surface: crate::ui::PopupSurface,
    pub drag_width: f32,
    pub drag_height: f32,
    pub drag_radius: f32,
    pub drag_padding: f32,
    pub drag_duration: f32,
    pub drag_preview: bool,
    pub drag_image: f32,
    pub drag_image_radius: f32,
    pub drag_stack: bool,
    pub drag_gap: f32,
    pub panel: bool,
    pub panel_height: f32,
    pub panel_duration: f32,
    pub panel_surface: PanelSurface,
    pub title_height: f32,
    pub fullscreen_height: f32,
    pub fullscreen_caption: bool,
    pub window_radius: f32,
    pub window_open: f32,
    pub window_initial: f32,
    pub window_close: f32,
    pub window_minimize: f32,
    pub window_transition: f32,
    pub window_grain: f32,
    pub controls: ControlStyle,
    pub launcher_width: f32,
    pub online_width: f32,
    pub launcher_radius: f32,
    pub menus: Vec<super::panel::Menu>,
    pub menu_padding: f32,
    pub menu_width: f32,
    pub show_activity: bool,
    pub show_network: bool,
    pub show_volume: bool,
    pub shortcuts: Vec<Shortcut>,
    pub pins: Vec<AppKind>,
    pub dock: bool,
    pub dock_size: f32,
    pub dock_gap: f32,
    pub dock_margin: f32,
    pub dock_radius: f32,
    pub dock_duration: f32,
    pub dock_preview: bool,
    pub dock_preview_size: [f32; 2],
    pub dock_preview_delay: f32,
    pub dock_preview_duration: f32,
    pub dock_lift: f32,
    pub indicator: f32,
    pub active_indicator: f32,
}

pub(super) fn label(text: &str) -> Option<&str> {
    (!text.trim().is_empty()
        && text.len() <= 64
        && !text
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '<' | '>' | '"')))
    .then_some(text)
}

type Layout = (Vec<AppKind>, Vec<Shortcut>, Vec<super::panel::Menu>);

fn layout(text: &str) -> Option<Layout> {
    if text.len() > 8192 {
        return None;
    }
    let mut lines = text.lines().map(str::trim).filter(|s| !s.is_empty());
    let mut pins = Vec::new();
    let mut shortcuts = Vec::<Shortcut>::new();
    if lines.next()? != r#"<main id="shell" data-version="1">"# { return None; }
    let menus = match lines.next()? {
        r#"<header id="panel">"# => super::panel::parse(&mut lines)?,
        // Older personal designs had an empty, single-line panel.
        r#"<header id="panel"></header>"# => {
            let (_, content) = LAYOUT.split_once(r#"<header id="panel">"#)?;
            super::panel::parse(&mut content.lines().map(str::trim).filter(|s| !s.is_empty()))?
        }
        _ => return None,
    };
    if lines.next()? != r#"<section id="desktop"></section>"#
        || lines.next()? != r#"<nav id="dock">"# { return None; }
    loop {
        let line = lines.next()?;
        if line == "</nav>" {
            break;
        }
        let name = line
            .strip_prefix("<button data-action=\"")?
            .strip_suffix("\"></button>")?;
        let kind = if name == "monitor" {
            AppKind::Monitor
        } else {
            AppKind::ALL.into_iter().find(|kind| kind.key() == name)?
        };
        if pins.contains(&kind) {
            return None;
        }
        pins.push(kind);
    }
    pins.retain(|kind| *kind != AppKind::Monitor);
    // A user's persisted dock profile also reserves the first slot for the launcher.
    if pins.first() != Some(&AppKind::About) || lines.next()? != r#"<nav id="launcher">"# {
        return None;
    }
    loop {
        let line = lines.next()?;
        if line == "</nav>" {
            break;
        }
        let (name, rest) = line
            .strip_prefix("<button data-action=\"")?
            .split_once("\" data-en=\"")?;
        let mut action = *ACTIONS.iter().find(|action| action.name == name)?;
        if shortcuts.iter().any(|s| s.action.name == name) {
            return None;
        }
        let (en, ru) = rest.strip_suffix("</button>")?.split_once("\">")?;
        let en = if let Some((text, icon)) = en.split_once("\" icon=\"") {
            action.glyph = Icon::by_name(icon)?;
            text
        } else {
            en
        };
        let (en, ru) = (label(en)?, label(ru)?);
        shortcuts.push(Shortcut {
            action,
            en: en.into(),
            ru: ru.into(),
            // A section such as `camera` or `archives` is a distinct view.
            // Keep its search index separate from the base app key so a
            // gallery query does not also select the camera tile.
            search: if action.arg.is_none() {
                format!("{ru}\n{en}\n{name}\n{}", action.kind.key()).to_lowercase()
            } else {
                format!("{ru}\n{en}\n{name}").to_lowercase()
            },
        });
    }
    if shortcuts.is_empty()
        || lines.next()? != r#"<section id="window"></section>"#
        || lines.next()? != "</main>"
        || lines.next().is_some()
    {
        return None;
    }
    Some((pins, shortcuts, menus))
}

impl ShellDesign {
    /// Header layout must remain stable while focus moves to the launcher or a dialog.
    /// A maximized document without a toolbar can use all pixels below the panel.
    pub(super) fn header(&self, maximized: bool, bottom: bool, toolbar: bool) -> (bool, f32) {
        if maximized && self.panel && !bottom && !self.fullscreen_caption {
            (true, if toolbar { self.fullscreen_height } else { 0. })
        } else {
            (false, self.title_height)
        }
    }

    pub fn bundled() -> Self {
        Self::parse(LAYOUT, STYLE).expect("tested built-in shell resources")
    }

    fn parse(html: &str, css: &str) -> Option<Self> {
        let (pins, shortcuts, menus) = layout(html)?;
        let mut rules = css.trim();
        if css.len() > 8192 {
            return None;
        }
        let mut declarations = Vec::new();
        while !rules.is_empty() {
            let (selector, rest) = rules.split_once('{')?;
            let (body, rest) = rest.split_once('}')?;
            rules = rest.trim();
            if body.trim().is_empty() {
                return None;
            }
            for pair in body
                .trim()
                .strip_suffix(';')
                .unwrap_or(body.trim())
                .split(';')
            {
                if declarations.len() >= 64 {
                    return None;
                }
                let (key, value) = pair.split_once(':')?;
                declarations.push((selector.trim(), key.trim(), value.trim()));
            }
        }
        // Every required declaration occurs once. Unknowns and duplicates
        // remain unconsumed and reject the candidate.
        let mut take = |selector: &str, key: &str| {
            let i = declarations
                .iter()
                .position(|&(s, k, _)| s == selector && k == key)?;
            Some(declarations.swap_remove(i).2)
        };
        let display = |v| match v {
            "none" => Some(false),
            "flex" => Some(true),
            _ => None,
        };
        let number = |v: &str, unit: &str, min: u16, max: u16| {
            let number = v.strip_suffix(unit)?;
            if !number.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let n = number.parse().ok()?;
            (min..=max).contains(&n).then_some(n as f32)
        };
        let px = |v, min, max| number(v, "px", min, max);
        let duration = |v| number(v, "ms", 0, 1000).map(|ms| ms / 1000.);
        let rgba = |v: &str| {
            let hex = v.strip_prefix('#')?;
            if hex.len() != 8 || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            Some(Color::hex(u32::from_str_radix(hex, 16).ok()?))
        };
        // Version 1 overrides made before motion became customizable still
        // load with their original timings and control geometry.
        let padding = px(take("#window header button", "padding").unwrap_or("1px"), 0, 5)?;
        let pressed = take("#window header button:active", "padding")
            .map_or(Some(padding), |v| px(v, padding as u16, 6))?;
        let indicator = px(take("#dock .indicator", "width").unwrap_or("4px"), 2, 6)?;
        let active_indicator = take("#dock button:focus .indicator", "width")
            .map_or(Some(indicator), |v| px(v, indicator as u16, 24))?;
        let title_height = px(take("#window header", "height")?, 36, 64)?;
        // Old sheets used the opening time for minimizing and the geometry
        // transition for closing. Inherit their actual values on omission.
        let opening = take("#window", "animation-duration").unwrap_or("420ms");
        let geometry = take("#window", "transition-duration").unwrap_or("240ms");
        let design = Self {
            workspace: html != LAYOUT || css != STYLE,
            pins,
            menus,
            menu_padding: px(take("#panel menu", "padding").unwrap_or("10px"), 4, 20)?,
            menu_width: px(take("#panel menu", "min-width").unwrap_or("264px"), 188, 520)?,
            show_activity: display(take("#panel .activity", "display").unwrap_or("flex"))?,
            show_network: display(take("#panel .network", "display").unwrap_or("flex"))?,
            show_volume: display(take("#panel .volume", "display").unwrap_or("flex"))?,
            shortcuts,
            panel: display(take("#panel", "display")?)?,
            icons: display(take("#desktop", "display")?)?,
            tinted_tile: super::icon_style::Tile::parse(&mut take, "#icons .tinted", "var(--accent-text)")?,
            mono_tile: super::icon_style::Tile::parse(&mut take, "#icons .mono", "var(--ink)")?,
            label_ink: rgba(take("#desktop label", "color")?)?,
            label_background: rgba(take("#desktop label", "background")?)?,
            popup_surface: crate::ui::PopupSurface {
                radius: px(take("#popup", "border-radius").unwrap_or("14px"), 0, 24)?,
                branch_opacity: number(take("#popup .submenu", "opacity").unwrap_or("82%"), "%", 68, 100)? / 100.,
                opacity: number(take("#popup .surface", "opacity").unwrap_or("96%"), "%", 92, 100)? / 100.,
            },
            drag_width: px(take("#drag", "max-width").unwrap_or("350px"), 160, 512)?,
            drag_height: px(take("#drag", "height").unwrap_or("32px"), 24, 64)?,
            drag_radius: px(take("#drag", "border-radius").unwrap_or("12px"), 0, 32)?,
            drag_padding: px(take("#drag", "padding").unwrap_or("10px"), 4, 16)?,
            drag_duration: duration(take("#drag", "transition-duration").unwrap_or("0ms"))?,
            drag_preview: display(take("#drag .preview", "display").unwrap_or("none"))?,
            drag_image: px(take("#drag .preview", "width").unwrap_or("40px"), 16, 56)?,
            drag_image_radius: px(take("#drag .preview", "border-radius").unwrap_or("8px"), 0, 28)?,
            drag_stack: display(take("#drag .stack", "display").unwrap_or("none"))?,
            drag_gap: px(take("#drag .stack", "gap").unwrap_or("3px"), 0, 6)?,
            panel_height: px(take("#panel", "height")?, 34, 64)?,
            panel_duration: duration(take("#panel button", "transition-duration").unwrap_or("140ms"))?,
            panel_surface: match take("#panel:fullscreen", "background").unwrap_or("var(--surface-base)") {
                "var(--surface-base)" => PanelSurface::Base,
                "var(--surface-raised)" => PanelSurface::Raised,
                "var(--surface-overlay)" => PanelSurface::Overlay,
                _ => return None,
            },
            title_height,
            fullscreen_height: take("#window:fullscreen header", "height")
                .map_or(Some(title_height), |v| px(v, 36, 64))?,
            fullscreen_caption: display(take("#window:fullscreen header .caption", "display").unwrap_or("flex"))?,
            window_radius: px(take("#window", "border-radius")?, 0, 32)?,
            window_open: duration(opening)?,
            window_initial: number(take("#window:opening", "opacity").unwrap_or("0%"), "%", 0, 100)? / 100.,
            window_close: duration(take("#window:closing", "transition-duration").unwrap_or(geometry))?,
            window_minimize: duration(take("#window:minimized", "transition-duration").unwrap_or(opening))?,
            window_transition: duration(geometry)?,
            window_grain: number(take("#window .grain", "opacity").unwrap_or("100%"), "%", 0, 100)? / 100.,
            controls: ControlStyle {
                padding,
                pressed,
                radius: px(take("#window header button", "border-radius").unwrap_or("12px"), 0, 16)?,
                duration: duration(take("#window header button", "transition-duration").unwrap_or("140ms"))?,
            },
            dock_duration: duration(take("#dock button", "transition-duration").unwrap_or("240ms"))?,
            dock_preview: display(take("#dock .preview", "display").unwrap_or("flex"))?,
            dock_preview_size: [
                px(take("#dock .preview", "width").unwrap_or("152px"), 110, 360)?,
                px(take("#dock .preview", "height").unwrap_or("114px"), 88, 270)?,
            ],
            dock_preview_delay: duration(take("#dock .preview", "transition-delay").unwrap_or("250ms"))?,
            dock_preview_duration: duration(take("#dock .preview", "transition-duration").unwrap_or("0ms"))?,
            dock_lift: px(take("#dock button:hover", "margin-bottom").unwrap_or("8px"), 0, 16)?,
            indicator,
            active_indicator,
            launcher_width: px(take("#launcher", "width")?, 360, 1280)?,
            online_width: px(take("#launcher .online", "width").unwrap_or("212px"), 196, 288)?,
            launcher_radius: px(take("#launcher", "border-radius")?, 0, 48)?,
            dock: display(take("#dock", "display")?)?,
            dock_gap: px(take("#dock", "gap")?, 0, 24)?,
            dock_size: px(take("#dock button", "width")?, 24, 72)?,
            dock_radius: px(take("#dock", "border-radius")?, 0, 48)?,
            dock_margin: px(take("#dock", "margin-bottom")?, 0, 64)?,
        };
        declarations.is_empty().then_some(design)
    }
}

impl Desktop {
    /// Atomically apply a complete shell design. Invalid input leaves the last
    /// working layout, window state, search query and user pins untouched.
    pub fn replace_shell_design(&mut self, layout: &str, css: &str) -> bool {
        let Some(candidate) = ShellDesign::parse(layout, css) else {
            return false;
        };
        super::panel::cancel(self);
        self.dock.load(self.sys.as_mut());
        let pins = if candidate.workspace { &candidate.pins } else { &self.skin.dock };
        self.dock.apply_design(pins, &mut self.ui);
        if !candidate.icons {
            self.marquee = None;
            self.file_menu = None;
            if self.ui.popup_open_for(id("desktop-file")) {
                self.ui.popup = None;
            }
        }
        if !candidate.panel {
            self.calendar = false;
            self.topbar_menu = None;
            if self.ui.popup_open_for(id("tb-input-layout"))
                || (0..3).any(|i| self.ui.popup_open_for(id2(id("tb-menu"), i)))
            {
                self.ui.popup = None;
            }
        }
        self.design = candidate;
        self.ui.anims.mark_active();
        true
    }
}

#[cfg(test)]
mod tests;
