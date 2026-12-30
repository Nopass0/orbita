//! Versioned browser chrome. Web documents cannot load this action table.
use crate::apps::layout::{Document, Order, Style, Surface};
use alloc::string::String;
use orbita_abi::shell_actions as sdk;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Design {
    pub(super) tools: Order<14>,
    pub(super) phone: Order<8>,
    pub(super) menu: Order<18>,
    pub(super) inspector: Order<7>,
    pub(super) debug: Order<9>,
    pub(super) code_line: f32,
    pub(super) code_gutter: f32,
    pub(super) log: Order<4>,
    pub(super) requests: Order<6>,
    pub(super) requests_height: f32,
    pub(super) requests_radius: f32,
    pub(super) filter_height: f32,
    pub(super) network_height: f32,
    pub(super) waterfall: bool,
    pub(super) inspect_position: usize,
    pub(super) inspect_width: f32,
    pub(super) inspect_height: f32,
    pub(super) inspect_motion: f32,
    pub(super) inspect_fill: Surface,
    pub(super) home: Order<6>,
    pub(super) library: Order<5>,
    preferences: Order<10>,
    media: Order<7>,
    pub(super) download: Order<2>,
    pub(super) download_width: f32,
    pub(super) camera_width: f32,
    pub(super) camera_row: f32,
    pub(super) camera_radius: f32,
    pub(super) camera_motion: f32,
    pub(super) settings_height: f32,
    pub(in crate::apps) media_height: f32,
    pub(super) media_radius: f32,
    pub(super) media_glass: bool,
    pub(super) progress_height: f32,
    pub(super) motion: f32,
    pub(super) toolbar_glass: bool,
    pub(super) phone_tint: f32,
    pub(super) toolbar_motion: f32,
    pub(super) overview_preview: usize,
    pub(super) overview_columns: usize,
    pub(super) overview_radius: f32,
    pub(super) overview_motion: f32,
    pub(super) suggestions: usize,
    pub(super) home_engine: bool,
    pub(super) home_palette: bool,
    pub(super) dyes: [Option<Surface>; 5],
    pub(super) palette_motion: f32,
    pub(super) home_icon_size: f32,
    pub(super) home_icon_style: usize,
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
    pub(super) favorites: usize,
    pub(super) reading: f32,
}

