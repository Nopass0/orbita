//! Strict, bounded CSS for source-grid surfaces.
use std::collections::BTreeMap;

/// Opaque sRGB in the same order used by the desktop wire format.
pub type Color = [u8; 3];

/// Pixel rectangle with exclusive right and bottom edges.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Rect {
    /// Left edge.
    pub x: u16,
    /// Top edge.
    pub y: u16,
    /// Number of columns.
    pub w: u16,
    /// Number of rows.
    pub h: u16,
}

impl Rect {
    /// Create a rectangle in the frame's unscaled pixel grid.
    pub const fn new(x: u16, y: u16, w: u16, h: u16) -> Self {
        Self { x, y, w, h }
    }
    /// Return the exclusive X boundary or the greatest representable pixel.
    pub fn right(self) -> u16 {
        self.x.saturating_add(self.w)
    }
    /// Return the exclusive Y boundary.
    pub fn bottom(self) -> u16 {
        self.y.saturating_add(self.h)
    }
    /// Check a pointer coordinate.
    pub fn hit(self, x: u16, y: u16) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    /// Check full containment without truncating overflow.
    pub fn contains(self, inner: Rect) -> bool {
        self.hit(inner.x, inner.y)
            && inner
                .x
                .checked_add(inner.w)
                .is_some_and(|end| end <= self.right())
            && inner
                .y
                .checked_add(inner.h)
                .is_some_and(|end| end <= self.bottom())
    }
    /// Inset on all four sides. Empty interiors are allowed.
    pub fn inset(self, n: u16) -> Self {
        Self::new(
            self.x.saturating_add(n),
            self.y.saturating_add(n),
            self.w.saturating_sub(n.saturating_mul(2)),
            self.h.saturating_sub(n.saturating_mul(2)),
        )
    }
}

/// Fully cascaded appearance of one element.
#[derive(Debug, Clone, Copy)]
pub struct Style {
    /// Absolute position and size in surface pixels.
    pub rect: Rect,
    /// A missing background is transparent.
    pub background: Option<Color>,
    /// Text or glyph foreground.
    pub color: Color,
    /// Font scale in source pixels.
    pub font: u16,
    /// Corner radius in source pixels.
    pub radius: u16,
    /// Hidden nodes cannot be pressed.
    pub visible: bool,
    /// Center the label in the rectangle.
    pub center: bool,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            rect: Rect::default(),
            background: None,
            color: [0; 3],
            font: 16,
            radius: 0,
            visible: true,
            center: false,
        }
    }
}

fn px(value: &str) -> Option<u16> {
    let n: u16 = value.strip_suffix("px")?.parse().ok()?;
    (n <= 1920).then_some(n)
}

fn color(value: &str) -> Option<Color> {
    let s = value.strip_prefix('#')?;
    if s.len() != 6 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let c = u32::from_str_radix(s, 16).ok()?;
    Some([(c >> 16) as u8, (c >> 8) as u8, c as u8])
}

pub(crate) fn name(s: &str) -> bool {
    (1..=48).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

impl Style {
    fn set(&mut self, field: &str, value: &str) -> Option<()> {
        match field {
            "left" => self.rect.x = px(value)?,
            "top" => self.rect.y = px(value)?,
            "width" => self.rect.w = px(value)?,
            "height" => self.rect.h = px(value)?,
            "font-size" => self.font = px(value).filter(|n| (8..=96).contains(n))?,
            "color" => self.color = color(value)?,
            "background" if value == "transparent" => self.background = None,
            "background" => self.background = Some(color(value)?),
            "border-radius" => self.radius = px(value)?.min(960),
            "display" if matches!(value, "none" | "block") => self.visible = value == "block",
            "text-align" if matches!(value, "left" | "center") => self.center = value == "center",
            _ => return None,
        }
        Some(())
    }
}

pub(crate) struct Sheet<'a>(BTreeMap<&'a str, Vec<(&'a str, &'a str)>>);
impl<'a> Sheet<'a> {
    pub(crate) fn parse(mut text: &'a str) -> Option<Self> {
        let mut sheet = Self(BTreeMap::new());
        while !text.trim().is_empty() {
            let (selector, body) = text.split_once('{')?;
            let selector = selector.trim();
            if selector != ":root" && !name(selector.strip_prefix(['.', '#']).unwrap_or(selector)) {
                return None;
            }
            let (properties, rest) = body.split_once('}')?;
            let declarations = sheet.0.entry(selector).or_default();
            for entry in properties
                .split(';')
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let (field, value) = entry.split_once(':')?;
                Style::default().set(field.trim(), value.trim())?;
                if declarations.len() >= 48 {
                    return None;
                }
                declarations.push((field.trim(), value.trim()));
            }
            text = rest;
        }
        Some(sheet)
    }

    pub(crate) fn style(&self, tag: &str, class: Option<&str>, id: Option<&str>) -> Option<Style> {
        let mut s = Style::default();
        for key in [
            Some(tag.to_owned()),
            class.map(|v| format!(".{v}")),
            id.map(|v| format!("#{v}")),
        ]
        .into_iter()
        .flatten()
        {
            if let Some(fields) = self.0.get(key.as_str()) {
                for (field, v) in fields {
                    s.set(field, v)?;
                }
            }
        }
        Some(s)
    }
}
