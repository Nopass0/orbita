//! Versioned native application views. Parse once on submission, retain the scene.
use super::AppCx;
use crate::{Color, Rect, anim::Ease, gfx::{Paint, bitmap::BitmapWallpaper}, tokens::text};
use alloc::{string::String, sync::Arc, vec::Vec};

/// Retained scene for one native window.
#[derive(Default)]
pub struct NativeView {
    /// Caption for the window manager.
    pub title: String,
    nodes: Vec<Node>,
    action: Option<u64>,
}

struct Node {
    id: String,
    label: String,
    action: Option<u64>,
    image: Option<(usize, Arc<BitmapWallpaper>)>,
    height: f32,
    size: f32,
    radius: f32,
    duration: f32,
    color: Option<Color>,
    bg: Option<Color>,
    hidden: bool,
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

fn color(value: &str) -> Option<Color> {
    let hex = value.strip_prefix('#')?;
    if hex.len() != 6 { return None; }
    Some(Color::rgb_hex(u32::from_str_radix(hex, 16).ok()?))
}

fn unit(value: &str, suffix: &str, max: u16) -> Option<f32> {
    let n = value.strip_suffix(suffix)?.parse::<u16>().ok()?;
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
        let mut actions = Vec::new();
        for _ in 0..count {
            let name = string(&mut data)?;
            if !ident(name) || actions.contains(&name) { return None; }
            actions.push(name);
        }
        let mut images = Vec::new();
        while !data.is_empty() {
            let name = string(&mut data)?;
            let bytes = field(&mut data)?;
            if images.len() >= 8 || !ident(name) || images.iter().any(|(n, _)| *n == name) { return None; }
            for dim in bytes.get(16..24)?.chunks_exact(4) {
                if u32::from_be_bytes(dim.try_into().ok()?) > 512 { return None; }
            }
            let image = Arc::new(BitmapWallpaper::decode_png(bytes).ok()?);
            let hash = bytes.iter().fold(17usize, |h, b| h.wrapping_mul(31) ^ *b as usize);
            images.push((name, (hash, image)));
        }
        let mut nodes: Vec<Node> = Vec::new();
        for line in layout.lines().map(str::trim).filter(|s| !s.is_empty()) {
            let (tag, rest) = line.strip_prefix('<')?.split_once(" id=\"")?;
            let (id, rest) = rest.split_once('"')?;
            if !ident(id) || nodes.len() == 32 || nodes.iter().any(|n| n.id == id) { return None; }
            let mut node = Node {
                id: id.into(), label: String::new(), action: None, image: None,
                height: 36., size: 16., radius: 0., duration: 0., color: None, bg: None, hidden: false,
            };
            if tag == "img" {
                let src = rest.strip_prefix(" src=\"")?.strip_suffix("\">")?;
                node.image = Some(images.iter().find(|(n, _)| *n == src)?.1.clone());
            } else {
                let (attrs, content) = rest.split_once('>')?;
                match tag {
                    "button" => {
                        let name = attrs.strip_prefix(" data-action=\"")?.strip_suffix('"')?;
                        node.action = Some(actions.iter().position(|a| *a == name)? as u64 + 1);
                    }
                    "p" | "h1" if attrs.is_empty() => {}
                    _ => return None,
                }
                let label = content.strip_suffix(&*alloc::format!("</{tag}>"))?;
                if label.contains('<') || label.len() > 256 { return None; }
                node.label = label.into();
            }
            nodes.push(node);
        }
        if nodes.is_empty() { return None; }
        let mut rules = css.trim();
        while !rules.is_empty() {
            let (selector, tail) = rules.split_once('{')?;
            let (body, tail) = tail.split_once('}')?;
            rules = tail.trim();
            let id = selector.trim().strip_prefix('#')?;
            let node = nodes.iter_mut().find(|n| n.id == id)?;
            for decl in body.split(';').map(str::trim).filter(|s| !s.is_empty()) {
                let (property, value) = decl.split_once(':')?;
                let v = value.trim();
                match property.trim() {
                    "color" => node.color = Some(color(v)?),
                    "background" => node.bg = Some(color(v)?),
                    "height" => node.height = unit(v, "px", 240)?.max(1.),
                    "font-size" => node.size = unit(v, "px", 48)?.max(8.),
                    "border-radius" => node.radius = unit(v, "px", 64)?,
                    "transition-duration" => node.duration = unit(v, "ms", 2000)? / 1000.,
                    "display" if v == "none" => node.hidden = true,
                    _ => return None,
                }
            }
        }
        Some(Self { title: title.into(), nodes, action: None })
    }

    /// Update a label in place, preserving layout and animation identity.
    pub fn text(&mut self, id: &str, label: String) {
        if let Some(n) = self.nodes.iter_mut().find(|n| n.id == id && n.image.is_none()) {
            n.label = label;
        }
    }

    /// Consume the button selected in the previous frame.
    pub fn take_action(&mut self) -> Option<u64> { self.action.take() }

    pub(super) fn draw(&mut self, cx: &mut AppCx, body: Rect) {
        let content = body.inset(20.);
        let mut y = content.y;
        for n in self.nodes.iter().filter(|n| !n.hidden) {
            if y + n.height > body.bottom() || content.w <= 0. { break; }
            let key = cx.id(&n.id);
            let ui = &mut cx.ui;
            let r = Rect::new(content.x, y, content.w, n.height);
            y += n.height + 8.;
            let mut bg = n.bg.unwrap_or(Color::TRANSPARENT);
            if let Some(action) = n.action {
                let resp = ui.interact(key, r);
                if resp.clicked { self.action = Some(action); }
                let t = ui.anims.to(key, if resp.hovered { 1. } else { 0. }, n.duration, Ease::Soft, ui.now);
                bg = bg.mix(Color::WHITE, 0.14 * t);
            }
            if let Some(source) = &n.image {
                // A fully transparent fallback emits no instance, so the
                // preview queue would have no card to replace. Use the theme
                // surface when CSS does not set a background.
                let fallback = if bg.a > 0. { bg } else { ui.theme.surface_sunken };
                ui.p.bitmap_card(r, n.radius, fallback, || Some(source.clone()));
            } else {
                if bg.a > 0. { ui.p.rect(r, n.radius, Paint::Solid(bg)); }
                let mut style = text::LABEL_SM;
                style.size = n.size;
                ui.p.text_in(r, &style, &n.label, n.color.unwrap_or(ui.theme.ink), 0.5);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_registered_actions_and_bounded_styles_are_accepted() {
        let mut packet = Vec::from(*b"OV01");
        let mut put = |s: &str| {
            packet.extend_from_slice(&(s.len() as u32).to_le_bytes());
            packet.extend_from_slice(s.as_bytes());
        };
        put("Test");
        put(r#"<button id="go" data-action="run">Go</button>"#);
        put("#go { height: 40px; }");
        packet.push(0);
        assert!(NativeView::parse(&packet).is_none());
        packet.pop();
        packet.extend_from_slice(&[1, 3, 0, 0, 0, b'r', b'u', b'n']);
        let mut view = NativeView::parse(&packet).unwrap();
        view.text("go", "Next".into());
        assert_eq!(view.nodes[0].label, "Next");
        for i in 0..packet.len() { assert!(NativeView::parse(&packet[..i]).is_none()); }
        assert_eq!(unit("999px", "px", 240), None);
    }
}
