//! Local fallback symbols for explicit icon-font text. The original run
//! still owns clipping, transforms, opacity, links, and hit-testing.
use crate::{
    Color,
    geom::{Rect, Vec2},
    gfx::Paint,
    icons::Icon,
    ui::Ui,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Symbol {
    Native(Icon),
    Donation,
    Mail,
    Menu,
    Triangle { up: bool },
    Warning,
}

impl Symbol {
    pub fn paint(self, ui: &mut Ui, r: Rect, ink: Color) {
        let point = |x: f32, y: f32| Vec2::new(r.x + x * r.w, r.y + y * r.h);
        let stroke = (r.w * 0.088).max(0.8);
        let line = |ui: &mut Ui, points: &[Vec2]| {
            ui.p.polyline(points, false, stroke, 0.78, Paint::Solid(ink), r)
        };
        match self {
            Self::Native(icon) => ui.icon(icon, r, ink),
            Self::Triangle { up } => {
                let (base, tip) = if up { (0.8, 0.2) } else { (0.2, 0.8) };
                ui.p.polyline(
                    &[point(0.08, base), point(0.92, base), point(0.50, tip)],
                    true,
                    0.,
                    0.7,
                    Paint::Solid(ink),
                    r,
                );
            }
            Self::Donation => {
                // A coin over a slot, kept inside the text run even at
                // small sizes. No dependency on a downloaded web font.
                let coin = Rect::new(r.x + 0.21 * r.w, r.y + 0.06 * r.h, 0.58 * r.w, 0.58 * r.h);
                ui.p.stroke_rect(coin, 0.29 * r.w, stroke, ink);
                line(ui, &[point(0.50, 0.23), point(0.50, 0.46)]);
                line(ui, &[point(0.39, 0.34), point(0.61, 0.34)]);
                line(
                    ui,
                    &[
                        point(0.12, 0.72),
                        point(0.12, 0.89),
                        point(0.88, 0.89),
                        point(0.88, 0.72),
                    ],
                );
            }
            Self::Mail => {
                ui.p.stroke_rect(r.inset_xy(0.06 * r.w, 0.17 * r.h), 0.09 * r.w, stroke, ink);
                line(
                    ui,
                    &[point(0.09, 0.26), point(0.5, 0.56), point(0.91, 0.26)],
                );
            }
            Self::Menu => {
                for y in [0.22, 0.50, 0.78] {
                    line(ui, &[point(0.1, y), point(0.9, y)]);
                }
            }
            Self::Warning => {
                line(
                    ui,
                    &[
                        point(0.5, 0.09),
                        point(0.05, 0.89),
                        point(0.95, 0.89),
                        point(0.5, 0.09),
                    ],
                );
                line(ui, &[point(0.5, 0.39), point(0.5, 0.57)]);
                line(ui, &[point(0.5, 0.71), point(0.5, 0.73)]);
            }
        }
    }
}
