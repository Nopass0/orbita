//! Bounded shell layout. Only the parsed representation enters the frame loop.
//! The immutable resources also seed /system/ui/shell/v1 at startup.
use super::{AppKind, Desktop, Notice, Status, chrome};
use crate::{apps::ShellDesign, gfx::bitmap::crc32, system::SystemPort};
use alloc::{format, string::String, vec::Vec};
use orbita_abi::shell_actions as actions;

pub(super) const HTML: &str = include_str!("../../../../assets/shell/v1/layout.html");
pub(super) const CSS: &str = include_str!("../../../../assets/shell/v1/style.css");
pub(super) const DIR: &str = "/home/user/Interface";
const LAYOUT: &str = "/home/user/Interface/layout.html";
const STYLE: &str = "/home/user/Interface/style.css";
const APPLIED: &str = "/home/user/Interface/.active-v1";
pub(crate) const LIMIT: usize = 8192;
use crate::apps::settings::Design;

type Parser<T> = fn(&str, &str) -> Result<T, String>;

/// A document pair and a typed, bounded parser. Each component gets a
/// separate last-known-good snapshot so broken edits remain recoverable.
pub(super) struct Files<T> {
    pub(super) dir: &'static str,
    pub(super) layout: &'static str,
    pub(super) style: &'static str,
    pub(super) applied: &'static str,
    pub(super) html: &'static str,
    pub(super) css: &'static str,
    pub(super) parse: Parser<T>,
}

const SHELL: Files<Skin> = Files {
    dir: DIR,
    layout: LAYOUT,
    style: STYLE,
    applied: APPLIED,
    html: HTML,
    css: CSS,
    parse: Skin::parse,
};

