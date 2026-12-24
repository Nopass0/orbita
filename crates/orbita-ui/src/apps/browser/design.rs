//! Versioned browser chrome. Web documents cannot load this action table.
use crate::apps::layout::{Document, Order, Style, Surface};
use alloc::string::String;
use orbita_abi::shell_actions as sdk;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Design {
    pub(super) tools: Order<14>,
    pub(super) phone: Order<8>,
    pub(super) menu: Order<15>,
    pub(super) home: Order<6>,
    pub(super) library: Order<4>,
    pub(in crate::apps) surface: Surface,
    pub(super) bar: Surface,
    pub(super) address: Surface,
    pub(super) paper: Surface,
    pub(super) header: bool,
    pub(super) width: f32,
    pub(super) tab_radius: f32,
    pub(super) height: f32,
    pub(super) phone_height: f32,
    pub(super) bottom: bool,
    pub(super) address_radius: f32,
    pub(super) inset: f32,
    pub(super) icon: f32,
    pub(super) background: usize,
    pub(super) home_width: f32,
    pub(super) home_radius: f32,
    pub(super) links: bool,
    pub(super) recent: bool,
    pub(super) reading: f32,
}

impl Design {
    pub(crate) fn parse(html: &str, css: &str) -> Result<Self, String> {
        let mut doc = Document::read(html)?;
        let mut s = Style::read(css)?;
        let view = Self {
            tools: doc.nav("browser-tools", sdk::BROWSER_TOOLS, &["address", "menu"])?,
            phone: doc.nav(
                "browser-phone",
                sdk::BROWSER_PHONE,
                &["address", "menu", "tabs"],
            )?,
            menu: doc.nav(
                "browser-menu",
                sdk::BROWSER_MENU,
                &["new", "settings", "style"],
            )?,
            home: doc.nav("browser-home", sdk::BROWSER_HOME, &[])?,
            library: doc.nav(
                "browser-library",
                sdk::BROWSER_LIBRARY,
                &["bookmarks", "history", "downloads", "settings"],
            )?,
            surface: s.surface()?,
            bar: s.pair("--toolbar-dark", "--toolbar-light")?,
            address: s.pair("--address-dark", "--address-light")?,
            paper: s.pair("--page-dark", "--page-light")?,
            header: s.choice("--tabs", &["header", "separate"])? == 0,
            width: s.px("--tab-width", 116, 288)?,
            tab_radius: s.px("--tab-radius", 0, 18)?,
            height: s.px("--toolbar-height", 42, 72)?,
            phone_height: s.px("--phone-toolbar-height", 54, 84)?,
            bottom: s.choice("--phone-position", &["bottom", "top"])? == 0,
            address_radius: s.px("--address-radius", 0, 32)?,
            inset: s.px("--inset", 8, 28)?,
            icon: s.px("--icon-size", 16, 24)?,
            background: s.choice("--home-background", &["sky", "plain", "accent"])?,
            home_width: s.px("--home-width", 360, 900)?,
            home_radius: s.px("--home-radius", 0, 30)?,
            links: s.choice("--home-links", &["show", "hide"])? == 0,
            recent: s.choice("--home-recent", &["show", "hide"])? == 0,
            reading: s.px("--reading-width", 480, 1920)?,
        };
        doc.end()?;
        s.end()?;
        Ok(view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const HTML: &str = include_str!("../../../../../assets/apps/browser/v1/layout.html");
    const CSS: &str = include_str!("../../../../../assets/apps/browser/v1/style.css");

    #[test]
    fn browser_chrome_accepts_reordering_not_navigation_code() {
        let base = Design::parse(HTML, CSS).unwrap();
        assert!(base.header && base.bottom);
        let changed = Design::parse(
            &HTML.replacen("data-action=\"back\"", "data-action=\"tabs\"", 1),
            &CSS.replace("bottom", "top").replace("header", "separate"),
        )
        .unwrap();
        assert!(!changed.bottom && !changed.header);
        assert_eq!(
            sdk::BROWSER_TOOLS[changed.tools.iter().next().unwrap()],
            "tabs"
        );
        assert!(Design::parse(&HTML.replace("\"address\"", "\"save\""), CSS).is_err());
        assert!(Design::parse(&HTML.replace("\"settings\"", "\"launch\""), CSS).is_err());
        assert!(Design::parse(HTML, &CSS.replace("204px", "12px")).is_err());
        assert!(Design::parse(HTML, &CSS.replace("#FFFFFF", "#020305")).is_err());
    }
}
