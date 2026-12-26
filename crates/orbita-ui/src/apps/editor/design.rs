//! Parsed once per accepted design. Temporary zoom and view overrides remain
//! local to the window. Reordering a button preserves its action and state.
use super::super::layout::{Document, Order, Style, Surface};
use super::{EditorApp, search::Mode};
use crate::{
    geom::Rect,
    tokens::{TextStyle, text},
    ui::Ui,
};
use alloc::string::String;
use orbita_abi::shell_actions as sdk;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Design {
    pub(super) tools: Order<9>,
    pub(super) phone: Order<7>,
    pub(super) file: Order<5>,
    pub(super) module: Order<4>,
    pub(super) edit: Order<10>,
    pub(super) view: Order<8>,
    pub(super) status: Order<5>,
    pub(super) reader: Order<7>,
    pub(super) reader_width: f32,
    pub(super) reader_inset: f32,
    pub(super) reader_switch: f32,
    pub(super) reader_radius: f32,
    pub(super) reader_size: f32,
    pub(in crate::apps) surface: Surface,
    pub(super) page: Surface,
    in_header: bool,
    pub(super) action_glass: f32,
    pub(super) tab_width: f32,
    pub(super) tab_radius: f32,
    tab_height: f32,
    bar: f32,
    pub(super) bottom: bool,
    touch_bar: f32,
    pad: f32,
    touch_pad: f32,
    font: f32,
    touch_font: f32,
    line: f32,
    wrap: usize,
    prose: usize,
    numbers: usize,
    highlight: bool,
    pub(super) current: f32,
    show_status: bool,
    status_h: f32,
}

#[derive(Default)]
pub(super) struct Preferences {
    pub wrap: Option<bool>,
    pub numbers: Option<bool>,
    pub status: Option<bool>,
    pub highlight: Option<bool>,
    pub zoom: i16,
}

#[derive(Clone, Copy)]
pub(super) struct Appearance {
    pub style: TextStyle,
    pub prose: bool,
    pub pad: f32,
    pub numbers: bool,
    pub wrap: bool,
    pub highlight: bool,
    pub status: bool,
}

pub(super) struct Layout {
    pub tabs: Option<Rect>,
    pub toolbar: Rect,
    pub find: Option<Rect>,
    pub area: Rect,
    pub status: Option<Rect>,
}

impl Design {
    pub(crate) fn parse(html: &str, css: &str) -> Result<Self, String> {
        let mut doc = Document::read(html)?;
        let mut s = Style::read(css)?;
        let design = Self {
            tools: doc.nav("editor-tools", sdk::EDITOR_TOOLS, &["file", "edit", "view"])?,
            phone: doc.nav("editor-phone", sdk::EDITOR_PHONE, &["options", "save"])?,
            file: doc.nav(
                "editor-file",
                sdk::EDITOR_FILE,
                &["save", "save-as", "open"],
            )?,
            module: doc.nav_or_default("editor-module", sdk::EDITOR_MODULE, &["module-reload"])?,
            edit: doc.nav("editor-edit", sdk::EDITOR_EDIT, &["find", "replace"])?,
            view: doc.nav("editor-view", sdk::EDITOR_VIEW, &["style"])?,
            status: doc.nav("editor-status", sdk::EDITOR_STATUS, &["position"])?,
            reader: doc.nav_or_default(
                "editor-reader",
                sdk::EDITOR_READER,
                &["mode", "options"],
            )?,
            reader_width: if s.has("--reader-width") {
                s.px("--reader-width", 320, 1260)?
            } else {
                728.
            },
            reader_inset: if s.has("--reader-inset") {
                s.px("--reader-inset", 12, 90)?
            } else {
                38.
            },
            reader_switch: if s.has("--reader-switch") {
                s.px("--reader-switch", 140, 260)?
            } else {
                182.
            },
            reader_radius: if s.has("--reader-radius") {
                s.px("--reader-radius", 0, 28)?
            } else {
                12.
            },
            reader_size: if s.has("--reader-size") {
                s.percent("--reader-size", 80, 150)?
            } else {
                1.06
            },
            surface: s.surface()?,
            page: s.pair("--page-dark", "--page-light")?,
            in_header: s.choice("--tabs", &["header", "separate"])? == 0,
            action_glass: if s.has("--phone-action-glass") {
                s.percent("--phone-action-glass", 0, 100)?
            } else {
                0.
            },
            tab_width: s.px("--tab-width", 135, 285)?,
            tab_radius: s.px("--tab-radius", 0, 18)?,
            tab_height: s.px("--tab-height", 32, 52)?,
            bar: s.px("--toolbar-height", 32, 56)?,
            bottom: s.choice("--phone-toolbar", &["top", "bottom"])? == 1,
            touch_bar: s.px("--phone-height", 44, 68)?,
            pad: s.px("--inset", 8, 42)?,
            touch_pad: s.px("--phone-inset", 8, 29)?,
            font: s.px("--font-size", 12, 24)?,
            touch_font: s.px("--phone-font-size", 14, 25)?,
            line: s.percent("--line-height", 125, 200)?,
            wrap: s.choice("--wrap", &["show", "phone", "hide"])?,
            prose: s.choice("--prose", &["sans", "phone", "mono"])?,
            numbers: s.choice("--numbers", &["show", "code", "hide"])?,
            highlight: s.choice("--highlight", &["auto", "off"])? == 0,
            current: s.percent("--current-line", 0, 100)?,
            show_status: s.choice("--status", &["show", "hide"])? == 0,
            status_h: s.px("--status-height", 24, 42)?,
        };
        doc.end()?;
        s.end()?;
        Ok(design)
    }
}