pub(super) const SETTINGS: Files<Design> = Files {
    dir: DIR,
    layout: "/home/user/Interface/settings.html",
    style: "/home/user/Interface/settings.css",
    applied: "/home/user/Interface/.settings-v1",
    html: include_str!("../../../../assets/settings/v1/layout.html"),
    css: include_str!("../../../../assets/settings/v1/style.css"),
    parse: Design::parse,
};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Style {
    pub dock_radius: f32,
    pub dock_gap: f32,
    pub dock_zoom: f32,
    pub dock_lift: f32,
    pub desktop_flow: bool,
    pub desktop_duration: f32,
    pub center_tile_opacity: f32,
    pub dock_opacity: f32,
    pub panel_opacity: f32,
    pub window_radius: f32,
    pub window_opacity: f32,
    pub header_opacity: f32,
    pub dots: bool,
    pub left: bool,
    pub desktop_icon: f32,
    pub desktop_gap: f32,
    pub desktop_right: bool,
    pub desktop_files: DesktopFiles,
    pub launcher_width: f32,
    pub launcher_columns: usize,
    pub launcher_icon: f32,
    pub launcher_radius: f32,
    pub launcher_opacity: f32,
    pub icon_radius: f32,
    pub lens: f32,
    pub tilt: f32,
    pub reflection: f32,
    pub glass_focus: f32,
    pub icon_press: f32,
    pub custom_icon_glass: f32,
    pub icon_parallax: f32,
    pub controls: crate::ui::ControlStyle,
    pub icon_fit: f32,
    pub dock_fit: f32,
    pub phone_headroom: f32,
    pub phone_dock_inset: f32,
    pub phone_dock_opacity: Option<f32>,
    pub customize_radius: f32,
    pub customize_opacity: f32,
    pub customize_duration: f32,
    pub search_duration: f32,
    pub launch_duration: f32,
    pub lift_cancel_duration: f32,
    pub return_duration: f32,
    pub recent_scale: f32,
    pub recent_radius: f32,
    pub recent_gap: f32,
    pub recent_duration: f32,
    pub wall_duration: f32,
    pub phone_dock_icon: f32,
    pub status_icon: f32,
    pub phone_pointer: PhonePointer,
    pub panel_split: f32,
    pub panel_duration: f32,
    pub phone_panel_radius: f32,
    pub phone_panel_gap: f32,
    pub phone_panel_opacity: f32,
    pub phone_panel_flow: bool,
    pub phone_control_opacity: f32,
    pub phone_control_radius: f32,
    pub phone_control_cover: f32,
    pub phone_player_edges: bool,
    pub indicator_linger: f32,
    pub indicator_fade: f32,
    pub indicator_height: f32,
    pub indicator_width: f32,
    pub volume_edge: Option<bool>,
    pub volume_height: f32,
    pub widget_height: f32,
    pub widget_radius: f32,
    pub widget_opacity: f32,
    pub wallpaper_contrast: f32,
    pub phone_label_size: f32,
    pub phone_row_height: f32,
    pub phone_columns: usize,
    pub phone_apk_rows: usize,
    pub launcher_apks: bool,
    pub launcher_portable: bool,
    pub phone_icon: f32,
    pub phone_dock_radius: f32,
    pub center_edit_height: f32,
    pub center_edit_radius: f32,
    pub center_edit_opacity: f32,
    pub center_width: f32,
    pub center_radius: f32,
    pub center_opacity: f32,
    pub toast_width: f32,
    pub phone_cards: bool,
    pub key_radius: f32,
    pub key_gap: f32,
    pub key_size: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum PhonePointer {
    #[default]
    Touch,
    Cursor,
    Hidden,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum DesktopFiles {
    #[default]
    All,
    Folder,
    Hidden,
}

#[derive(Debug, PartialEq)]
pub(super) struct Skin {
    pub style: Style,
    pub dock: Vec<AppKind>,
    pub launcher: Vec<usize>,
    /// Only simplify the bundled layout. Explicit personal shortcuts win.
    pub compact_launcher: bool,
    pub panel: Vec<usize>,
    pub window: Vec<usize>,
    pub phone: Vec<usize>,
    pub phone_dock: Vec<usize>,
    pub quick: Vec<usize>,
    pub widgets: Vec<usize>,
    pub status: Vec<usize>,
    pub controls: Vec<usize>,
    pub phone_buttons: Vec<usize>,
    pub levels: Vec<usize>,
    pub shortcuts: Vec<usize>,
    pub customize: Vec<usize>,
    pub center_editor: Vec<usize>,
    pub recents: Vec<usize>,
    pub extra_controls: Vec<usize>,
    pub extra_buttons: Vec<usize>,
    pub extra_quick: Vec<usize>,
    pub notice_options: Vec<usize>,
}

pub(crate) fn number(value: &str, unit: &str, lo: u16, hi: u16) -> Option<u16> {
    let value = value.strip_suffix(unit)?;
    if !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse().ok().filter(|v| (lo..=hi).contains(v))
}

impl Style {
    fn parse(css: &str) -> Result<Self, String> {
        let body = css
            .trim()
            .strip_prefix(":root")
            .map(str::trim)
            .and_then(|s| s.strip_prefix('{'))
            .and_then(|s| s.strip_suffix('}'))
            .ok_or("style.css — :root { … }")?;
        // v1 snapshots written before desktop file preferences stay usable.
        let mut out = Self {
            header_opacity: 0.54,
            center_edit_height: 62.,
            center_edit_radius: 24.,
            center_edit_opacity: 0.86,
            icon_radius: 0.24,
            lens: 0.86,
            tilt: 0.78,
            reflection: 0.94,
            glass_focus: 0.76,
            icon_press: 0.78,
            custom_icon_glass: 0.,
            icon_parallax: 0.72,
            controls: Default::default(),
            icon_fit: 1.,
            dock_fit: 1.,
            dock_lift: 8.,
            desktop_duration: 0.32,
            center_tile_opacity: 1.,
            phone_headroom: 0.,
            phone_dock_inset: 60.,
            phone_dock_opacity: None,
            customize_radius: 42.,
            customize_opacity: 0.64,
            customize_duration: 0.32,
            search_duration: 0.32,
            launch_duration: 0.42,
            lift_cancel_duration: crate::tokens::motion::FAST,
            return_duration: 0.32,
            recent_scale: 0.71,
            recent_radius: 28.,
            recent_gap: 18.,
            recent_duration: 0.32,
            wall_duration: 0.32,
            phone_dock_icon: 112.,
            phone_apk_rows: 1,
            launcher_apks: true,
            launcher_portable: true,
            status_icon: 16.,
            panel_split: 0.50,
            panel_duration: 0.32,
            phone_panel_radius: 32.,
            phone_panel_gap: 14.,
            phone_panel_opacity: 0.88,
            phone_panel_flow: false,
            phone_control_opacity: 0.66,
            phone_control_radius: 32.,
            phone_control_cover: 0.,
            phone_player_edges: false,
            indicator_linger: 0.55,
            indicator_fade: 0.30,
            indicator_height: 3.,
            indicator_width: 0.34,
            volume_edge: Some(false),
            volume_height: 146.,
            widget_height: 0.24,
            widget_radius: 34.,
            widget_opacity: 0.88,
            wallpaper_contrast: 0.,
            phone_label_size: 14.,
            phone_row_height: 0.16,
            desktop_icon: 48.,
            desktop_gap: 8.,
            key_radius: 9.,
            key_gap: 3.,
            key_size: 22.,
            ..Self::default()
        };
        let mut optional = 0usize;
        let mut seen = Vec::new();
        for declaration in body.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let (key, raw) = declaration
                .split_once(':')
                .ok_or("style.css — property without value")?;
            let (key, raw) = (key.trim(), raw.trim());
            let error = || format!("style.css — {:.50} = {:.30}", key, raw);
            if seen.contains(&key) {
                return Err(error());
            }
            seen.push(key);
            let px = |lo, hi| number(raw, "px", lo, hi).map(f32::from).ok_or_else(error);
            let pc = |lo, hi| {
                number(raw, "%", lo, hi)
                    .map(|n| f32::from(n) / 100.)
                    .ok_or_else(error)
            };
            let count = |lo, hi| number(raw, "", lo, hi).map(usize::from).ok_or_else(error);
            match key {
                "--desktop-icon" => { out.desktop_icon=px(32,96)?; optional+=1; }
                "--desktop-gap" => { out.desktop_gap=px(2,36)?; optional+=1; }
                "--desktop-side" => {
                    out.desktop_right=match raw {"left"=>false,"right"=>true,_=>return Err(error())};
                    optional+=1;
                }
                "--desktop-files" => {
                    out.desktop_files=match raw {
                        "all"=>DesktopFiles::All,
                        "folder"=>DesktopFiles::Folder,
                        "hidden"=>DesktopFiles::Hidden,
                        _=>return Err(error())
                    };
                    optional+=1;
                }
                "--dock-radius" => out.dock_radius = px(0, 48)?,
                "--dock-gap" => out.dock_gap = px(2, 30)?,
                "--dock-zoom" => out.dock_zoom = pc(0, 50)?,
                "--dock-opacity" => out.dock_opacity = pc(12, 100)?,
                "--panel-opacity" => out.panel_opacity = pc(20, 100)?,
                "--window-radius" => out.window_radius = px(0, 32)?,
                "--window-opacity" => out.window_opacity = pc(65, 100)?,
                "--window-header-opacity" => { out.header_opacity = pc(32, 100)?; optional += 1; }
                "--window-controls" => {
                    out.dots = match raw {
                        "dots" => true,
                        "symbols" => false,
                        _ => return Err(error()),
                    }
                }
                "--window-side" => {
                    out.left = match raw {
                        "left" => true,
                        "right" => false,
                        _ => return Err(error()),
                    }
                }
                "--desktop-panel-motion" => {
                    out.desktop_flow = match raw {
                        "flow" => true, "slide" => false, _ => return Err(error()),
                    };
                    optional += 1;
                }
                "--desktop-panel-duration" => {
                    out.desktop_duration = f32::from(number(raw, "ms", 0, 800).ok_or_else(error)?) / 1000.;
                    optional += 1;
                }
                "--dock-lift" => { out.dock_lift = px(0, 20)?; optional += 1; }
                "--center-tile-opacity" => { out.center_tile_opacity = pc(30, 100)?; optional += 1; }
                "--launcher-width" => out.launcher_width = px(400, 1440)?,
                "--launcher-columns" => out.launcher_columns = count(2, 10)?,
                "--launcher-icon" => out.launcher_icon = px(32, 100)?,
                "--launcher-radius" => out.launcher_radius = px(0, 56)?,
                "--launcher-opacity" => out.launcher_opacity = pc(65, 100)?,
                "--wallpaper-duration" => {
                    out.wall_duration = f32::from(number(raw, "ms", 0, 1200).ok_or_else(error)?) / 1000.;
                    optional += 1;
                }
                "--control-material" => {
                    out.controls.liquid = match raw {
                        "liquid" => true, "plain" => false, _ => return Err(error()),
                    };
                    optional += 1;
                }
                "--control-transmission" => { out.controls.transmission = pc(0,100)?; optional += 1; }
                "--control-duration" => {
                    out.controls.duration = f32::from(number(raw, "ms", 0, 650).ok_or_else(error)?) / 1000.;
                    optional += 1;
                }
                "--glass-depth" => { out.lens=pc(0,100)?; optional+=1; }
                "--glass-tilt" => { out.tilt=pc(0,100)?; optional+=1; }
                "--icon-parallax" => { out.icon_parallax=pc(0,100)?; optional+=1; }
                "--glass-focus" => { out.glass_focus=pc(0,100)?; optional+=1; }
                "--custom-icon-glass" => { out.custom_icon_glass=pc(0,100)?; optional+=1; }
                "--icon-press" => { out.icon_press=pc(0,100)?; optional+=1; }
                "--glass-reflection" => { out.reflection=pc(0,100)?; optional+=1; }
                "--phone-icon-fit" => { out.icon_fit=pc(55,100)?; optional+=1; }
                "--dock-icon-fit" => { out.dock_fit=pc(65,100)?; optional+=1; }
                "--phone-headroom" => { out.phone_headroom = px(0, 78)?; optional += 1; }
                "--phone-dock-inset" => { out.phone_dock_inset = px(12, 92)?; optional += 1; }
                "--phone-dock-opacity" => { out.phone_dock_opacity = Some(pc(8, 100)?); optional += 1; }
                "--phone-customize-radius" => { out.customize_radius = px(0, 62)?; optional += 1; }
                "--phone-customize-opacity" => { out.customize_opacity = pc(40, 100)?; optional += 1; }
                "--phone-recents-scale" => { out.recent_scale = pc(55, 82)?; optional += 1; }
                "--phone-recents-radius" => { out.recent_radius = px(0, 48)?; optional += 1; }
                "--phone-recents-gap" => { out.recent_gap = px(6, 44)?; optional += 1; }
                "--phone-recents-duration" => {
                    out.recent_duration = f32::from(number(raw, "ms", 0, 700).ok_or_else(error)?) / 1000.;
                    optional += 1;
                }
                "--phone-search-duration" => {
                    out.search_duration = f32::from(number(raw, "ms", 0, 650).ok_or_else(error)?) / 1000.;
                    optional += 1;
                }
                "--phone-launch-duration" => {
                    out.launch_duration = f32::from(number(raw, "ms", 0, 750).ok_or_else(error)?) / 1000.;
                    optional += 1;
                }
                "--phone-lift-cancel-duration" => {
                    out.lift_cancel_duration = f32::from(number(raw, "ms", 0, 750).ok_or_else(error)?) / 1000.;
                    optional += 1;
                }
                "--phone-return-duration" => {
                    out.return_duration = f32::from(number(raw, "ms", 0, 750).ok_or_else(error)?) / 1000.;
                    optional += 1;
                }
                "--phone-customize-duration" => {
                    out.customize_duration = f32::from(number(raw, "ms", 0, 650).ok_or_else(error)?) / 1000.;
                    optional += 1;
                }
                "--phone-dock-icon" => { out.phone_dock_icon=px(36,112)?; optional+=1; }
                "--phone-status-icon" => { out.status_icon=px(14,18)?; optional+=1; }
                "--icon-radius" => { out.icon_radius = pc(0, 50)?; optional += 1; }
                "--phone-pointer" => {
                    out.phone_pointer = match raw {
                        "cursor" => PhonePointer::Cursor,
                        "touch" => PhonePointer::Touch,
                        "hidden" => PhonePointer::Hidden,
                        _ => return Err(error()),
                    };
                    optional += 1;
                }
                "--key-volume-edge" => {
                    out.volume_edge = match raw {
                        "left" => Some(false), "right" => Some(true), "off" => None, _ => return Err(error()),
                    };
                    optional += 1;
                }
                "--key-volume-height" => { out.volume_height = px(80, 280)?; optional += 1; }
                "--phone-indicator-linger" => {
                    out.indicator_linger = f32::from(number(raw, "ms", 0, 3000).ok_or_else(error)?) / 1000.;
                    optional += 1;
                }
                "--phone-indicator-fade" => {
                    out.indicator_fade = f32::from(number(raw, "ms", 0, 900).ok_or_else(error)?) / 1000.;
                    optional += 1;
                }
                "--phone-indicator-height" => { out.indicator_height = px(2, 8)?; optional += 1; }
                "--phone-indicator-width" => { out.indicator_width = pc(20, 52)?; optional += 1; }
                "--phone-panel-split" => { out.panel_split = pc(25, 75)?; optional += 1; }
                "--phone-panel-duration" => {
                    out.panel_duration = f32::from(number(raw, "ms", 0, 650).ok_or_else(error)?) / 1000.;
                    optional += 1;
                }
                "--phone-panel-gap" => { out.phone_panel_gap = px(6, 22)?; optional += 1; }
                "--phone-panel-radius" => { out.phone_panel_radius = px(0, 54)?; optional += 1; }
                "--phone-panel-opacity" => { out.phone_panel_opacity = pc(40, 100)?; optional += 1; }
                "--phone-panel-motion" => {
                    out.phone_panel_flow = match raw {
                        "flow" => true,
                        "slide" => false,
                        _ => return Err(error()),
                    };
                    optional += 1;
                }
                "--phone-control-opacity" => { out.phone_control_opacity = pc(32, 100)?; optional += 1; }
                "--phone-player-edges" => {
                    out.phone_player_edges = match raw {
                        "artwork" => true,
                        "black" => false,
                        _ => return Err(error()),
                    };
                    optional += 1;
                }
                "--phone-control-cover" => { out.phone_control_cover = px(0, 88)?; optional += 1; }
                "--phone-control-radius" => { out.phone_control_radius = px(0, 64)?; optional += 1; }
                "--phone-widget-height" => { out.widget_height = pc(0, 36)?; optional += 1; }
                "--phone-widget-radius" => { out.widget_radius = px(0, 72)?; optional += 1; }
                "--phone-wallpaper-contrast" => { out.wallpaper_contrast = pc(0, 100)?; optional += 1; }
                "--phone-widget-opacity" => { out.widget_opacity = pc(30, 100)?; optional += 1; }
                "--phone-label-size" => { out.phone_label_size = px(11, 19)?; optional += 1; }
                "--phone-row-height" => { out.phone_row_height = pc(12, 24)?; optional += 1; }
                "--phone-apk-rows" => { out.phone_apk_rows = count(0, 3)?; optional += 1; }
                "--launcher-apks" => { out.launcher_apks = count(0, 1)? != 0; optional += 1; }
                "--launcher-portable" => { out.launcher_portable = count(0, 1)? != 0; optional += 1; }
                "--phone-columns" => out.phone_columns = count(3, 6)?,
                "--phone-icon" => out.phone_icon = px(44, 112)?,
                "--phone-dock-radius" => out.phone_dock_radius = px(0, 72)?,
                "--center-edit-height" => { out.center_edit_height = px(48, 76)?; optional += 1; }
                "--center-edit-radius" => { out.center_edit_radius = px(0, 36)?; optional += 1; }
                "--center-edit-opacity" => { out.center_edit_opacity = pc(40, 100)?; optional += 1; }
                "--center-width" => out.center_width = px(320, 640)?,
                "--center-radius" => out.center_radius = px(0, 56)?,
                "--center-opacity" => out.center_opacity = pc(65, 100)?,
                "--toast-width" => out.toast_width = px(280, 540)?,
                "--phone-key-radius" => { out.key_radius=px(0,18)?; optional+=1; }
                "--phone-key-gap" => { out.key_gap=px(1,5)?; optional+=1; }
                "--phone-key-size" => { out.key_size=px(16,27)?; optional+=1; }
                "--phone-alerts" => {
                    out.phone_cards=match raw {"compact"=>false,"cards"=>true,_=>return Err(error())};
                    optional+=1;
                }
                _ => return Err(error()),
            }
        }
        if seen.len() != 21 + optional {
            return Err("style.css — incomplete v1".into());
        }
        Ok(out)
    }
}

/// The grammar accepts whitespace between elements. It cannot express text,
/// scripts, paths, arguments or new behaviors. All names must match the SDK.
pub(crate) fn take(source: &mut &str, token: &str) -> Result<(), String> {
    *source = source
        .trim_start()
        .strip_prefix(token)
        .ok_or_else(|| format!("layout.html — expected {token}"))?;
    Ok(())
}

pub(crate) fn section<'a>(source: &mut &'a str, slot: &str) -> Result<Vec<&'a str>, String> {
    take(source, &format!("<nav id=\"{slot}\">"))?;
    let mut keys = Vec::new();
    while !source.trim_start().starts_with("</nav>") {
        take(source, "<button data-action=\"")?;
        let (key, rest) = source
            .split_once("\">")
            .ok_or("layout.html — data-action")?;
        *source = rest;
        take(source, "</button>")?;
        let allowed = actions::allows(slot, key);
        #[cfg(feature = "test-kit")]
        let allowed = allowed || crate::apps::hardware::permits(slot, key);
        if !allowed || keys.contains(&key) {
            return Err(format!("layout.html — {slot} / {:.40}", key));
        }
        keys.push(key);
    }
    take(source, "</nav>")?;
    if keys.is_empty() {
        return Err(format!("layout.html — empty {slot}"));
    }
    Ok(keys)
}

