//! Application-owned workspaces with OV01 chrome. Text editing keeps its own keyboard.
use super::{AppCx, NativeView, Node, Resources, Root, design, paint};
use crate::{Color, Rect, Vec2, gfx::Paint, tokens::{text, TextStyle}};

pub(crate) struct Workspace {
    pub rect: Rect,
    pub radius: f32,
    pub style: TextStyle,
    pub ink: Color,
}

pub(super) fn validate(nodes: &[Node], root: &Root) -> Option<()> {
    // Preserve space for the prompt or document at the minimum 240px window
    // height. Rows consume their tallest child, including after user edits.
    let slot = nodes.iter().find(|n| n.tag == "slot")?;
    if slot.size > 28. || slot.padding > 48. { return None; }
    let mut fixed = 2. * root.padding;
    let mut last = None;
    let mut height = 0.0_f32;
    for n in nodes.iter().filter(|n| !n.hidden) {
        if n.row.is_none() || last != n.row {
            fixed += root.gap + height;
            height = 0.;
        }
        height = height.max(n.height);
        last = n.row;
    }
    (fixed + height - root.gap <= 128.).then_some(())
}

impl NativeView {
    /// Build a trusted packaged panel using the same parser as OV01 windows.
    pub(crate) fn panel(layout: &str, css: &str, actions: &[&str]) -> Self {
        let resources = Resources {
            layout: layout.into(), css: css.into(), panel: true,
            actions: actions.iter().copied().map(Into::into).collect(),
            images: Default::default(),
        };
        // The built-in fallback is compiled into the image and tested on host.
        // An invalid user design is rejected separately by replace_design.
        let (mut nodes, root) = design::parse(layout, css, &resources).expect("invalid packaged panel");
        for node in &mut nodes { node.required = node.tag != "slot"; }
        Self { resources, nodes, root, ..Self::default() }
    }

    pub(crate) fn take_panel_action(&mut self) -> Option<&str> {
        let index = self.take_action()?.checked_sub(1)?;
        self.resources.actions.get(index as usize).map(|name| name.as_str())
    }

    /// Fill the single flexible slot; leave keyboard events and wheel input to its owner.
    pub(crate) fn draw_panel(&mut self, cx: &mut AppCx, body: Rect) -> Workspace {
        self.layout(body.w);
        let flexible = (body.h - self.content_h).max(0.);
        let mut origin = Vec2::new(body.x, body.y);
        let mut workspace = Workspace {
            rect: body, radius: 0., style: text::MONO_MD, ink: cx.ui.theme.ink,
        };
        for node in &mut self.nodes {
            if node.hidden { continue; }
            let mut r = node.rect.translate(origin);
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
            } else if let Some(action) = paint::draw_node(cx, node, r, false) {
                if self.events.len() < 32 { self.events.push_back(action); }
            }
        }
        workspace
    }
}
