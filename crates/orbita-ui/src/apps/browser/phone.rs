//! A page may supply a color, never the contents of the trusted status area.
//! Keep the sample on the CPU side of layout. This avoids a framebuffer read,
//! concurrent video access and a second DOM scan during composition.
use super::{Panel, Tab, location};
use crate::{Color, ui::Ui};

impl Tab {
    pub(super) fn phone_colors(&self, ui: &Ui) -> (Color, Color) {
        let d = ui.views.browser;
        let t = ui.theme;
        let paper = d.paper.color(t);
        let bar = d.bar.color(t);
        let (mut top, mut bottom) = if self.panel != Panel::Page {
            (if ui.screen().w < 640. { bar } else { paper }, paper)
        } else if self.url() == location::HOME {
            self.colors
                .unwrap_or_else(|| super::home::scenes::edges(ui, self.prefs.palette, self.private))
        } else if self.problem.is_some() || self.awaiting_page() || !self.prefs.css {
            (paper, paper)
        } else {
            self.colors.unwrap_or((paper, paper))
        };
        if self.find.is_some() {
            top = bar;
        }
        // With text focus the shell keeps a separate keyboard toggle below
        // the browser. Continue the inspector's trusted color through it.
        if self.inspector.is_some() && self.panel == Panel::Page && self.url() != location::HOME {
            bottom = d.inspect_fill.color(t);
        }
        if !d.toolbar_glass {
            if d.bottom {
                bottom = bar;
            } else {
                top = bar;
            }
        }
        (top, bottom)
    }
}

use super::{css, dom::Tree};
use crate::{
    geom::{Rect, Vec2},
    gfx::Paint,
    math,
};

/// A restricted document hint. Never use a nested component's metadata.
pub(super) fn hint(tree: &Tree, view: css::Viewport) -> Option<Color> {
    for node in tree
        .nodes
        .iter()
        .filter(|n| {
            n.scope == 0 && n.tag == "meta" && n.get("name").eq_ignore_ascii_case("theme-color")
        })
        .take(32)
    {
        let m = node.get("media").trim();
        if m.len() > 1024 || !m.is_empty() && !css::media(&m.to_ascii_lowercase(), view) {
            continue;
        }
        if let Some(c) = css::parse_color(node.get("content").trim())
            && c.a > 0.0
        {
            return Some(c);
        }
    }
    None
}

fn over(base: Color, ink: Color, alpha: f32) -> Color {
    base.with_alpha(1.)
        .mix(ink.with_alpha(1.), (ink.a * alpha).clamp(0., 1.))
}
fn stop(t: f32, mid: f32, end: f32, c0: Color, c1: Color, c2: Color) -> Color {
    if t <= mid {
        c0.mix(c1, t / mid.max(0.00001))
    } else {
        c1.mix(c2, (t - mid) / (end - mid).max(0.00001))
    }
}
// Use the same CSS angle, radial extents and sRGB stops as Painter.
fn sample(fill: Paint, r: Rect, p: Vec2) -> Color {
    match fill {
        Paint::Solid(color) => color,
        Paint::Linear {
            angle,
            c0,
            c1,
            c2,
            mid,
        } => {
            let a = angle.to_radians();
            let (x, y) = (math::sin(a), -math::cos(a));
            let size = ((r.w * x).abs() + (r.h * y).abs()).max(0.5);
            let dp = p.sub(r.center());
            stop(0.5 + (dp.x * x + dp.y * y) / size, mid, 1., c0, c1, c2)
        }
        Paint::Radial {
            cx,
            cy,
            rx,
            ry,
            c0,
            c1,
            c2,
            mid,
            end,
        } => {
            let x = (p.x - r.x - r.w * cx) / (r.w * rx).max(0.5);
            let y = (p.y - r.y - r.h * cy) / (r.h * ry).max(0.5);
            stop(math::sqrt(x * x + y * y), mid, end, c0, c1, c2)
        }
    }
}

pub(super) struct Edges {
    area: Rect,
    points: [Vec2; 2],
    colors: [Color; 2],
}
impl Edges {
    pub(super) fn new(area: Rect, paper: Color) -> Self {
        let x = area.center().x;
        Self {
            area,
            points: [
                Vec2::new(x, area.y + 0.5),
                Vec2::new(x, area.bottom() - 0.5),
            ],
            colors: [paper; 2],
        }
    }
    /// Called from the existing paint loop, after projection, clipping,
    /// stacking and CSS transitions. Exclude text, small cards, shadows,
    /// controls, image data and the contents of protected media surfaces.
    pub(super) fn cover(&mut self, r: Rect, clip: Option<Rect>, fill: Paint, opacity: f32) {
        if r.w < self.area.w * 0.94 || r.h < 4. || opacity <= 0.001 {
            return;
        }
        let bounds = clip.map_or(r, |c| r.intersect(&c)).intersect(&self.area);
        if bounds.w < self.area.w * 0.94 {
            return;
        }
        for (p, c) in self.points.into_iter().zip(&mut self.colors) {
            if bounds.contains(p) {
                let ink = sample(fill, r, p);
                if ink.a.is_finite() && ink.luma().is_finite() {
                    *c = over(*c, ink, opacity);
                }
            }
        }
    }
    pub(super) fn finish(self, hint: Option<Color>) -> (Color, Color) {
        let [top, bottom] = self.colors;
        (hint.map_or(top, |c| over(top, c, 1.)), bottom)
    }
}