fn indices(keys: &[&str], registry: &[&str]) -> Result<Vec<usize>, String> {
    keys.iter()
        .map(|k| {
            registry
                .iter()
                .position(|item| item == k)
                .ok_or_else(|| format!("layout.html — {k}"))
        })
        .collect()
}

impl Skin {
    fn parse(mut html: &str, css: &str) -> Result<Self, String> {
        if html.len() > LIMIT || css.len() > LIMIT {
            return Err("8 KiB per file".into());
        }
        // Editing only the switcher must not reintroduce duplicate Settings
        // shortcuts in a stock launcher, including a saved pre-switcher file.
        fn before_recents(layout: &str) -> Option<&str> {
            layout.split_once("<nav id=\"phone-recents\">").map(|(base, _)| base.trim_end())
                .or_else(|| layout.trim_end().strip_suffix("</main>").map(str::trim_end))
        }
        let compact_launcher = before_recents(html) == before_recents(HTML);
        let style = Style::parse(css)?;
        take(&mut html, "<main data-version=\"1\">")?;
        let [dock, launcher, panel, window, phone, phone_dock, quick] =
            actions::SLOTS.map(|slot| section(&mut html, slot));
        let (dock, launcher, panel, window, phone, phone_dock) =
            (dock?, launcher?, panel?, window?, phone?, phone_dock?);
        let quick = quick?;
        let widgets = if html.trim_start().starts_with("<nav id=\"phone-widgets\">") {
            let keys = section(&mut html, "phone-widgets")?;
            if keys.contains(&"digital") && keys.len() > 1 {
                return Err("layout.html — digital needs its own row".into());
            }
            indices(&keys, &actions::PHONE_WIDGETS)?
        } else {
            // Preserve the single large clock in earlier user layouts.
            indices(&["digital"], &actions::PHONE_WIDGETS)?
        };
        let controls = if html.trim_start().starts_with("<nav id=\"phone-controls\">") {
            indices(&section(&mut html, "phone-controls")?, &actions::PHONE_CONTROLS)?
        } else {
            // Existing layouts control both surfaces through quick.
            indices(&quick, &actions::PHONE_CONTROLS)?
        };
        let levels = if html.trim_start().starts_with("<nav id=\"phone-levels\">") {
            indices(&section(&mut html, "phone-levels")?, &actions::PHONE_LEVELS)?
        } else {
            indices(&actions::PHONE_LEVELS, &actions::PHONE_LEVELS)?
        };
        let phone_buttons = if html.trim_start().starts_with("<nav id=\"phone-buttons\">") {
            indices(&section(&mut html, "phone-buttons")?, &actions::PHONE_BUTTONS)?
        } else {
            indices(&["notifications","display","mute","search"], &actions::PHONE_BUTTONS)?
        };
        let shortcuts = if html.trim_start().starts_with("<nav id=\"phone-shortcuts\">") {
            section(&mut html, "phone-shortcuts")?
        } else {
            Vec::new()
        };
        let status = if html.trim_start().starts_with("<nav id=\"phone-status\">") {
            indices(&section(&mut html, "phone-status")?, &actions::PHONE_STATUS)?
        } else {
            indices(&actions::PHONE_STATUS, &actions::PHONE_STATUS)?
        };
        let customize = if html.trim_start().starts_with("<nav id=\"phone-customize\">") {
            indices(&section(&mut html, "phone-customize")?, &actions::PHONE_CUSTOMIZE)?
        } else {
            indices(&actions::PHONE_CUSTOMIZE[..6], &actions::PHONE_CUSTOMIZE)?
        };
        let mut options = |slot: &str, keys: &[&str]| {
            if html.trim_start().starts_with(&format!("<nav id=\"{slot}\">")) {
                indices(&section(&mut html,slot)?,keys)
            } else {
                Ok(Vec::new())
            }
        };
        let extra_controls = options("phone-controls-more", &actions::PHONE_CONTROLS)?;
        let extra_buttons = options("phone-buttons-more", &actions::PHONE_BUTTONS)?;
        let extra_quick = options("quick-more", &actions::QUICK)?;
        let notice_options = options("notice-options", &actions::NOTICE_OPTIONS)?;
        let center_editor = options("center-editor", &actions::CENTER_EDITOR)?;
        let recents = if html.trim_start().starts_with("<nav id=\"phone-recents\">") {
            let keys = section(&mut html, "phone-recents")?;
            if !keys.contains(&"title") {
                return Err("layout.html — phone-recents needs a title".into());
            }
            indices(&keys, &actions::PHONE_RECENTS)?
        } else {
            (0..actions::PHONE_RECENTS.len()).collect()
        };
        take(&mut html, "</main>")?;
        if !html.trim().is_empty()
            || dock.first() != Some(&"launcher")
            || !window.contains(&"close")
            || !launcher.contains(&"settings")
            || !panel.contains(&"notifications")
            || phone_buttons.len() > 4
            || shortcuts.len() > 5
            || phone_dock.len() > 5
            || phone.iter().any(|k| phone_dock.contains(k))
            || !phone.iter().chain(&phone_dock).any(|k| *k == "settings")
        {
            return Err("layout.html — check navigation".into());
        }
        let apps = |keys: &[&str]| {
            keys.iter()
                .map(|k| {
                    chrome::LAUNCH
                        .iter()
                        .position(|e| e.key() == *k)
                        .ok_or_else(|| format!("layout.html — {k}"))
                })
                .collect::<Result<Vec<_>, String>>()
        };
        let pins = dock
            .into_iter()
            .map(|k| {
                if k == "launcher" {
                    Ok(AppKind::About)
                } else {
                    AppKind::from_key(k).ok_or_else(|| format!("layout.html — {k}"))
                }
            })
            .collect::<Result<_, _>>()?;
        let launcher = apps(&launcher)?;
        #[cfg(feature = "test-kit")]
        let launcher = {
            let mut list = launcher;
            if let Some(slot) = chrome::LAUNCH.iter().position(|app| app.kind == AppKind::Hardware)
                && !list.contains(&slot) {
                // Preserve the keyboard order of all user-defined buttons.
                list.push(slot);
            }
            list
        };
        Ok(Self {
            style,
            dock: pins,
            launcher,
            compact_launcher,
            phone: apps(&phone)?,
            phone_dock: apps(&phone_dock)?,
            panel: indices(&panel, &actions::PANEL)?,
            window: indices(&window, &actions::WINDOW)?,
            quick: indices(&quick, &actions::QUICK)?,
            widgets,
            status,
            controls,
            phone_buttons,
            levels,
            shortcuts: apps(&shortcuts)?,
            customize,
            center_editor,
            recents,
            extra_controls,
            extra_buttons,
            extra_quick,
            notice_options,
        })
    }

