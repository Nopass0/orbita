//! A single flat vector mark shared by the desktop and early UEFI boot.
//!
//! The boot planet is painted separately so it can orbit without re-rasterizing
//! the mark. The shell uses the same coordinates through the first-frame fade.

use crate::color::Color;
use crate::geom::{Rect, Vec2};
use crate::gfx::{Paint, Painter};
use crate::icons::Icon;
use crate::math;
use crate::tokens::Theme;

/// The early boot sprite is centred on the framebuffer in physical pixels.
pub const TILE: usize = 216;
/// Side of the square containing the static mark, in pixels at 100% scale.
pub const SIZE: f32 = 128.;
/// Opaque ground behind the startup animation.
pub const GROUND: Color = Color::rgb_hex(0x0c1220);
/// Orbiting planet, drawn separately from the solid logo.
pub const PLANET: Color = Color::rgb_hex(0xaff5ff);
/// Start and handover angle of the orbit.
pub const START: f32 = -0.45;

/// Position and projected radius of the planet relative to the logo centre.
pub fn planet(size: f32, angle: f32) -> (Vec2, f32) {
    let (s, c) = (math::sin(angle), math::cos(angle));
    let x = size * 0.68 * c;
    let y = size * 0.48 * s;
    let offset = Vec2::new(0.883 * x + 0.469 * y, -0.469 * x + 0.883 * y);
    (offset, size * (0.048 + 0.011 * s))
}

/// A completed sequence lands at exactly the same phase as the desktop.
pub fn progress_angle(percent: usize) -> f32 {
    START + core::f32::consts::TAU * (percent.min(100) as f32 / 100.)
}

/// Draw the shared SVG mark. A positive satellite opacity adds the boot planet.
///
/// ```
/// use orbita_ui::{gfx::Painter, Color, Vec2, tokens::DARK};
/// let mut p = Painter::new();
/// p.begin_frame(200, 200, 1.0, Color::BLACK);
/// orbita_ui::shell::logo::draw(&mut p, Vec2::new(100.0, 100.0), 96.0, &DARK, 0.0, 1.0);
/// assert!(p.end_frame().instances.len() >= 5);
/// ```
pub fn draw(p: &mut Painter, c: Vec2, size: f32, t: &Theme, angle: f32, opacity: f32) {
    let square =
        |c: Vec2, radius: f32| Rect::new(c.x - radius, c.y - radius, radius * 2., radius * 2.);
    p.icon(Icon::Logo, square(c, size * 0.5), t.ink, t, 1.0);
    if opacity > 0. {
        let (offset, radius) = planet(size, angle);
        p.rect(
            square(c.add(offset), radius),
            radius,
            Paint::Solid(PLANET.percent(opacity)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projected_planet_stays_inside_the_baked_frame_and_rejoins_the_intro() {
        let mut previous = None;
        for i in 0..=100 {
            let (p, radius) = planet(SIZE, progress_angle(i));
            assert!(p.x.abs().max(p.y.abs()) + radius + 1. < TILE as f32 * 0.5);
            assert!(p.length() > SIZE * 0.45);
            if let Some(old) = previous {
                assert!((3.5..6.).contains(&p.sub(old).length()));
            }
            previous = Some(p);
        }
        assert!(previous.unwrap().sub(planet(SIZE, START).0).length() < 0.001);
        assert_eq!(progress_angle(200), progress_angle(100));
    }

    #[test]
    fn panel_uses_the_same_flat_mark_without_the_moving_planet() {
        let mut painter = Painter::new();
        painter.begin_frame(32, 32, 1., Color::BLACK);
        draw(
            &mut painter,
            Vec2::new(16., 16.),
            28.,
            &crate::tokens::DARK,
            START,
            0.,
        );
        assert_eq!(
            painter.end_frame().instances.len(),
            Icon::Logo.def().layers.len()
        );
        for layer in Icon::Logo.def().layers {
            assert!(matches!(layer.paint, crate::icons::IconPaint::Solid(_)));
        }
    }
}
