//! Paint-only CSS animation state, keyed by DOM node and animation name.
//! A change of layout or target color preserves elapsed time. Editing the
//! animation name creates a fresh clock. CSS pauses never accumulate time.
use super::super::css::animation::{
    BORDER, BOTTOM_LEFT, BOTTOM_RIGHT, FILL, OPACITY, SHADOW, TEXT, TOP_LEFT, TOP_RIGHT, TRANSFORM,
    Track,
};
use super::{Values, blend, mix, shadow};
use crate::gfx::Paint;
use alloc::{string::String, vec::Vec};

const PARTS: [u16; 10] = [
    FILL,
    TEXT,
    BORDER,
    SHADOW,
    OPACITY,
    TRANSFORM,
    TOP_LEFT,
    TOP_RIGHT,
    BOTTOM_RIGHT,
    BOTTOM_LEFT,
];

impl Values {
    fn interpolate(&mut self, property: u16, a: Self, b: Self, t: f32) {
        let v = t.clamp(0., 1.);
        match property {
            FILL => {
                self.d.fill = match (a.d.fill, b.d.fill) {
                    (Some(Paint::Solid(x)), Some(Paint::Solid(y))) => {
                        Some(Paint::Solid(x.mix(y, v)))
                    }
                    (Some(Paint::Solid(x)), None) if v < 1. => Some(Paint::Solid(x.fade(1. - v))),
                    (None, Some(Paint::Solid(y))) if v > 0. => Some(Paint::Solid(y.fade(v))),
                    _ => {
                        if v < 0.5 {
                            a.d.fill
                        } else {
                            b.d.fill
                        }
                    }
                }
            }
            TEXT => {
                self.foreground = match (a.foreground, b.foreground) {
                    (Some(x), Some(y)) => Some(x.mix(y, v)),
                    _ => {
                        if v < 0.5 {
                            a.foreground
                        } else {
                            b.foreground
                        }
                    }
                }
            }
            BORDER => self.d.border = blend(a.d.border, b.d.border, v),
            SHADOW => self.d.shadow = shadow(a.d.shadow, b.d.shadow, v),
            TOP_LEFT | TOP_RIGHT | BOTTOM_RIGHT | BOTTOM_LEFT => {
                let i = (property.trailing_zeros() - TOP_LEFT.trailing_zeros()) as usize;
                self.d.corners.interpolate(i, a.d.corners, b.d.corners, t);
            }
            OPACITY => self.opacity = mix(a.opacity, b.opacity, t).clamp(0., 1.),
            TRANSFORM => {
                for i in 0..2 {
                    self.d.translate[i] = mix(a.d.translate[i], b.d.translate[i], t);
                    self.d.relative[i] = mix(a.d.relative[i], b.d.relative[i], t);
                }
                self.d.scale = mix(a.d.scale, b.d.scale, t).clamp(0.01, 8.);
            }
            _ => {}
        }
    }

    pub(super) fn blend(self, target: Self, progress: f32) -> Self {
        if progress >= 1. {
            return target;
        }
        let mut value = target;
        let curve = target.d.curve.sample(progress);
        for property in PARTS {
            if target.d.properties & property != 0 {
                value.interpolate(property, self, target, curve);
            }
        }
        value
    }
}

impl Track {
    fn apply(&self, value: &mut Values, progress: f32) {
        let base = *value;
        for property in PARTS {
            if self.mask & property == 0 {
                continue;
            }
            let (mut from, mut to) = (base, base);
            let (mut lo, mut hi) = (0., 1.);
            let mut timing = self.spec.curve;
            for stop in &self.stops {
                if stop.mask & property == 0 {
                    if stop.at <= progress
                        && let Some(curve) = stop.curve
                    {
                        timing = curve;
                    }
                    continue;
                }
                if stop.at <= progress {
                    from = stop.value;
                    lo = stop.at;
                    timing = stop.curve.unwrap_or(self.spec.curve);
                } else {
                    to = stop.value;
                    hi = stop.at;
                    break;
                }
            }
            if lo >= hi {
                value.interpolate(property, from, from, 0.);
            } else {
                value.interpolate(
                    property,
                    from,
                    to,
                    timing.sample((progress - lo) / (hi - lo)),
                );
            }
        }
    }
}

struct Clock {
    name: String,
    last: f64,
    elapsed: f64,
    paused: bool,
}

#[derive(Default)]
pub(super) struct Timeline {
    clocks: Vec<Clock>,
}