    fn stock() -> Self {
        Self::parse(HTML, CSS).expect("shipped v1 shell")
    }

    pub(super) fn load(sys: &mut dyn SystemPort) -> Self {
        SHELL.load(sys).unwrap_or_else(Self::stock)
    }
}

impl<T> Files<T> {
    fn snapshot(html: &[u8], css: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(html.len() + css.len() + 6);
        bytes.extend_from_slice(&(html.len() as u16).to_le_bytes());
        bytes.extend_from_slice(html);
        bytes.extend_from_slice(css);
        bytes.extend_from_slice(&crc32(&bytes).to_le_bytes());
        bytes
    }

    fn decode(&self, bytes: &[u8]) -> Option<T> {
        if !(6..=2 * LIMIT + 6).contains(&bytes.len()) {
            return None;
        }
        let (body, checksum) = bytes.split_at(bytes.len() - 4);
        if checksum != crc32(body).to_le_bytes() {
            return None;
        }
        let end = 2 + u16::from_le_bytes([body[0], body[1]]) as usize;
        let html = core::str::from_utf8(body.get(2..end)?).ok()?;
        let css = core::str::from_utf8(body.get(end..)?).ok()?;
        (self.parse)(html, css).ok()
    }

    pub(super) fn load(&self, sys: &mut dyn SystemPort) -> Option<T> {
        self.decode(&sys.read_limited(self.applied, 2 * LIMIT + 6)?)
    }

