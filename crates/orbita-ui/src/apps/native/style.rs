//! Bounded styling rules for OV01. Theme tokens stay live across appearance changes.
use super::{Node, color, unit};
use crate::{Color, gfx::text::Face, icons::Icon, tokens::Theme};

/// Optional decoration is independent of hit targets, row layout and bindings.
#[derive(Default)]
pub(super) struct Decor {
    pub border: Option<Tint>,
    pub gradient: Option<(f32, Tint)>,
    pub leading: Option<Icon>,
    pub icon_color: Option<Tint>,
    pub weight: u16,
}

impl Decor {
    pub fn face(&self, mono: bool) -> Face {
        match (mono, self.weight) {
            (true, 600 | 700) => Face::Mono700,
            (true, _) => Face::Mono400,
            (_, 400) => Face::Sans400,
            (_, 600) => Face::Sans600,
            (_, 700) => Face::Sans700,
            _ => Face::Sans500,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Tint {
    Solid(Color),
    Token(fn(&Theme) -> Color),
}

impl Tint {
    pub(super) fn resolve(self, theme: &Theme) -> Color {
        match self { Self::Solid(c) => c, Self::Token(get) => get(theme) }
    }

    fn parse(value: &str) -> Option<Self> {
        if value.starts_with('#') { return Some(Self::Solid(color(value)?)); }
        Some(Self::Token(match value.strip_prefix("var(--")?.strip_suffix(')')? {
            "ink" => |t| t.ink,
            "ink-muted" => |t| t.ink_muted,
            "accent" => |t| t.accent,
            "on-accent" => |t| t.on_accent,
            "accent-text" => |t| t.accent_text,
            "accent-soft" => |t| t.accent_soft,
            "accent-hover" => |t| t.accent_hover,
            "accent-line" => |t| t.accent_line,
            "surface-base" => |t| t.surface_base,
            "surface-raised" => |t| t.surface_raised,
            "surface-sunken" => |t| t.surface_sunken,
            // Flat controls have no window shadow. On a white theme the
            // popup fill alone is indistinguishable from the window surface.
            "surface-overlay" => |t| if t.surface_overlay == t.surface_base {
                t.surface_raised
            } else { t.surface_overlay },
            "danger" => |t| t.danger,
            "warning" => |t| t.warning,
            "success" => |t| t.success,
            "stroke-subtle" => |t| t.stroke_subtle,
            "stroke-default" => |t| t.stroke_default,
            "term-bg" => |t| t.term_bg,
            "term-fg" => |t| t.term_fg,
            "term-dim" => |t| t.term_dim,
            "term-blue" => |t| t.term_blue,
            _ => return None,
        }))
    }
}

pub(super) struct Root {
    pub padding: f32,
    pub gap: f32,
    pub bg: Option<Tint>,
    pub sidebar: SideStyle,
}

#[derive(Clone, Copy)]
pub(super) struct SideStyle {
    pub width: f32,
    pub padding: f32,
    pub gap: f32,
    pub bg: Option<Tint>,
}

impl Default for Root {
    fn default() -> Self {
        Self { padding: 20., gap: 8., bg: None,
            sidebar: SideStyle { width: 200., padding: 12., gap: 6., bg: None } }
    }
}

fn style_node(node: &mut Node, property: &str, v: &str) -> Option<()> {
    if node.tag == "menu" {
        if property != "width" { return None; }
        let width = unit(v, "px", 420)?;
        if width < 120. { return None; }
        node.fixed_width = Some(width);
        return Some(());
    }
    if node.tag == "menuitem" && !matches!(property, "color" | "icon" | "icon-color" | "display") {
        return None;
    }
    if node.tag == "slot" && !(node.sidebar && property == "height")
        && !matches!(property, "background" | "color" | "padding" | "font-size" | "border-radius") {
        return None;
    }
    let text = matches!(node.tag, "h1" | "p" | "button" | "menuitem");
    match property {
        "color" => node.color = Some(Tint::parse(v)?),
        "background" if text && v.starts_with("linear-gradient(") => {
            let mut parts = v.strip_prefix("linear-gradient(")?.strip_suffix(')')?.split(',').map(str::trim);
            let angle = unit(parts.next()?, "deg", 360)?;
            node.bg = Some(Tint::parse(parts.next()?)?);
            node.decor.gradient = Some((angle, Tint::parse(parts.next()?)?));
            if parts.next().is_some() { return None; }
        }
        "background" => {
            node.bg = Some(Tint::parse(v)?);
            node.decor.gradient = None;
        }
        "border-color" if text => node.decor.border = Some(Tint::parse(v)?),
        "icon" if text && node.icon.is_none() => {
            node.decor.leading = if v == "none" { None } else { Some(Icon::by_name(v)?) };
        }
        "icon-color" if text => node.decor.icon_color = Some(Tint::parse(v)?),
        "font-weight" if text || node.tag == "widget" => node.decor.weight = match v {
            "400" => 400, "500" => 500, "600" => 600, "700" => 700,
            _ => return None,
        },
        "height" => node.height = unit(v, "px", if matches!(node.tag, "widget" | "video") { 720 } else { 240 })?.max(1.),
        "width" if node.titlebar => node.fixed_width = Some(unit(v, "px", 240)?.max(1.)),
        "font-size" => node.size = unit(v, "px", 48)?.max(8.),
        "border-radius" => node.radius = unit(v, "px", 64)?,
        "transition-duration" => node.duration = unit(v, "ms", 2000)? / 1000.,
        "display" if v == "none" => node.hidden = true,
        "object-fit" => node.contain = match v {
            "contain" => true, "cover" => false,
            _ => return None,
        },
        "flex-grow" => {
            node.grow = unit(v, "", 32)?;
            if node.grow < 1. { return None; }
        }
        "text-align" => node.align = match v {
            "left" => 0., "center" => 0.5, "right" => 1.,
            _ => return None,
        },
        "text-overflow" => node.overflow = match v {
            "ellipsis" => super::paint::Overflow::Ellipsis,
            "tail" => super::paint::Overflow::Tail,
            "shrink" => super::paint::Overflow::Shrink,
            _ => return None,
        },
        "padding" => node.padding = unit(v, "px", 64)?,
        "font-family" => node.mono = match v {
            "mono" => true, "sans" => false,
            _ => return None,
        },
        _ => return None,
    }
    Some(())
}

pub(super) fn apply(css: &str, nodes: &mut [Node], rows: &[&str]) -> Option<Root> {
    let mut root = Root::default();
    let mut rules = css.trim();
    while !rules.is_empty() {
        let (selector, tail) = rules.split_once('{')?;
        let (body, tail) = tail.split_once('}')?;
        rules = tail.trim();
        let selector = selector.trim();
        let id = selector.strip_prefix('#');
        let row = rows.iter().position(|r| Some(*r) == id).map(|n| n as u32);
        let is_root = selector == ":root";
        let is_side = selector == "#sidebar" && nodes.iter().any(|n| n.sidebar);
        let matches = |n: &Node| match id {
            Some(id) => n.id == id,
            None if selector == "menu button" => n.tag == "menuitem",
            None => n.tag == selector,
        };
        if !is_root && !is_side && row.is_none() && !nodes.iter().any(matches) { return None; }
        for decl in body.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let (property, value) = decl.split_once(':')?;
            let (prop, v) = (property.trim(), value.trim());
            if is_root {
                match prop {
                    "padding" => root.padding = unit(v, "px", 64)?,
                    "gap" => root.gap = unit(v, "px", 64)?,
                    "background" => root.bg = Some(Tint::parse(v)?),
                    _ => return None,
                }
            } else if is_side {
                match prop {
                    "width" => root.sidebar.width = unit(v, "px", 480)?.max(40.),
                    "padding" => root.sidebar.padding = unit(v, "px", 64)?,
                    "gap" => root.sidebar.gap = unit(v, "px", 64)?,
                    "background" => root.sidebar.bg = Some(Tint::parse(v)?),
                    _ => return None,
                }
            } else if row.is_some() {
                for n in nodes.iter_mut().filter(|n| n.row == row) {
                    match prop {
                        "gap" => n.row_gap = unit(v, "px", 64)?,
                        "display" if v == "none" => n.hidden = true,
                        _ => return None,
                    }
                }
            } else {
                for n in nodes.iter_mut().filter(|n| matches(n)) { style_node(n, prop, v)?; }
            }
        }
    }
    Some(root)
}
