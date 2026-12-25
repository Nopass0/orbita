//! The start page uses the same edge colors for its header and the trusted
//! phone strip. All color stops are local. There is no image or network
//! dependency, no continually advancing clock and no layout during a fade.
use crate::{
    Color,
    anim::Ease,
    geom::{Rect, Vec2},
    gfx::Paint,
    icons::Icon,
    tokens::text,
    ui::{CursorKind, MenuItem, Ui, id2},
};
use orbita_abi::appearance::Language;

#[derive(Clone, Copy)]
struct Scene {
    top: Color,
    base: Color,
    bottom: Color,
    high: Color,
    low: Color,
    edge: Color,
}

fn names(l: Language) -> [&'static str; 5] {
    [
        l.text("Как в теме", "Use design"),
        l.text("Вечер", "Sunset"),
        l.text("Лагуна", "Lagoon"),
        l.text("Сирень", "Lilac"),
        l.text("Однотонный", "Plain"),
    ]
}

fn scene(ui: &Ui, style: u8, private: bool) -> Scene {
    let t = ui.theme;
    let d = ui.views.browser;
    let paper = d.paper.color(t);
    let default = style == 0;
    if style == 4 || default && d.background == 1 {
        return Scene {
            top: paper,
            bottom: paper,
            base: paper,
            high: paper.fade(0.),
            low: paper.fade(0.),
            edge: paper.fade(0.),
        };
    }
    let row = if private && default {
        4
    } else {
        usize::from(style).min(4)
    };
    let (base, b, c) = match row {
        1 => (t.danger, t.amb_amber, t.amb_rose),
        2 => (t.amb_teal, t.amb_cyan, t.amb_blue),
        3 => (t.amb_rose, t.amb_rose, t.amb_indigo),
        4 => (t.amb_indigo, t.accent_deep, t.amb_rose),
        _ => (t.amb_cyan, t.amb_blue, t.amb_indigo),
    };
    let a = d.dyes[row].map_or(base, |surface| surface.color(t));
    let dark = t.ink.luma();
    let weight = 0.17 + 0.15 * dark;
    let edge = if default && d.background != 3 {
        0.
    } else {
        0.18 + 0.12 * dark
    };
    let mut scene = Scene {
        top: paper.mix(a.mix(c, 0.35), weight),
        base: paper.mix(c.mix(t.accent, 0.32), weight * 0.59),
        bottom: paper.mix(a.mix(b, 0.27), weight * 0.52),
        high: b.mix(c, 0.57).with_alpha(edge),
        low: a.with_alpha(edge),
        edge: Color::WHITE.with_alpha(0.32 * edge),
    };
    if default && d.background == 2 {
        scene.top = paper.mix(t.accent, 0.22);
        scene.base = paper.mix(t.accent, 0.09);
        scene.bottom = paper;
    } else if default && d.background == 0 {
        scene.top = paper.mix(t.amb_cyan, 0.20);
        scene.base = paper.mix(t.amb_blue, 0.09);
        scene.bottom = paper.mix(t.amb_indigo, 0.13);
    }
    scene
}

impl Scene {
    fn blend(self, target: Self, k: f32) -> Self {
        Self {
            top: self.top.mix(target.top, k),
            base: self.base.mix(target.base, k),
            bottom: self.bottom.mix(target.bottom, k),
            high: self.high.mix(target.high, k),
            low: self.low.mix(target.low, k),
            edge: self.edge.mix(target.edge, k),
        }
    }
}

