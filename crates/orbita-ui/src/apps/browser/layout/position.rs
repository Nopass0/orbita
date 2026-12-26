//! Retain document-space geometry. A scrolled position is an offset, never
//! another Taffy layout. Painting, hit tests and DOMRect share the same clamps.
use super::{Document, Layout, Rect};
use crate::apps::browser::{
    css::Placement,
    motion::{Motion, Transform},
};
use alloc::{vec, vec::Vec};
use taffy::prelude::Display;

#[derive(Clone, Copy)]
pub(in crate::apps::browser) struct Anchor {
    threshold: f32,
    lower: f32,
    upper: f32,
}

impl Anchor {
    pub(super) const FIXED: Self = Self {
        threshold: 0.,
        lower: 0.,
        upper: f32::MAX,
    };

    pub(super) fn sticky(
        doc: &Document,
        index: usize,
        area: Rect,
        parent: Rect,
        zoom: f32,
    ) -> Option<Self> {
        let offsets = doc.boxes[index].layout.inset;
        let height = doc.view.height;
        let resolve = |p: taffy::style::LengthPercentageAuto| {
            p.resolve_to_option(height, |_, _| 0.).map(|v| v * zoom)
        };
        if let Some(top) = resolve(offsets.top) {
            Some(Self {
                threshold: area.y - top,
                lower: 0.,
                upper: (parent.bottom() - area.bottom()).max(0.),
            })
        } else {
            resolve(offsets.bottom).map(|bottom| Self {
                threshold: area.bottom() + bottom - height * zoom,
                lower: (parent.y - area.y).min(0.),
                upper: 0.,
            })
        }
    }

    pub(super) fn fixed(self) -> bool {
        self.upper == f32::MAX
    }
    fn shift(self, y: f32) -> f32 {
        (y - self.threshold).clamp(self.lower, self.upper)
    }

    pub fn css(self, scale: f32) -> [i32; 3] {
        [self.threshold, self.lower, self.upper].map(|v| (v * scale) as i32)
    }
}

// The viewport contains out-of-flow boxes with no positioned ancestor. For
// fixed descendants a transformed ancestor creates a local containing block.
pub(super) fn container(doc: &Document, index: usize) -> Option<usize> {
    if index == 0 {
        return None;
    }
    let el = &doc.boxes[index];
    let fixed = el.decor.position == Placement::Fixed;
    if !fixed && el.decor.position != Placement::Absolute {
        return Some(el.parent);
    }
    let mut i = el.parent;
    loop {
        let item = &doc.boxes[i];
        let d = item.decor;
        if (!fixed && d.position != Placement::Static)
            || d.scale != 1.
            || d.translate != [0.; 2]
            || d.relative != [0.; 2]
        {
            return Some(i);
        }
        if i == 0 {
            return None;
        }
        i = item.parent;
    }
}

impl Layout {
    pub fn project(&self, motion: &Motion, index: usize, scroll: f32) -> Transform {
        let base = motion.project(index);
        self.boxes[index]
            .anchor
            .map_or(base, |pin| base.shift_y(pin.shift(scroll)))
    }

