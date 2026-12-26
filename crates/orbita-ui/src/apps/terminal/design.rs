//! Terminal v1 layout, loaded once on activation or successful hot reload.
use super::super::layout::{Document, Order, Style, Surface};
use crate::tokens::{TextStyle, text};
use alloc::string::String;
use orbita_abi::shell_actions as sdk;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Design {
    pub(super) tools: Order<3>,
    pub(super) menu: Order<13>,
    pub(super) keys: Order<8>,
    pub(super) start: Order<3>,
    pub(super) guide: Order<5>,
    pub(super) shortcuts: bool,
    pub(super) guide_height: f32,
    pub(super) phone_guide_height: f32,
    pub(super) download_height: f32,
    pub(super) phone_download_height: f32,
    pub(in crate::apps) surface: Surface,
    pub(super) paper: Surface,
    pub(super) header: bool,
    pub(super) action_glass: f32,
    pub(super) tab_width: f32,
    pub(super) radius: f32,
    pub(super) height: f32,
    pub(super) inset: f32,
    pub(super) phone_inset: f32,
    size: f32,
    phone_size: f32,
    leading: f32,
    pub(super) cursor: usize,
    pub(super) blink: bool,
    pub(super) keyboard: bool,
    pub(super) key_height: f32,
    pub(super) marks: bool,
}

impl Design {
    pub(crate) fn parse(html: &str, css: &str) -> Result<Self, String> {
        let mut doc = Document::read(html)?;
        let mut s = Style::read(css)?;
        let result = Self {
            tools: doc.nav("terminal-tabs", sdk::TERMINAL_TABS, &["new", "menu"])?,
            menu: doc.nav("terminal-menu", sdk::TERMINAL_MENU, &["find", "style"])?,
            keys: doc.nav("terminal-keys", sdk::TERMINAL_KEYS, &["tab"])?,
            start: doc.nav_or_default("terminal-start", sdk::TERMINAL_START, &[])?,
            guide: doc.nav_or_default(
                "terminal-guide",
                sdk::TERMINAL_GUIDE,
                &["previous", "page", "next", "close"],
            )?,
            shortcuts: !s.has("--phone-shortcuts")
                || s.choice("--phone-shortcuts", &["show", "hide"])? == 0,
            guide_height: if s.has("--guide-height") {
                s.px("--guide-height", 36, 52)?
            } else {
                40.
            },
            phone_guide_height: if s.has("--phone-guide-height") {
                s.px("--phone-guide-height", 44, 62)?
            } else {
                48.
            },
            download_height: if s.has("--download-height") {
                s.px("--download-height", 52, 84)?
            } else {
                56.
            },
            phone_download_height: if s.has("--phone-download-height") {
                s.px("--phone-download-height", 56, 92)?
            } else {
                62.
            },
            surface: s.surface()?,
            paper: s.pair("--paper-dark", "--paper-light")?,
            header: s.choice("--tabs", &["header", "separate"])? == 0,
            action_glass: if s.has("--phone-action-glass") {
                s.percent("--phone-action-glass", 0, 100)?
            } else {
                0.
            },
            tab_width: s.px("--tab-width", 126, 280)?,
            radius: s.px("--tab-radius", 0, 18)?,
            height: s.px("--phone-tab-height", 42, 62)?,
            inset: s.px("--inset", 12, 36)?,
            phone_inset: s.px("--phone-inset", 10, 26)?,
            size: s.px("--font-size", 11, 24)?,
            phone_size: s.px("--phone-font-size", 12, 21)?,
            leading: s.percent("--line-height", 125, 200)?,
            cursor: s.choice("--cursor", &["bar", "block", "line"])?,
            blink: s.choice("--cursor-blink", &["show", "hide"])? == 0,
            keyboard: s.choice("--phone-keys", &["show", "hide"])? == 0,
            key_height: s.px("--phone-key-height", 36, 62)?,
            marks: s.choice("--command-marks", &["show", "hide"])? == 0,
        };
        doc.end()?;
        s.end()?;
        Ok(result)
    }
    pub(super) fn font(self, touch: bool, zoom: i16) -> TextStyle {
        let size = ((if touch { self.phone_size } else { self.size }) * (100 + zoom) as f32 / 100.)
            .clamp(9., 42.);
        TextStyle {
            size,
            line: crate::math::round(size * self.leading),
            ..text::MONO_MD
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;

    #[test]
    fn guide_accepts_preexisting_skins_reordering_and_bounded_heights() {
        let html = include_str!("../../../../../assets/apps/terminal/v1/layout.html");
        let css = include_str!("../../../../../assets/apps/terminal/v1/style.css");
        let old_layout = format!(
            "{} </main>",
            html.split_once(r#"<nav id="terminal-start">"#).unwrap().0
        );
        let old_css = format!("{} }}", css.split_once("--phone-shortcuts").unwrap().0);
        let stock = Design::parse(html, css).unwrap();
        assert_eq!(Design::parse(&old_layout, &old_css).unwrap(), stock);
        let reordered = html
            .replace("help", "tmp")
            .replace("files", "help")
            .replace("tmp", "files");
        let altered = Design::parse(&reordered, &css.replace("48px;", "58px;")).unwrap();
        assert!(altered.start.iter().eq([1, 0, 2]));
        assert_eq!(altered.phone_guide_height, 58.);
        for bad in [
            html.replace("help", "run"),
            html.replace("files", "help"),
            html.replace("next", "search"),
        ] {
            assert!(Design::parse(&bad, css).is_err());
        }
        assert!(Design::parse(html, &css.replace("62px;", "122px;")).is_err());
        let short = html.replace(r#"<button data-action="search"></button>"#, "");
        assert!(
            Design::parse(&short, css)
                .unwrap()
                .guide
                .iter()
                .eq([0, 1, 2, 4])
        );
    }
}
