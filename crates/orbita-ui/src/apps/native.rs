//! Versioned native application views. Parse once on submission, retain the scene.
use super::AppCx;
use crate::view_updates::WindowEvent;
use crate::{
    Color, Key, Rect,
    gfx::bitmap::BitmapWallpaper,
    tokens::Theme,
};
use alloc::{collections::VecDeque, string::String, sync::Arc, vec::Vec};
use style::{Root, Tint};

mod design;
mod keys;
mod custom;
mod context;
mod layout;
mod meter;
mod paint;
mod panel;
pub(crate) use panel::Widget;
mod reading;
pub use reading::ReadingProgress;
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
    titlebar: bool,
    widgets: bool,
    paste_keys: Vec<(String, Option<u64>, Option<Key>)>,
}

impl Resources {
    fn add_image(&mut self, name: &str, bytes: &[u8]) -> Option<()> {
        if self.images.len() >= 8 || !ident(name) || self.images.iter().any(|(n, _)| n == name) {
            return None;
        }
        for dim in bytes.get(16..24)?.chunks_exact(4) {
            if u32::from_be_bytes(dim.try_into().ok()?) > 512 { return None; }
        }
        let image = Arc::new(BitmapWallpaper::decode_png(bytes).ok()?);
        let hash = bytes.iter().fold(17usize, |h, b| h.wrapping_mul(31) ^ *b as usize);
        self.images.push((name.into(), (hash, image)));
        Some(())
    }
}

// Only the host-owned Wayland bridge opts in. An application packet
// cannot enable this event, so existing canvas readers never see it.
#[derive(Default, PartialEq, Eq)]
enum Hover {
    #[default]
    Disabled,
    Outside,
    Inside,
    Leaving,
}

/// Retained scene for one native window.
#[derive(Default)]
pub struct NativeView {
    pub(crate) fixed_size: bool,
    media_presented: bool,
    static_wait: bool,
    /// Caption for the window manager.
    pub title: String,
    resources: Resources,
    nodes: Vec<Node>,
    root: Root,
    width: Option<f32>,
    content_h: f32,
    scroll: f32,
    side_scroll: f32,
    focused: Option<usize>,
    context: context::State,
    events: VecDeque<WindowEvent>,
    hover: Hover,
}

struct Node {
    id: String,
    tag: &'static str,
    label: String,
    english: Option<String>,
    bound: bool,
    required: bool,
    action: Option<u64>,
    double_action: Option<u64>,
    frame_input: bool,
    menu: Option<usize>,
    popup: bool,
    shortcut: Option<Key>,
    alternate: Option<Key>,
    copy_key: bool,
    paste: bool,
    meter: Option<meter::Meter>,
    enabled: bool,
    active: bool,
    titlebar: bool,
    sidebar: bool,
    filtered: bool,
    icon: Option<crate::icons::Icon>,
    fixed_width: Option<f32>,
    image: Option<Image>,
    change: Option<crate::gfx::WindowChange>,
    contain: bool,
    height: f32,
    size: f32,
    radius: f32,
    duration: f32,
    color: Option<Tint>,
    bg: Option<Tint>,
    decor: style::Decor,
    hidden: bool,
    row: Option<u32>,
    row_gap: f32,
    grow: f32,
    align: f32,
    padding: f32,
    mono: bool,
    overflow: paint::Overflow,
    changed: bool,
    rect: Rect,
    paint: paint::State,
}

