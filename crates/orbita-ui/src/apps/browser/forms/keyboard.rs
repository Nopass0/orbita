//! Keyboard navigation follows rendered nodes in the composed tree. Script
//! receives no browser shortcuts or raw text from the system keyboard.
//! Cancellable actions stay in Rust across the script worker round trip.
use super::super::{Document, Layout, document::Kind, dom::Node, motion::Motion};
use super::{DefaultAction, Event, Forms, Tree, control, draw::id, options};
use crate::{
    geom::{Rect, Vec2},
    input::{Key, KeyEvent},
    ui::Ui,
};
use alloc::{format, string::String, vec};

const KEYS_PER_FRAME: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum Action {
    Move(bool),
    Activate,
    Submit,
    Adjust(Key),
}

#[derive(Default)]
pub(super) struct Keyboard {
    pub(super) key: Option<u32>,
    visible: bool,
    marker: Option<(usize, Rect)>,
    pending: Option<(u32, Action)>,
    pub(super) enter: bool,
    pressed: Option<Key>,
    retired: Option<u32>,
}

impl Keyboard {
    pub(super) fn remap(&mut self, tree: &Tree) -> Option<usize> {
        self.marker = None;
        let key = self.key?;
        let index = tree.index(key).filter(|&i| !blocked(&tree.nodes[i]));
        if index.is_none() {
            self.retired = Some(key);
        }
        index
    }
}

pub(super) fn blocked(n: &Node) -> bool {
    n.has("hidden")
        || n.has("inert")
        || n.has("disabled")
        || n.tag == "input" && matches!(n.get("type"), "hidden" | "file")
}

fn order(n: &Node) -> Option<u16> {
    if blocked(n) {
        return None;
    }
    if let Some(value) = n
        .attr("tabindex")
        .and_then(|v| v.trim().parse::<i32>().ok())
    {
        return (value >= 0).then(|| {
            if value == 0 {
                u16::MAX
            } else {
                value.min(32767) as u16
            }
        });
    }
    (control(n) || matches!(n.tag.as_str(), "button" | "summary") || n.tag == "a" && n.has("href"))
        .then_some(u16::MAX)
}
fn editable(n: &Node) -> bool {
    n.tag == "textarea"
        || n.tag == "input"
            && !matches!(
                n.get("type"),
                "button" | "checkbox" | "radio" | "range" | "submit" | "reset" | "file" | "hidden"
            )
}

fn action(n: &Node, k: Key, reverse: bool) -> Option<Action> {
    let kind = n.get("type");
    match k {
        Key::Tab => Some(Action::Move(reverse)),
        Key::Enter if editable(n) && n.tag != "textarea" => Some(Action::Submit),
        Key::Enter if n.tag == "a" && n.has("href") => Some(Action::Activate),
        Key::Enter | Key::Space
            if matches!(n.tag.as_str(), "button" | "summary")
                || (n.tag == "input"
                    && (matches!(kind, "button" | "submit" | "reset")
                        || k == Key::Space && matches!(kind, "radio" | "checkbox"))) =>
        {
            Some(Action::Activate)
        }
        Key::Home | Key::End | Key::Left | Key::Right | Key::Down | Key::Up
            if n.tag == "select" || n.tag == "input" && kind == "range" =>
        {
            Some(Action::Adjust(k))
        }
        _ => None,
    }
}

fn named(k: Key) -> Option<(&'static str, u16)> {
    Some(match k {
        Key::Tab => ("Tab", 9),
        Key::Enter => ("Enter", 13),
        Key::Space => (" ", 32),
        Key::Backspace => ("Backspace", 8),
        Key::Delete => ("Delete", 46),
        Key::Home => ("Home", 36),
        Key::End => ("End", 35),
        Key::PageUp => ("PageUp", 33),
        Key::PageDown => ("PageDown", 34),
        Key::Left => ("ArrowLeft", 37),
        Key::Right => ("ArrowRight", 39),
        Key::Up => ("ArrowUp", 38),
        Key::Down => ("ArrowDown", 40),
        _ => return None,
    })
}
fn stroke(
    k: KeyEvent,
    repeat: bool,
    cancelable: bool,
) -> Option<(String, String, u16, bool, bool, bool)> {
    let (name, code, number) = if let Some((name, number)) = named(k.key) {
        (
            String::from(name),
            String::from(if k.key == Key::Space { "Space" } else { name }),
            number,
        )
    } else if let Key::Char(c) = k.key
        && c.is_ascii_alphanumeric()
    {
        let upper = c.to_ascii_uppercase();
        let code = if c.is_ascii_digit() {
            format!("Digit{c}")
        } else {
            format!("Key{upper}")
        };
        (
            String::from(if k.mods.shift { upper } else { c }),
            code,
            upper as u16,
        )
    } else {
        return None;
    };
    Some((name, code, number, k.mods.shift, repeat, cancelable))
}

