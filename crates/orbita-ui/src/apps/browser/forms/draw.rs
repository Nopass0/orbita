use super::super::{
    Document, Layout,
    document::{Element, Kind},
    motion::Motion,
};
use super::{DefaultAction, Event, Forms, MAX_VALUE, Tree, control, options};
use crate::{
    clipboard::Clipboard,
    geom::{Rect, Vec2},
    gfx::Paint,
    icons::Icon,
    input::{Key, MouseButtons},
    tokens::text,
    ui::{CursorKind, TextEdit, Ui, id2},
};
use alloc::{format, vec::Vec};

pub(super) fn id(scope: u64, key: u32) -> u64 {
    id2(id2(scope, 0x464d), u64::from(key))
}
fn bounded(edit: &mut TextEdit, limit: usize) {
    let bytes = edit
        .text
        .char_indices()
        .nth(limit)
        .map_or(edit.text.len(), |(i, _)| i);
    edit.text
        .truncate(edit.text.floor_char_boundary(bytes.min(MAX_VALUE)));
    let len = edit.text.chars().count();
    edit.cursor = edit.cursor.min(len);
    edit.anchor = edit.anchor.min(len);
}
struct Hit {
    target: usize,
    bounds: Rect,
    pointer: bool,
    field: bool,
}

fn hit(layout: &Layout, doc: &Document, motion: &Motion, point: Vec2, scroll: f32) -> Option<Hit> {
    for i in layout
        .candidates(point.y, point.y, motion.displaced())
        .rev()
    {
        let item = &doc.boxes[i];
        let g = &layout.boxes[i];
        let transform = layout.project(motion, i, scroll);
        if item.disabled
            || g.clip.is_some_and(|r| {
                !layout
                    .project(motion, g.clip_parent, scroll)
                    .apply(r)
                    .contains(point)
            })
        {
            continue;
        }
        if matches!(item.kind, Kind::Lines { .. }) {
            for f in layout.fragments[g.fragments.clone()].iter().rev() {
                if transform.apply(f.bounds).contains(point) {
                    let style = doc.spans[f.span].style;
                    return Some(Hit {
                        target: style.target,
                        bounds: transform.apply(f.bounds),
                        pointer: style.pointer,
                        field: false,
                    });
                }
            }
        } else if transform.apply(g.bounds).contains(point) {
            return Some(Hit {
                target: item.node,
                bounds: transform.apply(g.bounds),
                pointer: item.ink.pointer,
                field: item.kind == Kind::Field
                    || item.kind == Kind::Video && doc.tree.nodes[item.node].has("controls"),
            });
        }
    }
    None
}

