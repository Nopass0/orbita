//! Bounded player controls registered with the shell SDK.
use crate::apps::layout::{Document, Order, Style, Surface};
use alloc::string::String;
use orbita_abi::shell_actions as sdk;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Design {
    pub(super) sound: Order<4>,
    pub(super) playback: Order<5>,
    pub(super) tools: Order<8>,
    pub(super) phone: Order<5>,
    pub(super) menu: Order<13>,
    pub(super) audio_tools: Order<5>,
    pub(super) audio_menu: Order<11>,
    pub(super) queue: Order<5>,
    pub(super) open_actions: Order<2>,
    pub(super) sheet_actions: Order<3>,
    pub(super) queue_sheet: bool,
    pub(super) desktop_queue: usize,
    pub(super) sidebar_width: f32,
    pub(super) queue_row: f32,
    pub(super) queue_height: f32,
    pub(super) queue_radius: f32,
    pub(super) open_width: f32,
    pub(in crate::apps) surface: Surface,
    pub(super) controls: Surface,
    pub(super) cinema: bool,
    pub(super) ambient: bool,
    pub(super) ambient_power: f32,
    pub(super) ambient_depth: f32,
    pub(super) floating: bool,
    pub(super) hide: bool,
    pub(super) width: f32,
    pub(super) radius: f32,
    pub(super) opacity: f32,
    pub(super) inset: f32,
    pub(super) icon: f32,
    pub(super) track: f32,
    pub(super) bottom: bool,
    pub(super) accent: bool,
    pub(super) font: f32,
    pub(super) caption_width: f32,
    pub(super) caption_radius: f32,
    pub(super) caption_position: usize,
    pub(super) caption_tone: usize,
    pub(super) caption_opacity: f32,
    pub(super) caption_motion: bool,
    pub(super) visual_seek: bool,
    pub(super) animated_transport: bool,
    pub(super) play_size: f32,
    pub(super) skip_size: f32,
    pub(super) margin: f32,
    pub(super) wide: f32,
    pub(super) phone_bottom: bool,
    pub(super) glass: bool,
    pub(super) gesture: bool,
    pub(super) header: bool,
    pub(super) range: f64,
    pub(super) travel: f32,
    pub(super) dim: f32,
    pub(in crate::apps) waveform: bool,
    pub(super) audio_width: f32,
    pub(crate) artwork: bool,
    pub(crate) metadata: bool,
    pub(super) palette: bool,
    pub(super) black: bool,
    pub(super) glow: f32,
    pub(super) cover_size: f32,
    pub(super) bars: usize,
    pub(super) tint: f32,
}

