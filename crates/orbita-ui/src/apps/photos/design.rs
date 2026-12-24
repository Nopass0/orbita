//! The view keeps action identifiers and numeric values only. A rejected
//! document cannot replace a previously usable set of controls.
use crate::apps::layout::{Document, Order, Style, Surface};
use alloc::string::String;
use orbita_abi::shell_actions as sdk;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Design {
    pub(super) tools: Order<12>,
    pub(super) status: Order<9>,
    pub(super) top: Order<6>,
    pub(super) phone: Order<10>,
    pub(super) menu: Order<15>,
    pub(super) library: Order<5>,
    pub(in crate::apps) surface: Surface,
    pub(super) canvas: Surface,
    pub(super) floating: Surface,
    pub(crate) bar: f32,
    pub(super) step: f32,
    pub(super) icon: f32,
    pub(super) radius: f32,
    pub(super) footer: f32,
    pub(super) film: bool,
    pub(super) overlay: bool,
    pub(super) strip: f32,
    pub(super) round: f32,
    pub(super) opacity: f32,
    pub(super) gap: f32,
    pub(super) corner: f32,
    pub(super) margin: f32,
    pub(super) info: f32,
    pub(crate) cinema: bool,
    pub(super) tap: f32,
    pub(super) inset: f32,
    pub(super) compact: f32,
    pub(super) thumb: f32,
    pub(super) spacing: f32,
    pub(super) slide: f64,
}

impl Design {
    pub(crate) fn parse(html: &str, css: &str) -> Result<Self, String> {
        let mut doc = Document::read(html)?;
        let mut style = Style::read(css)?;
        let d = Self {
            tools: doc.nav("photos-tools", sdk::PHOTOS_TOOLS, &["menu"])?,
            status: doc.nav("photos-status", sdk::PHOTOS_STATUS, &[])?,
            top: doc.nav("photos-top", sdk::PHOTOS_TOP, &["gallery", "menu"])?,
            phone: doc.nav("photos-phone", sdk::PHOTOS_PHONE, &[])?,
            menu: doc.nav("photos-menu", sdk::PHOTOS_MENU, &["style"])?,
            library: doc.nav("photos-library", sdk::PHOTOS_LIBRARY, &["all"])?,
            surface: style.surface()?,
            canvas: style.pair("--canvas-dark", "--canvas-light")?,
            floating: style.pair("--floating-dark", "--floating-light")?,
            bar: style.px("--toolbar-width", 136, 576)?,
            step: style.px("--toolbar-button", 28, 48)?,
            icon: style.px("--icon-size", 15, 24)?,
            radius: style.px("--control-radius", 0, 24)?,
            footer: style.px("--status-height", 32, 68)?,
            film: style.choice("--filmstrip", &["on", "off"])? == 0,
            overlay: style.choice("--strip-placement", &["overlay", "docked"])? == 0,
            strip: style.px("--strip-height", 38, 88)?,
            round: style.px("--strip-radius", 0, 40)?,
            opacity: style.percent("--strip-opacity", 60, 100)?,
            gap: style.px("--strip-gap", 1, 10)?,
            corner: style.px("--thumbnail-radius", 0, 16)?,
            margin: style.px("--image-margin", 0, 60)?,
            info: style.px("--info-width", 212, 356)?,
            cinema: style.choice("--phone-theme", &["cinema", "system"])? == 0,
            tap: style.px("--phone-target", 42, 62)?,
            inset: style.px("--phone-margin", 4, 30)?,
            compact: style.px("--phone-strip", 24, 54)?,
            thumb: style.px("--gallery-thumb", 100, 260)?,
            spacing: style.px("--gallery-gap", 2, 28)?,
            slide: style.seconds("--slide-duration", 1, 60)?,
        };
        doc.end()?;
        style.end()?;
        Ok(d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const HTML: &str = include_str!("../../../../../assets/apps/photos/v1/layout.html");
    const CSS: &str = include_str!("../../../../../assets/apps/photos/v1/style.css");
    #[test]
    fn desktop_and_phone_layouts_can_change_independently() {
        let a = Design::parse(HTML, CSS).unwrap();
        let b = Design::parse(
            &HTML.replacen("\"previous\"", "\"folder\"", 1),
            &CSS.replace("overlay", "docked").replace("4s;", "12s;"),
        )
        .unwrap();
        assert_ne!(a.tools, b.tools);
        assert_eq!(a.phone, b.phone);
        assert!(!b.overlay);
        assert_eq!(b.slide, 12.);
        for broken in [
            HTML.replace("\"rotate\"", "\"run\""),
            HTML.replace("\"style\"", "\"gallery\""),
            HTML.replace("\"favorite\"", "\"menu\""),
        ] {
            assert!(Design::parse(&broken, CSS).is_err());
        }
        assert!(Design::parse(HTML, &CSS.replace("4s;", "0s;")).is_err());
    }
}