impl Forms {
    pub(in super::super) fn inspect_target(
        layout: &Layout,
        doc: &Document,
        motion: &Motion,
        point: Vec2,
        offset: f32,
    ) -> Option<(usize, Rect)> {
        hit(layout, doc, motion, point, offset).map(|h| (h.target, h.bounds))
    }
    pub(in super::super) fn interact(
        &mut self,
        ui: &mut Ui,
        scope: u64,
        doc: &Document,
        layout: &Layout,
        motion: &Motion,
        area: Rect,
        delta: Vec2,
        js: bool,
    ) {
        let scroll = area.y - delta.y;
        let old = (self.hover, self.active, self.focus);
        self.hover = None;
        self.active = None;
        if ui.left_pressed() {
            self.status = None;
        }
        let hovered = if ui.hovering(area) {
            hit(layout, doc, motion, ui.mouse.sub(delta), scroll)
        } else {
            None
        };
        self.pointer_target = hovered.as_ref().map(|hit| hit.target);
        if let Some(i) = self.focus
            && let Some(node) = doc.tree.nodes.get(i)
            && (ui.focus != Some(id(scope, node.key))
                || ui.left_pressed() && hovered.as_ref().is_none_or(|target| target.target != i))
        {
            if ui.focus == Some(id(scope, node.key)) {
                ui.focus = None;
            }
            self.focus = None;
            self.remember(None);
            self.commit(node.key);
            self.events.push(Event {
                kind: "blur",
                target: node.key,
                ..Default::default()
            });
        }
        use super::super::tabs::links::Gesture;
        let middle = ui.input.buttons.has(MouseButtons::MIDDLE);
        let released = if self.middle_down && !middle {
            self.middle.take()
        } else {
            None
        };
        let pressed = middle && !self.middle_down;
        self.middle_down = middle;
        if pressed {
            self.middle = None;
        }
        if let Some(hit) = hovered {
            let n = &doc.tree.nodes[hit.target];
            let is_link = || {
                super::ancestor(&doc.tree, hit.target, "a")
                    .is_some_and(|i| doc.tree.nodes[i].has("href"))
            };
            if pressed && !ui.touch && !hit.field && is_link() {
                self.middle = Some(n.key);
            }
            if !ui.touch && released == Some(n.key) && is_link() && !ui.panning() {
                let gesture = if ui.input.mods.shift {
                    Gesture::MiddleShift
                } else {
                    Gesture::Middle
                };
                let scale = 100. / layout.zoom() as f32;
                self.events.push(Event {
                    kind: "auxclick",
                    target: n.key,
                    action: DefaultAction::Link(n.key, gesture),
                    position: [
                        ((ui.mouse.x - area.x) * scale) as i32,
                        ((ui.mouse.y - area.y) * scale) as i32,
                    ],
                    ..Default::default()
                });
            }
            // An absolute tablet retains its final position after a tap.
            // Keep hit testing for release and click, but never leave
            // :hover painted over an unrelated page under a lifted finger.
            if !ui.touch || (ui.input.buttons.has(MouseButtons::LEFT) && !ui.panning()) {
                self.hover = Some(hit.target);
            }
            if !hit.field
                && (hit.pointer || js || matches!(n.tag.as_str(), "button" | "a" | "label"))
            {
                let r = hit.bounds.translate(delta);
                let response = ui.interact(id(scope, n.key), r);
                if response.down {
                    self.active = Some(hit.target);
                }
                if response.hovered && hit.pointer {
                    ui.cursor = CursorKind::Hand;
                }
                if response.pressed {
                    self.double = response.double_clicked.then_some(n.key);
                }
                if response.clicked && !ui.panning() {
                    let scale = 100. / layout.zoom() as f32;
                    let position = [
                        ((ui.mouse.x - area.x) * scale) as i32,
                        ((ui.mouse.y - area.y) * scale) as i32,
                    ];
                    let mods = ui.input.mods;
                    let action = if (mods.ctrl || mods.shift) && is_link() {
                        DefaultAction::Link(
                            n.key,
                            match (mods.ctrl, mods.shift) {
                                (true, true) => Gesture::ControlShift,
                                (true, _) => Gesture::Control,
                                _ => Gesture::Shift,
                            },
                        )
                    } else {
                        DefaultAction::Click(n.key)
                    };
                    self.events.push(Event {
                        kind: "click",
                        target: n.key,
                        action,
                        position,
                        ..Default::default()
                    });
                    if self.double.take() == Some(n.key) {
                        self.events.push(Event {
                            kind: "dblclick",
                            target: n.key,
                            position,
                            ..Default::default()
                        });
                    }
                }
            }
        }
        if doc.interactive_styles() && old != (self.hover, self.active, self.focus) {
            ui.anims.mark_active();
        }
    }