impl Node {
    fn new(id: &str, tag: &'static str, row: Option<u32>) -> Self {
        Self {
            id: id.into(), tag, label: String::new(), english: None, bound: false, required: false,
            action: None, double_action: None, frame_input: false, shortcut: None, image: None, change: None, contain: false,
            menu: None, popup: false,
            alternate: None, copy_key: false, paste: false,
            meter: None,
            enabled: true, active: false, titlebar: false, sidebar: false, filtered: false,
            icon: None, fixed_width: None,
            height: 36., size: 16., radius: 0., duration: 0., color: None, bg: None, hidden: false,
            row, row_gap: 6., grow: 1., align: 0.5, padding: 0., mono: false, changed: false,
            rect: Rect::ZERO, paint: paint::State::default(),
            decor: style::Decor::default(),
            overflow: paint::Overflow::Ellipsis,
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
    // A dedicated frame view has no menu, labels or registered actions. A
    // live design edit cannot turn a plain media view into an input surface.
    fn enable_frame_input(nodes: &mut [Node], root: &Root) -> Option<()> {
        let [node] = nodes else { return None };
        if node.tag != "video" || !node.contain || node.hidden || node.filtered
            || node.fixed_width.is_some() || node.padding != 0. || root.padding != 0.
            || node.radius != 0. || node.in_menu() || node.action.is_some()
            || node.double_action.is_some() || node.shortcut.is_some()
        {
            return None;
        }
        node.frame_input = true;
        Some(())
    }

    /// The package is still on the medium. Use the system package mark
    /// until the application provides its own independently checked art.
    pub fn reading_application(title: &str) -> Option<Self> {
        let icon = crate::view_updates::WindowIcon(super::icon_pack::package_mark()?);
        Self::launch_scene(title, &icon,
            include_str!("../../../../assets/ui/app-start/reading.html"),
            include_str!("../../../../assets/ui/app-start/reading.css"))
    }

    /// Read-only launch scene. Reuse an independently verified window icon,
    /// including its premultiplied alpha, without a second decode. The
    /// application name stays a label and never becomes markup.
    pub fn starting_application(title: &str, icon: &crate::view_updates::WindowIcon) -> Option<Self> {
        Self::launch_scene(title, icon,
            include_str!("../../../../assets/ui/app-start/layout.html"),
            include_str!("../../../../assets/ui/app-start/style.css"))
    }

    /// The package is verified and mapped. Show a read-only wait state
    /// without a percentage until the process publishes its own window.
    pub fn waiting_for_window(title: &str, icon: &crate::view_updates::WindowIcon) -> Option<Self> {
        let mut view = Self::launch_scene(title, icon,
            include_str!("../../../../assets/ui/app-start/waiting.html"),
            include_str!("../../../../assets/ui/app-start/waiting.css"))?;
        // Check the bundled design once. SDK packets with matching labels,
        // titles or even identical markup never opt into slower idle frames.
        view.static_wait = view.nodes.iter().all(|n| {
            matches!(n.tag, "img" | "h1" | "p") && n.action.is_none() && n.double_action.is_none()
        });
        Some(view)
    }

    pub(crate) fn is_static_wait(&self) -> bool {
        self.static_wait
    }

    fn launch_scene(title: &str, icon: &crate::view_updates::WindowIcon, layout: &str, css: &str) -> Option<Self> {
        if title.is_empty() || title.len() > 96 || title.chars().any(char::is_control) {
            return None;
        }
        let resources = Resources {
            layout: layout.into(),
            css: css.into(),
            images: alloc::vec![("logo".into(), icon.0.clone())],
            ..Resources::default()
        };
        let mut view = Self::build(title, resources)?;
        view.text("product", title.into());
        Some(view)
    }

    /// Validate the entire SDK packet before replacing a live window.
    pub fn parse(packet: &[u8]) -> Option<Self> {
        if packet.len() > 512 * 1024 { return None; }
        let (mut data, fixed_size, frame_input) = if let Some(data) = packet.strip_prefix(b"OV01") {
            (data, false, false)
        } else if let Some(data) = packet.strip_prefix(b"OV02\x02") {
            (data, false, true)
        } else {
            (packet.strip_prefix(b"OV02\x01")?, true, false)
        };
        let title = string(&mut data)?;
        let layout = string(&mut data)?;
        let css = string(&mut data)?;
        if title.len() > 96 || layout.len() > 8192 || css.len() > 8192 { return None; }
        let (&count, rest) = data.split_first()?;
        if count > 32 || (frame_input && (count != 0 || !rest.is_empty())) { return None; }
        data = rest;
        let mut actions: Vec<String> = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let name = string(&mut data)?;
            if !action_name(name) || actions.iter().any(|a| a == name) { return None; }
            actions.push(name.into());
        }
        let mut resources = Resources { layout: layout.into(), css: css.into(), actions, ..Resources::default() };
        while !data.is_empty() {
            let name = string(&mut data)?;
            let bytes = field(&mut data)?;
            resources.add_image(name, bytes)?;
        }
        let mut view = Self::build(title, resources)?;
        if frame_input { Self::enable_frame_input(&mut view.nodes, &view.root)?; }
        view.fixed_size = fixed_size;
        Some(view)
    }

    fn build(title: &str, mut resources: Resources) -> Option<Self> {
        let (mut nodes, root) = design::parse(&resources.layout, &resources.css, &resources)?;
        resources.paste_keys = nodes.iter().filter(|n| n.paste)
            .map(|n| (n.id.clone(), n.action, n.shortcut)).collect();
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
        self.change_design(layout, css, false)
    }

    // A user-owned HTML override can temporarily remove a plain text label.
    // Keep a hidden binding for future updates. Workspace panels and SDK
    // design replacements still enforce the complete package contract.
    fn change_design(&mut self, layout: &str, css: &str, local: bool) -> bool {
        // A fresh file generation can contain the very same stock pair.
        // Only a still-unmodified wait view may skip rebuilding its nodes.
        if self.static_wait && self.original_design() == (layout, css) { return true; }
        let Some((mut nodes, root)) = design::parse(layout, css, &self.resources) else { return false };
        if nodes.iter().filter(|n| n.paste).any(|n| !self.resources.paste_keys.iter()
            .any(|(id, action, key)| *id == n.id && *action == n.action && *key == n.shortcut)) {
            return false;
        }
        let mut focused = None;
        for (idx, old) in self.nodes.iter().enumerate() {
            let Some((next, new)) = nodes.iter_mut().enumerate().find(|(_, n)| n.id == old.id) else {
                if old.required && local && !self.resources.panel
                    && !old.titlebar && !old.sidebar && matches!(old.tag, "p" | "h1")
                    && nodes.len() < 32
                {
                    let mut label = Node::new(&old.id, old.tag, None);
                    label.label.clone_from(&old.label);
                    label.bound = old.bound;
                    label.required = true;
                    label.hidden = true;
                    nodes.push(label);
                } else if old.required { return false; }
                continue;
            };
            if old.required && (new.image.is_some() || old.titlebar != new.titlebar
                || old.sidebar != new.sidebar
                || (new.tag == "menu") != (old.tag == "menu")
                || (new.tag == "menuitem") != (old.tag == "menuitem")
                || (new.tag == "slot") != (old.tag == "slot")
                || (new.tag == "progress") != (old.tag == "progress")
                || (new.tag == "video") != (old.tag == "video")
                || new.meter.is_some() != old.meter.is_some()
                || (new.tag == "widget") != (old.tag == "widget")) { return false; }
            new.required = old.required;
            new.enabled = old.enabled;
            new.active = old.active;
            new.filtered = old.filtered;
            if old.tag == "video" { new.image.clone_from(&old.image); }
            if old.bound && new.image.is_none() {
                new.label.clone_from(&old.label);
                new.english = None;
                new.bound = true;
            }
            if self.focused == Some(idx) && !new.hidden && new.action == old.action {
                focused = Some(next);
            }
        }
        if self.nodes.first().is_some_and(|n| n.frame_input)
            && Self::enable_frame_input(&mut nodes, &root).is_none() { return false; }
        // A live layout can introduce e.g. a media surface. Keep rejected
        // edits atomic and fall back to normal pacing on a successful swap.
        self.static_wait = false;
        self.nodes = nodes;
        self.context.invalidate();
        self.root = root;
        self.width = None;
        self.focused = focused;
        true
    }

    /// Return the IDs of controls that accept text updates.
    pub fn label_ids(&self) -> impl Iterator<Item = &str> {
        self.nodes.iter().filter(|n| matches!(n.tag, "p" | "h1" | "button" | "progress" | "menuitem")).map(|n| n.id.as_str())
    }

    /// Check a target before applying a group of label changes.
    pub fn has_label(&self, id: &str) -> bool {
        self.label_ids().any(|name| name == id)
    }

    /// Update a label in place, preserving layout and animation identity.
    pub fn text(&mut self, id: &str, label: String) {
        if let Some(n) = self.nodes.iter_mut().find(|n| n.id == id && matches!(n.tag, "p" | "h1" | "button" | "progress" | "menuitem")) {
            n.bound = true;
            if n.english.take().is_some() || n.label != label {
                n.label = label;
                n.changed = true;
                if n.tag == "menuitem" { self.context.invalidate(); }
                for meter in self.nodes.iter_mut().filter_map(|n| n.meter.as_mut()) {
                    meter.invalidate(id);
                }
            }
        }
    }

    /// Consume the oldest pending action. Canvases can queue up to 32 controls and 256 layout characters in order.
    pub fn take_action(&mut self) -> Option<u64> { self.take_client_event().map(|e| e.word) }

    /// Private bridge event. No SDK action, pressure, text or clipboard
    /// operation has this encoding. The event never carries a position.
    pub const POINTER_LEAVE: u64 = 0x5750_0000_0000_0000;

    /// Request boundary events for a kernel-hosted Wayland window only.
    pub fn track_pointer_leave(&mut self) {
        if self.interactive_frame() && self.hover == Hover::Disabled {
            self.hover = Hover::Outside;
        }
    }

    pub(crate) fn leave_pointer(&mut self) {
        if self.hover == Hover::Inside {
            self.hover = Hover::Leaving;
        }
        self.flush_leave();
    }

    fn flush_leave(&mut self) {
        // Never displace the release of a drag. If all slots are busy,
        // retry as soon as the mailbox has accepted the oldest event.
        if self.hover == Hover::Leaving && !self.controls_full(31) {
            self.events.push_back(Self::POINTER_LEAVE.into());
            self.hover = Hover::Outside;
        }
    }

    /// Deliver one complete input operation to this window's mailbox.
    pub fn take_client_event(&mut self) -> Option<WindowEvent> {
        let event = self.events.pop_front();
        self.flush_leave();
        event
    }

    /// Hand off a pending action. Only opted-in canvases can supply a
    /// consecutive run of already translated keyboard text.
    pub fn poll_events(&mut self, mailbox: &mut crate::view_updates::Mailbox, input: Option<f64>) {
        if self.interactive_frame() {
            mailbox.poll_canvas(input, &mut self.events);
            self.flush_leave();
        } else {
            mailbox.poll_client(input, || self.take_client_event());
        }
    }

    /// Coalesce hover and size changes. A captured path carries actual stroke
    /// geometry, so keep its intermediate points until the bounded queue fills.
    /// Always leave room for the corresponding button release.
    pub(crate) fn queue_input(&mut self, event: orbita_abi::window::FrameInput, captured: bool) -> bool {
        self.queue_sample(event, captured, None)
    }

    /// Keep pressure and position in the same queue entry even when
    /// replacing a move under backpressure. Release still has a reserved slot.
    pub(crate) fn queue_sample(&mut self, event: orbita_abi::window::FrameInput,
                               captured: bool, pressure: Option<u16>) -> bool {
        use orbita_abi::window::{CanvasInput, CanvasSample, FrameInput};
        if !self.interactive_frame() { return false; }
        self.flush_leave();
        // A saturated queue must not coalesce motion across a pending leave.
        if self.hover == Hover::Leaving && matches!(event, FrameInput::Move { .. }) {
            return false;
        }
        let sample = CanvasSample { input: CanvasInput::Frame(event), pressure };
        let Some(word) = sample.encode() else { return false; };
        if matches!(event, FrameInput::Move { .. })
            && (!captured || self.controls_full(31))
            && let Some(last) = self.events.back_mut()
            && matches!(CanvasSample::decode(last.word).map(|s| s.input),
                        Some(CanvasInput::Frame(FrameInput::Move { .. }))) {
            *last = word.into();
            return true;
        }
        if matches!(event, FrameInput::Resize { .. }) {
            self.events.retain(|evt| !matches!(FrameInput::decode(evt.word), Some(FrameInput::Resize { .. })));
        }
        let limit = if matches!(event, FrameInput::Release { .. }) { 32 } else { 31 };
        if self.controls_full(limit) { return false; }
        if self.hover == Hover::Outside
            && matches!(event, FrameInput::Press { .. } | FrameInput::Move { .. })
        {
            self.hover = Hover::Inside;
        }
        self.events.push_back(word.into());
        true
    }

    pub(super) fn pending(&self) -> bool { !self.events.is_empty() }

    pub(super) fn background(&self, theme: &Theme) -> Option<Color> {
        self.root.bg.map(|color| color.resolve(theme))
    }

    /// Whether this scene has a dedicated, mutable media surface.
    pub fn accepts_frame(&self) -> bool {
        self.nodes.iter().any(|node| node.tag == "video")
    }

    // The manager consumes the first frame even if the initial custom
    // layout opted out of fitting. Subsequent edits must not resize it.
    pub(crate) fn has_presented_media(&self) -> bool { self.media_presented }

    /// An OV02 interaction surface is an application window. The client
    /// needs enough initial space for readable content and small hit targets.
    pub fn interactive_frame(&self) -> bool {
        self.nodes.first().is_some_and(|n| n.frame_input)
    }

    // Context menu rows do not take up space in the document.
    fn standalone_media(&self) -> Option<(usize, &Node)> {
        let mut content = self.nodes.iter().enumerate().filter(|(_, node)| !node.in_menu());
        let (i, node) = content.next()?;
        (node.tag == "video" && !node.hidden && !node.filtered && content.next().is_none())
            .then_some((i, node))
    }

    // The view already owns the last submitted pixels. Hover and minimize
    // take one Arc, never a second full-resolution snapshot or a screen crop.
    pub(crate) fn dock_frame(&self) -> Option<crate::apps::icon_pack::Tile> {
        if !self.media_presented { return None; }
        self.standalone_media()?.1.image.clone()
    }

    // Only a standalone, edge-to-edge media element has an intrinsic
    // window size. A control strip, padding or object-fit: cover opts out.
    pub(crate) fn intrinsic_media_size(&self) -> Option<(usize, usize)> {
        let (_, node) = self.standalone_media()?;
        if !node.contain || node.fixed_width.is_some()
            || node.padding != 0. || self.root.padding != 0. || self.fixed_size
        {
            return None;
        }
        Some(node.image.as_ref()?.1.dimensions())
    }

    /// Swap the displayed frame. A renderer can retain the old pixels until
    /// it finishes painting. A generation distinguishes reused allocations.
    pub fn present_frame(&mut self, image: Arc<BitmapWallpaper>) -> bool {
        use core::sync::atomic::{AtomicUsize, Ordering};
        static GENERATION: AtomicUsize = AtomicUsize::new(1);
        let Some(node) = self.nodes.iter_mut().find(|n| n.tag == "video") else { return false };
        let current = GENERATION.fetch_add(1, Ordering::Relaxed);
        node.change = match &node.image {
            Some((prior, old)) if node.frame_input && self.media_presented =>
                crate::gfx::WindowChange::between(*prior, old, current, &image),
            _ => None,
        };
        self.media_presented = true;
        node.changed = node.image.is_none();
        node.image = Some((current, image));
        true
    }

    pub(super) fn draw(&mut self, cx: &mut AppCx, body: Rect) {
        if body.is_empty() { return; }
        self.layout(body.w);
        self.sync_menu(cx);
        if cx.focused && !cx.ui.keys_taken && cx.ui.popup.is_none() {
            if cx.ui.input.ctrl('v') { self.paste_keys(cx.ui.clipboard.text()); }
            self.keyboard(&cx.ui.input, body.h);
            cx.ui.keys_taken = true;
        }

        cx.ui.push_clip(body, 0.);
        let scroll_id = cx.id("native.scroll");
        // The single media surface absorbs vertical slack. Shrink it first
        // when a window gets smaller to keep playback controls reachable.
        let stretch = self.nodes.iter().find(|n| n.tag == "video" && !n.hidden)
            .map_or(0., |n| (body.h - self.content_h).max(1. - n.height));
        let content = self.content_h + stretch;
        let offset = cx.ui.scroll(scroll_id, body, content, &mut self.scroll)
            .clamp(0., (content - body.h).max(0.));
        let mut origin = crate::Vec2::new(body.x, body.y - offset);
        let last = self.nodes.iter().rposition(|n| !n.hidden && !n.in_menu());
        for (i, node) in self.nodes.iter_mut().enumerate() {
            let mut r = node.rect.translate(origin);
            if node.tag == "video" && !node.hidden {
                r.h += stretch;
                origin.y += stretch;
            }
            if node.hidden || node.in_menu() { continue; }
            if node.meter.is_some() && last == Some(i) && node.row.is_none() {
                r.h += (body.h - self.content_h).max(0.);
            }
            // Logical focus can advance before a scroll animation finishes.
            let mut anchor = r;
            if self.context.keyboard == Some(i) { anchor.y += offset - self.scroll; }
            self.context.target(cx, i, node, anchor);
            if r.intersect(&body).is_empty() { continue; }
            if let Some(meter) = &mut node.meter {
                let color = node.color.map_or(cx.ui.theme.ink, |c| c.resolve(&cx.ui.theme));
                if let Some(bg) = node.bg {
                    cx.ui.p.rect(r, node.radius, crate::gfx::Paint::Solid(bg.resolve(&cx.ui.theme)));
                }
                meter.draw(cx, r.inset_xy(node.padding, 0.), color, node.size);
                continue;
            }
            let focused = cx.focused && self.focused == Some(i);
            if let Some(action) = self.context.draw(cx, i, node, r, focused) {
                self.focused = None;
                if self.events.len() < 32 { self.events.push_back(action.into()); }
            }
        }
        cx.ui.pop_clip();
        self.open_menu(cx);
    }
}