/// Collect rectangles only during navigation or reflow of a keyboard marker.
/// Inline links often have fragments but no box of their own. Propagating
/// the first rendered child backwards avoids scanning the page for every link.
fn rectangles(doc: &Document, layout: &Layout) -> alloc::vec::Vec<Option<(usize, Rect)>> {
    let mut result = vec![None; doc.tree.nodes.len()];
    for (box_id, (item, g)) in doc.boxes.iter().zip(&layout.boxes).enumerate() {
        if item.disabled || item.decor.generated != 0 {
            continue;
        }
        if !matches!(item.kind, Kind::Lines { .. }) && !g.bounds.is_empty() {
            result[item.node].get_or_insert((box_id, g.bounds));
        }
        for f in &layout.fragments[g.fragments.clone()] {
            let target = doc.spans[f.span].style.target;
            if !f.bounds.is_empty() {
                result[target].get_or_insert((box_id, f.bounds));
            }
        }
    }
    for index in (1..result.len()).rev() {
        let parent = doc.tree.nodes[index].parent;
        if result[parent].is_none() && !blocked(&doc.tree.nodes[index]) {
            result[parent] = result[index];
        }
    }
    let mut skip = 0;
    for (i, n) in doc.tree.nodes.iter().enumerate() {
        if n.has("inert") || n.has("hidden") || n.tag == "fieldset" && n.has("disabled") {
            skip = skip.max(n.end)
        }
        if i < skip {
            result[i] = None;
        }
    }
    result
}

