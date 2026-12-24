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
    pub(super) menu: Order<12>,
    pub(in crate::apps) surface: Surface,
    pub(super) controls: Surface,
    pub(super) cinema: bool,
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
    pub(in crate::apps) artwork: bool,
    pub(in crate::apps) metadata: bool,
    pub(super) palette: bool,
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
            surface: style.surface()?,
            controls: style.pair("--controls-dark", "--controls-light")?,
            cinema: style.choice("--theme", &["cinema", "system"])? == 0,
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
