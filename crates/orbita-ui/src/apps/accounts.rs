//! Presentation resources shared by the lock screen and account settings.
//! None of these values can configure identity, retries, or credential policy.
use super::layout::{Document, Order, Style, Surface};
use crate::{Color, tokens::Theme};
use alloc::string::String;
use orbita_abi::shell_actions as sdk;

pub(crate) const HTML: &str = include_str!("../../../../assets/accounts/v1/layout.html");
pub(crate) const CSS: &str = include_str!("../../../../assets/accounts/v1/style.css");

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Design {
    cover: Order<3>,
    methods: Order<2>,
    keys: Order<12>,
    options: Order<10>,
    surface: Surface,
    avatar: Surface,
    key: Surface,
    pub key_size: f32,
    pub key_radius: f32,
    pub key_gap: f32,
    pub digit_size: f32,
    pub clock_size: f32,
    pub avatar_size: f32,
    pub card_width: f32,
    pub card_radius: f32,
    pub media_top: f32,
    pub media_cover: f32,
    pub media_width: f32,
    pub media_opacity: f32,
    pub card_opacity: f32,
    pub field_radius: f32,
    pub shade: f32,
    pub top: f32,
    pub control: f32,
    pub row: f32,
    pub gap: f32,
    pub motion: f32,
}

impl Design {
    pub fn parse(html: &str, css: &str) -> Result<Self, String> {
        let mut h = Document::read(html)?;
        let mut c = Style::read(css)?;
        let result = Self {
            cover: h.nav("account-cover", sdk::ACCOUNT_COVER, &["lock", "clock"])?,
            methods: h.nav(
                "account-methods",
                sdk::ACCOUNT_METHODS,
                &sdk::ACCOUNT_METHODS,
            )?,
            keys: h.nav("account-keys", sdk::ACCOUNT_KEYS, &sdk::ACCOUNT_KEYS)?,
            options: h.nav(
                "account-options",
                sdk::ACCOUNT_OPTIONS,
                &["lock", "password", "users", "disable", "style"],
            )?,
            surface: c.surface()?,
            avatar: c.accent_pair("--avatar-dark", "--avatar-light")?,
            key: c.pair("--key-dark", "--key-light")?,
            key_size: c.px("--key-size", 48, 110)?,
            key_radius: c.percent("--key-radius", 16, 50)?,
            key_gap: c.px("--key-gap", 4, 28)?,
            digit_size: c.px("--digit-size", 20, 42)?,
            clock_size: c.px("--clock-size", 66, 154)?,
            avatar_size: c.px("--avatar-size", 48, 108)?,
            card_width: c.px("--card-width", 320, 520)?,
            card_radius: c.px("--card-radius", 14, 54)?,
            media_top: if c.has("--media-top") {
                c.percent("--media-top", 7, 25)?
            } else {
                0.08
            },
            media_cover: if c.has("--media-cover") {
                c.px("--media-cover", 160, 500)?
            } else {
                382.
            },
            media_width: if c.has("--media-width") {
                c.px("--media-width", 300, 560)?
            } else {
                422.
            },
            media_opacity: if c.has("--media-opacity") {
                c.percent("--media-opacity", 16, 86)?
            } else {
                0.67
            },
            card_opacity: c.percent("--card-opacity", 62, 96)?,
            field_radius: c.px("--field-radius", 8, 30)?,
            shade: c.percent("--cover-shade", 15, 66)?,
            top: c.percent("--cover-top", 8, 27)?,
            control: c.px("--controls-height", 44, 64)?,
            row: c.px("--option-height", 54, 80)?,
            gap: c.px("--option-gap", 4, 22)?,
            motion: c.count("--transition-ms", 120, 540)? as f32 / 1000.,
        };
        h.end()?;
        c.end()?;
        Ok(result)
    }

    pub fn cover(self) -> impl ExactSizeIterator<Item = usize> {
        self.cover.iter()
    }
    pub fn methods(self) -> impl ExactSizeIterator<Item = usize> {
        self.methods.iter()
    }
    pub fn keys(self) -> impl ExactSizeIterator<Item = usize> {
        self.keys.iter()
    }
    pub fn options(self) -> impl ExactSizeIterator<Item = usize> {
        self.options.iter()
    }
    pub fn surface(self, t: Theme) -> Color {
        self.surface.color(t)
    }
    pub fn avatar(self, t: Theme) -> Color {
        self.avatar.color(t)
    }
    pub fn key(self, t: Theme) -> Color {
        self.key.color(t)
    }
}

impl Default for Design {
    fn default() -> Self {
        Self::parse(HTML, CSS).expect("bundled account layout")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn account_layout_has_no_privilege_or_password_binding() {
        let design = Design::default();
        assert_eq!(design.keys().count(), 12);
        assert_eq!(design.methods().count(), 2);
        assert_eq!(design.options().count(), 10);
        assert_eq!(design.cover().count(), 3);
        for x in [
            "password=123456",
            "grant",
            "uid",
            "open",
            "run",
            "skip",
            "reset-password",
        ] {
            assert!(!sdk::allows("account-keys", x));
            assert!(!sdk::allows("account-options", x));
            assert!(Design::parse(&HTML.replace("erase", x), CSS).is_err());
        }
        assert!(Design::parse(HTML, &CSS.replace("26%", "0%")).is_err());
        assert!(Design::parse(HTML, &CSS.replace("330;", "1;")).is_err());
        assert!(Design::parse(HTML, &CSS.replace("#111725", "#FFFFFF")).is_err());
        let without_date = HTML.replace("<button data-action=\"date\"></button>", "");
        assert_eq!(
            Design::parse(&without_date, CSS).unwrap().cover().count(),
            2
        );
    }
}
