//! Lightweight transitions for the trusted browser surfaces and the author
//! styles of a document. Pointer hit testing uses the current transforms,
//! including while an interrupted hover animation changes direction.
use super::{Document, Layout, Panel, css::Decoration, document::Kind};
use crate::{
    Color,
    anim::Ease,
    geom::{Rect, Vec2},
    gfx::{Paint, Shadow},
    ui::Ui,
};
use alloc::{collections::BTreeMap, vec::Vec};

const TWEENS: usize = 256;

#[derive(Default)]
pub(super) struct Motion {
    panel: Option<Panel>,
    waiting: bool,
    entered: f64,
    values: BTreeMap<u32, Tween>,
    transforms: Vec<Transform>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Transform {
    pub scale: f32,
    x: f32,
    y: f32,
}
impl Transform {
    pub const IDENTITY: Self = Self {
        scale: 1.,
        x: 0.,
        y: 0.,
    };
    fn compose(self, origin: Vec2, scale: f32, offset: Vec2) -> Self {
        // Clamp the cumulative scale, including deeply nested author styles.
        let next = (self.scale * scale).clamp(0.0625, 8.);
        let delta = self.scale - next;
        Self {
            scale: next,
            x: (self.x + origin.x * delta + self.scale * offset.x).clamp(-1e7, 1e7),
            y: (self.y + origin.y * delta + self.scale * offset.y).clamp(-1e7, 1e7),
        }
    }
    pub fn apply(self, r: Rect) -> Rect {
        Rect::new(
            self.x + r.x * self.scale,
            self.y + r.y * self.scale,
            r.w * self.scale,
            r.h * self.scale,
        )
    }
}
#[derive(Clone, Copy, PartialEq)]
struct Values {
    d: Decoration,
    foreground: Option<Color>,
    opacity: f32,
}
struct Tween {
    from: Values,
    target: Values,
    value: Values,
    at: f64,
    visited: bool,
}

fn blend(a: Option<Color>, b: Option<Color>, t: f32) -> Option<Color> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.mix(y, t)),
        (Some(x), None) => Some(x.fade(1. - t)),
        (None, Some(y)) => Some(y.fade(t)),
        _ => None,
    }
}
fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
fn shadow(from: Option<Shadow>, to: Option<Shadow>, t: f32) -> Option<Shadow> {
    let empty = |s: Shadow| Shadow {
        color: s.color.fade(0.),
        ..s
    };
    let (a, b) = match (from, to) {
        (Some(a), Some(b)) => (a, b),
        (Some(a), None) => (a, empty(a)),
        (None, Some(b)) => (empty(b), b),
        _ => return None,
    };
    Some(Shadow::new(
        mix(a.dx, b.dx, t),
        mix(a.dy, b.dy, t),
        mix(a.blur, b.blur, t),
        mix(a.spread, b.spread, t),
        a.color.mix(b.color, t),
    ))
}
impl Values {
    fn blend(self, target: Self, t: f32) -> Self {
        if t >= 1. {
            return target;
        }
        let (a, b) = (self.d, target.d);
        let fg = if self.foreground.is_some() && target.foreground.is_some() {
            blend(self.foreground, target.foreground, t)
        } else {
            target.foreground
        };
        let fill = match (a.fill, b.fill) {
            (Some(Paint::Solid(x)), Some(Paint::Solid(y))) => Some(Paint::Solid(x.mix(y, t))),
            (Some(Paint::Solid(x)), None) => Some(Paint::Solid(x.fade(1. - t))),
            (None, Some(Paint::Solid(y))) => Some(Paint::Solid(y.fade(t))),
            _ => b.fill,
        };
        Self {
            d: Decoration {
                fill,
                border: blend(a.border, b.border, t),
                shadow: shadow(a.shadow, b.shadow, t),
                radius: mix(a.radius, b.radius, t),
                round: mix(a.round, b.round, t),
                translate: [
                    mix(a.translate[0], b.translate[0], t),
                    mix(a.translate[1], b.translate[1], t),
                ],
                scale: mix(a.scale, b.scale, t),
                ..b
            },
            foreground: fg,
            opacity: mix(self.opacity, target.opacity, t),
        }
    }
}
impl Tween {
    fn new(value: Values, now: f64) -> Self {
        Self {
            from: value,
            target: value,
            value,
            at: now,
            visited: true,
        }
    }
    fn progress(&self, now: f64) -> f32 {
        if self.from == self.target || self.target.d.transition <= 0. {
            return 1.;
        }
        ((now - self.at) as f32 / self.target.d.transition).clamp(0., 1.)
    }
    fn advance(&mut self, next: Values, now: f64) -> bool {
        self.visited = true;
        let p = self.progress(now);
        self.value = self.from.blend(self.target, Ease::Soft.apply(p));
        if next != self.target {
            self.at = now;
            self.from = self.value;
            self.target = next;
        } else if p >= 1. {
            self.from = next;
        }
        self.value != self.target
    }
}

