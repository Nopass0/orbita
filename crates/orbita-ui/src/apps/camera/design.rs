//! The camera shares Photos' versioned view and SDK with the gallery.
use crate::apps::layout::{Document, Order, Style};
use alloc::string::String;
use orbita_abi::shell_actions as sdk;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::apps) struct Design {
    pub(super) tools: Order<5>,
    pub(super) actions: Order<3>,
    pub(super) ratios: Order<3>,
    pub(super) modes: Order<2>,
    pub(super) ambient: f32,
    pub(super) landscape: usize,
    pub(super) overlay: bool,
    pub(super) shutter: f32,
    pub(super) corner: f32,
    pub(super) reticle: f32,
    pub(super) margin: f32,
    pub(super) glass: f32,
    pub(super) seconds: usize,
    pub(super) interval: f64,
    pub(super) grid: bool,
    pub(super) cinema: bool,
}

impl Design {
    pub(in crate::apps) fn parse(
        doc: &mut Document<'_>,
        s: &mut Style<'_>,
    ) -> Result<Self, String> {
        Ok(Self {
            tools: doc.nav_or_default("photos-camera", sdk::PHOTOS_CAMERA, &["back"])?,
            actions: doc.nav_or_default("photos-capture", sdk::PHOTOS_CAPTURE, &["shutter"])?,
            ratios: doc.nav_or_default("photos-framing", sdk::PHOTOS_FRAMING, &["sensor"])?,
            modes: doc.nav_or_default("photos-modes", sdk::PHOTOS_MODES, &["photo"])?,
            landscape: if s.has("--camera-landscape") {
                s.choice("--camera-landscape", &["right", "left", "bottom"])?
            } else {
                0
            },
            overlay: s.has("--camera-landscape-strip")
                && s.choice("--camera-landscape-strip", &["glass", "below"])? == 0,
            ambient: if s.has("--camera-ambient") {
                s.percent("--camera-ambient", 0, 40)?
            } else {
                0.18
            },
            shutter: if s.has("--camera-shutter") {
                s.px("--camera-shutter", 52, 92)?
            } else {
                74.
            },
            corner: if s.has("--camera-corner") {
                s.px("--camera-corner", 0, 36)?
            } else {
                24.
            },
            reticle: if s.has("--camera-target") {
                s.px("--camera-target", 0, 92)?
            } else {
                60.
            },
            margin: if s.has("--camera-margin") {
                s.px("--camera-margin", 4, 28)?
            } else {
                16.
            },
            glass: if s.has("--camera-glass") {
                s.percent("--camera-glass", 44, 96)?
            } else {
                0.64
            },
            seconds: if s.has("--camera-seconds") {
                s.count("--camera-seconds", 1, 60)?
            } else {
                60
            },
            interval: 1.
                / if s.has("--camera-fps") {
                    s.count("--camera-fps", 1, 30)? as f64
                } else {
                    15.
                },
            grid: s.has("--camera-grid") && s.choice("--camera-grid", &["off", "on"])? == 1,
            cinema: !s.has("--camera-theme")
                || s.choice("--camera-theme", &["cinema", "system"])? == 0,
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::apps::photos::design::Design;
    const HTML: &str = include_str!("../../../../../assets/apps/photos/v1/layout.html");
    const CSS: &str = include_str!("../../../../../assets/apps/photos/v1/style.css");

    #[test]
    fn old_views_keep_their_shutter_and_new_views_validate_controls() {
        let old = alloc::format!(
            "{}</main>",
            HTML.split("<nav id=\"photos-camera\">").next().unwrap()
        );
        let css = alloc::format!("{}}}", CSS.split("--camera-shutter").next().unwrap());
        let design = Design::parse(&old, &css).unwrap().camera;
        assert!(design.actions.contains(1));
        assert!(design.tools.contains(0));
        assert_eq!(design.interval, 1. / 15.);
        assert!(Design::parse(&HTML.replace("\"shutter\"", "\"save\""), CSS).is_err());
        assert!(
            Design::parse(
                &HTML.replace("<button data-action=\"back\"></button>", ""),
                CSS
            )
            .is_err()
        );
        assert!(
            Design::parse(HTML, &CSS.replace("--camera-fps: 15", "--camera-fps: 120")).is_err()
        );
        let updated = Design::parse(
            HTML,
            &CSS.replace("--camera-grid: off", "--camera-grid: on")
                .replace("--camera-theme: cinema", "--camera-theme: system"),
        )
        .unwrap()
        .camera;
        assert!(updated.grid && !updated.cinema);
        assert_eq!(updated.reticle, 60.);
        assert!(
            Design::parse(
                HTML,
                &CSS.replace("--camera-target: 60px", "--camera-target: 98px")
            )
            .is_err()
        );
    }
}