    pub(super) fn export(&self, sys: &mut dyn SystemPort) -> Result<(), String> {
        sys.mkdir(self.dir)?;
        let files = sys.list_dir(self.dir)?;
        for (path, content) in [(self.layout, self.html), (self.style, self.css)] {
            let name = path.rsplit('/').next().unwrap();
            match files.iter().find(|f| f.name == name) {
                Some(entry) if entry.is_dir => return Err(format!("Directory — {name}")),
                Some(_) => {}
                None => sys.write_file(path, content.as_bytes())?,
            }
        }
        Ok(())
    }

    pub(super) fn apply(&self, sys: &mut dyn SystemPort, reset: bool) -> Result<T, String> {
        if reset {
            let original = (self.parse)(self.html, self.css)?;
            sys.mkdir(self.dir)?;
            sys.write_file(self.applied, b"default")?;
            return Ok(original);
        }
        let entries = sys.list_dir(self.dir)?;
        for path in [self.layout, self.style] {
            let name = path.rsplit('/').next().unwrap();
            if !entries
                .iter()
                .any(|e| e.name == name && !e.is_dir && e.size <= LIMIT as u64)
            {
                return Err(format!("{name} — 8 KiB"));
            }
        }
        let html = sys.read_file(self.layout)?;
        let css = sys.read_file(self.style)?;
        let next = (self.parse)(
            core::str::from_utf8(&html).map_err(|_| "UTF-8")?,
            core::str::from_utf8(&css).map_err(|_| "UTF-8")?,
        )?;
        sys.write_file(self.applied, &Self::snapshot(&html, &css))?;
        Ok(next)
    }
}

impl Desktop {
    fn apply_skin(&mut self, reset: bool) -> Result<(), String> {
        let mut next = SHELL.apply(self.sys.as_mut(), reset)?;
        self.center_layout = super::center_layout::CenterLayout::load(&mut next, self.sys.as_mut());
        if self.skin.dock != next.dock {
            self.dock = super::dock::Dock::from_skin(&next.dock);
        }
        if self.skin.phone != next.phone || self.skin.phone_dock != next.phone_dock {
            if let Some(phone) = &mut self.phone {
                phone.configure(&next, self.sys.as_mut());
            }
        }
        self.skin = next;
        self.launcher.selected = 0;
        self.launcher.scroll = 0.;
        Ok(())
    }

    pub(super) fn reload_shell_file(&mut self, path: &str) {
        if matches!(path, LAYOUT | STYLE) {
            self.shell_design(ShellDesign::Reload);
        } else if path == SETTINGS.layout || path == SETTINGS.style {
            self.settings_design(ShellDesign::Reload);
        } else if path == super::accounts::PAIR.layout || path == super::accounts::PAIR.style {
            self.account_design(ShellDesign::Reload);
        } else {
            self.reload_app_file(path);
        }
    }

    pub(super) fn shell_design(&mut self, action: ShellDesign) {
        let lang = self.settings.language;
        let title = lang.text("Интерфейс", "Interface");
        let result = match action {
            ShellDesign::Edit => SHELL.export(self.sys.as_mut()).map(|()| {
                self.open(AppKind::Editor, Some(LAYOUT));
                self.open(AppKind::Editor, Some(STYLE));
            }),
            ShellDesign::Reload | ShellDesign::Reset => {
                self.apply_skin(action == ShellDesign::Reset)
            }
        };
        self.report_design(title, action, result);
    }

    pub(super) fn settings_design(&mut self, action: ShellDesign) {
        let result = match action {
            ShellDesign::Edit => SETTINGS.export(self.sys.as_mut()).map(|()| {
                self.open(AppKind::Editor, Some(SETTINGS.layout));
                self.open(AppKind::Editor, Some(SETTINGS.style));
            }),
            _ => SETTINGS
                .apply(self.sys.as_mut(), action == ShellDesign::Reset)
                .map(|design| {
                    self.ui.settings_design = design;
                }),
        };
        self.report_design(
            self.settings.language.text("Настройки", "Settings"),
            action,
            result,
        );
    }

    pub(super) fn report_design(&mut self, title: &str, action: ShellDesign, result: Result<(), String>) {
        let lang = self.settings.language;
        match result {
            Ok(()) if action != ShellDesign::Edit => self.notify(Notice::new(
                title,
                lang.text("Оформление применено", "Design applied"),
                Status::Success,
            ).refreshable()),
            Err(error) => self.notify(Notice::new(
                lang.text("Прежнее оформление сохранено", "Design unchanged"),
                &error,
                Status::Warning,
            )),
            _ => {}
        }
    }
}

#[cfg(all(test, feature = "system"))]
mod tests {
    use super::*;
    use crate::system::ShellPort;

    #[test]
    fn portable_launcher_is_independent_of_android_visibility() {
        let old = Style::parse(&CSS.replace("  --launcher-portable: 1;", "")).unwrap();
        assert!(old.launcher_portable);
        let off = Style::parse(&CSS.replace("launcher-portable: 1", "launcher-portable: 0")).unwrap();
        assert!(!off.launcher_portable && off.launcher_apks);
        assert!(Style::parse(&CSS.replace("launcher-portable: 1", "launcher-portable: 2")).is_err());
    }

    #[test]
    fn android_launcher_controls_are_optional_and_keep_bounds() {
        let old = CSS.replace("  --launcher-apks: 1;", "").replace("  --phone-apk-rows: 1;", "");
        let legacy = Style::parse(&old).unwrap();
        assert!(legacy.launcher_apks);
        assert_eq!(legacy.phone_apk_rows, 1);
        let off = CSS.replace("launcher-apks: 1", "launcher-apks: 0")
            .replace("phone-apk-rows: 1", "phone-apk-rows: 0");
        let hidden = Style::parse(&off).unwrap();
        assert!(!hidden.launcher_apks);
        assert_eq!(hidden.phone_apk_rows, 0);
        assert!(Style::parse(&CSS.replace("launcher-apks: 1", "launcher-apks: 2")).is_err());
        assert!(Style::parse(&CSS.replace("phone-apk-rows: 1", "phone-apk-rows: 4")).is_err());
    }

