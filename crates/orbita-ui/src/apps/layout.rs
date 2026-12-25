//! Declarative app layouts share the shell's bounded HTML vocabulary.
//! The result owns only numeric styles and indices into static SDK actions.
use crate::{
    Color,
    shell::skin::{LIMIT, number, section, take},
    tokens::{self, Theme},
};
use alloc::{collections::BTreeMap, format, string::String};

/// A checked section in document order. Identity comes from the SDK even
/// after an item is moved or an optional control is removed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Order<const N: usize> {
    ids: [u8; N],
    len: usize,
}

impl<const N: usize> Order<N> {
    pub fn iter(self) -> impl ExactSizeIterator<Item = usize> {
        self.ids.into_iter().take(self.len).map(usize::from)
    }

    pub fn contains(self, index: usize) -> bool {
        self.iter().any(|i| i == index)
    }
}

pub(super) struct Document<'a>(&'a str);

impl<'a> Document<'a> {
    pub fn read(mut html: &'a str) -> Result<Self, String> {
        if html.len() > LIMIT {
            return Err("layout.html — 8 KiB".into());
        }
        take(&mut html, "<main data-version=\"1\">")?;
        Ok(Self(html))
    }

    /// Optional sections let older user layouts retain their previous
    /// controls. Unknown sections still fail validation in end().
    pub fn optional_nav<const N: usize>(
        &mut self, slot: &str, actions: [&str; N],
    ) -> Result<Order<N>, String> {
        if self.0.trim_start().starts_with(&format!("<nav id=\"{slot}\">")) {
            self.nav(slot, actions, &[])
        } else {
            Ok(Order { ids: [0; N], len: 0 })
        }
    }

    /// A new surface may need mandatory controls even when the user's
    /// layout predates it. In that case use its registered SDK ordering.
    pub fn nav_or_default<const N: usize>(
        &mut self, slot: &str, actions: [&str; N], required: &[&str],
    ) -> Result<Order<N>, String> {
        if self.0.trim_start().starts_with(&format!("<nav id=\"{slot}\">")) {
            self.nav(slot, actions, required)
        } else if N <= 256 {
            Ok(Order { ids: core::array::from_fn(|i| i as u8), len: N })
        } else {
            Err(format!("layout.html — {slot}"))
        }
    }

    pub fn nav<const N: usize>(
        &mut self,
        slot: &str,
        actions: [&str; N],
        required: &[&str],
    ) -> Result<Order<N>, String> {
        let names = section(&mut self.0, slot)?;
        if N > 256 || names.len() > N {
            return Err(format!("layout.html — {slot}"));
        }
        for key in required {
            if !names.contains(key) {
                return Err(format!("layout.html — {slot} / {key}"));
            }
        }
        let mut ids = [0; N];
        for (id, key) in ids.iter_mut().zip(&names) {
            *id = actions.iter().position(|a| a == key).ok_or("layout.html")? as u8;
        }
        Ok(Order {
            ids,
            len: names.len(),
        })
    }

    pub fn end(mut self) -> Result<(), String> {
        take(&mut self.0, "</main>")?;
        if self.0.trim().is_empty() {
            Ok(())
        } else {
            Err("layout.html".into())
        }
    }
}

/// Consume the expected properties exactly once. This is only built when a
/// document is imported or saved. No style maps survive into the frame loop.
pub(super) struct Style<'a>(BTreeMap<&'a str, &'a str>);

