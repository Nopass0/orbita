//! Versioned native application views. Parse once on submission, retain the scene.
use super::AppCx;
use crate::{
    Color, Key, Rect,
    gfx::bitmap::BitmapWallpaper,
    tokens::Theme,
};
use alloc::{collections::VecDeque, string::String, sync::Arc, vec::Vec};
use style::{Root, Tint};

mod design;
mod layout;
mod paint;
mod panel;
mod style;
#[cfg(test)]
mod tests;

type Image = (usize, Arc<BitmapWallpaper>);

#[derive(Default)]
struct Resources {
    layout: String,
    css: String,
    actions: Vec<String>,
    images: Vec<(String, Image)>,
    panel: bool,
}

/// Retained scene for one native window.
#[derive(Default)]
pub struct NativeView {
    /// Caption for the window manager.
    pub title: String,
    resources: Resources,
    nodes: Vec<Node>,
    root: Root,
    width: Option<f32>,
    content_h: f32,
    scroll: f32,
    focused: Option<usize>,
    events: VecDeque<u64>,
}

struct Node {
    id: String,
    tag: &'static str,
    label: String,
    english: Option<String>,
    bound: bool,
    required: bool,
    action: Option<u64>,
    shortcut: Option<Key>,
    image: Option<Image>,
    contain: bool,
    height: f32,
    size: f32,
    radius: f32,
    duration: f32,
    color: Option<Tint>,
    bg: Option<Tint>,
    hidden: bool,
    row: Option<u32>,
    row_gap: f32,
    grow: f32,
    align: f32,
    padding: f32,
    mono: bool,
    changed: bool,
    rect: Rect,
    paint: paint::State,
}

impl Node {
    fn new(id: &str, tag: &'static str, row: Option<u32>) -> Self {
        Self {
            id: id.into(), tag, label: String::new(), english: None, bound: false, required: false,
            action: None, shortcut: None, image: None, contain: false,
            height: 36., size: 16., radius: 0., duration: 0., color: None, bg: None, hidden: false,
            row, row_gap: 6., grow: 1., align: 0.5, padding: 0., mono: false, changed: false,
            rect: Rect::ZERO, paint: paint::State::default(),
        }
    }
}

fn field<'a>(data: &mut &'a [u8]) -> Option<&'a [u8]> {
    let len = u32::from_le_bytes(data.get(..4)?.try_into().ok()?) as usize;
    let (value, rest) = data.get(4..)?.split_at_checked(len)?;
    *data = rest;
    Some(value)
}

fn string<'a>(data: &mut &'a [u8]) -> Option<&'a str> {
    core::str::from_utf8(field(data)?).ok()
}