    #[test]
    fn volume_key_layout_supports_both_edges_and_optional_hud() {
        let still = Style::parse(&CSS.replace("glass-tilt: 78%", "glass-tilt: 0%")).unwrap();
        assert_eq!(still.tilt, 0.);
        let fixed = Style::parse(&CSS.replace("icon-parallax: 72%", "icon-parallax: 0%")).unwrap();
        assert_eq!(fixed.icon_parallax, 0.);
        assert!(Style::parse(&CSS.replace("icon-parallax: 72%", "icon-parallax: 110%")).is_err());
        let muted = Style::parse(&CSS.replace("glass-reflection: 94%", "glass-reflection: 0%")).unwrap();
        assert_eq!(muted.reflection, 0.);
        let still = Style::parse(&CSS.replace("glass-focus: 76%", "glass-focus: 0%")
            .replace("icon-press: 78%", "icon-press: 0%")).unwrap();
        assert_eq!(still.glass_focus, 0.);
        assert_eq!(still.icon_press, 0.);
        assert!((still.wallpaper_contrast - 0.82).abs() < 0.001);
        let legacy = CSS.lines().filter(|s| !s.contains("--phone-wallpaper-contrast:")).collect::<Vec<_>>().join("\n");
        assert_eq!(Style::parse(&legacy).unwrap().wallpaper_contrast, 0.);
        assert!(Style::parse(&CSS.replace("wallpaper-contrast: 82%", "wallpaper-contrast: 101%")).is_err());
        assert!((still.custom_icon_glass - 0.90).abs() < 0.001);
        assert_eq!(Style::parse(&CSS.replace("  --custom-icon-glass: 90%;", "")).unwrap().custom_icon_glass, 0.);
        assert!(Style::parse(&CSS.replace("custom-icon-glass: 90%", "custom-icon-glass: 101%")).is_err());
        assert!(Style::parse(&CSS.replace("glass-focus: 76%", "glass-focus: 101%")).is_err());
        assert!(Style::parse(&CSS.replace("icon-press: 78%", "icon-press: -1%")).is_err());
        assert!(Style::parse(&CSS.replace("glass-tilt: 78%", "glass-tilt: 101%")).is_err());
        let legacy = CSS.lines().filter(|line| !line.contains("--key-volume") && !line.contains("--glass-tilt"))
            .collect::<alloc::vec::Vec<_>>().join("\n");
        assert_eq!(Style::parse(&legacy).unwrap(), Style::parse(CSS).unwrap());
        let changed = CSS.replace("volume-edge: left", "volume-edge: right")
            .replace("volume-height: 146px", "volume-height: 185px");
        let parsed = Style::parse(&changed).unwrap();
        assert_eq!(parsed.volume_edge, Some(true));
        assert_eq!(parsed.volume_height, 185.);
        let off = CSS.replace("volume-edge: left", "volume-edge: off");
        assert_eq!(Style::parse(&off).unwrap().volume_edge, None);
        assert!(Style::parse(&CSS.replace("volume-edge: left", "volume-edge: both")).is_err());
        assert!(Style::parse(&changed.replace("height: 185px", "height: 281px")).is_err());
    }

    #[test]
    fn desktop_material_and_motion_have_a_legacy_path_and_limits() {
        let theme = Style::parse(CSS).unwrap();
        assert!(theme.desktop_flow);
        assert_eq!(theme.desktop_duration, 0.36);
        assert_eq!(theme.dock_lift, 10.);
        assert_eq!(theme.center_tile_opacity, 0.52);
        for bad in ["motion: instant", "duration: 805ms", "duration: 200px"] {
            let start = if bad.starts_with("motion") { "motion: flow" } else { "duration: 360ms" };
            assert!(Style::parse(&CSS.replace(&format!("desktop-panel-{start}"), &format!("desktop-panel-{bad}"))).is_err());
        }
        for (key, bad) in [("lift: 10px", "lift: 21px"), ("tile-opacity: 52%", "tile-opacity: 29%")] {
            assert!(Style::parse(&CSS.replace(key, bad)).is_err());
        }
        let legacy = CSS.lines().filter(|s| {
            !s.contains("--desktop-panel-") && !s.contains("--center-tile-opacity") && !s.contains("--dock-lift")
        }).collect::<alloc::vec::Vec<_>>().join("\n");
        let old = Style::parse(&legacy).unwrap();
        assert!(!old.desktop_flow);
        assert_eq!(old.center_tile_opacity, 1.);
        assert_eq!(old.dock_lift, 8.);
    }

    #[test]
    fn shade_motion_and_control_material_are_validated_before_install() {
        let theme = Style::parse(CSS).unwrap();
        assert!(theme.phone_panel_flow);
        assert_eq!(theme.phone_control_radius, 46.);
        assert_eq!(theme.phone_control_cover, 64.);
        assert!(theme.phone_player_edges);
        assert_eq!(theme.phone_control_opacity, 0.52);
        let slide = CSS.replace("phone-panel-motion: flow", "phone-panel-motion: slide");
        assert!(!Style::parse(&slide).unwrap().phone_panel_flow);
        for invalid in [
            CSS.replace("phone-panel-motion: flow", "phone-panel-motion: fast"),
            CSS.replace("control-opacity: 52%", "control-opacity: 31%"),
            CSS.replace("control-radius: 46px", "control-radius: 65px"),
            CSS.replace("control-cover: 64px", "control-cover: 89px"),
            CSS.replace("player-edges: artwork", "player-edges: white"),
        ] {
            assert!(Style::parse(&invalid).is_err());
        }
        let legacy = CSS.lines().filter(|s| {
            !s.contains("--phone-control-") && !s.contains("phone-panel-motion")
        }).collect::<alloc::vec::Vec<_>>().join("\n");
        assert!(!Style::parse(&legacy).unwrap().phone_panel_flow);
    }

    #[test]
    fn phone_recents_allow_reordering_and_hiding_parts_with_legacy_default() {
        let (legacy, _) = HTML.split_once("<nav id=\"phone-recents\">").unwrap();
        let legacy = format!("{legacy}</main>");
        let previous = Skin::parse(&legacy, CSS).unwrap();
        assert_eq!(previous.recents, Skin::stock().recents);
        assert!(previous.compact_launcher);
        let with = |names: &[&str]| {
            let mut buttons = String::new();
            for name in names {
                buttons.push_str(&format!("<button data-action=\"{name}\"></button>"));
            }
            let html = legacy.replace("</main>", &format!("<nav id=\"phone-recents\">{buttons}</nav></main>"));
            Skin::parse(&html, CSS)
        };
        assert_eq!(with(&["close", "title", "hint"]).unwrap().recents, [2, 1, 4]);
        let minimal = with(&["title"]).unwrap();
        assert_eq!(minimal.recents, [1]);
        assert!(minimal.compact_launcher);
        assert!(with(&["close"]).is_err());
        assert!(with(&["title", "title"]).is_err());
        assert!(with(&["title", "camera"]).is_err());
    }

    #[test]
    fn phone_recents_custom_sizes_are_bounded_and_compatible() {
        let stock = Style::parse(CSS).unwrap();
        assert_eq!((stock.recent_scale, stock.recent_radius, stock.recent_gap), (0.71, 28., 18.));
        assert_eq!(stock.recent_duration, 0.32);
        let legacy = CSS.lines().filter(|l| !l.contains("--phone-recents-"))
            .collect::<alloc::vec::Vec<_>>().join("\n");
        assert_eq!(Style::parse(&legacy).unwrap(), stock);
        for (key, bad) in [
            ("scale: 71%", "scale: 105%"), ("radius: 28px", "radius: 65px"),
            ("gap: 18px", "gap: 4px"), ("duration: 320ms", "duration: 2s")
        ] {
            let change = CSS.replace(&format!("phone-recents-{key}"), &format!("phone-recents-{bad}"));
            assert!(Style::parse(&change).is_err());
        }
        let off = CSS.replace("phone-recents-duration: 320ms", "phone-recents-duration: 0ms");
        assert_eq!(Style::parse(&off).unwrap().recent_duration, 0.);
    }

    #[test]
    fn phone_zoom_timings_can_be_disabled_independently_or_omitted() {
        let stock = Style::parse(CSS).unwrap();
        assert_eq!((stock.launch_duration, stock.return_duration), (0.41, 0.36));
        let old = CSS.replace("  --phone-launch-duration: 410ms;", "")
            .replace("  --phone-return-duration: 360ms;", "");
        let legacy = Style::parse(&old).unwrap();
        assert_eq!((legacy.launch_duration, legacy.return_duration), (0.42, 0.32));
        let quick = Style::parse(&CSS.replace("410ms", "0ms")).unwrap();
        assert_eq!((quick.launch_duration, quick.return_duration), (0., 0.36));
        for invalid in ["-1ms", "751ms", "1s", "100%"] {
            assert!(Style::parse(&CSS.replace("410ms", invalid)).is_err());
        }
    }