impl EditorApp {
    pub(in crate::apps) fn header_width(&self, ui: &Ui, room: f32) -> Option<f32> {
        let d = ui.views.editor;
        (d.in_header && !ui.touch && room >= 256. && self.prompt.is_none())
            .then(|| (self.tabs.len() as f32 * d.tab_width + 36.).min(room - 60.))
    }

    pub(super) fn appearance(&self, ui: &Ui) -> Appearance {
        let d = ui.views.editor;
        let phone = ui.touch;
        let size =
            (if phone { d.touch_font } else { d.font }) * (100 + self.prefs.zoom) as f32 / 100.;
        let size = size.clamp(9., 48.);
        let wrap = self
            .prefs
            .wrap
            .unwrap_or(d.wrap == 0 || (d.wrap == 1 && phone));
        // Avoid maintaining a second large document for minified code and logs.
        let prose = wrap
            && (d.prose == 0 || (d.prose == 1 && phone))
            && self.syntax().is_none()
            && self.flow.count() <= 256 * 1024
            && self.lines.len() <= 16384;
        let base = if prose { text::BODY_LG } else { text::MONO_MD };
        let style = TextStyle {
            size,
            line: crate::math::round(d.line * size),
            ..base
        };
        Appearance {
            style,
            pad: if phone { d.touch_pad } else { d.pad },
            numbers: self
                .prefs
                .numbers
                .unwrap_or(d.numbers == 0 || (d.numbers == 1 && self.syntax().is_some() && !phone)),
            wrap,
            prose,
            highlight: self.prefs.highlight.unwrap_or(d.highlight),
            status: self.prefs.status.unwrap_or(d.show_status),
        }
    }