fn ident(name: &str) -> bool {
    (1..=48).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

/// Action identifiers also allow dotted namespaces such as `calculator.clear`.
fn action_name(name: &str) -> bool {
    (1..=48).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn color(value: &str) -> Option<Color> {
    let hex = value.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
    Some(Color::rgb_hex(u32::from_str_radix(hex, 16).ok()?))
}

fn unit(value: &str, suffix: &str, max: u16) -> Option<f32> {
    let number = value.strip_suffix(suffix)?;
    if !number.bytes().all(|b| b.is_ascii_digit()) { return None; }
    let n = number.parse::<u16>().ok()?;
    (n <= max).then_some(n as f32)
}

impl NativeView {
    /// Validate the entire SDK packet before replacing a live window.
    pub fn parse(packet: &[u8]) -> Option<Self> {
        if packet.len() > 512 * 1024 { return None; }
        let mut data = packet.strip_prefix(b"OV01")?;
        let title = string(&mut data)?;
        let layout = string(&mut data)?;
        let css = string(&mut data)?;
        if title.len() > 96 || layout.len() > 8192 || css.len() > 8192 { return None; }
        let (&count, rest) = data.split_first()?;
        if count > 32 { return None; }
        data = rest;
        let mut actions: Vec<String> = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let name = string(&mut data)?;
            if !action_name(name) || actions.iter().any(|a| a == name) { return None; }
            actions.push(name.into());
        }
        let mut images: Vec<(String, Image)> = Vec::new();
        while !data.is_empty() {
            let name = string(&mut data)?;
            let bytes = field(&mut data)?;
            if images.len() >= 8 || !ident(name) || images.iter().any(|(n, _)| n == name) { return None; }
            for dim in bytes.get(16..24)?.chunks_exact(4) {
                if u32::from_be_bytes(dim.try_into().ok()?) > 512 { return None; }
            }
            let image = Arc::new(BitmapWallpaper::decode_png(bytes).ok()?);
            let hash = bytes.iter().fold(17usize, |h, b| h.wrapping_mul(31) ^ *b as usize);
            images.push((name.into(), (hash, image)));
        }
        let resources = Resources { layout: layout.into(), css: css.into(), actions, images, panel: false };
        let (mut nodes, root) = design::parse(layout, css, &resources)?;
        for node in &mut nodes { node.required = node.image.is_none(); }
        Some(Self { title: title.into(), resources, nodes, root, ..Self::default() })
    }

    /// Return the original package layout and stylesheet, including after a live edit.
    pub fn original_design(&self) -> (&str, &str) {
        (&self.resources.layout, &self.resources.css)
    }

    /// Replace just the layout and stylesheet, using the existing action table and
    /// decoded images. Invalid input or missing package labels leaves the scene intact.
    pub fn replace_design(&mut self, layout: &str, css: &str) -> bool {
        let Some((mut nodes, root)) = design::parse(layout, css, &self.resources) else { return false };
        let mut focused = None;
        for (idx, old) in self.nodes.iter().enumerate() {
            let Some((next, new)) = nodes.iter_mut().enumerate().find(|(_, n)| n.id == old.id) else {
                if old.required { return false; }
                continue;
            };
            if old.required && new.image.is_some() { return false; }
            new.required = old.required;
            if old.bound && new.image.is_none() {
                new.label.clone_from(&old.label);
                new.english = None;
                new.bound = true;
            }
            if self.focused == Some(idx) && !new.hidden && new.action == old.action {
                focused = Some(next);
            }
        }
        self.nodes = nodes;
        self.root = root;
        self.width = None;
        self.focused = focused;
        true
    }

    /// Return the IDs of controls that accept text updates.
    pub fn label_ids(&self) -> impl Iterator<Item = &str> {
        self.nodes.iter().filter(|n| n.image.is_none() && n.tag != "slot").map(|n| n.id.as_str())
    }

    /// Check a target before applying a group of label changes.
    pub fn has_label(&self, id: &str) -> bool {
        self.label_ids().any(|name| name == id)
    }

    /// Update a label in place, preserving layout and animation identity.
    pub fn text(&mut self, id: &str, label: String) {
        if let Some(n) = self.nodes.iter_mut().find(|n| n.id == id && n.image.is_none() && n.tag != "slot") {
            n.bound = true;
            if n.english.take().is_some() || n.label != label {
                n.label = label;
                n.changed = true;
            }
        }
    }

    /// Consume the oldest pending action. At most 32 events are queued per window.
    pub fn take_action(&mut self) -> Option<u64> { self.events.pop_front() }

    pub(super) fn background(&self, theme: &Theme) -> Option<Color> {
        self.root.bg.map(|color| color.resolve(theme))
    }

    pub(super) fn draw(&mut self, cx: &mut AppCx, body: Rect) {
        if body.is_empty() { return; }
        self.layout(body.w);
        if cx.focused && !cx.ui.keys_taken && cx.ui.popup.is_none() {
            self.keyboard(&cx.ui.input, body.h);
            cx.ui.keys_taken = true;
        }

        cx.ui.push_clip(body, 0.);
        let scroll_id = cx.id("native.scroll");
        let offset = cx.ui.scroll(scroll_id, body, self.content_h, &mut self.scroll)
            .clamp(0., (self.content_h - body.h).max(0.));
        let origin = crate::Vec2::new(body.x, body.y - offset);
        for (i, node) in self.nodes.iter_mut().enumerate() {
            let r = node.rect.translate(origin);
            if node.hidden || r.intersect(&body).is_empty() { continue; }
            let focused = cx.focused && self.focused == Some(i);
            if let Some(action) = paint::draw_node(cx, node, r, focused) {
                self.focused = None;
                if self.events.len() < 32 { self.events.push_back(action); }
            }
        }
        cx.ui.pop_clip();
    }
}