impl Design {
    pub(super) fn preferences(self) -> impl Iterator<Item = usize> {
        self.preferences.iter().chain(
            0..if self.preferences.iter().len() == 0 {
                8
            } else {
                0
            },
        )
    }
    pub(super) fn media(self) -> impl Iterator<Item = usize> {
        self.media
            .iter()
            .chain(0..if self.media.iter().len() == 0 { 5 } else { 0 })
    }
    pub(crate) fn parse(html: &str, css: &str) -> Result<Self, String> {
        let mut doc = Document::read(html)?;
        let mut s = Style::read(css)?;
        let mut dyes = [None; 5];
        for (target, (dark, light)) in dyes.iter_mut().zip([
            ("--sky-dark", "--sky-light"),
            ("--evening-dark", "--evening-light"),
            ("--lagoon-dark", "--lagoon-light"),
            ("--lilac-dark", "--lilac-light"),
            ("--private-dark", "--private-light"),
        ]) {
            if s.has(dark) || s.has(light) {
                *target = Some(s.accent_pair(dark, light)?);
            }
        }
        let surface = s.surface()?;
        let view = Self {
            dyes,
            palette_motion: if s.has("--palette-motion") {
                s.count("--palette-motion", 0, 600)? as f32 / 1000.
            } else {
                0.2
            },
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
            preferences: doc.optional_nav("browser-preferences", sdk::BROWSER_PREFERENCES)?,
            media: doc.optional_nav("browser-media", sdk::BROWSER_MEDIA)?,
            download: doc.nav_or_default(
                "browser-download",
                sdk::BROWSER_DOWNLOAD,
                &sdk::BROWSER_DOWNLOAD,
            )?,
            inspector: doc.nav_or_default(
                "browser-inspect",
                sdk::BROWSER_INSPECT,
                &["elements"],
            )?,
            log: doc.nav_or_default("browser-log", sdk::BROWSER_LOG, &[])?,
            debug: doc.nav_or_default("browser-debug", sdk::BROWSER_DEBUG, &["run"])?,
            requests: doc.optional_nav("browser-requests", sdk::BROWSER_REQUESTS)?,
            requests_height: if s.has("--inspect-requests-height") {
                s.px("--inspect-requests-height", 32, 52)?
            } else {
                38.
            },
            requests_radius: if s.has("--inspect-requests-radius") {
                s.px("--inspect-requests-radius", 0, 24)?
            } else {
                10.
            },
            code_line: if s.has("--inspect-code-line") {
                s.px("--inspect-code-line", 20, 40)?
            } else {
                26.
            },
            code_gutter: if s.has("--inspect-code-gutter") {
                s.px("--inspect-code-gutter", 48, 80)?
            } else {
                54.
            },
            filter_height: if s.has("--inspect-filter-height") {
                s.px("--inspect-filter-height", 32, 54)?
            } else {
                38.
            },
            waterfall: s.has("--inspect-network-time")
                && s.choice("--inspect-network-time", &["duration", "waterfall"])? == 1,
            network_height: if s.has("--inspect-network-height") {
                s.px("--inspect-network-height", 66, 96)?
            } else {
                70.
            },
            inspect_position: if s.has("--inspect-position") {
                s.choice("--inspect-position", &["auto", "bottom", "right"])?
            } else {
                0
            },
            inspect_width: if s.has("--inspect-width") {
                s.px("--inspect-width", 300, 640)?
            } else {
                392.
            },
            inspect_height: if s.has("--inspect-height") {
                s.percent("--inspect-height", 25, 72)?
            } else {
                0.48
            },
            inspect_motion: if s.has("--inspect-motion") {
                s.count("--inspect-motion", 0, 480)? as f32 / 1000.
            } else {
                0.17
            },
            inspect_fill: if s.has("--inspect-dark") || s.has("--inspect-light") {
                s.pair("--inspect-dark", "--inspect-light")?
            } else {
                surface
            },
            camera_width: if s.has("--camera-width") {
                s.px("--camera-width", 320, 600)?
            } else {
                432.
            },
            camera_row: if s.has("--camera-row") {
                s.px("--camera-row", 42, 60)?
            } else {
                46.
            },
            camera_radius: if s.has("--camera-radius") {
                s.px("--camera-radius", 0, 36)?
            } else {
                24.
            },
            camera_motion: if s.has("--camera-motion") {
                s.count("--camera-motion", 0, 480)? as f32 / 1000.
            } else {
                0.21
            },
            download_width: if s.has("--download-width") {
                s.px("--download-width", 300, 548)?
            } else {
                392.
            },
            settings_height: if s.has("--settings-height") {
                s.px("--settings-height", 52, 80)?
            } else {
                59.
            },
            media_height: if s.has("--media-height") {
                s.px("--media-height", 34, 52)?
            } else {
                38.
            },
            media_radius: if s.has("--media-radius") {
                s.px("--media-radius", 0, 26)?
            } else {
                19.
            },
            media_glass: !s.has("--media-fill")
                || s.choice("--media-fill", &["glass", "solid"])? == 0,
            progress_height: if s.has("--progress-height") {
                s.px("--progress-height", 1, 6)?
            } else {
                2.
            },
            motion: if s.has("--page-motion") {
                s.count("--page-motion", 0, 600)? as f32 / 1000.
            } else {
                0.19
            },
            toolbar_glass: !s.has("--toolbar-fill")
                || s.choice("--toolbar-fill", &["glass", "solid"])? == 0,
            phone_tint: if s.has("--phone-toolbar-opacity") {
                s.percent("--phone-toolbar-opacity", 18, 100)?
            } else {
                0.35
            },
            toolbar_motion: if s.has("--toolbar-motion") {
                s.count("--toolbar-motion", 0, 480)? as f32 / 1000.
            } else {
                0.16
            },
            overview_preview: if s.has("--overview-preview") {
                s.choice("--overview-preview", &["page", "text", "private"])?
            } else {
                1
            },
            overview_columns: if s.has("--overview-columns") {
                s.count("--overview-columns", 1, 4)?
            } else {
                4
            },
            overview_radius: if s.has("--overview-radius") {
                s.px("--overview-radius", 0, 32)?
            } else {
                18.
            },
            overview_motion: if s.has("--overview-motion") {
                s.count("--overview-motion", 0, 600)? as f32 / 1000.
            } else {
                0.2
            },
            suggestions: if s.has("--local-suggestions") {
                s.count("--local-suggestions", 0, 8)?
            } else {
                0
            },
            home_palette: s.has("--home-palette")
                && s.choice("--home-palette", &["show", "hide"])? == 0,
            home_engine: s.has("--home-engine")
                && s.choice("--home-engine", &["show", "hide"])? == 0,
            home_icon_size: if s.has("--home-icon-size") {
                s.px("--home-icon-size", 34, 56)?
            } else {
                47.
            },
            home_icon_style: if s.has("--home-icon-style") {
                s.choice("--home-icon-style", &["auto", "color", "glass", "tinted"])?
            } else {
                1
            },
            surface,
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
            background: s.choice("--home-background", &["sky", "plain", "accent", "aurora"])?,
            home_width: s.px("--home-width", 360, 900)?,
            home_radius: s.px("--home-radius", 0, 30)?,
            links: s.choice("--home-links", &["show", "hide"])? == 0,
            favorites: if s.has("--home-favorites") {
                s.count("--home-favorites", 0, 8)?
            } else {
                0
            },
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
    fn optional_v1_panels_migrate_and_glass_controls_validate() {
        let h = alloc::format!(
            "{}</main>",
            HTML.split_once("<nav id=\"browser-preferences\">")
                .unwrap()
                .0
        );
        let old_style = alloc::format!(
            "{}}}",
            CSS.split_once("--settings-height")
                .unwrap()
                .0
                .replace("--home-favorites: 4;", "")
        );
        let old = Design::parse(&h, &old_style).unwrap();
        assert!(old.media().eq(0..5) && old.preferences().eq(0..8));
        let prior = HTML
            .replace("<button data-action=\"captions\"></button>", "")
            .replace("<button data-action=\"quality\"></button>", "");
        assert!(
            Design::parse(&prior, CSS)
                .unwrap()
                .media()
                .eq([0, 1, 2, 4, 3])
        );
        assert!(
            Design::parse(HTML, CSS)
                .unwrap()
                .media()
                .eq([0, 1, 2, 6, 5, 4, 3])
        );
        assert_eq!(old.favorites, 0);
        assert_eq!(old.suggestions, 0);
        assert_eq!(old.home_icon_size, 47.);
        assert!(!old.home_engine);
        assert!(!old.home_palette);
        assert!(old.inspector.iter().eq(0..7));
        let previous = HTML.replace("<button data-action=\"storage\"></button>", "");
        assert!(
            Design::parse(&previous, CSS)
                .unwrap()
                .inspector
                .iter()
                .eq([0, 1, 2, 3, 5, 4])
        );
        assert!(
            Design::parse(HTML, CSS)
                .unwrap()
                .inspector
                .iter()
                .eq([0, 1, 2, 3, 5, 6, 4])
        );
        assert!(old.debug.iter().eq(0..9));
        assert_eq!(old.inspect_position, 0);
        assert!(old.log.iter().eq(0..4));
        assert_eq!(old.overview_preview, 1);
        assert_eq!(old.overview_columns, 4);
        assert_eq!(Design::parse(HTML, CSS).unwrap().overview_preview, 0);
        assert_eq!(
            Design::parse(HTML, &CSS.replace("preview: page", "preview: private"))
                .unwrap()
                .overview_preview,
            2
        );
        let style = CSS
            .replace("glass", "solid")
            .replace("--page-motion: 190", "--page-motion: 0");
        let current = Design::parse(HTML, &style).unwrap();
        assert!(current.preferences().eq([0, 1, 2, 5, 6, 7, 8, 9, 4, 3]));
        assert!(!current.media_glass && !current.toolbar_glass);
        assert_eq!(current.motion, 0.);
        assert_eq!(current.favorites, 4);
        assert_eq!(current.suggestions, 5);
        assert_eq!(current.home_icon_style, 0);
        assert!(current.home_engine);
        assert!(current.home_palette);
        for (valid, bad) in [
            ("camera-row: 46px", "camera-row: 1px"),
            ("camera-width: 432px", "camera-width: 5px"),
            ("camera-motion: 210", "camera-motion: 700"),
            ("camera-radius: 24px", "camera-radius: 70px"),
            ("inspect-motion: 170", "inspect-motion: 600"),
            ("inspect-code-line: 26px", "inspect-code-line: 4px"),
            ("inspect-code-gutter: 54px", "inspect-code-gutter: 99px"),
            ("inspect-filter-height: 38px", "inspect-filter-height: 20px"),
            ("inspect-requests-height: 38px", "inspect-requests-height: 1px"),
            ("inspect-requests-radius: 10px", "inspect-requests-radius: 64px"),
            (
                "inspect-network-height: 70px",
                "inspect-network-height: 1024px",
            ),
            ("inspect-network-time: waterfall", "inspect-network-time: timer"),
            ("inspect-position: auto", "inspect-position: hidden"),
            ("inspect-height: 48%", "inspect-height: 100%"),
            ("overview-radius: 22px", "overview-radius: 34px"),
            ("overview-columns: 4", "overview-columns: 0"),
            ("overview-preview: page", "overview-preview: stream"),
            ("overview-motion: 255", "overview-motion: 601"),
            ("toolbar-motion: 180", "toolbar-motion: 500"),
            ("favorites: 4", "favorites: 9"),
            ("suggestions: 5", "suggestions: 9"),
            ("icon-size: 44px", "icon-size: 25px"),
            ("icon-style: auto", "icon-style: chrome"),
            ("private-light: #6538BB", "private-light: #444"),
            ("home-palette: show", "home-palette: inject"),
            ("palette-motion: 265", "palette-motion: 760"),
            ("home-engine: show", "home-engine: url(https://bad.test)"),
            ("motion: 190", "motion: 601"),
            ("height: 38px", "height: 12px"),
            ("fill: glass", "fill: url(bad)"),
        ] {
            assert!(Design::parse(HTML, &CSS.replace(valid, bad)).is_err());
        }
        assert!(
            Design::parse(
                &HTML.replace("data-action=\"seek\"", "data-action=\"save\""),
                CSS
            )
            .is_err()
        );
    }

    #[test]
    fn inspector_log_controls_have_stable_identity_and_no_page_actions() {
        let base = HTML.split_once("<nav id=\"browser-log\">").unwrap().0;
        let nav =
            |items: &str| alloc::format!("{base}<nav id=\"browser-log\">{items}</nav></main>");
        let order =
            nav("<button data-action=\"save\"></button><button data-action=\"filter\"></button>");
        assert!(Design::parse(&order, CSS).unwrap().log.iter().eq([2, 0]));
        for invalid in ["play", "launch", "execute", "inspect"] {
            assert!(Design::parse(&order.replace("save", invalid), CSS).is_err());
        }
    }

    #[test]
    fn request_controls_can_move_or_be_omitted_without_enabling_other_actions() {
        let base = HTML.split_once("<nav id=\"browser-requests\">").unwrap().0;
        let old = alloc::format!("{base}</main>");
        let previous = Design::parse(&old, CSS).unwrap();
        assert_eq!(previous.requests.iter().len(), 0);
        let stock = Design::parse(HTML, CSS).unwrap();
        assert!(stock.requests.iter().eq(0..6));
        assert!(stock.waterfall);
        for time in ["", "--inspect-network-time: duration;"] {
            let skin = CSS.replace("--inspect-network-time: waterfall;", time);
            assert!(!Design::parse(HTML, &skin).unwrap().waterfall);
        }
        let custom = alloc::format!(
            "{base}<nav id=\"browser-requests\"><button data-action=\"bytes\"></button>\
             <button data-action=\"errors\"></button></nav></main>"
        );
        assert!(Design::parse(&custom, CSS).unwrap().requests.iter().eq([5, 1]));
        for action in ["bytes", "clear", "save", "run", "share"] {
            assert!(Design::parse(&custom.replace("errors", action), CSS).is_err());
        }
    }

    #[test]
    fn debugger_keeps_a_resume_button_and_rejects_arbitrary_code() {
        let base = HTML.split_once("<nav id=\"browser-debug\">").unwrap().0;
        let nav =
            |items: &str| alloc::format!("{base}<nav id=\"browser-debug\">{items}</nav></main>");
        let order =
            nav("<button data-action=\"run\"></button><button data-action=\"mark\"></button>");
        assert!(Design::parse(&order, CSS).unwrap().debug.iter().eq([3, 5]));
        let old = HTML.replace("<button data-action=\"into\"></button>", "")
            .replace("<button data-action=\"out\"></button>", "");
        assert!(Design::parse(&old, CSS).unwrap().debug.iter().eq(0..7));
        assert!(Design::parse(HTML, CSS).unwrap().debug.iter().eq(0..9));
        let order = nav("<button data-action=\"out\"></button><button data-action=\"run\"></button><button data-action=\"into\"></button>");
        assert!(Design::parse(&order, CSS).unwrap().debug.iter().eq([8, 3, 7]));
        for invalid in ["play", "execute", "launch", "copy"] {
            assert!(
                Design::parse(
                    &order.replace("\"run\"", &alloc::format!("\"{invalid}\"")),
                    CSS
                )
                .is_err()
            );
        }
    }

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
