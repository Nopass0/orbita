//! Checked phone resources. The layout may rearrange actions but cannot
//! supply a telephone number, send a DTMF sequence, or bypass a confirmation.
use crate::apps::layout::{Document, Order, Style, Surface};
use alloc::string::String;
use orbita_abi::shell_actions as sdk;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Design {
    pub(super) tabs: Order<3>,
    pub(super) directory: Order<2>,
    pub(super) filter: Order<3>,
    pub(super) person: Order<3>,
    pub(super) edit: Order<2>,
    pub(super) rules: Order<2>,
    pub(super) header: Order<2>,
    pub(super) keys: Order<12>,
    pub(super) tools: Order<3>,
    pub(super) ringing: Order<2>,
    pub(super) line: Order<3>,
    pub(super) history: Order<2>,
    pub(in crate::apps) surface: Surface,
    pub(super) key: Surface,
    pub(super) accept: Surface,
    pub(super) decline: Surface,
    pub(super) tab: Surface,
    pub(super) size: f32,
    pub(super) radius: f32,
    pub(super) number: f32,
    pub(super) digit: f32,
    pub(super) small: f32,
    pub(super) gap: f32,
    pub(super) pitch: f32,
    pub(super) letters: bool,
    pub(super) bottom: bool,
    pub(super) tabs_width: f32,
    pub(super) bar: f32,
    pub(super) round: f32,
    pub(super) icon: f32,
    pub(super) button: f32,
    pub(super) avatar: f32,
    pub(super) row: f32,
    pub(super) contact_height: f32,
    pub(super) contact_avatar: f32,
    pub(super) contact_radius: f32,
    pub(super) inset: f32,
}

impl Design {
    pub(super) fn tab_order(self) -> [usize; 3] {
        let mut items = self.tabs.iter();
        let first = items.next().unwrap_or(0);
        let second = items.next().unwrap_or(1);
        if let Some(third) = items.next() {
            [first, second, third]
        } else {
            [first, 2, second]
        }
    }

    pub(crate) fn parse(html: &str, css: &str) -> Result<Self, String> {
        let mut h = Document::read(html)?;
        let mut c = Style::read(css)?;
        let result = Self {
            tabs: h.nav("dialer-tabs", sdk::DIALER_TABS, &["history", "keypad"])?,
            header: h.nav("dialer-header", sdk::DIALER_HEADER, &["style"])?,
            keys: h.nav("dialer-keys", sdk::DIALER_KEYS, &sdk::DIALER_KEYS)?,
            tools: h.nav("dialer-tools", sdk::DIALER_TOOLS, &["dial"])?,
            ringing: h.nav("dialer-ring", sdk::DIALER_RING, &sdk::DIALER_RING)?,
            line: h.nav("dialer-line", sdk::DIALER_LINE, &["hangup"])?,
            history: h.nav("dialer-history", sdk::DIALER_HISTORY, &["clear"])?,
            directory: h.nav_or_default(
                "dialer-directory",
                sdk::DIALER_DIRECTORY,
                &sdk::DIALER_DIRECTORY,
            )?,
            filter: h.nav_or_default("dialer-filter", sdk::DIALER_FILTER, &sdk::DIALER_FILTER)?,
            person: h.nav_or_default("dialer-person", sdk::DIALER_PERSON, &sdk::DIALER_PERSON)?,
            edit: h.nav_or_default("dialer-edit", sdk::DIALER_EDIT, &sdk::DIALER_EDIT)?,
            rules: h.nav_or_default("dialer-rules", sdk::DIALER_RULES, &sdk::DIALER_RULES)?,
            surface: c.surface()?,
            key: c.pair("--key-dark", "--key-light")?,
            accept: c.accent_pair("--accept-dark", "--accept-light")?,
            decline: c.accent_pair("--decline-dark", "--decline-light")?,
            tab: c.pair("--tab-dark", "--tab-light")?,
            size: c.px("--key-size", 48, 124)?,
            radius: c.percent("--key-radius", 0, 50)?,
            number: c.px("--number-size", 25, 56)?,
            digit: c.px("--digit-size", 22, 54)?,
            small: c.px("--letter-size", 10, 16)?,
            gap: c.px("--row-gap", 1, 36)?,
            pitch: c.px("--column-gap", 2, 44)?,
            letters: c.choice("--letters", &["on", "off"])? == 0,
            bottom: c.choice("--tabs-position", &["bottom", "top"])? == 0,
            tabs_width: c.px("--tabs-width", 200, 420)?,
            bar: c.px("--tabs-height", 44, 70)?,
            round: c.px("--tabs-radius", 0, 36)?,
            icon: c.px("--icon-size", 16, 32)?,
            button: c.px("--call-button", 52, 108)?,
            avatar: c.px("--avatar-size", 68, 160)?,
            row: c.px("--history-height", 60, 106)?,
            contact_height: if c.has("--contact-height") {
                c.px("--contact-height", 56, 106)?
            } else {
                70.
            },
            contact_avatar: if c.has("--contact-avatar") {
                c.px("--contact-avatar", 32, 76)?
            } else {
                44.
            },
            contact_radius: if c.has("--contact-radius") {
                c.px("--contact-radius", 0, 34)?
            } else {
                19.
            },
            inset: c.px("--inset", 4, 28)?,
        };
        h.end()?;
        c.end()?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const HTML: &str = include_str!("../../../../../assets/apps/phone/v1/layout.html");
    const CSS: &str = include_str!("../../../../../assets/apps/phone/v1/style.css");
    #[test]
    fn legacy_dialer_gets_a_directory_and_invalid_actions_remain_rejected() {
        let (main, _) = HTML.split_once("  <nav id=\"dialer-directory\">").unwrap();
        let old = alloc::format!("{main}</main>")
            .replace("    <button data-action=\"contacts\"></button>", "");
        let mut css = String::new();
        for line in CSS.lines().filter(|l| !l.contains("--contact-")) {
            css.push_str(line);
            css.push('\n');
        }
        let d = Design::parse(&old, &css).unwrap();
        assert_eq!(d.tab_order(), [0, 2, 1]);
        assert_eq!(d.contact_height, 70.);
        assert!(Design::parse(&HTML.replace("\"block\"", "\"hangup\""), CSS).is_err());
        assert!(
            Design::parse(
                HTML,
                &CSS.replace("--contact-height: 70px", "--contact-height: 9px")
            )
            .is_err()
        );
    }
    #[test]
    fn both_actions_are_required_and_a_layout_cannot_inject_a_number() {
        let d = Design::parse(HTML, CSS).unwrap();
        assert_eq!(d.keys.iter().len(), 12);
        assert!(d.letters);
        for remove in [
            "dial", "decline", "answer", "hangup", "erase", "0", "1", "style", "clear",
        ] {
            assert!(
                Design::parse(
                    &HTML.replace(
                        &alloc::format!("<button data-action=\"{remove}\"></button>"),
                        ""
                    ),
                    CSS
                )
                .is_err(),
                "{remove}"
            );
        }
        for wrong in ["dial 911", "hangup", "answer", "42", "link"] {
            assert!(
                Design::parse(
                    &HTML.replace("\"dial\"", &alloc::format!("\"{wrong}\"")),
                    CSS
                )
                .is_err()
            );
        }
        let html = HTML
            .replacen("paste", "other", 1)
            .replacen("copy", "paste", 1)
            .replacen("other", "copy", 1);
        let next =
            Design::parse(&html, &CSS.replace("bottom", "top").replace("50%", "18%")).unwrap();
        assert_ne!(next.tools, d.tools);
        assert!(!next.bottom);
        assert!(next.radius < d.radius);
    }
}
