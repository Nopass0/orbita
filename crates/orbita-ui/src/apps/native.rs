//! Versioned native application views. Parse once on submission, retain the scene.
use super::AppCx;
use crate::{Color, Rect, Vec2, anim::Ease, gfx::{Paint, bitmap::BitmapWallpaper}, tokens::text, ui::CursorKind};
use alloc::{boxed::Box, string::String, sync::Arc, vec::Vec};
use crate::system::SystemPort;

const SOURCE_DIR: &str = "/home/user/OrbitaUI";
const SOURCE_LIMIT: usize = 8192;
type Image = (usize, Arc<BitmapWallpaper>);

/// Immutable authority and original design from the app. Overrides are never
/// used as the basis for registration, image discovery or the export path.
struct Source {
    key: u64,
    layout: String,
    style: String,
    actions: Vec<String>,
    images: Vec<(String, Image)>,
    // A live value is distinct from a static label, even when they match.
    // Keep the original IDs so temporary removal need not lose state.
    labels: Vec<(String, Option<String>)>,
}

/// Retained scene for one native window.
#[derive(Default)]
pub struct NativeView {
    /// Caption for the window manager.
    pub title: String,
    nodes: Vec<Node>,
    source: Option<Box<Source>>,
    action: Option<u64>,
}

struct Node {
    id: String,
    label: String,
    action: Option<u64>,
    image: Option<Image>,
    double_action: Option<u64>,
    contain: bool,
    height: f32,
    size: f32,
    radius: f32,
    duration: f32,
    color: Option<Color>,
    bg: Option<Color>,
    hidden: bool,
    row: Option<u32>,
    align: f32,
    padding: f32,
    mono: bool,
    changed: bool,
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
        if title.len() > 96 || layout.len() > SOURCE_LIMIT || css.len() > SOURCE_LIMIT { return None; }
        let (&count, rest) = data.split_first()?;
        if count > 32 { return None; }
        data = rest;
        let mut actions: Vec<String> = Vec::new();
        // A package may submit identical HTML with distinct light/dark palettes.
        // An edited light skin must never replace its dark sibling on the next launch.
        let mut key = crate::ui::id2(crate::ui::id(layout), crate::ui::id(css));
        for _ in 0..count {
            let name = string(&mut data)?;
            if !action_name(name) || actions.iter().any(|a| a == name) { return None; }
            key = crate::ui::id2(key, crate::ui::id(name));
            actions.push(name.into());
        }
        let mut images: Vec<(String, Image)> = Vec::new();
        while !data.is_empty() {
            let name = string(&mut data)?;
            let bytes = field(&mut data)?;
            if images.len() >= 8 || !ident(name) || images.iter().any(|(n, _)| *n == name) { return None; }
            for dim in bytes.get(16..24)?.chunks_exact(4) {
                if u32::from_be_bytes(dim.try_into().ok()?) > 512 { return None; }
            }
            let image = Arc::new(BitmapWallpaper::decode_png(bytes).ok()?);
            let hash = bytes.iter().fold(17usize, |h, b| h.wrapping_mul(31) ^ *b as usize);
            images.push((name.into(), (hash, image)));
        }
        let nodes = Self::parse_nodes(layout, css, &actions, &images)?;
        let labels = nodes.iter().filter(|n| n.image.is_none()).map(|n| (n.id.clone(), None)).collect();
        let source = Source {
            key, layout: layout.into(), style: css.into(), actions, images, labels,
        };
        Some(Self { title: title.into(), nodes, source: Some(Box::new(source)), action: None })
    }

    /// Resolve handlers and image names against the original registration.
    fn parse_nodes(layout: &str, css: &str, actions: &[String], images: &[(String, Image)]) -> Option<Vec<Node>> {
        if layout.len() > SOURCE_LIMIT || css.len() > SOURCE_LIMIT { return None; }
        let mut nodes: Vec<Node> = Vec::new();
        let mut row_ids: Vec<String> = Vec::new();
        let mut open_row: Option<u32> = None;
        for line in layout.lines().map(str::trim).filter(|s| !s.is_empty()) {
            if line == "</row>" {
                if open_row.take().is_none() { return None; }
                continue;
            }
            let (tag, rest) = line.strip_prefix('<')?.split_once(" id=\"")?;
            let (id, rest) = rest.split_once('"')?;
            if !ident(id) { return None; }
            if tag == "row" {
                if rest != ">" || open_row.is_some() || row_ids.iter().any(|r| r.as_str() == id)
                    || nodes.iter().any(|n| n.id == id)
                { return None; }
                let index = row_ids.len() as u32;
                row_ids.push(id.into());
                open_row = Some(index);
                continue;
            }
            if nodes.len() == 32 || nodes.iter().any(|n| n.id == id) || row_ids.iter().any(|r| r.as_str() == id) {
                return None;
            }
            let mut node = Node {
                id: id.into(), label: String::new(), action: None, image: None,
                double_action: None, contain: false,
                height: 36., size: 16., radius: 0., duration: 0., color: None, bg: None, hidden: false,
                row: open_row, align: 0.5, padding: 0., mono: false, changed: false,
            };
            if tag == "img" {
                let (src, attrs) = rest.strip_prefix(" src=\"")?.split_once('"')?;
                if attrs != ">" {
                    // Exactly one registered handler. Neither a click nor a
                    // surrounding card may activate the image's double click.
                    let name = attrs.strip_prefix(" ondblclick=\"")?.strip_suffix("()\">")?;
                    node.double_action = Some(actions.iter().position(|a| *a == name)? as u64 + 1);
                }
                node.image = Some(images.iter().find(|(n, _)| *n == src)?.1.clone());
            } else {
                let (attrs, content) = rest.split_once('>')?;
                match tag {
                    "button" => {
                        // An unadorned button binds its id to an SDK listener.
                        // onclick is a registered name, never an expression evaluator.
                        let name = if attrs.is_empty() { id }
                            else if let Some(value) = attrs.strip_prefix(" onclick=\"") {
                                value.strip_suffix("()\"")?
                            } else { attrs.strip_prefix(" data-action=\"")?.strip_suffix('"')? };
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
        if open_row.is_some() || nodes.is_empty() { return None; }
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
                    "object-fit" if node.image.is_some() && v == "contain" => node.contain = true,
                    "text-align" => node.align = match v {
                        "left" => 0.,
                        "center" => 0.5,
                        "right" => 1.,
                        _ => return None,
                    },
                    "padding" => node.padding = unit(v, "px", 64)?,
                    "font-family" => node.mono = match v {
                        "mono" => true,
                        "sans" => false,
                        _ => return None,
                    },
                    _ => return None,
                }
            }
        }
        Some(nodes)
    }

    /// Stable HTML and CSS paths for this version of the application layout.
    /// The original layout, stock stylesheet and ordered actions identify the design.
    /// Window titles, live labels and subsequent edits never affect the path.
    pub fn source_paths(&self) -> (String, String) {
        let key = self.source.as_ref().map_or(0, |s| s.key);
        let base = alloc::format!("{SOURCE_DIR}/v1-{key:016x}");
        (alloc::format!("{base}.html"), alloc::format!("{base}.css"))
    }

    /// Install editable copies of missing design files. Existing user files,
    /// including invalid edits, remain untouched. Returns HTML then CSS paths.
    pub fn export(&self, sys: &mut dyn SystemPort) -> Result<(String, String), String> {
        let source = self.source.as_ref().ok_or("Окно ещё не загружено")?;
        let paths = self.source_paths();
        sys.mkdir(SOURCE_DIR)?;
        let entries = sys.list_dir(SOURCE_DIR)?;
        for (path, text) in [(&paths.0, &source.layout), (&paths.1, &source.style)] {
            let name = path.rsplit('/').next().unwrap_or("");
            match entries.iter().find(|e| e.name == name) {
                Some(e) if e.is_dir => return Err(alloc::format!("Здесь находится папка: {path}")),
                Some(_) => {}
                None => sys.write_file(path, text.as_bytes())?,
            }
        }
        Ok(paths)
    }

    /// Validate both user files, then atomically replace the node list.
    /// Keeps dynamic labels, the window ID and decoded images. An invalid
    /// edit or read error leaves the previous layout and pending action intact.
    /// Call only at a reload boundary, never once per frame.
    pub fn reload(&mut self, sys: &mut dyn SystemPort) -> Result<(), String> {
        let source = self.source.as_ref().ok_or("Окно ещё не загружено")?;
        let (layout, style) = self.source_paths();
        let entries = sys.list_dir(SOURCE_DIR)?;
        let mut read = |path: &str| -> Result<String, String> {
            let name = path.rsplit('/').next().unwrap_or("");
            let entry = entries.iter().find(|e| !e.is_dir && e.name == name)
                .ok_or_else(|| alloc::format!("Файл отсутствует: {path}"))?;
            if entry.size > SOURCE_LIMIT as u64 {
                return Err(alloc::format!("Больше 8 КиБ: {path}"));
            }
            String::from_utf8(sys.read_file(path)?)
                .map_err(|_| alloc::format!("Требуется UTF-8: {path}"))
        };
        let layout = read(&layout)?;
        let style = read(&style)?;
        let mut nodes = Self::parse_nodes(&layout, &style, &source.actions, &source.images)
            .ok_or("Проверьте разметку, стили и имена действий. Сохранён прежний вид.")?;
        for node in nodes.iter_mut().filter(|n| n.image.is_none()) {
            if let Some((_, Some(value))) = source.labels.iter().find(|(id, _)| *id == node.id) {
                node.label.clone_from(value);
            }
        }
        self.nodes = nodes;
        self.action = None;
        Ok(())
    }

    /// Update a label in place, preserving layout and animation identity.
    pub fn text(&mut self, id: &str, label: String) {
        if let Some(source) = &mut self.source
            && let Some((_, value)) = source.labels.iter_mut().find(|(key, _)| key == id)
            && value.as_ref() != Some(&label)
        {
            *value = Some(label.clone());
        }
        if let Some(n) = self.nodes.iter_mut().find(|n| n.id == id && n.image.is_none()) {
            if n.label != label {
                n.label = label;
                n.changed = true;
            }
        }
    }

    /// Consume one registered button or image action from the previous frame.
    pub fn take_action(&mut self) -> Option<u64> { self.action.take() }

    pub(super) fn draw(&mut self, cx: &mut AppCx, body: Rect) {
        let content = body.inset(20.);
        let visible: Vec<usize> = self.nodes.iter().enumerate()
            .filter(|(_, n)| !n.hidden)
            .map(|(i, _)| i)
            .collect();
        let mut placed: Vec<(usize, Rect)> = Vec::new();
        let mut y = content.y;
        let mut pos = 0;
        while pos < visible.len() {
            if content.w <= 0. { break; }
            if let Some(row) = self.nodes[visible[pos]].row {
                let mut end = pos + 1;
                while end < visible.len() && self.nodes[visible[end]].row == Some(row) { end += 1; }
                let count = end - pos;
                let height = visible[pos..end].iter()
                    .map(|&i| self.nodes[i].height)
                    .fold(0.0f32, f32::max);
                if y + height > body.bottom() { break; }
                let width = ((content.w - 6.0 * (count as f32 - 1.0)) / count as f32).max(0.0);
                for (j, &idx) in visible[pos..end].iter().enumerate() {
                    let x = content.x + j as f32 * (width + 6.0);
                    placed.push((idx, Rect::new(x, y, width, self.nodes[idx].height)));
                }
                y += height + 8.;
                pos = end;
            } else {
                let n = &self.nodes[visible[pos]];
                if y + n.height > body.bottom() { break; }
                placed.push((visible[pos], Rect::new(content.x, y, content.w, n.height)));
                y += n.height + 8.;
                pos += 1;
            }
        }
        let Self { nodes, action, .. } = self;
        for (idx, r) in placed {
            draw_node(cx, &mut nodes[idx], r, action);
        }
    }
}