    // Every new stacking context remains an atomic sibling at its signed
    // level. Flatten contexts once at layout time. A high z inside one
    // context cannot escape across a higher sibling of the context.
    pub(super) fn stack(&mut self, doc: &Document) {
        self.order.clear();
        if !doc
            .boxes
            .iter()
            .any(|item| item.decor.position != Placement::Static || item.decor.z.is_some())
        {
            return;
        }
        let n = doc.boxes.len();
        let mut owner = vec![0; n];
        let mut layers = vec![Vec::<(i8, i32, usize)>::new(); n];
        for (i, item) in doc.boxes.iter().enumerate().skip(1) {
            let d = item.decor;
            let grouped = matches!(
                doc.boxes[item.parent].layout.display,
                Display::Grid | Display::Flex
            );
            let positioned = d.position != Placement::Static;
            let z = if grouped || positioned {
                d.z.unwrap_or(0)
            } else {
                0
            };
            let context = positioned
                || (grouped && d.z.is_some())
                || item.ink.local_alpha < 1.
                || d.scale != 1.
                || d.translate != [0.; 2]
                || d.relative != [0.; 2];
            let parent = owner[item.parent];
            owner[i] = if context { i } else { parent };
            let phase = if z < 0 {
                -1
            } else if context {
                1
            } else {
                0
            };
            layers[parent].push((phase, z, i));
        }
        let mut pending = vec![0];
        while let Some(i) = pending.pop() {
            self.order.push(i);
            let group = &mut layers[i];
            group.sort_unstable();
            pending.extend(group.iter().rev().map(|(_, _, id)| *id));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{apps::browser::css::Viewport, gfx::text::Fonts};
    use alloc::format;

    fn index(doc: &Document, id: &str) -> usize {
        doc.boxes
            .iter()
            .position(|b| doc.tree.nodes[b.node].get("id") == id)
            .unwrap()
    }

    #[test]
    fn fixed_and_sticky_share_bounds_across_zoom_and_height_changes() {
        let html = format!(
            r#"<style>
          body{{margin:0}} *{{box-sizing:border-box}}
          section{{height:800px}} aside{{height:120px}}
          #bar{{position:sticky;inset-block-start:10px;height:48px}}
          #button{{display:block;width:116px;height:40px;position:fixed;inset-inline-end:16px;bottom:12px;z-index:9}}
          #child{{height:20px}} p{{margin:0;height:42px}}
          #ghost{{position:fixed;top:8000px;left:10px;height:50px}}
        </style><section><aside></aside><div id=bar><div id=child></div></div>
        <a id=button>Action</a><div id=ghost></div></section>{}"#,
            "<p>A</p>".repeat(120)
        );
        let mut doc = Document::html(&html, true).unwrap();
        let mut fonts = Fonts::new();
        let motion = Motion::default();
        for (w, h, zoom) in [(390., 700., 100), (844., 370., 125), (844., 310., 125)] {
            let factor = zoom as f32 / 100.;
            assert!(
                doc.prepare(Viewport {
                    width: w,
                    height: h,
                    ..Default::default()
                })
                .unwrap()
            );
            let mut layout = Layout::default();
            layout.reflow(&doc, &mut fonts, w * factor, zoom).unwrap();
            assert!(layout.height / factor < 6000. && layout.height / factor >= 5840.);
            let pos = |id: &str, scroll: f32| {
                let i = index(&doc, id);
                let r = layout
                    .project(&motion, i, scroll * factor)
                    .apply(layout.boxes[i].bounds);
                Rect::new(
                    r.x / factor,
                    r.y / factor - scroll,
                    r.w / factor,
                    r.h / factor,
                )
            };
            for y in [0., 64., 420., 862., 3710.] {
                assert_eq!(pos("button", y), Rect::new(w - 132., h - 52., 116., 40.));
                let screen_top = (120. - y).max(10_f32).min(752. - y);
                assert_eq!(pos("bar", y).y, screen_top);
                assert_eq!(pos("child", y).y, screen_top);
                let visible = layout
                    .candidates(y * factor, (y + h) * factor, false)
                    .collect::<Vec<_>>();
                assert!(visible.contains(&index(&doc, "button")));
                assert!(visible.len() < 110);
            }
        }
    }
    #[test]
    fn a_positioned_parent_confines_absolute_children_and_their_paint_order() {
        let mut doc=Document::html(r#"<style>
          body{margin:0}section{position:relative;z-index:1;width:300px;height:290px;margin-left:20px}
          #box{width:30px;height:18px;position:absolute;bottom:10px;right:16px;z-index:999}
          #front{position:fixed;z-index:2;top:0;left:0;width:100px;height:140px}
          #behind{position:absolute;z-index:-1;top:0;left:0;width:100px;height:120px}
        </style><div id=front></div><section id=base><div><b id=box>Map</b></div></section>
          <div id=normal>Text</div><div id=behind></div>"#, true).unwrap();
        doc.prepare(Viewport {
            width: 480.,
            height: 800.,
            ..Default::default()
        })
        .unwrap();
        let mut l = Layout::default();
        l.reflow(&doc, &mut Fonts::new(), 480., 100).unwrap();
        assert_eq!(
            l.boxes[index(&doc, "box")].bounds,
            Rect::new(274., 262., 30., 18.)
        );
        let names = l
            .candidates(0., 800., false)
            .filter_map(|i| {
                let item = &doc.boxes[i];
                if matches!(
                    item.kind,
                    crate::apps::browser::document::Kind::Lines { .. }
                ) {
                    return None;
                }
                doc.tree.nodes[item.node].attr("id")
            })
            .collect::<Vec<_>>();
        assert_eq!(names, ["behind", "normal", "base", "box", "front"]);
    }
}
