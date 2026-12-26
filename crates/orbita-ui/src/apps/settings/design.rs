//! A parsed settings view. This file contains only the contract of the
//! named actions and property limits, the shipped design lives under assets/.

use super::Section;
use crate::shell::skin::{LIMIT, number, section, take};
use alloc::{format, string::String, vec::Vec};
use orbita_abi::shell_actions::{DESKTOP_OPTIONS, DISPLAY_OPTIONS, MONITOR_ACTIONS, NETWORK_OPTIONS};

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(super) enum Part {
    #[default]
    Theme,
    Accent,
    Wallpaper,
    Effects,
    Interface,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Blocks<const N: usize> {
    items: [&'static str; N],
    count: usize,
}

impl<const N: usize> Blocks<N> {
    fn parse(
        doc: &mut &str,
        slot: &str,
        names: [&'static str; N],
        required: &str,
    ) -> Result<Self, String> {
        // Keep settings documents exported before the section was introduced valid.
        if !doc
            .trim_start()
            .starts_with(&format!("<nav id=\"{slot}\">"))
        {
            return Ok(Self {
                items: names,
                count: N,
            });
        }
        let rows = section(doc, slot)?;
        if !rows.contains(&required) || rows.len() > N {
            return Err(format!("settings.html — {required}"));
        }
        let mut items = names;
        let count = rows.len();
        for (slot, item) in items.iter_mut().zip(rows) {
            *slot = names
                .into_iter()
                .find(|s| *s == item)
                .ok_or("settings.html")?;
        }
        Ok(Self { items, count })
    }

    pub(super) fn iter(self) -> impl ExactSizeIterator<Item = &'static str> {
        self.items.into_iter().take(self.count)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Design {
    pub(super) pages: [Section; Section::ALL.len()],
    pub(super) parts: [Part; 5],
    pub(super) visible: usize,
    pub(super) sidebar: f32,
    pub(super) step: f32,
    pub(super) radius: f32,
    pub(super) preview: f32,
    pub(super) columns: usize,
    pub(super) gap: f32,
    pub(super) color: bool,
    pub(super) spectrum: bool,
    pub(super) desktop: Blocks<7>,
    pub(super) display: Blocks<{ DISPLAY_OPTIONS.len() }>,
    pub(super) network: Blocks<{ NETWORK_OPTIONS.len() }>,
    pub(super) developer: Blocks<6>,
    pub(super) monitors: Blocks<{ MONITOR_ACTIONS.len() }>,
    pub(super) map_height: f32,
    pub(super) display_row: f32,
    pub(super) bezel: f32,
    pub(super) control: f32,
    pub(super) spacing: f32,
    pub(super) touch: f32,
    pub(super) mixer_icons: bool,
    pub(super) mixer_glass: bool,
    pub(super) meter_height: f32,
}

impl Default for Design {
    fn default() -> Self {
        Self::parse(
            include_str!("../../../../../assets/settings/v1/layout.html"),
            include_str!("../../../../../assets/settings/v1/style.css"),
        )
        .expect("shipped settings design")
    }
}

impl Design {
    pub(crate) fn parse(mut html: &str, css: &str) -> Result<Self, String> {
        if html.len() > LIMIT || css.len() > LIMIT {
            return Err("8 KiB".into());
        }
        take(&mut html, "<main data-version=\"1\">")?;
        let mut nav = section(&mut html, "settings-nav")?;
        if !nav.contains(&"developer") && nav.len()+1==Section::ALL.len(){
            nav.push("developer");
        }
        let items = section(&mut html, "appearance")?;
        let desktop = Blocks::parse(&mut html, "desktop-options", DESKTOP_OPTIONS, "interface")?;
        let display = Blocks::parse(&mut html, "display-options", DISPLAY_OPTIONS, "monitor")?;
        let monitors = Blocks::parse(&mut html, "monitor-actions", MONITOR_ACTIONS, "arrange")?;
        let network = Blocks::parse(&mut html, "network-options", NETWORK_OPTIONS, "ethernet")?;
        let developer = Blocks::parse(&mut html,"developer-options",orbita_abi::shell_actions::DEVELOPER_OPTIONS,"mode")?;
        take(&mut html, "</main>")?;
        if !html.trim().is_empty()
            || nav.len() != Section::ALL.len()
            || !items.contains(&"theme")
            || !items.contains(&"interface")
        {
            return Err("settings.html — navigation".into());
        }
        let mut pages = Section::ALL;
        for (s, key) in pages.iter_mut().zip(nav) {
            *s = Section::ALL
                .into_iter()
                .find(|s| s.key() == key)
                .ok_or("settings.html")?;
        }
        let mut parts = [Part::default(); 5];
        for (part, key) in parts.iter_mut().zip(items.iter()) {
            *part = match *key {
                "theme" => Part::Theme,
                "accent" => Part::Accent,
                "wallpaper" => Part::Wallpaper,
                "effects" => Part::Effects,
                "interface" => Part::Interface,
                _ => return Err("settings.html".into()),
            };
        }
        let mut out = Design {
            pages,
            parts,
            visible: items.len(),
            sidebar: 0.,
            step: 0.,
            radius: 0.,
            preview: 0.,
            columns: 0,
            gap: 0.,
            color: false,
            spectrum: false,
            desktop,
            display,
            network,
            developer,
            monitors,
            map_height: 164.,
            display_row: 54.,
            bezel: 3.,
            control: 222.,
            spacing: 14.,
            touch: 44.,
            mixer_icons: true,
            mixer_glass: true,
            meter_height: 4.,
        };
        let body = css
            .trim()
            .strip_prefix(":root")
            .map(str::trim)
            .and_then(|s| s.strip_prefix('{'))
            .and_then(|s| s.strip_suffix('}'))
            .ok_or("settings.css")?;
        let mut seen = Vec::new();
        for line in body.split(';').map(str::trim).filter(|v| !v.is_empty()) {
            let (key, v) = line.split_once(':').ok_or("settings.css")?;
            let (key, v) = (key.trim(), v.trim());
            let bad = || format!("settings.css — {:.48}", line);
            if seen.contains(&key) {
                return Err(bad());
            }
            seen.push(key);
            let px = |lo, hi| number(v, "px", lo, hi).map(f32::from).ok_or_else(bad);
            match key {
                "--sidebar-width" => out.sidebar = px(202, 292)?,
                "--navigation-height" => out.step = px(34, 68)?,
                "--group-radius" => out.radius = px(0, 30)?,
                "--theme-height" => out.preview = px(84, 210)?,
                "--wallpaper-columns" => {
                    out.columns = number(v, "", 2, 8).ok_or_else(bad)? as usize
                }
                "--wallpaper-gap" => out.gap = px(8, 24)?,
                "--control-width" => out.control = px(180, 320)?,
                "--section-gap" => out.spacing = px(8, 32)?,
                "--touch-height" => out.touch = px(40, 56)?,
                "--display-map-height" => out.map_height = px(128, 300)?,
                "--display-row-height" => out.display_row = px(48, 80)?,
                "--display-bezel" => out.bezel = px(1, 6)?,
                "--mixer-icons" | "--mixer-glass" => {
                    let on = match v {
                        "on" => true,
                        "off" => false,
                        _ => return Err(bad()),
                    };
                    if key == "--mixer-icons" { out.mixer_icons = on; } else { out.mixer_glass = on; }
                }
                "--meter-height" => out.meter_height = px(0, 6)?,
                "--accent-picker" => {
                    out.spectrum = match v {
                        "spectrum" => true,
                        "presets" => false,
                        _ => return Err(bad()),
                    }
                }
                "--navigation-icons" => {
                    out.color = match v {
                        "color" => true,
                        "mono" => false,
                        _ => return Err(bad()),
                    }
                }
                _ => return Err(bad()),
            }
        }
        if seen
            .iter()
            .filter(|&&s| {
                !matches!(
                    s,
                    "--accent-picker"
                        | "--control-width"
                        | "--section-gap"
                        | "--touch-height"
                        | "--display-map-height"
                        | "--display-row-height"
                        | "--display-bezel"
                        | "--mixer-icons"
                        | "--mixer-glass"
                        | "--meter-height"
                )
            })
            .count()
            != 7
        {
            return Err("settings.css — v1".into());
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preference_blocks_accept_existing_layouts_and_require_recovery_controls() {
        let html = include_str!("../../../../../assets/settings/v1/layout.html");
        let css = include_str!("../../../../../assets/settings/v1/style.css");
        let old = format!(
            "{}</main>",
            html.split("<nav id=\"desktop-options\">").next().unwrap()
        );
        let old_css = format!("{}}}", css.split("--control-width").next().unwrap());
        let old_design = Design::parse(&old, &old_css).unwrap();
        assert_eq!(old_design, Design::parse(html, css).unwrap());
        let modified = html
            .replace("<button data-action=\"frequency\"></button>", "")
            .replace("launcher", "swap")
            .replace("panel", "launcher")
            .replace("swap", "panel");
        let new = Design::parse(&modified, &css.replace("222px", "260px")).unwrap();
        assert_eq!(new.control, 260.);
        assert_eq!(new.desktop.iter().next(), Some("launcher"));
        assert_eq!(new.display.iter().len(), DISPLAY_OPTIONS.len() - 1);
        assert!(Design::parse(&html.replace("monitor", "frequency"), css).is_err());
        assert!(Design::parse(&html.replace("pointer", "shell"), css).is_err());
        assert!(Design::parse(html, &css.replace("44px", "12px")).is_err());
    }

    #[test]
    fn settings_contract_checks_resources_reordering_omissions_and_limits() {
        assert_eq!(
            Section::ALL.map(Section::key),
            orbita_abi::shell_actions::SETTINGS
        );
        let html = include_str!("../../../../../assets/settings/v1/layout.html");
        let css = include_str!("../../../../../assets/settings/v1/style.css");
        let reorder = html
            .replace("account", "a1")
            .replace("data-action=\"network\"", "data-action=\"account\"")
            .replace("a1", "network")
            .replace("<button data-action=\"effects\"></button>", "");
        let d = Design::parse(&reorder, &css.replace("color", "mono")).unwrap();
        assert!(!d.color);
        assert_eq!(d.pages[0], Section::Network);
        assert_eq!(d.visible, 4);
        for bad in [
            html.replace("desktop", "display"),
            html.replace("theme", "exec"),
            html.replace("cellular", "run"),
            html.replace("airplane", "ethernet"),
            html.replace("sound", "terminal"),
            html.replace("1", "2"),
            format!("{html}<p>"),
        ] {
            assert!(Design::parse(&bad, css).is_err());
        }
        for bad in [
            css.replace("5;", "10;"),
            css.replace("16px", "40%"),
            css.replace("232px", "0px"),
            css.replace("color", "gradient"),
            css.replace("12px;", "12px; --wallpaper-gap: 14px;"),
        ] {
            assert!(Design::parse(html, &bad).is_err());
        }
    }
}
