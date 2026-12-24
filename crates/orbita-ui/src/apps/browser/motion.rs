//! Lightweight transitions for the trusted browser surfaces and the author
//! styles of a document. Pointer hit testing uses the current transforms,
//! including while an interrupted hover animation changes direction.
mod timeline;
use super::css::animation::Values;
use super::{Document, Layout, Panel, css::Decoration, document::Kind};
use crate::{
    Color,
    anim::Ease,
    geom::{Rect, Vec2},
    gfx::Shadow,
    ui::Ui,
};
use alloc::{collections::BTreeMap, vec::Vec};

const TWEENS: usize = 256;

#[derive(Default)]
pub(super) struct Motion {
    panel: Option<Panel>,
    waiting: bool,
    entered: f64,
    values: BTreeMap<(u32, u8), Tween>,
    layers: Vec<Layer>,
    displaced: bool,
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
    pub fn shift_y(mut self, delta: f32) -> Self {
        self.y += delta;
        self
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
#[derive(Clone, Copy)]
struct Layer {
    transform: Transform,
    source: Option<Color>,
    foreground: Option<Color>,
    opacity: f32,
    original: f32,
}
impl Default for Layer {
    fn default() -> Self {
        Self {
            transform: Transform::IDENTITY,
            source: None,
            foreground: None,
            opacity: 1.,
            original: 1.,
        }
    }
}

struct Tween {
    from: Values,
    target: Values,
    value: Values,
    painted: Values,
    timeline: timeline::Timeline,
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
impl Tween {
    fn new(value: Values, now: f64) -> Self {
        Self {
            from: value,
            target: value,
            value,
            painted: value,
            timeline: Default::default(),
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
        let progress = self.progress(now);
        self.value = self.from.blend(self.target, progress);
        if self.target != next {
            self.from = self.value;
            self.target = next;
            self.at = now + f64::from(next.d.delay);
            self.value = self.from.blend(next, self.progress(now));
        } else if progress >= 1. {
            self.from = next;
        }
        self.painted = self.value;
        self.value != self.target && self.progress(now) < 1.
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
    pub(super) fn entrance(&self, ui: &mut Ui) -> f32 {
        let duration = ui.views.browser.motion;
        if !ui.look.animations || duration <= 0. {
            return 1.;
        }
        let p = ((ui.now - self.entered) as f32 / (duration * 1.7)).clamp(0., 1.);
        if p < 1. {
            ui.anims.mark_active();
        }
        p
    }
    pub fn displaced(&self) -> bool {
        self.displaced
    }
    pub fn project(&self, index: usize) -> Transform {
        self.layers
            .get(index)
            .map_or(Transform::IDENTITY, |layer| layer.transform)
    }
    pub fn prepare(
        &mut self,
        ui: &mut Ui,
        doc: &Document,
        layout: &Layout,
        zoom: f32,
        enabled: bool,
        visible: Rect,
    ) {
        self.layers.clear();
        self.displaced = false;
        if !enabled {
            self.values.clear();
            return;
        }
        for state in self.values.values_mut() {
            state.visited = false;
        }
        for (item, geo) in doc.boxes.iter().zip(&layout.boxes) {
            let parent = self.layers.get(item.parent).copied().unwrap_or_default();
            if matches!(item.kind, Kind::Lines { .. }) {
                self.layers.push(parent);
                continue;
            }
            let key = (doc.tree.nodes[item.node].key, item.decor.generated);
            let tracks = doc.animations.get(&key).map(Vec::as_slice).unwrap_or(&[]);
            let next = Values {
                d: item.decor,
                foreground: item.ink.color,
                opacity: item.ink.local_alpha,
            };
            let mut active = false;
            let mut current = if ui.look.animations
                && (!tracks.is_empty() || next.d.transition > 0.)
                && (self.values.len() < TWEENS || self.values.contains_key(&key))
            {
                let state = self
                    .values
                    .entry(key)
                    .or_insert_with(|| Tween::new(next, ui.now));
                active = state.advance(next, ui.now);
                active |= state.timeline.paint(tracks, &mut state.painted, ui.now);
                state.painted
            } else {
                self.values.remove(&key);
                next
            };
            if current.foreground == parent.source && current.foreground == next.foreground {
                current.foreground = parent.foreground;
            }
            let d = current.d;
            let offset = Vec2::new(
                (d.translate[0] - item.decor.translate[0]) * zoom + d.relative[0] * geo.bounds.w,
                (d.translate[1] - item.decor.translate[1]) * zoom + d.relative[1] * geo.bounds.h,
            );
            let transform = parent
                .transform
                .compose(geo.bounds.center(), d.scale, offset);
            self.displaced |= transform != Transform::IDENTITY;
            if active
                && (!transform.apply(geo.bounds).intersect(&visible).is_empty()
                    || !parent
                        .transform
                        .apply(geo.bounds)
                        .intersect(&visible)
                        .is_empty())
            {
                ui.anims.mark_active();
            }
            self.layers.push(Layer {
                transform,
                source: item.ink.color,
                foreground: current.foreground,
                opacity: (parent.opacity * current.opacity).clamp(0., 1.),
                original: item.ink.opacity,
            });
        }
        self.values.retain(|_, state| state.visited);
    }
    pub fn paint(
        &self,
        index: usize,
        key: u32,
        target: Decoration,
        opacity: f32,
    ) -> (Decoration, f32) {
        let decoration = self
            .values
            .get(&(key, target.generated))
            .map_or(target, |v| v.painted.d);
        (
            decoration,
            self.layers.get(index).map_or(opacity, |v| v.opacity),
        )
    }
    pub fn text(&self, index: usize, target: Option<Color>, opacity: f32) -> (Option<Color>, f32) {
        let Some(layer) = self.layers.get(index) else {
            return (target, opacity);
        };
        let ink = if target == layer.source {
            layer.foreground
        } else {
            target
        };
        let opacity = if layer.original == 0. {
            layer.opacity
        } else {
            (layer.opacity * opacity / layer.original).clamp(0., 1.)
        };
        (ink, opacity)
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
                properties: super::super::css::animation::ALL,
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
