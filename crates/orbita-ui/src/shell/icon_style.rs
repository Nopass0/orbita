//! Appearance and typed glyph overrides for the launcher, taskbar and dock.
//! Stock gradients remain available. Alternate icon styles take all paint
//! tokens and proportions from the versioned shell stylesheet.
use super::{AppKind, Icon, Paint, Rect, Ui};

/// Saved icon treatment shared by the application menu and the taskbar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum IconStyle {
    /// Original per-application colors and artwork.
    #[default]
    Color,
    /// One adaptive accent shared by all application symbols.
    Tinted,
    /// Neutral symbols using the current foreground and surface.
    Mono,
}

impl IconStyle {
    /// Stable identifier for shell commands and session files.
    pub fn key(self) -> &'static str {
        match self {
            Self::Color => "color",
            Self::Tinted => "tinted",
            Self::Mono => "mono",
        }
    }

    /// Load a known identifier without modifying the current selection on error.
    pub fn parse(s: &str) -> Option<Self> {
        [Self::Color, Self::Tinted, Self::Mono]
            .into_iter()
            .find(|v| v.key() == s)
    }

    pub(crate) fn from_index(i: u32) -> Option<Self> {
        Some(match i {
            0 => Self::Color,
            1 => Self::Tinted,
            2 => Self::Mono,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy)]
pub(super) struct Tile {
    tinted: bool,
    raised: bool,
    radius: f32,
    padding: f32,
}

impl Tile {
    pub(super) fn parse<'a>(
        take: &mut impl FnMut(&str, &str) -> Option<&'a str>,
        selector: &str,
        fallback: &str,
    ) -> Option<Self> {
        let fraction = |text: &str, max: u8| {
            let v = text.strip_suffix('%')?.parse::<u8>().ok()?;
            (v <= max).then_some(v as f32 * 0.01)
        };
        Some(Self {
            tinted: match take(selector, "color").unwrap_or(fallback) {
                "var(--accent-text)" => true,
                "var(--ink)" => false,
                _ => return None,
            },
            raised: match take(selector, "background").unwrap_or("var(--surface-raised)") {
                "var(--surface-base)" => false,
                "var(--surface-raised)" => true,
                _ => return None,
            },
            radius: fraction(take(selector, "border-radius").unwrap_or("30%"), 50)?,
            padding: fraction(take(selector, "padding").unwrap_or("20%"), 36)?,
        })
    }

    pub(super) fn draw(&self, ui: &mut Ui, glyph: Icon, rect: Rect) {
        let t = ui.theme;
        let background = if self.raised {
            t.surface_raised
        } else {
            t.surface_base
        };
        let ink = if self.tinted { t.accent_text } else { t.ink };
        let radius = self.radius * rect.w;
        ui.p.rect(rect, radius, Paint::Solid(background));
        if self.tinted {
            ui.p.rect(rect, radius, Paint::Solid(t.accent_soft));
        }
        ui.p.stroke_rect(rect, radius, 1., t.stroke_subtle);
        ui.icon(glyph, rect.inset(self.padding * rect.w), ink);
    }
}

impl super::design::ShellDesign {
    pub(super) fn tile(&self, style: IconStyle) -> Option<Tile> {
        match style {
            IconStyle::Color => None,
            IconStyle::Tinted => Some(self.tinted_tile),
            IconStyle::Mono => Some(self.mono_tile),
        }
    }

    pub(super) fn glyph(&self, kind: AppKind) -> Icon {
        self.shortcuts
            .iter()
            .find(|shortcut| shortcut.action.name == kind.key())
            .map_or_else(|| kind.glyph(), |shortcut| shortcut.action.glyph)
    }
}

impl super::design::ShellDesign {
    pub(super) fn app_icon(
        &self,
        ui: &mut Ui,
        style: IconStyle,
        kind: AppKind,
        rect: Rect,
        dock: bool,
    ) {
        let glyph = self.glyph(kind);
        if kind != AppKind::About
            && let Some(tile) = self.tile(style)
        {
            tile.draw(ui, glyph, rect);
        } else {
            crate::apps::draw_app_glyph(ui, kind, glyph, rect, dock);
        }
    }
}