impl Design {
    pub(crate) fn parse(html: &str, css: &str) -> Result<Self, String> {
        let mut doc = Document::read(html)?;
        let mut style = Style::read(css)?;
        let d = Self {
            sound: doc.nav("video-sound", sdk::VIDEO_SOUND, &[])?,
            playback: doc.nav("video-transport", sdk::VIDEO_TRANSPORT, &["play"])?,
            tools: doc.nav("video-tools", sdk::VIDEO_TOOLS, &["menu"])?,
            phone: doc.nav("video-phone", sdk::VIDEO_PHONE, &["play"])?,
            menu: doc.nav("video-menu", sdk::VIDEO_MENU, &["style"])?,
            audio_tools: doc.nav_or_default("video-audio", sdk::VIDEO_AUDIO, &["menu"])?,
            audio_menu: doc.nav_or_default(
                "video-audio-menu",
                sdk::VIDEO_AUDIO_MENU,
                &["style"],
            )?,
            queue: doc.optional_nav("video-queue", sdk::VIDEO_TRANSPORT)?,
            open_actions: doc.nav_or_default(
                "video-opening",
                sdk::VIDEO_OPENING,
                &["pause", "cancel"],
            )?,
            sheet_actions: doc.nav_or_default(
                "video-queue-sheet",
                sdk::VIDEO_QUEUE_SHEET,
                &["close"],
            )?,
            queue_sheet: !style.has("--queue-view")
                || style.choice("--queue-view", &["sheet", "menu"])? == 0,
            desktop_queue: if style.has("--queue-desktop") {
                style.choice("--queue-desktop", &["menu", "auto", "sidebar"])?
            } else {
                0
            },
            sidebar_width: if style.has("--queue-width") {
                style.px("--queue-width", 302, 455)?
            } else {
                344.
            },
            queue_row: if style.has("--queue-row-height") {
                style.px("--queue-row-height", 56, 92)?
            } else {
                68.
            },
            queue_height: if style.has("--queue-height") {
                style.percent("--queue-height", 46, 96)?
            } else {
                0.78
            },
            queue_radius: if style.has("--queue-radius") {
                style.px("--queue-radius", 0, 48)?
            } else {
                35.
            },
            open_width: if style.has("--opening-width") {
                style.px("--opening-width", 244, 640)?
            } else {
                376.
            },

            surface: style.surface()?,
            controls: style.pair("--controls-dark", "--controls-light")?,
            cinema: style.choice("--theme", &["cinema", "system"])? == 0,
            ambient: style.has("--cinema-backdrop")
                && style.choice("--cinema-backdrop", &["ambient", "black"])? == 0,
            ambient_power: if style.has("--ambient-power") {
                style.percent("--ambient-power", 0, 58)?
            } else {
                0.28
            },
            ambient_depth: if style.has("--ambient-depth") {
                style.px("--ambient-depth", 40, 420)?
            } else {
                228.
            },
            floating: style.choice("--controls", &["floating", "docked"])? == 0,
            hide: style.choice("--auto-hide", &["on", "off"])? == 0,
            width: style.px("--bar-width", 380, 1024)?,
            radius: style.px("--bar-radius", 0, 40)?,
            opacity: style.percent("--bar-opacity", 65, 100)?,
            inset: style.px("--bar-margin", 4, 48)?,
            icon: style.px("--icon-size", 16, 26)?,
            track: style.px("--progress-height", 3, 9)?,
            bottom: style.choice("--timeline", &["bottom", "top"])? == 0,
            accent: style.choice("--timeline-color", &["foreground", "accent"])? == 1,
            font: style.px("--caption-size", 14, 32)?,
            caption_width: if style.has("--caption-width") {
                style.percent("--caption-width", 40, 96)?
            } else {
                0.90
            },
            caption_radius: if style.has("--caption-radius") {
                style.px("--caption-radius", 0, 20)?
            } else {
                6.
            },
            caption_position: if style.has("--caption-position") {
                style.choice("--caption-position", &["track", "top", "bottom"])?
            } else {
                0
            },
            caption_tone: if style.has("--caption-theme") {
                style.choice("--caption-theme", &["glass", "solid", "yellow", "paper"])?
            } else {
                0
            },
            caption_opacity: if style.has("--caption-opacity") {
                style.percent("--caption-opacity", 55, 100)?
            } else {
                0.77
            },
            caption_motion: !style.has("--caption-motion")
                || style.choice("--caption-motion", &["on", "off"])? == 0,
            visual_seek: style.has("--phone-skip")
                && style.choice("--phone-skip", &["arrows", "seconds"])? == 1,
            animated_transport: style.has("--transport-motion")
                && style.choice("--transport-motion", &["off", "on"])? == 1,
            play_size: style.px("--phone-play-size", 50, 82)?,
            skip_size: style.px("--phone-skip-size", 38, 62)?,
            wide: if style.has("--phone-landscape-width") {
                style.px("--phone-landscape-width", 380, 1024)?
            } else {
                620.
            },
            margin: style.px("--phone-margin", 8, 36)?,
            phone_bottom: style.choice("--phone-timeline", &["bottom", "top"])? == 0,
            glass: !style.has("--controls-glass")
                || style.choice("--controls-glass", &["on", "off"])? == 0,
            gesture: !style.has("--gesture-seek")
                || style.choice("--gesture-seek", &["on", "off"])? == 0,
            header: style.has("--phone-header")
                && style.choice("--phone-header", &["on", "off"])? == 0,
            range: if style.has("--gesture-range") {
                style.seconds("--gesture-range", 5, 300)?
            } else {
                90.
            },
            travel: if style.has("--bar-slide") {
                style.px("--bar-slide", 0, 48)?
            } else {
                16.
            },
            waveform: !style.has("--audio-waveform")
                || style.choice("--audio-waveform", &["on", "off"])? == 0,
            artwork: !style.has("--audio-artwork")
                || style.choice("--audio-artwork", &["on", "off"])? == 0,
            metadata: !style.has("--audio-tags")
                || style.choice("--audio-tags", &["on", "off"])? == 0,
            palette: !style.has("--audio-palette")
                || style.choice("--audio-palette", &["on", "off"])? == 0,
            black: style.has("--audio-background")
                && style.choice("--audio-background", &["tinted", "black"])? == 1,
            glow: if style.has("--audio-glow") {
                style.percent("--audio-glow", 0, 40)?
            } else {
                0.
            },
            cover_size: if style.has("--audio-cover-size") {
                style.px("--audio-cover-size", 128, 512)?
            } else {
                374.
            },
            audio_width: if style.has("--audio-width") {
                style.px("--audio-width", 180, 760)?
            } else {
                472.
            },
            bars: if style.has("--audio-bars") {
                style.count("--audio-bars", 8, 80)?
            } else {
                48
            },
            tint: if style.has("--audio-tint") {
                style.percent("--audio-tint", 0, 45)?
            } else {
                0.34
            },
            dim: if style.has("--phone-dim") {
                style.percent("--phone-dim", 0, 60)?
            } else {
                0.22
            },
        };
        if d.queue.iter().len() > 0 && !d.queue.contains(1) {
            return Err(String::from("video-queue / play"));
        }
        doc.end()?;
        style.end()?;
        Ok(d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const HTML: &str = include_str!("../../../../../assets/apps/video/v1/layout.html");
    const CSS: &str = include_str!("../../../../../assets/apps/video/v1/style.css");

    #[test]
    fn optional_ambient_keys_respect_old_skins_black_and_power_limits() {
        let legacy = CSS
            .lines()
            .filter(|line| !line.contains("--ambient-") && !line.contains("--cinema-backdrop"))
            .collect::<alloc::vec::Vec<_>>()
            .join("\n");
        let markup = HTML.replace("<button data-action=\"ambient\"></button>", "");
        let old = Design::parse(&markup, &legacy).unwrap();
        assert!(!old.ambient);
        assert!(!old.menu.contains(12));
        let current = Design::parse(HTML, CSS).unwrap();
        assert!(current.ambient && current.menu.contains(12));
        let dark = CSS.replace("--cinema-backdrop: ambient", "--cinema-backdrop: black");
        assert!(!Design::parse(HTML, &dark).unwrap().ambient);
        for (old, new) in [
            ("--ambient-power: 28%", "--ambient-power: 59%"),
            ("--ambient-depth: 228px", "--ambient-depth: 39px"),
            ("--cinema-backdrop: ambient", "--cinema-backdrop: on"),
        ] {
            assert!(Design::parse(HTML, &CSS.replace(old, new)).is_err());
        }
    }

    #[test]
    fn old_layouts_still_parse_and_new_motion_and_glass_respect_limits() {
        let legacy = CSS
            .lines()
            .filter(|l| {
                ![
                    "--gesture-",
                    "--audio-",
                    "--bar-slide:",
                    "--phone-header:",
                    "--controls-glass:",
                    "--phone-dim:",
                ]
                .iter()
                .any(|tag| l.contains(tag))
            })
            .collect::<alloc::vec::Vec<_>>()
            .join("\n");
        let markup = HTML.replace("<button data-action=\"library\"></button>", "");
        let old = Design::parse(&markup, &legacy).unwrap();
        assert_eq!(old.bars, 48);
        assert!(!old.black && old.glow == 0.);
        let black = CSS.replace("--audio-background: tinted", "--audio-background: black");
        assert!(Design::parse(HTML, &black).unwrap().black);
        let bad = CSS.replace("--audio-glow: 25%", "--audio-glow: 41%");
        assert!(Design::parse(HTML, &bad).is_err());
        assert!(old.waveform && old.artwork && old.palette && old.metadata);
        let compact = CSS
            .replace("--audio-artwork: on", "--audio-artwork: off")
            .replace("--audio-tags: on", "--audio-tags: off")
            .replace("--audio-palette: on", "--audio-palette: off");
        let minimal = Design::parse(HTML, &compact).unwrap();
        assert!(!minimal.artwork && !minimal.metadata && !minimal.palette);
        assert!(Design::parse(HTML, &CSS.replace("374px;", "1024px;")).is_err());
        assert!(
            Design::parse(HTML, &CSS.replace("--audio-bars: 48;", "--audio-bars: 81;")).is_err()
        );
        assert!(!old.header && old.gesture && !old.tools.contains(7));
        let style = CSS
            .replace("--controls-glass: on", "--controls-glass: off")
            .replace("--gesture-range: 90s", "--gesture-range: 180s");
        let design = Design::parse(HTML, &style).unwrap();
        assert!(design.header && !design.glass && design.range == 180.);
        assert!(Design::parse(HTML, &CSS.replace("90s;", "700s;")).is_err());
        assert!(Design::parse(HTML, &CSS.replace("15%;", "70%;")).is_err());
    }

    #[test]
    fn loading_actions_reorder_with_keyboard_fallback_and_keep_old_themes() {
        let compact = CSS.replace("--opening-width: 376px", "--opening-width: 244px");
        let swapped = HTML
            .replace("\"cancel\"", "\"swap\"")
            .replace("\"pause\"", "\"cancel\"")
            .replace("\"swap\"", "\"pause\"");
        let d = Design::parse(&swapped, &compact).unwrap();
        assert_eq!(d.open_width, 244.);
        assert!(d.open_actions.iter().eq([1, 0]));
        let legacy = alloc::format!(
            "{}</main>",
            HTML.split_once("<nav id=\"video-opening\">").unwrap().0
        );
        let d = Design::parse(&legacy, &CSS.replace("--opening-width: 376px;", "")).unwrap();
        assert_eq!(d.open_width, 376.);
        assert!(d.open_actions.iter().eq([0, 1]));
        assert!(
            Design::parse(
                &HTML.replace("<button data-action=\"cancel\"></button>", ""),
                CSS
            )
            .is_err()
        );
        assert!(Design::parse(&HTML.replace("\"pause\"", "\"cancel\""), CSS).is_err());
        for n in ["243px", "641px"] {
            assert!(Design::parse(HTML, &CSS.replace("376px", n)).is_err());
        }
    }

    #[test]
    fn only_known_controls_and_roles_can_be_loaded() {
        let d = Design::parse(HTML, CSS).unwrap();
        assert!(d.hide && d.floating && d.cinema && d.phone_bottom);
        let d = Design::parse(
            &HTML.replacen("\"previous\"", "\"rewind\"", 1),
            &CSS.replace("floating", "docked").replace("bottom", "top"),
        )
        .unwrap();
        assert!(!d.floating && !d.bottom && !d.phone_bottom);
        assert_eq!(
            sdk::VIDEO_TRANSPORT[d.playback.iter().next().unwrap()],
            "rewind"
        );
        assert!(Design::parse(&HTML.replace("\"play\"", "\"menu\""), CSS).is_err());
        assert!(Design::parse(&HTML.replace("\"save\"", "\"exec\""), CSS).is_err());
        assert!(Design::parse(HTML, &CSS.replace("85%", "5%")).is_err());
    }
}

#[cfg(test)]
mod audio_layout {
    use super::*;
    const HTML: &str = include_str!("../../../../../assets/apps/video/v1/layout.html");
    const CSS: &str = include_str!("../../../../../assets/apps/video/v1/style.css");

    #[test]
    fn queue_menu_and_subtitle_preferences_upgrade_independently() {
        let old = alloc::format!(
            "{}</main>",
            HTML.split_once("<nav id=\"video-audio\">").unwrap().0
        );
        let legacy = CSS
            .lines()
            .filter(|s| !s.contains("--caption-") || s.contains("--caption-size"))
            .collect::<alloc::vec::Vec<_>>()
            .join("\n");
        let d = Design::parse(&old, &legacy).unwrap();
        assert!(d.audio_menu.contains(10) && d.audio_tools.contains(4));
        assert_eq!(d.queue.iter().len(), 0);
        assert_eq!(d.caption_width, 0.90);
        assert_eq!(d.caption_radius, 6.);
        let d = Design::parse(
            HTML,
            &CSS.replace("theme: glass", "theme: paper")
                .replace("motion: on", "motion: off"),
        )
        .unwrap();
        assert_eq!(d.caption_tone, 3);
        assert!(!d.caption_motion);
        assert!(d.queue.iter().eq([0, 1, 2]));
        for bad in [
            "--caption-motion: indefinitely",
            "--caption-width: 999%",
            "--caption-theme: javascript",
        ] {
            let key = bad.split_once(':').unwrap().0;
            let line = CSS.lines().find(|s| s.contains(key)).unwrap();
            assert!(Design::parse(HTML, &CSS.replace(line, &alloc::format!("{bad};"))).is_err());
        }
        let (top, body) = HTML.split_once("<nav id=\"video-queue\">").unwrap();
        let missing = alloc::format!(
            "{}<nav id=\"video-queue\">{}",
            top,
            body.replace("<button data-action=\"play\"></button>", "")
        );
        assert!(Design::parse(&missing, CSS).is_err());
    }
}