    #[test]
    fn cancelled_lift_duration_is_optional_and_independent_of_launch_and_home() {
        let line = "  --phone-lift-cancel-duration: 140ms;";
        assert!(CSS.contains(line));
        let stock = Style::parse(CSS).unwrap();
        assert_eq!(stock.lift_cancel_duration, 0.14);
        assert_eq!(Style::parse(&CSS.replace(line, "")).unwrap(), stock);
        for (value, seconds) in [("0ms", 0.), ("750ms", 0.75)] {
            let edited = CSS.replace(line, &line.replace("140ms", value));
            assert_eq!(Style::parse(&edited).unwrap(), Style { lift_cancel_duration: seconds, ..stock });
        }
        for invalid in ["-1ms", "751ms", "0.5s", "100%"] {
            assert!(Style::parse(&CSS.replace(line, &line.replace("140ms", invalid))).is_err());
        }
        assert!(Style::parse(&CSS.replace(line, &format!("{line}\n{line}"))).is_err());
    }

    #[test]
    fn search_morph_respects_speed_limits_and_existing_layouts() {
        let line = "  --phone-search-duration: 340ms;";
        assert!(CSS.contains(line));
        assert_eq!(Style::parse(CSS).unwrap().search_duration, 0.34);
        assert_eq!(Style::parse(&CSS.replace(line,"")).unwrap().search_duration, 0.32);
        assert_eq!(Style::parse(&CSS.replace("search-duration: 340ms", "search-duration: 0ms")).unwrap().search_duration, 0.);
        assert!(Style::parse(&CSS.replace("search-duration: 340ms", "search-duration: 651ms")).is_err());
    }

    #[test]
    fn document_headers_are_optional_and_honor_an_opaque_skin() {
        let field = "--window-header-opacity: 54%;";
        assert!(CSS.contains(field));
        assert_eq!(Style::parse(&CSS.replace(field, "")).unwrap(), Style::parse(CSS).unwrap());
        assert_eq!(Style::parse(&CSS.replace(field, "--window-header-opacity: 100%;")).unwrap().header_opacity, 1.);
        assert!(Style::parse(&CSS.replace(field, "--window-header-opacity: 31%;")).is_err());
    }

    #[test]
    fn icon_corners_and_gesture_indicator_are_optional_and_bounded() {
        let legacy = CSS
            .lines()
            .filter(|line| !line.contains("--phone-indicator") && !line.contains("--icon-radius"))
            .collect::<alloc::vec::Vec<_>>()
            .join("\n");
        assert_eq!(Style::parse(&legacy).unwrap(), Style::parse(CSS).unwrap());
        let custom = CSS
            .replace("radius: 24%", "radius: 50%")
            .replace("height: 3px", "height: 2px")
            .replace("width: 34%", "width: 25%");
        let style = Style::parse(&custom).unwrap();
        assert_eq!(style.icon_radius, 0.5);
        assert_eq!(style.phone_pointer, PhonePointer::Touch);
        assert!(Style::parse(&CSS.replace("pointer: touch", "pointer: arrow")).is_err());
        assert_eq!(
            Style::parse(&CSS.replace("pointer: touch", "pointer: cursor"))
                .unwrap()
                .phone_pointer,
            PhonePointer::Cursor
        );
        assert_eq!(style.indicator_height, 2.);
        assert_eq!(style.indicator_width, 0.25);
        assert_eq!(style.indicator_fade, 0.3);
        assert_eq!(style.indicator_linger, 0.55);
        assert!(Style::parse(&CSS.replace("fade: 300ms", "fade: 1200ms")).is_err());
        assert!(Style::parse(&CSS.replace("linger: 550ms", "linger: -1ms")).is_err());
        assert!(Style::parse(&CSS.replace("radius: 24%", "radius: 51%")).is_err());
        assert!(Style::parse(&CSS.replace("height: 3px", "height: 1px")).is_err());
        assert!(Style::parse(&CSS.replace("width: 34%", "width: 8%")).is_err());
    }

    #[test]
    fn desktop_styles_are_additive_and_cannot_replace_required_properties(){
        let legacy=CSS.lines().filter(|s|!s.contains("--desktop-")).collect::<alloc::vec::Vec<_>>().join("\n");
        let stock=Style::parse(CSS).unwrap();
        assert_eq!(Style::parse(&legacy).unwrap(), Style {
            desktop_flow: false, desktop_duration: 0.32, ..stock
        });
        let custom=CSS.replace("desktop-icon: 48px","desktop-icon: 64px")
            .replace("desktop-side: left","desktop-side: right")
            .replace("desktop-files: all","desktop-files: folder");
        let style=Style::parse(&custom).unwrap();
        assert!(style.desktop_right);
        assert_eq!(style.desktop_icon,64.);
        assert_eq!(style.desktop_files,DesktopFiles::Folder);
        assert!(Style::parse(&CSS.replace("--dock-gap: 14px;", "")).is_err());
        assert!(Style::parse(&CSS.replace("desktop-icon: 48px","desktop-icon: 2px")).is_err());
    }

    #[test]
    fn home_widgets_preserve_v1_and_are_strictly_registered() {
        let before = HTML.split("<nav id=\"phone-widgets\">").next().unwrap();
        let legacy = format!("{before}</main>");
        assert_eq!(Skin::parse(&legacy, CSS).unwrap().widgets, [2]);
        assert_eq!(Skin::stock().widgets, [0, 1]);
        let swap = HTML
            .replacen("\"clock\"", "\"tmp\"",1)
            .replace("\"calendar\"", "\"clock\"")
            .replace("\"tmp\"", "\"calendar\"");
        assert_eq!(Skin::parse(&swap, CSS).unwrap().widgets, [1, 0]);
        for invalid in ["digital", "exec", "calendar"] {
            assert!(Skin::parse(&HTML.replacen("clock", invalid,1), CSS).is_err());
        }
        assert_eq!(
            Style::parse(&CSS.replace("height: 24%", "height: 0%"))
                .unwrap()
                .widget_height,
            0.
        );
        assert!(Style::parse(&CSS.replace("size: 14px", "size: 22px")).is_err());
    }

    #[test]
    fn center_palette_cannot_authorize_unregistered_actions_or_break_older_skins() {
        let old=HTML.split("<nav id=\"phone-controls-more\">").next().unwrap();
        let legacy=Skin::parse(&format!("{old}</main>"),CSS).unwrap();
        assert!(legacy.extra_buttons.is_empty() && legacy.center_editor.is_empty());
        let s=Skin::stock();
        assert_eq!(s.extra_buttons,[1,2,4]);
        assert_eq!(s.center_editor,[0,1,2,3,4]);
        assert!(Skin::parse(&HTML.replace("recent","terminal"),CSS).is_err());
        assert!(Skin::parse(&HTML.replace("\"badges\"","\"preview\""),CSS).is_err());
        assert!(Style::parse(&CSS.replace("--center-edit-height: 62px","--center-edit-height: 16px")).is_err());
    }

    #[test]
    fn home_style_sheet_respects_order_visibility_and_older_skins() {
        let head = HTML.split("<nav id=\"phone-customize\">").next().unwrap();
        let old = Skin::parse(&format!("{head}</main>"), CSS).unwrap();
        assert_eq!(old.customize, [0, 1, 2, 3, 4, 5]);
        let custom = format!("{head}<nav id=\"phone-customize\"><button data-action=\"glass\"></button><button data-action=\"size\"></button></nav></main>");
        assert_eq!(Skin::parse(&custom, CSS).unwrap().customize, [4, 3]);
        for id in ["terminal", "exec", "size"] {
            assert!(Skin::parse(&custom.replace("glass", id), CSS).is_err());
        }
        assert!(Style::parse(&CSS.replace("customize-duration: 320ms", "customize-duration: 920ms")).is_err());
    }

