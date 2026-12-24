//! A parsed settings view. This file contains only the contract of the
//! named actions and property limits, the shipped design lives under assets/.

use super::Section;
use crate::shell::skin::{LIMIT, number, section, take};
use alloc::{format, string::String, vec::Vec};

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
        let nav = section(&mut html, "settings-nav")?;
        let items = section(&mut html, "appearance")?;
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
        if seen.len() != 7 {
            return Err("settings.css — v1".into());
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            .replace("network", "account")
            .replace("a1", "network")
            .replace("<button data-action=\"effects\"></button>", "");
        let d = Design::parse(&reorder, &css.replace("color", "mono")).unwrap();
        assert!(!d.color);
        assert_eq!(d.pages[0], Section::Network);
        assert_eq!(d.visible, 4);
        for bad in [
            html.replace("desktop", "display"),
            html.replace("theme", "exec"),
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
