//! Bounded layout for the monitor. Each measurement and setting is mapped
//! to a whitelisted SDK item. Templates cannot supply a command or a value.
use crate::apps::layout::{Document, Order, Style, Surface};
use alloc::string::String;
use orbita_abi::shell_actions as sdk;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Design {
    pub(super) tabs: Order<2>,
    pub(super) activity: Order<8>,
    pub(super) options: Order<3>,
    pub(super) readings: Order<10>,
    pub(in crate::apps) surface: Surface,
    pub(super) card: Surface,
    pub(super) signal: Surface,
    pub(super) inset: f32,
    pub(super) gap: f32,
    pub(super) radius: f32,
    pub(super) tab_h: f32,
    pub(super) tab_w: f32,
    pub(super) chart: f32,
    pub(super) row: f32,
    pub(super) level: f32,
    pub(super) tilt: bool,
    pub(super) curve: bool,
    pub(super) split: bool,
    pub(super) wide_min: f32,
    pub(super) wide_column: f32,
}

impl Design {
    pub(crate) fn parse(html: &str, css: &str) -> Result<Self, String> {
        let mut h = Document::read(html)?;
        let mut c = Style::read(css)?;
        let tabs = h.nav("monitor-tabs", sdk::MONITOR_TABS, &sdk::MONITOR_TABS)?;
        h.nav("monitor-header", sdk::MONITOR_HEADER, &["style"])?;
        let design = Self {
            tabs,
            activity: h.nav("monitor-activity", sdk::MONITOR_ACTIVITY, &[])?,
            options: h.nav("monitor-options", sdk::MONITOR_OPTIONS, &[])?,
            readings: h.nav("monitor-readings", sdk::MONITOR_READINGS, &[])?,
            surface: c.surface()?,
            card: c.pair("--card-dark", "--card-light")?,
            signal: c.accent_pair("--signal-dark", "--signal-light")?,
            inset: c.px("--inset", 6, 32)?,
            gap: c.px("--gap", 4, 28)?,
            radius: c.px("--radius", 0, 40)?,
            tab_h: c.px("--tabs-height", 38, 64)?,
            tab_w: c.px("--tabs-width", 184, 440)?,
            chart: c.px("--chart-height", 128, 288)?,
            row: c.px("--row-height", 44, 78)?,
            level: c.px("--level-size", 72, 172)?,
            tilt: c.choice("--level-motion", &["on", "off"])? == 0,
            curve: c.choice("--plot", &["curve", "bars"])? == 0,
            split: c.has("--wide-layout") && c.choice("--wide-layout", &["split", "stack"])? == 0,
            wide_min: if c.has("--wide-min") {
                c.px("--wide-min", 700, 1440)?
            } else {
                840.
            },
            wide_column: if c.has("--wide-column") {
                c.percent("--wide-column", 30, 52)?
            } else {
                0.36
            },
        };
        h.end()?;
        c.end()?;
        Ok(design)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const HTML: &str = include_str!("../../../../../assets/apps/monitor/v1/layout.html");
    const CSS: &str = include_str!("../../../../../assets/apps/monitor/v1/style.css");

    #[test]
    fn wide_preferences_are_optional_and_bounded() {
        let stock = Design::parse(HTML, CSS).unwrap();
        assert!(stock.split);
        assert_eq!(stock.wide_min, 840.);
        assert_eq!(stock.wide_column, 0.36);
        let old = CSS
            .lines()
            .filter(|line| !line.contains("--wide-"))
            .collect::<alloc::vec::Vec<_>>()
            .join("\n");
        assert!(!Design::parse(HTML, &old).unwrap().split);
        for css in [
            CSS.replace("840px", "699px"),
            CSS.replace("36%", "53%"),
            CSS.replace("split", "wide"),
        ] {
            assert!(Design::parse(HTML, &css).is_err());
        }
    }

    #[test]
    fn layout_can_hide_position_but_cannot_supply_commands_or_invalid_units() {
        let stock = Design::parse(HTML, CSS).unwrap();
        let next = Design::parse(
            &HTML.replace("<button data-action=\"position\"></button>", ""),
            &CSS.replace("curve", "bars").replace("124px", "98px"),
        )
        .unwrap();
        assert_ne!(stock.readings, next.readings);
        assert!(!next.curve);
        assert_eq!(next.level, 98.);
        for change in ["light", "set brightness 100", "location", "../oops"] {
            assert!(Design::parse(&HTML.replace("position", change), CSS).is_err());
        }
        assert!(Design::parse(HTML, &CSS.replace("124px", "175px")).is_err());
        assert!(Design::parse(HTML, &CSS.replace("50px", "48%")).is_err());
    }
}