    #[test]
    fn sdk_registry_and_installed_skin_match() {
        let s = Skin::stock();
        assert_eq!(s.dock, AppKind::DOCK);
        assert_eq!(s.launcher.len() + 1, chrome::LAUNCH.len());
        assert!(s.launcher.iter().all(|&i|chrome::LAUNCH[i].kind != AppKind::Video));
        assert!(s.launcher.iter().any(|&i|chrome::LAUNCH[i].key() == "contacts"));
        assert_eq!(&chrome::LAUNCH.map(|e| e.key())[..actions::DESTINATIONS.len()], &actions::DESTINATIONS);
        assert_eq!(s.panel, [0, 1, 5, 6, 2, 3, 4]);
        assert_eq!(s.status, [0,1,2,3]);
        assert!(Skin::parse(&HTML.replace("wired", "shell"), CSS).is_err());
        assert!(Skin::parse(&HTML.replace("wired", "cellular"), CSS).is_err());
        assert_eq!(s.window, [0, 1, 2]);
        assert_eq!(s.quick, [0, 1, 2, 3]);
        assert_eq!(s.style.center_width, 416.);
        assert!(s.style.controls.liquid);
        assert!(Skin::parse(HTML, &CSS.replace("--control-material: liquid", "--control-material: plain")).is_ok_and(|s| !s.style.controls.liquid));
        for edit in ["--control-material: smooth", "--control-duration: 651ms","--control-transmission: 101%"] {
            let key = edit.split_once(':').unwrap().0;
            let original = CSS.lines().map(str::trim).find(|l|l.starts_with(key)).unwrap();
            assert!(Skin::parse(HTML, &CSS.replace(original, &format!("{edit};"))).is_err());
        }
        assert!(Skin::parse(&HTML.replace("quiet", "exec"), CSS).is_err());
        assert!(Skin::parse(&HTML.replacen("quiet", "sound", 1), CSS).is_ok());
        // The phone already contains sound, a second binding is ambiguous.
        assert!(Skin::parse(&HTML.replace("quiet", "sound"), CSS).is_err());
        assert_eq!(s.controls, [0,1,2,4,3,9,7,10,6]);
        assert_eq!(s.levels,[0,1]);
        assert!(s.shortcuts.is_empty());
        let pinned = HTML.replace("<nav id=\"phone-status\">",
            "<nav id=\"phone-shortcuts\"><button data-action=\"browser\"></button></nav><nav id=\"phone-status\">");
        assert_eq!(Skin::parse(&pinned, CSS).unwrap().shortcuts.len(), 1);
        assert!(Style::parse(&CSS.replace("320ms","950ms")).is_err());
        assert!(Style::parse(&CSS.replace("split: 50%", "split: 0%")).is_err());
        assert!(Skin::parse(&HTML.replace("brightness", "run"), CSS).is_err());
        let legacy = format!("{}</main>", HTML.split("<nav id=\"phone-controls\">").next().unwrap());
        let previous = Skin::parse(&legacy, CSS).unwrap();
        assert_eq!(previous.controls, [0,3,4,2]);
        assert_eq!(s.style.dock_gap, 14.);
        assert!(
            Skin::parse(
                &HTML
                    .replace("minimize", "_")
                    .replacen("close", "minimize", 1)
                    .replace("\"_\"", "\"close\""),
                CSS
            )
            .is_ok()
        );
    }

    #[test]
    fn bad_syntax_unknown_actions_and_bad_units_are_rejected() {
        for html in [
            HTML.replace("1", "2"),
            HTML.replace("close", "shell"),
            HTML.replace("browser", "editor"),
            HTML.replace("keyboard", "terminal"),
            HTML.replace("launcher\"", "files\""),
            format!("{HTML}<script>"),
            HTML.replace("minimize", "minimize\" onclick=\"anything"),
            HTML.repeat(4),
        ] {
            assert!(Skin::parse(&html, CSS).is_err());
        }
        for css in [
            CSS.replace("30px", "NaN"),
            CSS.replace("14px", "-1px"),
            CSS.replace("26%", "51%"),
            {
                let field = CSS.lines().map(str::trim)
                    .find(|line| line.starts_with("--dock-opacity:")).unwrap();
                CSS.replace(field, "--dock-opacity: 14px;")
            },
            CSS.replace("dots", "symbols")
                .replace("--window-side", "--foo"),
            CSS.replace("right;", "left; --window-side: right;"),
            CSS.replace("4;", "99;"),
            CSS.replace("right", "url(file)"),
        ] {
            assert_ne!(css, CSS, "invalid fixture must actually change the stylesheet");
            assert!(Skin::parse(HTML, &css).is_err(), "accepted invalid stylesheet {css}");
        }
    }

    #[test]
    fn saving_settings_keeps_shell_unchanged_and_recovers_last_good_view() {
        let mut d = Desktop::new(alloc::boxed::Box::new(ShellPort::demo("test", "software")));
        d.settings_design(ShellDesign::Edit);
        let css = SETTINGS.css.replace("232px", "250px");
        d.sys.write_file(SETTINGS.style, css.as_bytes()).unwrap();
        d.reload_saved(SETTINGS.style);
        assert_ne!(d.ui.settings_design, Design::default());
        let good = d.ui.settings_design;
        d.sys.write_file(SETTINGS.layout, b"bad").unwrap();
        d.reload_saved(SETTINGS.layout);
        assert_eq!(d.ui.settings_design, good);
        assert_eq!(SETTINGS.load(d.sys.as_mut()), Some(good));
        assert_eq!(d.skin, Skin::stock());
        assert!(d.sys.read_limited(SETTINGS.applied, 5).is_none());
        d.settings_design(ShellDesign::Reset);
        assert_eq!(d.ui.settings_design, Design::default());
        assert_eq!(d.sys.read_file(SETTINGS.layout).unwrap(), b"bad");
    }

    #[test]
    fn save_applies_both_files_and_restart_rejects_broken_drafts() {
        let mut d = Desktop::new(alloc::boxed::Box::new(ShellPort::demo("test", "software")));
        d.shell_design(ShellDesign::Edit);
        assert_eq!(d.windows.len(), 1);
        let css = CSS
            .replace("14px", "19px")
            .replace("symbols", "dots")
            .replace("right", "left");
        d.sys.write_file(STYLE, css.as_bytes()).unwrap();
        d.reload_saved(STYLE);
        assert_eq!(d.skin.style.dock_gap, 19.);
        assert!(d.skin.style.dots && d.skin.style.left);
        let snapshot = d.sys.read_file(APPLIED).unwrap();
        d.sys.write_file(LAYOUT, b"bad").unwrap();
        d.reload_saved(LAYOUT);
        assert_eq!(d.skin, Skin::load(d.sys.as_mut()));
        assert_eq!(d.skin.style.dock_gap, 19.);
        assert_eq!(snapshot, d.sys.read_file(APPLIED).unwrap());
        d.shell_design(ShellDesign::Reset);
        assert_eq!(d.skin, Skin::stock());
        assert_eq!(d.skin, Skin::load(d.sys.as_mut()));
        d.shell_design(ShellDesign::Edit);
        assert_eq!(d.sys.read_file(LAYOUT).unwrap(), b"bad");
        for n in [0, 1, 2, 7, 34, snapshot.len() - 1] {
            let mut bad = snapshot.clone();
            bad[n] ^= 1;
            assert!(SHELL.decode(&bad).is_none());
            assert!(SHELL.decode(&snapshot[..n]).is_none());
        }
    }
}
