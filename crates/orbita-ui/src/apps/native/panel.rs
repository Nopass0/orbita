//! Application-owned workspaces with OV01 chrome. Text editing keeps its own keyboard.
use super::{AppCx, NativeView, Node, Resources, Root};
use crate::{Color, Rect, Vec2, gfx::Paint, tokens::{text, TextStyle}};

/// The visible content box for a custom control registered by a hosted window.
pub(crate) struct Widget<'a> {
    pub id: &'a str,
    pub label: &'a str,
    pub rect: Rect,
    pub style: TextStyle,
    pub ink: Color,
}

pub(crate) struct Workspace {
    pub rect: Rect,
    pub radius: f32,
    pub style: TextStyle,
    pub ink: Color,
    pub sidebar_tail: Option<Rect>,
    /// The typed binding index under a captured drag, clipped by the sidebar.
    pub sidebar_hover: Option<(usize, Rect)>,
    pub search: Option<Rect>,
}

pub(super) fn validate(nodes: &[Node], root: &Root) -> Option<()> {
    // Preserve space for the prompt or document at the minimum 240px window
    // height. Rows consume their tallest child, including after user edits.
    let slot = nodes.iter().find(|n| n.tag == "slot" && n.id == "workspace")?;
    if slot.size > 28. || slot.padding > 48. { return None; }
    if nodes.iter().any(|n| n.titlebar) && !nodes.iter().any(|n| n.titlebar && n.tag == "slot") {
        return None;
    }
    let mut fixed = 2. * root.padding;
    let mut last = None;
    let mut height = 0.0_f32;
    for n in nodes.iter().filter(|n| !n.hidden && !n.titlebar && !n.sidebar && n.tag != "widget" && !n.in_menu()) {
        if n.row.is_none() || last != n.row {
            fixed += root.gap + height;
            height = 0.;
        }
        height = height.max(n.height);
        last = n.row;
    }
    (fixed + height - root.gap <= 128.).then_some(())
}

impl orbita_sdk::view::HostedSurface for NativeView {
    fn mount(layout: &str, css: &str, actions: &[&str], images: &[(&str, &[u8])], panel: bool) -> Option<Self> {
        let mut resources = Resources {
            layout: layout.into(), css: css.into(), panel,
            titlebar: panel && layout.lines().any(|line| line.trim() == "<row id=\"titlebar\">"),
            widgets: panel && layout.lines().any(|line| line.trim().starts_with("<widget id=")),
            actions: actions.iter().copied().map(Into::into).collect(),
            images: Default::default(),
            paste_keys: Default::default(),
        };
        for &(id, image) in images { resources.add_image(id, image)?; }
        Self::build("", resources)
    }

    fn take_action(&mut self) -> Option<u64> { self.take_action() }
}

impl NativeView {
    /// Optional palette and size for a document-owned overlay or card.
    pub(crate) fn document_box(&self, id: &str, theme: &crate::tokens::Theme) -> Option<(Color, f32, f32, f32, f32)> {
        let node = self.nodes.iter().find(|n| n.id == id && !n.hidden)?;
        let bg = node.bg.map_or(theme.surface_base, |color|color.resolve(theme));
        Some((bg, node.radius, node.padding, node.height, node.duration))
    }

    /// Local, trusted label and icon for a menu entry.
    pub(crate) fn control_label(&self, id: &str, lang: orbita_abi::appearance::Language)
        -> Option<(&str, Option<crate::icons::Icon>)> {
        let n = self.nodes.iter().find(|n| n.id == id && !n.hidden)?;
        let label = if lang == orbita_abi::appearance::Language::English {
            n.english.as_deref().unwrap_or(&n.label)
        } else { &n.label };
        Some((label, n.icon))
    }

    /// Suppress a low-priority control on narrow headers. The resource
    /// remains mounted, so it may still supply its label to an overflow menu.
    pub(crate) fn compact(&mut self, id: &str, omit: bool) {
        if let Some(n) = self.nodes.iter_mut().find(|n| n.id == id && n.row.is_some()) {
            n.filtered = omit;
        }
    }

    /// Resolve typography for process-supplied document runs. The stylesheet
    /// comes from local resources, never from the document itself.
    pub(crate) fn document_style(&self, id: &str, theme: &crate::tokens::Theme) -> Option<(TextStyle, Color, f32, f32)> {
        let node = self.nodes.iter().find(|n| n.tag == "widget" && n.id == id)?;
        let style = TextStyle {
            size: node.size, line: node.size * 1.45, face: node.decor.face(node.mono),
            ..text::BODY_MD
        };
        let ink = node.color.map_or(theme.ink, |color| color.resolve(theme));
        Some((style, ink, node.padding, node.height))
    }

