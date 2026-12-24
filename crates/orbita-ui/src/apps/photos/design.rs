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
    pub(super) library: Order<11>,
    pub(super) options: Order<11>,
    pub(super) item: Order<6>,
    pub(in crate::apps) camera: crate::apps::camera::Design,
    pub(super) sidebar: f32,
    pub(super) floating_tabs: bool,
    pub(super) tab_height: f32,
    pub(super) stack_size: f32,
    pub(super) hold_time: f64,
    pub(super) columns: usize,
    pub(super) landscape_columns: usize,
    pub(super) landscape_header: bool,
    pub(super) media_radius: f32,
    pub(super) row_height: f32,
    pub(super) recording: Order<4>,
    pub(super) audio_button: f32,
    pub(super) audio_progress: bool,
    pub(super) audio_time: usize,
    pub(super) captions: bool,
    pub(super) lift: f32,
    pub(super) glass: f32,
    pub(super) opening_width: f32,
    pub(super) travel: f32,
    pub(super) slide_gap: f32,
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
            options: doc.optional_nav("photos-options", sdk::PHOTOS_OPTIONS)?,
            item: doc.optional_nav("photos-item", sdk::PHOTOS_ITEM)?,
            recording: doc.nav_or_default("photos-recording", sdk::PHOTOS_RECORDING, &["open"])?,
            opening_width: if style.has("--opening-width") {
                style.px("--opening-width", 122, 220)?
            } else {
                138.
            },
            audio_button: if style.has("--audio-button-size") {
                style.px("--audio-button-size", 28, 44)?
            } else {
                36.
            },
            audio_progress: !style.has("--audio-progress")
                || style.choice("--audio-progress", &["on", "off"])? == 0,
            audio_time: if style.has("--audio-time") {
                style.choice("--audio-time", &["remaining", "elapsed", "duration"])?
            } else {
                0
            },
            camera: crate::apps::camera::Design::parse(&mut doc, &mut style)?,
            floating_tabs: style.has("--library-navigation")
                && style.choice("--library-navigation", &["rail", "floating"])? == 1,
            stack_size: if style.has("--stack-size") {
                style.px("--stack-size", 64, 132)?
            } else {
                94.
            },
            hold_time: if style.has("--stack-hold-ms") {
                style.count("--stack-hold-ms", 300, 950)? as f64 / 1000.
            } else {
                0.48
            },
            tab_height: if style.has("--tab-height") {
                style.px("--tab-height", 44, 72)?
            } else {
                68.
            },
            sidebar: if style.has("--library-sidebar") {
                style.px("--library-sidebar", 144, 248)?
            } else {
                176.
            },
            columns: if style.has("--phone-columns") {
                style.count("--phone-columns", 2, 6)?
            } else {
                4
            },
            landscape_columns: if style.has("--landscape-columns") {
                style.count("--landscape-columns", 4, 12)?
            } else {
                7
            },
            landscape_header: !style.has("--landscape-tabs")
                || style.choice("--landscape-tabs", &["header", "bottom"])? == 0,
            row_height: if style.has("--audio-row-height") {
                style.px("--audio-row-height", 68, 112)?
            } else {
                84.
            },
            media_radius: if style.has("--media-radius") {
                style.px("--media-radius", 0, 30)?
            } else {
                9.
            },
            captions: !style.has("--library-captions")
                || style.choice("--library-captions", &["on", "off"])? == 0,
            lift: if style.has("--tile-lift") {
                style.px("--tile-lift", 0, 8)?
            } else {
                0.
            },
            glass: if style.has("--library-opacity") {
                style.percent("--library-opacity", 60, 100)?
            } else {
                0.86
            },
            slide_gap: if style.has("--swipe-gap") {
                style.px("--swipe-gap", 0, 48)?
            } else {
                12.
            },
            travel: if style.has("--transition-distance") {
                style.px("--transition-distance", 0, 54)?
            } else {
                28.
            },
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
    fn opening_progress_width_is_optional_and_bounded() {
        let fallback = CSS.replace("--opening-width: 138px;", "");
        assert_eq!(Design::parse(HTML, &fallback).unwrap().opening_width, 138.);
        let custom = CSS.replace("--opening-width: 138px", "--opening-width: 180px");
        assert_eq!(Design::parse(HTML, &custom).unwrap().opening_width, 180.);
        assert!(Design::parse(HTML, &custom.replace("180px", "910px")).is_err());
    }

    #[test]
    fn library_groups_are_optional_and_new_actions_are_checked() {
        let old = alloc::format!(
            "{}</main>",
            HTML.split("<nav id=\"photos-options\">").next().unwrap()
        );
        let parsed = Design::parse(&old, CSS).unwrap();
        assert_eq!(parsed.options.iter().len(), 0);
        assert_eq!(parsed.item.iter().len(), 0);
        assert_eq!(parsed.recording.iter().len(), 4);
        assert_eq!(parsed.audio_time, 0);
        let labels_only = HTML.replace("<button data-action=\"artwork\"></button>", "");
        let tuned = Design::parse(
            &labels_only,
            &CSS.replace("--audio-time: remaining", "--audio-time: elapsed"),
        )
        .unwrap();
        assert!(!tuned.recording.contains(0));
        assert_eq!(tuned.audio_time, 1);
        assert!(Design::parse(&HTML.replace("\"artwork\"", "\"run-shell\""), CSS).is_err());
        assert!(Design::parse(&HTML.replace("\"open\"", "\"play\""), CSS).is_err());
        assert!(
            Design::parse(
                HTML,
                &CSS.replace("--audio-button-size: 36px", "--audio-button-size: 54px")
            )
            .is_err()
        );
        assert!(Design::parse(&HTML.replace("\"new-album\"", "\"run-shell\""), CSS).is_err());
        assert!(
            Design::parse(
                HTML,
                &CSS.replace("--phone-columns: 3", "--phone-columns: 12")
            )
            .is_err()
        );
        let tuned = Design::parse(
            HTML,
            &CSS.replace("--phone-columns: 3", "--phone-columns: 5")
                .replace("--library-captions: on", "--library-captions: off"),
        )
        .unwrap();
        assert_eq!(tuned.columns, 5);
        assert!(!tuned.captions);
    }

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