pub(super) fn draw(
    ui: &mut Ui,
    scope: u64,
    r: Rect,
    palette: u8,
    private: bool,
    arrival: f32,
) -> (Color, Color) {
    let mut colors = scene(ui, 0, private);
    let duration = ui.views.browser.palette_motion;
    for index in 1..=4 {
        let k = ui.anim(
            id2(scope, 0x730 + index as u64),
            if palette == index { 1. } else { 0. },
            duration,
            Ease::Soft,
        );
        if k > 0.0001 {
            colors = colors.blend(scene(ui, index, private), k);
        }
    }
    if colors.top == colors.bottom && colors.top == colors.base {
        return (colors.top, colors.bottom);
    }
    ui.p.rect(
        r,
        0.,
        Paint::Linear {
            angle: 180.,
            c0: colors.top,
            c1: colors.base,
            c2: colors.bottom,
            mid: 0.52,
        },
    );
    if colors.high.a > 0.005 {
        let unit = r.w.max(r.h * 0.72).min(r.h * 1.75);
        let arrive = (1. - arrival).clamp(0., 1.);
        let rise = unit * 0.035 * arrive;
        // Curved highlights stay outside the central text column on both
        // orientations. Each ring uses a single analytic radial gradient.
        for (cx, cy, radius, fill) in [
            (r.right() - r.w * 0.04, r.y - rise, unit * 0.48, colors.high),
            (
                r.x + r.w * 0.045,
                r.bottom() + rise,
                unit * 0.52,
                colors.low,
            ),
        ] {
            let area = Rect::new(cx - radius, cy - radius, radius * 2., radius * 2.);
            ui.p.rect(
                area,
                radius,
                Paint::Radial {
                    cx: 0.5,
                    cy: 0.5,
                    rx: 0.5,
                    ry: 0.5,
                    c0: fill.fade(0.76),
                    c1: fill.fade(0.25),
                    c2: fill.mix(Color::WHITE.with_alpha(0.17), 0.40),
                    mid: 0.87,
                    end: 1.,
                },
            );
            ui.p.stroke_rect(area, radius, 1., colors.edge);
        }
        let height = (r.h * 0.26).min(168.);
        let (a, _) = r.split_top(height);
        let (_, b) = r.split_bottom(height);
        for (band, color, angle) in [(a, colors.top, 180.), (b, colors.bottom, 0.)] {
            ui.p.rect(band, 0., Paint::linear(angle, color, color.with_alpha(0.)));
        }
    }
    (colors.top, colors.bottom)
}

pub(in crate::apps::browser) fn edges(ui: &Ui, palette: u8, private: bool) -> (Color, Color) {
    let colors = scene(ui, palette, private);
    (colors.top, colors.bottom)
}

pub(super) fn picker(ui: &mut Ui, scope: u64, area: Rect, lang: Language, palette: u8) {
    let id = id2(scope, 0x739);
    let t = ui.theme;
    let name = lang.text("Оформление", "Appearance");
    let width = if area.w > 455. && !ui.touch {
        ui.p.measure(&text::LABEL_MD, name) + 59.
    } else {
        42.
    };
    let r = Rect::new(area.right() - width - 16., area.y + 14., width, 42.);
    let hit = ui.interact(id, r);
    let hover = ui.hover_t(id, hit.hovered || ui.popup_open_for(id));
    if ui.views.browser.toolbar_glass {
        ui.p.fresh_lenses();
        ui.lens(r, 21., t.surface_base.fade(0.22 + hover * 0.20));
    } else {
        ui.p.rect(
            r,
            21.,
            Paint::Solid(t.surface_base.fade(0.62 + hover * 0.24)),
        );
    }
    ui.p.stroke_rect(r, 21., 1., t.ink.fade(0.075 + 0.12 * hover));
    let (icon, label) = r.split_left(42.);
    ui.icon(Icon::IPalette, icon.center_box(19., 19.), t.ink);
    if label.w > 0. {
        ui.p.text_in(label, &text::LABEL_MD, name, t.ink, 0.);
    }
    if hit.hovered {
        ui.cursor = CursorKind::Hand;
        if width < 50. && !ui.touch {
            ui.show_tooltip(name, r);
        }
    }
    if hit.clicked {
        ui.hide_keyboard = true;
        let choices = names(lang)
            .iter()
            .enumerate()
            .map(|(i, label)| {
                MenuItem::new(
                    label,
                    Some(
                        [
                            Icon::ITune,
                            Icon::ISun,
                            Icon::IGlobe,
                            Icon::IMoon,
                            Icon::IFocus,
                        ][i],
                    ),
                )
                .checked(usize::from(palette) == i)
            })
            .collect();
        ui.open_keyboard_popup(
            id,
            Vec2::new((r.right() - 204.).max(area.x), r.bottom() + 5.),
            204.,
            choices,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn palette_edges_are_opaque_and_flat_is_a_single_color() {
        let ui = Ui::new();
        for i in 0..5 {
            let (top, bottom) = edges(&ui, i, false);
            assert_eq!((top.a, bottom.a), (1., 1.));
            if i == 4 {
                assert_eq!(top, bottom);
            }
        }
        assert_ne!(edges(&ui, 1, false), edges(&ui, 3, false));
    }
}