    /// Draw registered controls in document order. Only the visible rows
    /// of the current page execute their Rust rendering callbacks.
    pub(crate) fn draw_widgets<A: Copy>(&self, cx: &mut AppCx, area: Rect, scroll: &mut f32,
        actions: &[A], visible: impl Fn(A) -> bool, mut draw: impl FnMut(&mut AppCx, A, Widget<'_>)) {
        let rows = self.nodes.iter().filter_map(|node| {
            if node.hidden || node.tag != "widget" { return None; }
            let action = *actions.get(node.action?.checked_sub(1)? as usize)?;
            visible(action).then_some((node, action))
        });
        let gap = self.root.gap;
        let height = rows.clone().map(|(n, _)| n.height + gap).sum::<f32>();
        cx.ui.push_clip(area, 0.);
        let offset = cx.ui.scroll(cx.id("widgets.scroll"), area, height, scroll)
            .min((height - area.h).max(0.));
        let mut y = area.y - offset;
        for (node, action) in rows {
            let rect = Rect::new(area.x, y, (area.w - 9.).max(0.), node.height);
            y += node.height + gap;
            if rect.intersect(&area).is_empty() { continue; }
            if let Some(bg) = node.bg {
                cx.ui.p.rect(rect, node.radius, Paint::Solid(bg.resolve(&cx.ui.theme)));
            }
            let label = if cx.settings.language == orbita_abi::appearance::Language::English {
                node.english.as_deref().unwrap_or(&node.label)
            } else { &node.label };
            let style = TextStyle { size: node.size, line: node.size + 6., ..text::LABEL_MD };
            let ink = node.color.map_or(cx.ui.theme.ink, |c| c.resolve(&cx.ui.theme));
            let rect = rect.inset_xy(node.padding.min(rect.w / 3.), 0.);
            cx.ui.push_clip(rect, 0.);
            draw(cx, action, Widget { id: &node.id, label, rect, style, ink });
            cx.ui.pop_clip();
        }
        cx.ui.pop_clip();
    }

    /// Disable hit testing as well as keyboard activation of a registered action.
    pub fn enabled(&mut self, id: &str, enabled: bool) {
        if let Some(node) = self.nodes.iter_mut().find(|n| n.id == id) {
            if node.in_menu() && node.enabled != enabled { self.context.invalidate(); }
            node.enabled = enabled;
        }
    }

    /// Highlight a selected toggle in the current theme.
    pub fn active(&mut self, id: &str, active: bool) {
        if let Some(node) = self.nodes.iter_mut().find(|n| n.id == id) { node.active = active; }
    }

    /// Omit a sidebar item while a host search filter is active.
    pub fn filtered(&mut self, id: &str, filtered: bool) {
        if let Some(node) = self.nodes.iter_mut().find(|n| n.sidebar && n.id == id) {
            node.filtered = filtered;
        }
    }

    fn sidebar(&mut self, cx: &mut AppCx, body: Rect, work: &mut Workspace) -> Rect {
        if !self.nodes.iter().any(|n| n.sidebar) { return body; }
        let side = self.root.sidebar;
        let (area, main) = body.split_left(side.width.min(body.w * 0.4));
        let pad = side.padding.min(area.w / 3.);
        if let Some(bg) = side.bg {
            cx.ui.p.rect(area, 0., Paint::Solid(bg.resolve(&cx.ui.theme)));
        }
        cx.ui.push_clip(area, 0.);
        let visible = |n: &&Node| n.sidebar && !n.hidden && !n.filtered;
        let content_h = self.nodes.iter().filter(visible)
            .map(|n| n.height + side.gap).sum::<f32>() + pad * 2. - side.gap;
        let offset = cx.ui.scroll(cx.id("native.sidebar"), area, content_h, &mut self.side_scroll)
            .min((content_h - area.h).max(0.));
        let mut y = area.y + pad - offset;
        for (i, node) in self.nodes.iter_mut().enumerate().filter(|(_, n)| n.sidebar && !n.hidden && !n.filtered) {
            let rect = Rect::new(area.x + pad, y, area.w - 2. * pad, node.height);
            y += node.height + side.gap;
            if node.tag == "slot" {
                work.search = Some(rect.intersect(&area));
            } else if !rect.intersect(&area).is_empty() {
                if cx.ui.drag_hover(rect) {
                    work.sidebar_hover = node.action.and_then(|a| a.checked_sub(1))
                        .map(|i| (i as usize, rect.intersect(&area)));
                }
                self.context.target(cx, i, node, rect);
                if let Some(action) = self.context.draw(cx, i, node, rect, false) {
                    if self.events.len() < 32 { self.events.push_back(action.into()); }
                }
            }
        }
        if area.bottom() > y + pad {
            work.sidebar_tail = Some(Rect::new(area.x + pad, y, area.w - 2. * pad, area.bottom() - y - pad));
        }
        cx.ui.pop_clip();
        main
    }

    /// Lay out the dedicated header row without reducing the size of the body.
    /// Buttons shrink together when the window is narrower than its controls.
    pub(crate) fn draw_titlebar(&mut self, cx: &mut AppCx, area: Rect) -> Option<Workspace> {
        self.draw_control_row(cx, area, "address", "address")
    }

    /// Render a floating control row from the retained layout. The caller
    /// may fill one named placeholder with its own editable input.
    pub(crate) fn draw_control_row(&mut self, cx: &mut AppCx, area: Rect, anchor: &str, slot: &str) -> Option<Workspace> {
        self.sync_menu(cx);
        let row = self.nodes.iter().find(|n| n.id == anchor)?.row?;
        let visible = |n: &&Node| n.row == Some(row) && !n.hidden && !n.filtered;
        let width = |n: &Node| n.fixed_width.or_else(||
            (!n.titlebar && n.icon.is_some()).then(|| n.height.min(area.h)));
        let mut slots = self.nodes.iter().filter(visible);
        let first = slots.next()?;
        let count = slots.count() + 1;
        let gap = first.row_gap.min(area.w.max(0.) / (2 * count) as f32);
        let available = (area.w - gap * (count - 1) as f32).max(0.);
        let mut fixed = 0.;
        let mut weight = 0.;
        for node in self.nodes.iter().filter(visible) {
            if let Some(w) = width(node) { fixed += w; } else { weight += node.grow; }
        }
        let scale = ((available * 0.8) / fixed.max(1.)).min(1.);
        let unit = (available - fixed * scale) / weight.max(1.);
        let mut x = area.x;
        let mut workspace = None;
        for (i, node) in self.nodes.iter_mut().enumerate().filter(|(_, n)| n.row == Some(row) && !n.hidden && !n.filtered) {
            let w = width(node).map_or(unit * node.grow, |v| v * scale);
            let h = if node.tag == "slot" { area.h } else { node.height.min(area.h) };
            let r = Rect::new(x, area.y + (area.h - h) * 0.5, w, h);
            self.context.target(cx, i, node, r);
            if node.id == slot {
                workspace = Some(Workspace { rect: r.inset_xy(node.padding.min(w / 2.), 0.),
                    radius: node.radius, style: text::LABEL_MD, ink: cx.ui.theme.ink,
                    sidebar_tail: None, sidebar_hover: None, search: None });
            } else if let Some(action) = self.context.draw(cx, i, node, r, false) {
                if self.events.len() < 32 { self.events.push_back(action.into()); }
            }
            x += w + gap;
        }
        self.open_menu(cx);
        workspace
    }

    /// Fill the single flexible slot; leave keyboard events and wheel input to its owner.
    pub(crate) fn draw_panel(&mut self, cx: &mut AppCx, body: Rect) -> Workspace {
        let mut workspace = Workspace {
            rect: body, radius: 0., style: text::MONO_MD, ink: cx.ui.theme.ink,
            sidebar_tail: None, sidebar_hover: None, search: None,
        };
        self.sync_menu(cx);
        let body = self.sidebar(cx, body, &mut workspace);
        self.layout(body.w);
        let flexible = (body.h - self.content_h).max(0.);
        let mut origin = Vec2::new(body.x, body.y);
        for (i, node) in self.nodes.iter_mut().enumerate() {
            if node.hidden || node.titlebar || node.sidebar || node.tag == "widget" || node.in_menu() { continue; }
            let mut r = node.rect.translate(origin);
            self.context.target(cx, i, node, r);
            if node.tag == "slot" {
                r.h = flexible;
                workspace.rect = r.inset_xy(node.padding, 0.);
                workspace.radius = node.radius;
                workspace.style.size = node.size;
                workspace.style.line = (node.size + 8.).min(node.size * 1.6);
                if let Some(color) = node.color { workspace.ink = color.resolve(&cx.ui.theme); }
                if let Some(bg) = node.bg {
                    cx.ui.p.rect(workspace.rect, node.radius, Paint::Solid(bg.resolve(&cx.ui.theme)));
                }
                origin.y += flexible;
            } else if let Some(action) = self.context.draw(cx, i, node, r, false) {
                if self.events.len() < 32 { self.events.push_back(action.into()); }
            }
        }
        self.open_menu(cx);
        workspace
    }
}