impl Timeline {
    pub(super) fn paint(&mut self, tracks: &[Track], value: &mut Values, now: f64) -> bool {
        self.clocks.truncate(tracks.len());
        let mut active = false;
        for (i, track) in tracks.iter().enumerate() {
            let spec = &track.spec;
            let reset = || Clock {
                name: spec.name.clone(),
                last: now,
                elapsed: 0.,
                paused: spec.paused,
            };
            if self.clocks.len() == i {
                self.clocks.push(reset());
            } else if self.clocks[i].name != spec.name {
                self.clocks[i] = reset();
            }
            let clock = &mut self.clocks[i];
            if !clock.paused {
                clock.elapsed += (now - clock.last).max(0.);
            }
            clock.last = now;
            clock.paused = spec.paused;
            let sample = spec.sample(clock.elapsed);
            if let Some(at) = sample.progress {
                track.apply(value, at);
            }
            active |= sample.active;
        }
        active
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Document, Layout, Motion, Rect, Ui};
    use super::*;
    use crate::{Color, apps::browser::css::Viewport, gfx::text::Fonts};

    const HTML: &str = r#"
        <style>
        @keyframes slide {
            from { opacity:0; color:#ff0000; transform:translateX(0%); border-radius:4px }
            50% { background-color: var(--green); }
            to { opacity:1; color:#0000ff; transform:translateX(50%) scale(1.5); border-radius:20px }
        }
        main{opacity:0.5;--green:#218177}
        section{width:180px;height:90px;background:#ffffff;color:#202020}
        @media(min-width:680px){section{animation:1s linear both slide}}
        </style>
        <main><section><p>Hello</p></section></main>
    "#;
    fn index(doc: &Document, tag: &str) -> usize {
        doc.boxes
            .iter()
            .position(|e| doc.tree.nodes[e.node].tag == tag)
            .unwrap()
    }
    fn frame(motion: &mut Motion, ui: &mut Ui, doc: &Document, layout: &Layout, now: f64) -> bool {
        ui.now = now;
        ui.anims.take_active();
        motion.prepare(ui, doc, layout, 1., true, Rect::new(0., 0., 900., 600.));
        ui.anims.take_active()
    }
    #[test]
    fn sparse_visual_keyframes_inherit_variables_apply_to_children_and_leave_layout_intact() {
        let mut doc = Document::html(HTML, true).unwrap();
        let mut layout = Layout::default();
        layout.reflow(&doc, &mut Fonts::new(), 900., 100).unwrap();
        let section = index(&doc, "section");
        let child = index(&doc, "p");
        let key = doc.tree.nodes[doc.boxes[section].node].key;
        assert_eq!(doc.animations.len(), 1);
        assert_eq!(doc.animations[&(key, 0)][0].stops.len(), 3);
        let original = layout.boxes[section].bounds;
        let mut ui = Ui::new();
        ui.look.animations = true;
        let mut motion = Motion::default();
        assert!(frame(&mut motion, &mut ui, &doc, &layout, 0.));
        assert!(frame(&mut motion, &mut ui, &doc, &layout, 0.5));
        let (d, alpha) = motion.paint(section, key, doc.boxes[section].decor, 1.);
        assert_eq!(alpha, 0.25);
        assert_eq!(d.corners.resolve(original, 1.), crate::Radii::all(12.));
        assert!(d.fill == Some(Paint::Solid(Color::rgb_hex(0x218177))));
        let r = motion.project(section).apply(original);
        assert_eq!(r.w, original.w * 1.25);
        assert!((r.center().x - original.center().x - original.w * 0.25).abs() < 0.01);
        let (color, opacity) = motion.text(
            child,
            doc.boxes[child].ink.color,
            doc.boxes[child].ink.opacity,
        );
        assert_eq!(opacity, 0.25);
        assert!(color == Some(Color::rgb_hex(0xff0000).mix(Color::rgb_hex(0x0000ff), 0.5)));
        assert!(!frame(&mut motion, &mut ui, &doc, &layout, 1.5));
        assert_eq!(motion.project(section).apply(original).w, original.w * 1.5);
        assert!(layout.boxes[section].bounds == original);
        ui.look.animations = false;
        assert!(!frame(&mut motion, &mut ui, &doc, &layout, 3.));
        assert!(motion.project(section).apply(original) == original);
        doc.prepare(Viewport {
            width: 390.,
            ..Default::default()
        })
        .unwrap();
        assert!(doc.animations.is_empty());
    }

    #[test]
    fn timeline_pause_cascade_important_and_reduced_motion() {
        let mut doc=Document::html(r#"
           <style>
             @keyframes badge{0%,100%{opacity:0;border-radius:0px}50%{opacity:1;border-radius:20px}}
             section{animation:badge 2s linear infinite; opacity:0.8!important; width:100px;height:50px}
           </style><section></section>
        "#,true).unwrap();
        let section = index(&doc, "section");
        let key = doc.tree.nodes[doc.boxes[section].node].key;
        let mut motion = Motion::default();
        let mut ui = Ui::new();
        ui.look.animations = true;
        let mut layout = Layout::default();
        layout.reflow(&doc, &mut Fonts::new(), 900., 100).unwrap();
        assert!(frame(&mut motion, &mut ui, &doc, &layout, 0.));
        doc.animations.get_mut(&(key, 0)).unwrap()[0].spec.paused = true;
        assert!(!frame(&mut motion, &mut ui, &doc, &layout, 0.5));
        assert!(!frame(&mut motion, &mut ui, &doc, &layout, 4.));
        let (d, a) = motion.paint(section, key, doc.boxes[section].decor, 1.);
        assert_eq!(a, 0.8);
        assert_eq!(
            d.corners.resolve(layout.boxes[section].bounds, 1.),
            crate::Radii::all(10.)
        );
        doc.animations.get_mut(&(key, 0)).unwrap()[0].spec.paused = false;
        assert!(frame(&mut motion, &mut ui, &doc, &layout, 10.));
        assert!(frame(&mut motion, &mut ui, &doc, &layout, 10.5));
        assert_eq!(
            motion
                .paint(section, key, doc.boxes[section].decor, 1.)
                .0
                .corners
                .resolve(layout.boxes[section].bounds, 1.),
            crate::Radii::all(20.)
        );
        doc.prepare(Viewport {
            reduced_motion: true,
            ..Default::default()
        })
        .unwrap();
        assert!(doc.animations.is_empty());
    }

    #[test]
    fn individual_corners_animate_without_moving_or_unlocking_their_neighbors() {
        let doc = Document::html(
            r#"<style>
            @keyframes curve {
                from {border-radius:0}
                50% {border-bottom-right-radius:20px}
                to {border-radius:50% 40% 30% 20%}
            }
            section{border-top-left-radius:9px!important;animation:curve 1s linear both}
            </style><section></section>"#,
            true,
        )
        .unwrap();
        let section = &doc.boxes[index(&doc, "section")];
        let key = doc.tree.nodes[section.node].key;
        let track = &doc.animations[&(key, 0)][0];
        for (progress, expected) in [
            (0., [9., 0., 0., 0.]),
            (0.25, [9., 5., 10., 2.5]),
            (0.5, [9., 10., 20., 5.]),
            (1., [9., 20., 15., 10.]),
        ] {
            let mut value = Values {
                d: section.decor,
                foreground: None,
                opacity: 1.,
            };
            track.apply(&mut value, progress);
            let radii = value
                .d
                .corners
                .resolve(Rect::new(0., 0., 100., 50.), 1.)
                .to_array();
            for (actual, want) in radii.into_iter().zip(expected) {
                assert!((actual - want).abs() < 0.01, "{progress}: {radii:?}");
            }
        }
    }

    #[test]
    fn percentage_transition_uses_the_live_box_size_and_zoom() {
        let doc = Document::html(
            "<style>section{border-radius:10px}aside{border-radius:50%;transition:border-bottom-left-radius 1s linear}</style><section></section><aside></aside>",
            true,
        ).unwrap();
        let sample = |name| Values {
            d: doc.boxes[index(&doc, name)].decor,
            foreground: None,
            opacity: 1.,
        };
        let middle = sample("section").blend(sample("aside"), 0.5);
        let box_ = Rect::new(0., 0., 100., 50.);
        let c = middle.d.corners;
        assert_eq!(c.resolve(box_, 1.).to_array(), [25., 25., 25., 17.5]);
        assert_eq!(c.resolve(box_, 2.).to_array(), [25., 25., 25., 22.5]);
        assert_eq!(
            c.resolve(Rect::new(0., 0., 40., 24.), 1.).to_array(),
            [12., 12., 12., 11.]
        );
    }

    #[test]
    fn transitions_respect_property_duration_delay_and_curve() {
        let doc = Document::html(
            "<style>section{transition:opacity 500ms linear 250ms}</style><section></section>",
            true,
        )
        .unwrap();
        let d = doc.boxes[index(&doc, "section")].decor;
        let from = Values {
            d,
            opacity: 0.,
            foreground: None,
        };
        let mut tween = super::super::Tween::new(from, 0.);
        let mut target = Values {
            opacity: 1.,
            ..from
        };
        target.d.scale = 2.;
        assert!(tween.advance(target, 0.));
        assert_eq!(tween.value.d.scale, 2.);
        assert!(tween.advance(target, 0.2));
        assert_eq!(tween.value.opacity, 0.);
        assert!(tween.advance(target, 0.5));
        assert_eq!(tween.value.opacity, 0.5);
        assert!(!tween.advance(target, 0.75));
        assert_eq!(tween.value.opacity, 1.);
    }
}
