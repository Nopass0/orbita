//! Every corner can transition between an absolute radius and a percentage.
//! Keep the two terms until paint, when both dimensions and zoom are known.
//! Four fixed-point pairs cost 16 bytes per box and need no side allocation.
use super::{
    Units,
    values::{edges, ratio},
};
use crate::{Radii, Rect};

#[derive(Default, Clone, Copy, PartialEq)]
struct Radius {
    // Sixteenths of a CSS pixel. The existing upper bound is 4096px.
    pixels: u16,
    fraction: u16,
}

impl Radius {
    fn parse(s: &str, u: Units) -> Option<Self> {
        if let Some(n) = ratio(s) {
            return (n >= 0.).then_some(Self {
                pixels: 0,
                fraction: (n.min(0.5) * 65536. + 0.5) as u16,
            });
        }
        // resolve() uses the viewport for a bare percentage in an expression.
        // Do not substitute it for the final box in a mixed expression.
        if s.contains('%') {
            return None;
        }
        let n = u.pixels(s)?;
        (n >= 0.).then_some(Self {
            pixels: (n * 16. + 0.5) as u16,
            fraction: 0,
        })
    }

    fn mix(self, next: Self, t: f32) -> Self {
        let lerp = |a: u16, b: u16| (a as f32 + (b as f32 - a as f32) * t + 0.5) as u16;
        Self {
            pixels: lerp(self.pixels, next.pixels),
            fraction: lerp(self.fraction, next.fraction).min(32768),
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq)]
pub(crate) struct Corners([Radius; 4]);

impl Corners {
    pub(super) fn update(&mut self, key: &str, value: &str, u: Units) -> bool {
        let value = if matches!(value, "initial" | "unset") {
            "0"
        } else {
            value
        };
        if key == "border-radius" {
            let Some(all) = edges(value, |s| Radius::parse(s, u)) else {
                return false;
            };
            // CSS uses clockwise order starting at the top left. The 1–4
            // expansion matches the shorthand for the four physical edges.
            self.0 = [all.top, all.right, all.bottom, all.left];
            return true;
        }
        let i = match key {
            "border-top-left-radius" => 0,
            "border-top-right-radius" => 1,
            "border-bottom-right-radius" => 2,
            "border-bottom-left-radius" => 3,
            _ => return false,
        };
        let Some(radius) = Radius::parse(value, u) else {
            return false;
        };
        self.0[i] = radius;
        true
    }

    pub fn interpolate(&mut self, i: usize, start: Self, end: Self, t: f32) {
        self.0[i] = start.0[i].mix(end.0[i], t);
    }

    pub fn resolve(self, bounds: Rect, scale: f32) -> Radii {
        if self == Self::default() {
            return Radii::ZERO;
        }
        let base = bounds.w.min(bounds.h);
        let [tl, tr, br, bl] = self.0.map(|radius| {
            (radius.pixels as f32 * (scale / 16.) + radius.fraction as f32 * (base / 65536.))
                .min(base * 0.5)
        });
        Radii { tl, tr, br, bl }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::browser::css::conditions::supports;

    fn units() -> Units {
        Units {
            em: 12.,
            root: 16.,
            view: Default::default(),
        }
    }

    #[test]
    fn shorthand_and_single_corner_properties_preserve_order_and_scale() {
        let mut c = Corners::default();
        let u = units();
        let bounds = Rect::new(0., 0., 320., 80.);
        for (raw, expected) in [
            ("1em", [12.; 4]),
            ("2px 25%", [2., 20., 2., 20.]),
            ("0 4px 1rem", [0., 4., 16., 4.]),
            ("1px 2px 3px 4px", [1., 2., 3., 4.]),
        ] {
            assert!(c.update("border-radius", raw, u));
            assert_eq!(c.resolve(bounds, 1.).to_array(), expected);
        }
        assert!(c.update("border-top-right-radius", "9999px", u));
        assert!(c.update("border-bottom-right-radius", "50%", u));
        assert_eq!(c.resolve(bounds, 2.).to_array(), [2., 40., 40., 8.]);
        assert!(c.update("border-top-left-radius", "unset", u));
        assert_eq!(c.resolve(bounds, 1.).to_array(), [0., 40., 40., 4.]);
        for invalid in [
            "-1px",
            "-3%",
            "1px bogus",
            "2px 3px 4px 5px 6px",
            "1px / 2px",
        ] {
            assert!(!c.update("border-radius", invalid, u));
            assert_eq!(c.resolve(bounds, 1.).to_array(), [0., 40., 40., 4.]);
        }
        assert!(supports("(border-bottom-left-radius: 1.5em)"));
        assert!(!supports("(border-top-right-radius: -1px)"));
    }
}