fn draw_node(cx: &mut AppCx, n: &mut Node, r: Rect, action: &mut Option<u64>) {
    // A button rebound under an existing ID must not dispatch the release
    // of a press received by its predecessor.
    let binding = n.action.unwrap_or(0) | (n.double_action.unwrap_or(0) << 8);
    let key = crate::ui::id2(cx.id(&n.id), binding);
    let ui = &mut cx.ui;
    let mut bg = n.bg.unwrap_or(Color::TRANSPARENT);
    if let Some(code) = n.action {
        let resp = ui.interact(key, r);
        if resp.clicked { *action = Some(code); }
        if resp.hovered { ui.cursor = CursorKind::Hand; }
        let (hover_t, press_t) = if n.duration > 0.0 {
            let hover = ui.anims.to(key, if resp.hovered { 1. } else { 0. }, n.duration, Ease::Soft, ui.now);
            let press = ui.anims.to(
                key ^ 0x9e3779b97f4a7c15,
                if resp.down && resp.hovered { 1. } else { 0. },
                (n.duration * 0.55).clamp(0.04, 0.12),
                Ease::Out,
                ui.now,
            );
            (hover, press)
        } else {
            (if resp.hovered { 1. } else { 0. }, if resp.down && resp.hovered { 1. } else { 0. })
        };
        bg = bg.mix(Color::WHITE, 0.10 * hover_t).mix(Color::BLACK, 0.16 * press_t);
        let scale = 1.0 + 0.012 * hover_t - 0.028 * press_t;
        ui.p.push_transform(r.center(), scale, Vec2::ZERO);
    }
    if let Some(source) = &n.image {
        // A fully transparent fallback emits no instance, so the
        // preview queue would have no card to replace. Use the theme
        // surface when CSS does not set a background.
        let fallback = if bg.a > 0. { bg } else { ui.theme.surface_sunken };
        let card = if n.contain {
            // Preserve aspect ratio and respect the bitmap preview's physical
            // raster limits, including maximized and high-DPI windows.
            let (w, h) = source.1.dimensions();
            let ratio = (r.w / w as f32).min(r.h / h as f32)
                .min(382.0 / (ui.p.scale * w as f32))
                .min(238.0 / (ui.p.scale * h as f32));
            ui.p.rect(r, n.radius, Paint::Solid(fallback));
            let min = 1.0 / ui.p.scale;
            r.center_box((w as f32 * ratio).max(min).min(r.w), (h as f32 * ratio).max(min).min(r.h))
        } else { r };
        ui.p.bitmap_card(card, n.radius, fallback, || Some(source.clone()));
        if let Some(code) = n.double_action {
            let response = ui.interact(key, card);
            if response.double_clicked { *action = Some(code); }
            if response.hovered { ui.cursor = CursorKind::Hand; }
            let highlighted = ui.anim(key, if response.hovered { 1.0 } else { 0.0 }, n.duration, Ease::Soft);
            ui.p.stroke_rect(card, n.radius, 1.5, ui.theme.accent_line.fade(highlighted));
        }
    } else {
        if bg.a > 0. { ui.p.rect(r, n.radius, Paint::Solid(bg)); }
        let mut style = text::LABEL_SM;
        style.size = n.size;
        if n.mono { style.face = crate::gfx::text::Face::Mono400; }
        if n.changed {
            if n.duration > 0.0 {
                ui.anims.start(key ^ 0x12345678, 0.0, 1.0, n.duration.max(0.12), Ease::Out, ui.now);
            }
            n.changed = false;
        }
        let pop = if n.duration > 0.0 {
            ui.anims.get(key ^ 0x12345678, ui.now).unwrap_or(1.0)
        } else {
            1.0
        };
        let color = n.color.unwrap_or(ui.theme.ink).mix(ui.theme.accent, (1.0 - pop) * 0.85);
        let tr = Rect::new(r.x + n.padding, r.y, (r.w - 2.0 * n.padding).max(0.0), r.h);
        if n.duration > 0.0 {
            ui.p.push_transform(tr.center(), 0.97 + 0.03 * pop, Vec2::ZERO);
        }
        ui.p.text_in(tr, &style, &n.label, color, n.align);
        if n.duration > 0.0 { ui.p.pop_transform(); }
    }
    if n.action.is_some() { ui.p.pop_transform(); }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(packet: &mut Vec<u8>, s: &str) {
        packet.extend_from_slice(&(s.len() as u32).to_le_bytes());
        packet.extend_from_slice(s.as_bytes());
    }

    fn packet(layout: &str, css: &str, actions: &[&str]) -> Vec<u8> {
        let mut p = Vec::from(*b"OV01");
        put(&mut p, "Test");
        put(&mut p, layout);
        put(&mut p, css);
        p.push(actions.len() as u8);
        for a in actions { put(&mut p, a); }
        p
    }

    const TINY_PNG: [u8; 69] = [
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1,
        8, 2, 0, 0, 0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 120, 218, 99, 248, 207,
        192, 0, 0, 3, 1, 1, 0, 247, 3, 65, 67, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];

    #[test]
    fn handlers_must_be_registered_by_name_or_button_id() {
        for attrs in ["", " onclick=\"go()\"", " data-action=\"go\""] {
            let html = alloc::format!("<button id=\"go\"{attrs}>Go</button>");
            assert!(NativeView::parse(&packet(&html, "", &["go"])).is_some());
            assert!(NativeView::parse(&packet(&html, "", &["other"])).is_none());
        }
        assert!(NativeView::parse(&packet(r#"<button id="go" onclick="go(1)">Go</button>"#, "", &["go"])).is_none());
    }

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

    #[test]
    fn dotted_action_names_are_accepted_for_registered_controls() {
        let view = NativeView::parse(&packet(
            "<button id=\"go\" data-action=\"calculator.submit\">=</button>",
            "",
            &["calculator.submit"],
        ))
        .unwrap();
        assert_eq!(view.nodes[0].action, Some(1));
        let rejected = NativeView::parse(&packet(
            "<button id=\"go\" data-action=\"calculator.submit\">=</button>",
            "",
            &["calculator submit"],
        ));
        assert!(rejected.is_none());
    }

    #[test]
    fn row_container_groups_buttons() {
        let layout = "<row id=\"keys\">\n\
            <button id=\"one\" data-action=\"one\">1</button>\n\
            <button id=\"two\" data-action=\"two\">2</button>\n\
            </row>";
        let view = NativeView::parse(&packet(layout, "", &["one", "two"])).unwrap();
        assert_eq!(view.nodes.len(), 2);
        assert_eq!(view.nodes[0].id, "one");
        assert_eq!(view.nodes[0].action, Some(1));
        assert_eq!(view.nodes[0].row, Some(0));
        assert_eq!(view.nodes[1].id, "two");
        assert_eq!(view.nodes[1].action, Some(2));
        assert_eq!(view.nodes[1].row, Some(0));
    }

    #[test]
    fn malformed_or_nested_rows_are_rejected() {
        let cases = [
            "<row id=\"r\">\n<button id=\"a\" data-action=\"x\">1</button>",
            "</row>\n<p id=\"a\">A</p>",
            "<row id=\"r\">\n<button id=\"a\" data-action=\"x\">1</button>\n</row>\n</row>",
            "<row id=\"r\">\n<row id=\"s\">\n<p id=\"a\">A</p>\n</row>\n</row>",
            "<row id=\"r\">\n<p id=\"a\">A</p>\n</row>\n<row id=\"r\">\n<p id=\"b\">B</p>\n</row>",
            "<row id=\"a\">\n<p id=\"a\">A</p>\n</row>",
        ];
        for layout in cases {
            assert!(NativeView::parse(&packet(layout, "", &["x"])).is_none(), "{layout}");
        }
    }

    #[test]
    fn text_style_properties_are_parsed_and_bounded() {
        let view = NativeView::parse(&packet(
            "<p id=\"a\">A</p>",
            "#a { text-align: right; padding: 12px; font-family: mono; }",
            &[],
        )).unwrap();
        assert_eq!(view.nodes[0].align, 1.0);
        assert_eq!(view.nodes[0].padding, 12.0);
        assert!(view.nodes[0].mono);
        for (value, align) in [("left", 0.0), ("center", 0.5), ("right", 1.0)] {
            let css = alloc::format!("#a {{ text-align: {value}; }}");
            let v = NativeView::parse(&packet("<p id=\"a\">A</p>", &css, &[])).unwrap();
            assert_eq!(v.nodes[0].align, align);
        }
        let sans = NativeView::parse(&packet(
            "<p id=\"a\">A</p>", "#a { font-family: sans; padding: 64px; }", &[],
        )).unwrap();
        assert!(!sans.nodes[0].mono);
        assert_eq!(sans.nodes[0].padding, 64.0);
        let rejected = [
            "#a { text-align: justify; }",
            "#a { padding: 65px; }",
            "#a { padding: -1px; }",
            "#a { font-family: serif; }",
            "#a { unknown: 1px; }",
            "#missing { text-align: left; }",
        ];
        for css in rejected {
            assert!(NativeView::parse(&packet("<p id=\"a\">A</p>", css, &[])).is_none(), "{css}");
        }
    }

    #[test]
    fn text_updates_label_changed_flag_and_skips_images() {
        let mut p = packet("<h1 id=\"title\">Calc</h1>\n<img id=\"pic\" src=\"p\">", "", &[]);
        put(&mut p, "p");
        p.extend_from_slice(&(TINY_PNG.len() as u32).to_le_bytes());
        p.extend_from_slice(&TINY_PNG);
        let mut view = NativeView::parse(&p).unwrap();
        assert!(!view.nodes[0].changed);
        view.text("title", "Calc".into());
        assert_eq!(view.nodes[0].label, "Calc");
        assert!(!view.nodes[0].changed);
        view.text("title", "Next".into());
        assert_eq!(view.nodes[0].label, "Next");
        assert!(view.nodes[0].changed);
        view.text("pic", "Changed".into());
        assert_eq!(view.nodes[1].label, "");
        assert!(!view.nodes[1].changed);
    }

    fn with_photo(layout: &str, css: &str, actions: &[&str]) -> Option<NativeView> {
        let mut p = packet(layout, css, actions);
        put(&mut p, "photo");
        p.extend_from_slice(&(TINY_PNG.len() as u32).to_le_bytes());
        p.extend_from_slice(&TINY_PNG);
        NativeView::parse(&p)
    }

    #[test]
    fn image_handlers_cannot_add_actions_or_execute_expressions() {
        let layout = r#"<img id="pic" src="photo" ondblclick="photo.toggle()">"#;
        assert!(with_photo(layout, "", &[]).is_none());
        assert!(with_photo(layout, "", &["photo.toggle"]).is_some());
        for bad in [
            r#"<img id="pic" src="photo" onclick="photo.toggle()">"#,
            r#"<img id="pic" src="photo" ondblclick="photo.toggle(1)">"#,
            r#"<img id="pic" src="photo" ondblclick="photo.toggle()" onclick="photo.toggle()">"#,
            r#"<img id="pic" src="photo" ondblclick="unregistered()">"#,
        ] {
            assert!(with_photo(bad, "", &["photo.toggle"]).is_none());
        }
        assert!(NativeView::parse(&packet("<p id=\"text\">x</p>", "#text { object-fit: contain; }", &[])).is_none());
        assert!(with_photo(layout, "#pic { object-fit: stretch; }", &["photo.toggle"]).is_none());
    }

    #[test]
    fn images_package_styles_and_actions_are_accepted_in_both_themes() {
        let layout = include_str!("../../../../apps/images/ui/layout.html");
        let error = include_str!("../../../../apps/images/ui/error.html");
        let base = include_str!("../../../../apps/images/ui/style.css");
        let controls = include_str!("../../../../apps/images/ui/controls.css");
        let actions = ["close", "photo.less", "photo.more", "photo.fit", "photo.rotate", "photo.toggle"];
        for light in [true, false] {
            let mut css = String::from(base);
            if light { css.push_str(include_str!("../../../../apps/images/ui/surface-light.css")); }
            assert!(NativeView::parse(&packet(error, &css, &["close"])).is_some());
            css.push_str(controls);
            if light { css.push_str(include_str!("../../../../apps/images/ui/light.css")); }
            let view = with_photo(layout, &css, &actions).unwrap();
            assert_eq!(view.nodes[1].double_action, Some(6));
            assert!(view.nodes[1].contain);
            assert_eq!(view.nodes[5].action, Some(1));
        }
    }

    #[test]
    fn double_click_is_scoped_to_the_visible_bitmap_and_the_dpi_limit() {
        use crate::{FrameInput, MouseButtons, shell::{Settings, Stats}, system::NullSystem, ui::Ui};
        let mut ui = Ui::new();
        let mut view = with_photo(
            r#"<img id="pic" src="photo" ondblclick="zoom()">"#,
            "#pic { height: 208px; object-fit: contain; }", &["close", "zoom"],
        ).unwrap();
        let mut click = |x| {
            let mut action = None;
            for pressed in [true, false] {
                ui.begin(&FrameInput {
                    width: 1800, height: 900, scale: 2.0, time: ui.now + 0.1,
                    mouse: Some(Vec2::new(x, 124.)),
                    buttons: MouseButtons(if pressed { MouseButtons::LEFT } else { 0 }),
                    ..Default::default()
                });
                view.draw(&mut AppCx {
                    ui: &mut ui, sys: &mut NullSystem, settings: &mut Settings::default(),
                    stats: &Stats::default(), requests: &mut Vec::new(), focused: true, wid: 7,
                }, Rect::new(0., 0., 800., 380.));
                ui.end();
                let cards = &ui.p.frame().previews;
                assert_eq!(cards.len(), 1);
                assert_eq!(cards[0].card, [681, 129, 238, 238]);
                if let Some(code) = view.take_action() {
                    assert!(action.replace(code).is_none());
                }
            }
            action
        };
        assert_eq!(click(100.), None);
        assert_eq!(click(100.), None);
        assert_eq!(click(400.), None);
        assert_eq!(click(401.), Some(2));
        assert_eq!(click(400.), None);
        assert_eq!(click(400.), Some(2));
    }

    #[test]
    fn design_paths_ignore_caption_and_dynamic_values_but_distinguish_layout_and_registry() {
        let html = r#"<p id="status">Ready</p>"#;
        let mut a = NativeView::parse(&packet(html, "", &["one", "two"])).unwrap();
        let paths = a.source_paths();
        a.title = "../../etc/no".into();
        a.text("status", "changed".into());
        assert_eq!(paths, a.source_paths());
        assert!(paths.0.starts_with("/home/user/OrbitaUI/v1-"));
        assert!(paths.0.ends_with(".html") && paths.1.ends_with(".css"));
        for input in [packet(html, "#status { color: #ffffff; }", &["one", "two"]),
            packet(html, "", &["two", "one"]), packet(html, "", &["one"]),
            packet(r#"<p id="status">New layout</p>"#, "", &["one","two"])]
        {
            assert_ne!(paths, NativeView::parse(&input).unwrap().source_paths());
        }
    }

    #[cfg(feature = "system")]
    #[test]
    fn export_fills_only_missing_files_and_reload_preserves_live_labels() {
        let mut sys = crate::system::DemoSystem::boxed();
        let layout = "<p id=\"value\">0</p>\n<button id=\"save\">Save</button>";
        let style = "#save { height: 32px; }";
        let mut view = NativeView::parse(&packet(layout, style, &["save"])).unwrap();
        view.text("value", "0".into()); // owner wrote the same bytes as the placeholder
        let (html, css) = view.export(sys.as_mut()).unwrap();
        assert_eq!(sys.read_file(&html).unwrap(), layout.as_bytes());
        assert_eq!(sys.read_file(&css).unwrap(), style.as_bytes());
        let new_html = b"<button id=\"save\">Apply</button>\n<h1 id=\"value\">static</h1>";
        sys.write_file(&html, new_html).unwrap();
        sys.remove(&css).unwrap();
        let paths = view.export(sys.as_mut()).unwrap();
        assert_eq!(paths, view.source_paths());
        assert_eq!(sys.read_file(&html).unwrap(), new_html);
        assert_eq!(sys.read_file(&css).unwrap(), style.as_bytes());
        sys.write_file(&css, b"#save { height: 54px; }").unwrap();
        view.action = Some(1);
        view.reload(sys.as_mut()).unwrap();
        assert_eq!(view.nodes[0].label, "Apply");
        assert_eq!(view.nodes[0].height, 54.);
        assert_eq!(view.nodes[0].action, Some(1));
        assert_eq!(view.nodes[1].label, "0");
        assert_eq!(view.take_action(), None);
        sys.write_file(&html, b"<button id=\"save\">Save</button>").unwrap();
        view.reload(sys.as_mut()).unwrap();
        view.text("value", "42".into());
        sys.write_file(&html, new_html).unwrap();
        view.reload(sys.as_mut()).unwrap();
        assert_eq!(view.nodes[1].label, "42");
        assert_eq!(paths, view.source_paths());
    }

    #[cfg(feature = "system")]
    #[test]
    fn invalid_reloads_leave_last_good_design_and_pending_input_untouched() {
        let mut sys = crate::system::DemoSystem::boxed();
        let layout = r#"<button id="ok">OK</button>"#;
        let mut view = NativeView::parse(&packet(layout, "", &["ok"])).unwrap();
        let (html, css) = view.export(sys.as_mut()).unwrap();
        sys.write_file(&css,b"#ok { height: 49px; }").unwrap();
        view.reload(sys.as_mut()).unwrap();
        view.action = Some(1);
        for bad in [
            &b"<button id=\"ok\" onclick=\"other()\">Other</button>"[..],
            b"<script id=\"js\">ok()</script>", b"", &[0xff], &alloc::vec![b' '; SOURCE_LIMIT+1]
        ] {
            sys.write_file(&html,bad).unwrap();
            assert!(view.reload(sys.as_mut()).is_err());
            assert_eq!(view.nodes[0].label,"OK");
            assert_eq!(view.nodes[0].height,49.);
            assert_eq!(view.action, Some(1));
        }
        sys.write_file(&html,b"<button id=\"ok\">New</button>").unwrap();
        sys.write_file(&css,b"#ok { height: 900px; }").unwrap();
        assert!(view.reload(sys.as_mut()).is_err());
        assert_eq!(view.nodes[0].label,"OK");
        sys.remove(&css).unwrap();
        assert!(view.reload(sys.as_mut()).is_err());
        assert_eq!(view.take_action(), Some(1));
    }

    #[cfg(feature = "system")]
    #[test]
    fn image_reload_uses_only_existing_assets_and_registered_double_clicks() {
        let mut sys = crate::system::DemoSystem::boxed();
        let mut view = with_photo(r#"<img id="pic" src="photo">"#,"",&["zoom"]).unwrap();
        let before = view.nodes[0].image.as_ref().unwrap().1.clone();
        let (html, _) = view.export(sys.as_mut()).unwrap();
        for bad in [
            r#"<img id="pic" src="/home/user/other.png">"#,
            r#"<img id="pic" src="photo" ondblclick="unregistered()">"#,
        ] {
            sys.write_file(&html,bad.as_bytes()).unwrap();
            assert!(view.reload(sys.as_mut()).is_err());
            assert_eq!(view.nodes[0].double_action, None);
        }
        sys.write_file(&html,br#"<img id="pic" src="photo" ondblclick="zoom()">"#).unwrap();
        view.reload(sys.as_mut()).unwrap();
        assert_eq!(view.nodes[0].double_action, Some(1));
        assert!(Arc::ptr_eq(&before,&view.nodes[0].image.as_ref().unwrap().1));
    }

    #[test]
    fn calculator_design_meets_the_same_ov01_budget_in_both_themes() {
        let layout = include_str!("../../../../apps/calculator/ui/layout.html");
        let css = include_str!("../../../../apps/calculator/ui/style.css");
        let actions: Vec<&str> = layout.lines().filter_map(|line|
            line.split_once(" data-action=\"").and_then(|(_, tail)| tail.split_once('"').map(|(name,_)| name))
        ).collect();
        assert_eq!(actions.len(),29);
        let light = alloc::format!("{css}{}",include_str!("../../../../apps/calculator/ui/light.css"));
        for style in [css,&light] {
            let view = NativeView::parse(&packet(layout,style,&actions)).unwrap();
            assert_eq!(view.nodes.len(),32);
        }
    }
}