impl Motion {
    pub fn reveal(&mut self, ui: &mut Ui, panel: Panel, waiting: bool) -> f32 {
        if self.panel != Some(panel) || self.waiting != waiting {
            self.entered = ui.now;
            self.panel = Some(panel);
            self.waiting = waiting;
        }
        let duration = ui.views.browser.motion;
        if !ui.look.animations || duration <= 0. || waiting {
            return 1.;
        }
        let p = ((ui.now - self.entered) as f32 / duration).clamp(0., 1.);
        if p < 1. {
            ui.anims.mark_active();
        }
        // Start legibly even when the first frame remains on a slow display.
        0.68 + 0.32 * Ease::Out.apply(p)
    }
    pub fn project(&self, index: usize) -> Transform {
        self.transforms
            .get(index)
            .copied()
            .unwrap_or(Transform::IDENTITY)
    }
    pub fn prepare(
        &mut self,
        ui: &mut Ui,
        doc: &Document,
        layout: &Layout,
        zoom: f32,
        enabled: bool,
    ) {
        self.transforms.clear();
        if !enabled {
            self.values.clear();
            return;
        }
        for state in self.values.values_mut() {
            state.visited = false;
        }
        for (i, (item, geo)) in doc.boxes.iter().zip(&layout.boxes).enumerate() {
            let parent = self.project(item.parent);
            if matches!(item.kind, Kind::Lines { .. }) {
                self.transforms.push(parent);
                continue;
            }
            let mut d = item.decor;
            let key = doc.tree.nodes[item.node].key;
            if ui.look.animations
                && d.transition > 0.
                && (self.values.len() < TWEENS || self.values.contains_key(&key))
            {
                let next = Values {
                    d,
                    foreground: item.ink.color,
                    opacity: item.ink.opacity,
                };
                let state = self
                    .values
                    .entry(key)
                    .or_insert_with(|| Tween::new(next, ui.now));
                if state.advance(next, ui.now) {
                    ui.anims.mark_active();
                }
                d = state.value.d;
            } else {
                self.values.remove(&key);
            }
            let offset = Vec2::new(
                (d.translate[0] - item.decor.translate[0]) * zoom,
                (d.translate[1] - item.decor.translate[1]) * zoom,
            );
            debug_assert_eq!(i, self.transforms.len());
            self.transforms
                .push(parent.compose(geo.bounds.center(), d.scale, offset));
        }
        self.values.retain(|_, state| state.visited);
    }
    pub fn paint(&self, key: u32, target: Decoration, opacity: f32) -> (Decoration, f32) {
        self.values
            .get(&key)
            .map_or((target, opacity), |v| (v.value.d, v.value.opacity))
    }
    pub fn text(&self, key: u32, target: Option<Color>, opacity: f32) -> (Option<Color>, f32) {
        self.values
            .get(&key)
            .map_or((target, opacity), |v| (v.value.foreground, v.value.opacity))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn style(scale: f32) -> Values {
        Values {
            d: Decoration {
                scale,
                transition: 1.,
                ..Default::default()
            },
            foreground: None,
            opacity: 1.,
        }
    }
    #[test]
    fn interrupted_hover_returns_from_the_current_interpolated_value() {
        let mut t = Tween::new(style(1.), 3.);
        assert!(t.advance(style(2.), 3.));
        assert!(t.advance(style(2.), 3.4));
        let before = t.value.d.scale;
        assert!(before > 1. && before < 2.);
        assert!(t.advance(style(1.), 3.4));
        assert_eq!(t.value.d.scale, before);
        assert!(!t.advance(style(1.), 4.5));
        assert_eq!(t.value.d.scale, 1.);
    }
    #[test]
    fn nested_transforms_scale_children_about_their_own_center() {
        let r = Rect::new(10., 20., 80., 40.);
        let t = Transform::IDENTITY.compose(r.center(), 2., Vec2::new(12., 7.));
        let child = t.compose(r.center(), 0.5, Vec2::new(0., 0.));
        assert_eq!(child.apply(r), Rect::new(22., 27., 80., 40.));
    }
}