impl Forms {
    pub fn focus_visible(&self, tree: &Tree) -> bool {
        self.keyboard.visible
            || self
                .focus
                .and_then(|i| tree.nodes.get(i))
                .is_some_and(editable)
    }
    pub fn field_handles_arrows(&self, tree: &Tree) -> bool {
        self.focus
            .and_then(|i| tree.nodes.get(i))
            .is_some_and(|n| control(n) && !blocked(n))
    }
    pub(super) fn remember(&mut self, key: Option<u32>) {
        self.keyboard.key = key;
        self.keyboard.visible = false;
        self.keyboard.marker = None;
        self.keyboard.pending = None;
        self.keyboard.pressed = None;
    }
    pub(super) fn accepted(&mut self, tree: &Tree, target: u32, kind: Action) {
        let Some(i) = tree.index(target) else { return };
        let node = &tree.nodes[i];
        if self.focus.unwrap_or(tree.body) != i || blocked(node) {
            return;
        }
        match kind {
            Action::Move(_) => self.keyboard.pending = Some((target, kind)),
            Action::Activate => self.events.push(Event {
                kind: "click",
                target,
                action: DefaultAction::Click(target),
                ..Default::default()
            }),
            Action::Submit if editable(node) => {
                self.commit(target);
                self.submit(tree, i, false);
            }
            Action::Submit => {}
            Action::Adjust(key) => self.adjust(tree, i, key),
        }
    }
    fn adjust(&mut self, tree: &Tree, i: usize, key: Key) {
        let n = &tree.nodes[i];
        if n.has("readonly") {
            return;
        }
        let value = self.value(tree, i);
        let next = if n.tag == "select" {
            let list: alloc::vec::Vec<_> = options(tree, i).collect();
            if list.is_empty() {
                return;
            }
            let current = list.iter().position(|(_, _, v)| v == &value).unwrap_or(0);
            let last = list.len() - 1;
            let target = match key {
                Key::Home => 0,
                Key::End => last,
                Key::Left | Key::Up => current.saturating_sub(1),
                _ => (current + 1).min(last),
            };
            list[target].2.clone()
        } else if n.tag == "input" && n.get("type") == "range" {
            let parse = |s: &str| s.parse::<f32>().ok().filter(|v| v.is_finite());
            let lo = parse(n.get("min")).unwrap_or(0.);
            let hi = parse(n.get("max")).unwrap_or(100.);
            let width = hi - lo;
            if width <= 0. || !width.is_finite() {
                return;
            }
            let step = parse(n.get("step")).filter(|v| *v > 0.).unwrap_or(1.);
            let current = parse(&value).unwrap_or(lo + width * 0.5);
            let target = match key {
                Key::Home => lo,
                Key::End => hi,
                Key::Left | Key::Down => current - step,
                _ => current + step,
            };
            format!("{}", target.clamp(lo, hi))
        } else {
            return;
        };
        if next != value
            && let Some(c) = self.edit(tree, i)
        {
            c.edit.set(&next);
            self.update(n.key, true);
        }
    }
    fn place(&mut self, ui: &mut Ui, scope: u64, doc: &Document, target: usize, keyboard: bool) {
        let next = &doc.tree.nodes[target];
        self.next_focus = None;
        ui.focus = Some(id(scope, next.key));
        if self.focus != Some(target) {
            if let Some(old) = self.focus.and_then(|i| doc.tree.nodes.get(i)) {
                self.commit(old.key);
                self.events.push(Event {
                    kind: "blur",
                    target: old.key,
                    ..Default::default()
                });
                ui.hide_keyboard |= editable(old) && !editable(next);
            }
            self.focus = Some(target);
            self.keyboard.key = Some(next.key);
            self.events.push(Event {
                kind: "focus",
                target: next.key,
                ..Default::default()
            });
        }
        self.keyboard.visible = keyboard;
        ui.anims.mark_active();
    }
    fn advance(
        &mut self,
        ui: &mut Ui,
        scope: u64,
        doc: &Document,
        layout: &Layout,
        backwards: bool,
    ) {
        let bounds = rectangles(doc, layout);
        let tree = &doc.tree;
        let mut stops: alloc::vec::Vec<_> = tree
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(i, n)| {
                bounds[i]?;
                order(n).map(|priority| (priority, i))
            })
            .collect();
        if stops.is_empty() {
            return;
        }
        stops.sort_unstable();
        let n = stops.len();
        let current = stops.iter().position(|&(_, i)| self.focus == Some(i));
        let next = if backwards {
            (current.unwrap_or(0) + n - 1) % n
        } else {
            current.map_or(0, |p| (p + 1) % n)
        };
        let index = stops[next].1;
        self.place(ui, scope, doc, index, true);
        self.keyboard.marker = bounds[index];
    }

    /// A focused browser window does not imply that the page owns input.
    /// Address/find fields, the keyboard overlay, native menus, other tabs
    /// and callers holding input all take precedence over a document.
    pub fn keyboard(
        &mut self,
        ui: &mut Ui,
        scope: u64,
        doc: &Document,
        layout: &Layout,
        scroll: &mut f32,
        viewport: Rect,
        active: bool,
        js: bool,
        reflow: bool,
    ) {
        self.keyboard.enter = false;
        if reflow {
            self.keyboard.marker = None;
        }
        let tree = &doc.tree;
        if let Some(old) = self.keyboard.retired.take()
            && ui.focus == Some(id(scope, old))
        {
            ui.focus = None;
            ui.hide_keyboard = true;
        }
        let owns = ui.focus.is_none()
            || self
                .keyboard
                .key
                .is_some_and(|key| ui.focus == Some(id(scope, key)));
        if !active || ui.popup.is_some() || ui.keys_taken || !owns || tree.nodes.is_empty() {
            self.keyboard.pending = None;
            self.keyboard.pressed = None;
            // Do not apply a delayed script focus request to a chrome field.
            self.next_focus = None;
            return;
        }
        if ui.left_pressed() {
            self.keyboard.visible = false;
            self.keyboard.marker = None;
            self.keyboard.pending = None;
            self.next_focus = None;
            return;
        }
        let mut reveal = false;
        if let Some((target, Action::Move(reverse))) = self.keyboard.pending.take()
            && self.focus.unwrap_or(tree.body) == tree.index(target).unwrap_or(usize::MAX)
        {
            self.advance(ui, scope, doc, layout, reverse);
            reveal = true;
        }
        if let Some((target, prevent_scroll)) = self.next_focus.take() {
            if target == 0 {
                if self.focus.is_some() {
                    ui.focus = None;
                }
                return;
            }
            if self.keyboard.key != Some(target)
                && let Some(i) = tree.index(target)
                && !blocked(&tree.nodes[i])
                && let Some(bounds) = rectangles(doc, layout)[i]
            {
                self.place(ui, scope, doc, i, false);
                self.keyboard.marker = Some(bounds);
                reveal = !prevent_scroll;
            }
        }
        let mut consumed = false;
        for at in 0..ui.input.keys.len().min(KEYS_PER_FRAME) {
            let k = ui.input.keys[at];
            if k.mods.ctrl
                || k.mods.alt
                || k.mods.logo
                || ui.input.mods.ctrl
                || ui.input.mods.alt
                || ui.input.mods.logo
            {
                continue;
            }
            let repeat = k.down && self.keyboard.pressed == Some(k.key);
            if k.down {
                self.keyboard.pressed = Some(k.key)
            } else if self.keyboard.pressed == Some(k.key) {
                self.keyboard.pressed = None;
            }
            let i = self.focus.unwrap_or(tree.body);
            let Some(n) = tree.nodes.get(i) else { continue };
            if blocked(n) {
                continue;
            }
            let target = n.key;
            let next = k.down.then(|| action(n, k.key, k.mods.shift)).flatten();
            let password = n.tag == "input" && n.get("type").eq_ignore_ascii_case("password");
            // A typed password goes through the existing edit/submit
            // control only, never through the page's key stream.
            if password && k.key != Key::Tab {
                continue;
            }
            if next == Some(Action::Submit) {
                self.keyboard.enter = true;
            }
            if js {
                let Some(stroke) = stroke(k, repeat, next.is_some()) else {
                    continue;
                };
                self.events.push(Event {
                    kind: if k.down { "keydown" } else { "keyup" },
                    target,
                    stroke: Some(stroke),
                    action: next.map_or(DefaultAction::None, |kind| DefaultAction::Keyboard {
                        target,
                        kind,
                    }),
                    ..Default::default()
                });
            } else if let Some(kind) = next {
                if let Action::Move(reverse) = kind {
                    self.advance(ui, scope, doc, layout, reverse);
                    reveal = true;
                } else {
                    self.accepted(tree, target, kind);
                }
            }
            consumed |= next.is_some() && next != Some(Action::Submit);
        }
        ui.keys_taken |= consumed;
        if self.keyboard.visible
            && self.keyboard.marker.is_none()
            && let Some(i) = self.focus
        {
            self.keyboard.marker = rectangles(doc, layout)[i];
            reveal = true;
        }
        if reveal
            && let Some((i, r)) = self.keyboard.marker
            && layout.boxes[i].anchor.is_none()
        {
            let margin = (viewport.h * 0.06).min(18.);
            if r.y < *scroll + margin {
                *scroll = (r.y - margin).max(0.)
            } else if r.bottom() > *scroll + viewport.h - margin {
                *scroll = (r.bottom() + margin - viewport.h).max(0.)
            }
        }
    }
    pub fn ring(&self, ui: &mut Ui, layout: &Layout, motion: &Motion, offset: f32, delta: Vec2) {
        if !self.keyboard.visible {
            return;
        }
        let Some((i, base)) = self.keyboard.marker else {
            return;
        };
        let Some(geo) = layout.boxes.get(i) else {
            return;
        };
        let r = layout
            .project(motion, i, offset)
            .apply(base)
            .translate(delta);
        if let Some(clip) = geo.clip {
            ui.push_clip(
                layout
                    .project(motion, geo.clip_parent, offset)
                    .apply(clip)
                    .translate(delta),
                0.,
            );
        }
        let radius = (r.h * 0.23).clamp(3., 12.);
        ui.p.stroke_rect(r.inset(-2.), radius, 3.5, ui.theme.surface_base);
        ui.p.stroke_rect(r.inset(-2.), radius, 2., ui.theme.focus_ring);
        if geo.clip.is_some() {
            ui.pop_clip()
        }
    }
}