    pub(in super::super) fn draw(
        &mut self,
        ui: &mut Ui,
        scope: u64,
        tree: &Tree,
        item: &Element,
        outer: Rect,
        inner: Rect,
        radius: crate::Radii,
    ) {
        let i = item.node;
        let n = &tree.nodes[i];
        if !control(n) {
            return;
        }
        let key = n.key;
        let id = id(scope, key);
        if outer.is_empty() {
            return;
        }
        let kind = n.get("type").to_ascii_lowercase();
        let t = ui.theme;
        let ink = item.ink.color.unwrap_or(t.ink);
        let disabled = item.disabled;
        if matches!(
            kind.as_str(),
            "checkbox" | "radio" | "submit" | "button" | "reset"
        ) {
            let radio = kind == "radio";
            let state = self.checked(n);
            let resp = if disabled {
                Default::default()
            } else {
                ui.interact(id, outer.inset(-3.))
            };
            if resp.hovered {
                ui.cursor = CursorKind::Hand;
            }
            if resp.clicked && !ui.panning() {
                self.events.push(Event {
                    kind: "click",
                    target: key,
                    action: DefaultAction::Click(key),
                    ..Default::default()
                });
            }
            if kind == "checkbox" || radio {
                let amount = ui.hover_t(id, state);
                if amount > 0. {
                    let s = outer.w.min(outer.h);
                    let bg = outer.center_box(s, s);
                    ui.p.rect(bg, radius, Paint::Solid(t.accent.fade(amount)));
                    if radio {
                        ui.p.rect(
                            bg.center_box(s * 0.5, s * 0.5),
                            s * 0.25,
                            Paint::Solid(t.on_accent.fade(amount)),
                        );
                    } else {
                        ui.icon(Icon::ICheck, bg.inset(3.), t.on_accent.fade(amount));
                    }
                }
            } else {
                let default = if kind == "reset" { "Reset" } else { "Submit" };
                ui.p.text_in(
                    outer.inset_xy(4., 0.),
                    &item.ink.text,
                    n.attr("value").unwrap_or(default),
                    ink,
                    0.5,
                );
            }
            return;
        }
        if disabled || n.has("readonly") || kind == "file" {
            let s = self.value(tree, i);
            let shown = if kind == "password" {
                "•".repeat(s.chars().count())
            } else {
                s
            };
            ui.p.text_in(inner, &item.ink.text, &shown, ink, 0.);
            return;
        }
        if n.tag == "select" {
            let list: Vec<_> = options(tree, i).collect();
            let labels: Vec<_> = list.iter().map(|(_, name, _)| name.as_str()).collect();
            if let Some(c) = self.edit(tree, i) {
                let selected = list
                    .iter()
                    .position(|(_, _, v)| *v == c.edit.text)
                    .unwrap_or(0);
                if let Some(next) = ui
                    .select(id, outer, &labels, selected)
                    .and_then(|j| list.get(j))
                {
                    c.edit.set(&next.2);
                    self.update(key, true);
                }
            }
            return;
        }
        if kind == "range" {
            if let Some(c) = self.edit(tree, i) {
                let low = finite(n.get("min")).unwrap_or(0.);
                let high = finite(n.get("max")).unwrap_or(100.);
                let span = high - low;
                if span > 0. && span.is_finite() {
                    let mut f = finite(&c.edit.text)
                        .map_or(0.5, |v| (v - low) / span)
                        .clamp(0., 1.);
                    if ui.slider(id, inner.center_box(inner.w, 4.), &mut f) {
                        let step = finite(n.get("step")).filter(|s| *s > 0.).unwrap_or(1.);
                        let value = (low + libm::roundf(f * span / step) * step).clamp(low, high);
                        c.edit.set(&format!("{value}"));
                        self.update(key, true);
                    }
                }
            }
            return;
        }
        let Some(c) = self.edit(tree, i) else {
            return;
        };
        let focused = ui.focus == Some(id);
        let old = (focused && (!ui.input.keys.is_empty() || !ui.input.text.is_empty()))
            .then(|| c.edit.text.clone());
        let placeholder = n.get("placeholder");
        // The host shell can be dark while the document has an explicit
        // light theme. Match the normal, secure and multiline controls to
        // the cascaded foreground, then restore the chrome palette.
        if item.ink.color.is_some() {
            ui.theme.ink = ink;
            ui.theme.ink_faint = ink.fade(0.62);
            ui.theme.accent_text = ink;
        }
        let enter = if kind == "password" || n.tag == "textarea" {
            special(ui, id, outer, &mut c.edit, placeholder, kind == "password")
        } else {
            // Respect the horizontal content box. Search controls often
            // reserve one side for a submit icon using CSS padding.
            let field = edit_bounds(outer, inner);
            let fitted = if c.edit.text.is_empty() && !placeholder.is_empty() {
                Some(ui.p.ellipsize(&text::BODY_MD, placeholder, (field.w - 10.).max(1.)))
            } else {
                None
            };
            ui.inline_field(
                id,
                field,
                &mut c.edit,
                fitted.as_deref().unwrap_or(placeholder),
            )
            .clicked
        };
        ui.theme = t;
        if let Some(old) = old
            && old != c.edit.text
        {
            bounded(
                &mut c.edit,
                n.get("maxlength")
                    .parse()
                    .unwrap_or(MAX_VALUE)
                    .min(MAX_VALUE),
            );
            self.update(key, false);
        }
        if ui.focus == Some(id) {
            ui.p.stroke_rect(outer, radius, 1.5, t.focus_ring);
            if self.focus != Some(i) {
                self.focus = Some(i);
                self.remember(Some(key));
                self.events.push(Event {
                    kind: "focus",
                    target: key,
                    ..Default::default()
                });
            }
        }
        if enter && !self.keyboard.enter {
            self.commit(key);
            self.submit(tree, i, false);
        }
    }
}