impl<'a> Style<'a> {
    pub fn read(css: &'a str) -> Result<Self, String> {
        if css.len() > LIMIT {
            return Err("style.css — 8 KiB".into());
        }
        let body = css
            .trim()
            .strip_prefix(":root")
            .map(str::trim)
            .and_then(|s| s.strip_prefix('{'))
            .and_then(|s| s.strip_suffix('}'))
            .ok_or("style.css — :root")?;
        let mut properties = BTreeMap::new();
        for line in body.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let (key, value) = line.split_once(':').ok_or("style.css")?;
            let (key, value) = (key.trim(), value.trim());
            if !key.starts_with("--") || value.is_empty() || properties.insert(key, value).is_some()
            {
                return Err(format!("style.css — {:.40}", key));
            }
        }
        Ok(Self(properties))
    }

    pub fn end(self) -> Result<(), String> {
        match self.0.keys().next() {
            Some(name) => Err(format!("style.css — {:.40}", name)),
            None => Ok(()),
        }
    }

    /// Check for an optional property without consuming it.
    pub fn has(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    fn value(&mut self, key: &str) -> Result<&'a str, String> {
        self.0
            .remove(key)
            .ok_or_else(|| format!("style.css — {key}"))
    }

    pub fn choice(&mut self, key: &str, choices: &[&str]) -> Result<usize, String> {
        let value = self.value(key)?;
        choices
            .iter()
            .position(|s| *s == value)
            .ok_or_else(|| format!("style.css — {key}"))
    }

    pub fn px(&mut self, key: &str, lo: u16, hi: u16) -> Result<f32, String> {
        number(self.value(key)?, "px", lo, hi)
            .map(f32::from)
            .ok_or_else(|| format!("style.css — {key} ({lo}–{hi}px)"))
    }

    /// Bounded unitless integer, such as a column count.
    pub fn count(&mut self, key: &str, lo: u16, hi: u16) -> Result<usize, String> {
        number(self.value(key)?, "", lo, hi)
            .map(usize::from)
            .ok_or_else(|| format!("style.css — {key} ({lo}–{hi})"))
    }

    pub fn seconds(&mut self, key: &str, lo: u16, hi: u16) -> Result<f64, String> {
        number(self.value(key)?, "s", lo, hi)
            .map(f64::from)
            .ok_or_else(|| format!("style.css — {key} ({lo}–{hi}s)"))
    }

    pub fn percent(&mut self, key: &str, lo: u16, hi: u16) -> Result<f32, String> {
        number(self.value(key)?, "%", lo, hi)
            .map(|v| f32::from(v) / 100.)
            .ok_or_else(|| format!("style.css — {key} ({lo}–{hi}%)"))
    }

    fn shade(&mut self, key: &str, min: u8, max: u8) -> Result<Color, String> {
        let value = self.value(key)?;
        let rgb = value
            .strip_prefix('#')
            .filter(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|s| u32::from_str_radix(s, 16).ok())
            .filter(|rgb| {
                rgb.to_be_bytes()[1..]
                    .iter()
                    .all(|v| (min..=max).contains(v))
            })
            .ok_or_else(|| format!("style.css — {key} (RGB {min}–{max})"))?;
        Ok(Color::rgb_hex(rgb))
    }

    // Only for glyphs and other accents whose foreground is chosen at
    // paint time. Text-bearing surfaces keep the tighter bounds below.
    pub(super) fn accent_pair(&mut self, dark: &str, light: &str) -> Result<Surface, String> {
        Ok(Surface {
            dark: self.shade(dark, 0, 255)?,
            light: self.shade(light, 0, 255)?,
        })
    }

    pub fn surface(&mut self) -> Result<Surface, String> {
        self.pair("--surface-dark", "--surface-light")
    }

    pub fn pair(&mut self, dark: &str, light: &str) -> Result<Surface, String> {
        Ok(Surface {
            dark: self.shade(dark, 0, 52)?,
            light: self.shade(light, 226, 255)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Surface {
    dark: Color,
    light: Color,
}

impl Surface {
    /// Follow the same interpolation as text and chrome through theme changes.
    pub fn color(self, theme: Theme) -> Color {
        let lo = tokens::DARK.surface_base.r;
        let hi = tokens::LIGHT.surface_base.r;
        let step = (theme.surface_base.r - lo) / (hi - lo);
        self.dark.mix(self.light, step)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const CSS: &str = ":root{--surface-dark:#1F1F1F;--surface-light:#F5F5F5}";

    #[test]
    fn colors_are_opaque_retargetable_and_keep_contrast() {
        let mut s = Style::read(CSS).unwrap();
        let surface = s.surface().unwrap();
        s.end().unwrap();
        assert_eq!(surface.color(tokens::DARK), Color::rgb_hex(0x1f1f1f));
        assert_eq!(surface.color(tokens::LIGHT), Color::rgb_hex(0xf5f5f5));
        let mut middle = tokens::DARK;
        middle.surface_base = middle.surface_base.mix(tokens::LIGHT.surface_base, 0.5);
        let c = surface.color(middle);
        assert_eq!(c.a, 1.);
        assert!((c.r - 138. / 255.).abs() < 0.00001);
        for bad in ["#0000", "#FF00FF", "#1F1F1F00", "+111111", "#00ВБ"] {
            assert!(
                Style::read(&CSS.replace("#1F1F1F", bad))
                    .unwrap()
                    .surface()
                    .is_err()
            );
        }
        assert!(Style::read(":root{--x:1;--x:2}").is_err());
        assert!(Style::read(":root{--url:file}").unwrap().end().is_err());
        assert!(Document::read(&"a".repeat(LIMIT + 1)).is_err());
    }
}