    pub(super) fn layout(&mut self, ui: &Ui, body: Rect) -> Layout {
        let d = ui.views.editor;
        let phone = ui.touch;
        let integrated = core::mem::take(&mut self.header);
        let small = body.h < 285.;
        let prompt = self.prompt.is_some();
        let search = if !prompt { self.search.mode } else { None };
        let tabs = !integrated && !prompt && !(small && search.is_some());
        let tabs_h = if !tabs {
            0.
        } else if phone {
            d.tab_height.max(44.)
        } else {
            d.tab_height
        };
        let (tabs_box, content) = body.split_top(tabs_h);
        let show_status = self.appearance(ui).status && (!small || self.message.is_some());
        let bar = if prompt {
            if phone { 94. } else { 80. }
        } else if small && search.is_some() {
            0.
        } else if phone {
            d.touch_bar
        } else {
            d.bar
        };
        let (toolbar, content) = if phone && d.bottom && !prompt {
            let (rest, bar) = content.split_bottom(bar);
            (bar, rest)
        } else {
            content.split_top(bar)
        };
        let (main, status) = content.split_bottom(if show_status { d.status_h } else { 0. });
        let h: f32 = match search {
            None => 0.,
            Some(Mode::Replace) => 2.,
            Some(_) => 1.,
        } * if phone { 50. } else { 42. };
        let (find, area) = main.split_top(h.min((main.h - 32.).max(0.)));
        Layout {
            tabs: tabs.then_some(tabs_box.inset_xy(if phone { 6. } else { 12. }, 0.)),
            toolbar,
            find: search.map(|_| find),
            area,
            status: show_status.then_some(status),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const HTML: &str = include_str!("../../../../../assets/apps/editor/v1/layout.html");
    const CSS: &str = include_str!("../../../../../assets/apps/editor/v1/style.css");
    #[test]
    fn reader_layout_has_legacy_defaults_and_a_validated_custom_order() {
        let default = Design::parse(HTML, CSS).unwrap();
        let start = HTML.find(r#"<nav id="editor-reader">"#).unwrap();
        let end = HTML[start..].find("</nav>").unwrap() + "</nav>".len();
        let mut old = String::from(HTML);
        old.replace_range(start..start + end, "");
        let mut plain = String::new();
        for line in CSS.lines().filter(|line| !line.contains("--reader-")) {
            plain.push_str(line);
            plain.push('\n');
        }
        let legacy = Design::parse(&old, &plain).unwrap();
        assert_eq!(legacy.reader, default.reader);
        assert_eq!(legacy.reader_width, default.reader_width);
        assert_eq!(legacy.reader_size, default.reader_size);
        let reordered = HTML[start..start + end]
            .replace(r#""mode""#, r#""tmp""#)
            .replace(r#""options""#, r#""mode""#)
            .replace(r#""tmp""#, r#""options""#);
        old.insert_str(start, &reordered);
        assert_eq!(
            Design::parse(&old, CSS).unwrap().reader.iter().next(),
            Some(6)
        );
        assert!(Design::parse(&HTML.replace(r#""mode""#, r#""launch""#), CSS).is_err());
        assert!(Design::parse(HTML, &CSS.replace("106%", "151%")).is_err());
        assert!(
            Design::parse(
                HTML,
                &CSS.replace("--reader-radius: 12px", "--reader-radius: 30px")
            )
            .is_err()
        );
    }

    #[test]
    fn templates_are_strict_and_actions_survive_reordering() {
        let d = Design::parse(HTML, CSS).unwrap();
        assert_eq!(d.tools.iter().len(), 8);
        let old = CSS.replace("  --phone-action-glass: 90%;", "");
        assert_eq!(Design::parse(HTML, &old).unwrap().action_glass, 0.);
        assert_eq!(d.action_glass, 0.9);
        assert!(Design::parse(HTML, &CSS.replace("90%", "101%")).is_err());
        let mut legacy = String::from(HTML);
        legacy.replace_range(
            HTML.find("<nav id=\"editor-module\">").unwrap()
                ..HTML.find("<nav id=\"editor-edit\">").unwrap(),
            "",
        );
        assert_eq!(Design::parse(&legacy, CSS).unwrap().module, d.module);
        let order = HTML
            .replacen("file\"", "tmp\"", 1)
            .replacen("edit\"", "file\"", 1)
            .replacen("tmp\"", "edit\"", 1);
        let mut menu = Design::parse(&order, CSS).unwrap().tools.iter();
        assert_eq!((menu.next(), menu.next()), (Some(1), Some(0)));
        for bad in ["open", "paste", "shell", "find", "save-as"] {
            assert!(
                Design::parse(&HTML.replacen("file\"", &alloc::format!("{bad}\""), 1), CSS)
                    .is_err()
            );
        }
        assert!(Design::parse(HTML, &CSS.replace("15px", "1500px")).is_err());
        assert!(Design::parse(HTML, &CSS.replace("#FFFFFF", "#111111")).is_err());
    }
}