fn edit_bounds(outer: Rect, content: Rect) -> Rect {
    // Inline fields already leave 2px before text and 8px after the caret.
    // Keep the full vertical hit area for touch and clamp hostile padding.
    let x = (content.x - 2.).max(outer.x);
    let end = (content.right() + 8.).min(outer.right());
    if end - x < 12. {
        return outer;
    }
    Rect::new(x, outer.y, end - x, outer.h)
}

#[test]
fn text_area_keeps_room_for_search_button_and_vertical_hit_slop() {
    let outer = Rect::new(12., 11., 250., 40.);
    let inner = Rect::new(23., 23., 210., 16.);
    let field = edit_bounds(outer, inner);
    assert_eq!((field.x + 2., field.right() - 8.), (inner.x, inner.right()));
    assert_eq!((field.y, field.h), (outer.y, outer.h));
    let tiny = Rect::new(3., 10., 4., 2.);
    assert_eq!(edit_bounds(tiny, inner).w, 4.);
}

fn finite(s: &str) -> Option<f32> {
    s.parse().ok().filter(|n: &f32| n.is_finite())
}

fn special(ui: &mut Ui, id: u64, r: Rect, edit: &mut TextEdit, hint: &str, password: bool) -> bool {
    let resp = ui.interact(id, r);
    if resp.hovered {
        ui.cursor = CursorKind::Text;
    }
    if resp.pressed {
        ui.focus = Some(id);
    }
    if ui.touch && resp.clicked && !ui.panning() {
        ui.show_keyboard = true;
    }
    let focused = ui.focus == Some(id);
    let mut enter = false;
    if focused && !ui.keys_taken {
        if password {
            // Password selections must never reach the shared clipboard.
            edit.apply(&ui.input, &mut Clipboard::default());
        } else {
            edit.apply(&ui.input, &mut ui.clipboard);
        }
        if ui.input.pressed(Key::Enter) {
            if password || ui.input.mods.ctrl {
                enter = true;
            } else {
                edit.insert("\n");
            }
        }
        ui.keys_taken = true;
    }
    let r = r.inset_xy(8., 4.);
    let t = ui.theme;
    let font = &text::BODY_MD;
    let hidden;
    let s = if password {
        hidden = "•".repeat(edit.text.chars().count());
        hidden.as_str()
    } else {
        edit.text.as_str()
    };
    let cursor = s
        .char_indices()
        .nth(edit.cursor)
        .map_or(s.len(), |(i, _)| i);
    let before = &s[..cursor];
    let row = before.bytes().filter(|&b| b == b'\n').count();
    let dx = ui.p.measure(font, before.rsplit('\n').next().unwrap_or(""));
    let dy = row as f32 * font.line;
    let x = r.x - if focused { (dx + 2. - r.w).max(0.) } else { 0. };
    let mut y = if password {
        r.center().y - font.line * 0.5
    } else {
        r.y
    };
    if focused {
        y -= (dy + font.line - r.h).max(0.);
    }
    ui.push_clip(r, 0.);
    if s.is_empty() {
        ui.p.text(Vec2::new(x, y), font, hint, t.ink_faint);
    }
    for (i, line) in s.lines().enumerate() {
        let top = y + i as f32 * font.line;
        if top > r.bottom() {
            break;
        }
        if top + font.line >= r.y {
            ui.p.text(Vec2::new(x, top), font, line, t.ink);
        }
    }
    if focused {
        ui.p.rect(
            Rect::new(x + dx, y + dy, 1.5, font.line),
            0.,
            Paint::Solid(t.accent_text),
        );
    }
    ui.pop_clip();
    enter
}
