//! Menu rows are retained with the scene. Only the visible snapshot and a
//! mapping back to the originating view are needed while a popup is open.
use super::{AppCx, NativeView, Node, Rect, paint};
use crate::{Vec2, ui::{MenuItem, id2}};
use alloc::vec::Vec;
use orbita_abi::appearance::Language;

impl Node {
    pub(super) fn in_menu(&self) -> bool {
        matches!(self.tag, "menu" | "menuitem")
    }
}

#[derive(Default)]
pub(super) struct State {
    pub keyboard: Option<usize>,
    request: Option<(usize, Vec2)>,
    current: Option<Open>,
}

struct Open {
    owner: u64,
    source: usize,
    rows: Vec<usize>,
    valid: bool,
    language: Language,
}

impl State {
    /// A live edit may reorder rows or change the registered action. Never
    /// interpret an old pointer release or queued result against new indices.
    pub fn invalidate(&mut self) {
        if let Some(menu) = &mut self.current { menu.valid = false; }
        self.keyboard = None;
        self.request = None;
    }

    pub fn target(&mut self, cx: &AppCx, index: usize, node: &Node, rect: Rect) {
        if node.menu.is_none() || !node.enabled || cx.ui.popup.is_some() { return; }
        if self.keyboard == Some(index) {
            self.request = Some((index, Vec2::new(rect.x, rect.bottom())));
        } else if cx.ui.right_pressed() && cx.ui.active.is_none() && cx.ui.hovering(rect) {
            self.request = Some((index, cx.ui.mouse));
        }
    }

    pub fn draw(&mut self, cx: &mut AppCx, index: usize, node: &mut Node,
                rect: Rect, focused: bool) -> Option<u64> {
        let action = paint::draw_node(cx, node, rect, focused)?;
        if !node.popup { return Some(action); }
        if cx.ui.popup.is_none() {
            self.request = Some((index, Vec2::new(rect.x, rect.bottom())));
        }
        None
    }
}

impl NativeView {
    pub(super) fn sync_menu(&mut self, cx: &mut AppCx) {
        let Some(menu) = &self.context.current else { return };
        let choice = cx.ui.take_popup_result(menu.owner);
        let valid = menu.valid && cx.settings.language == menu.language &&
            self.nodes.get(menu.source).is_some_and(|n| n.enabled && !n.hidden && !n.filtered);
        if cx.ui.popup_open_for(menu.owner) {
            // A titlebar and its panel can be painted in the same frame.
            // Right-clicking an inactive window raises it on the next frame.
            let opening = cx.ui.popup.as_ref().is_some_and(|p| p.opened == cx.ui.now);
            if valid && (cx.focused || opening) {
                cx.ui.keep_app_popup();
                return;
            }
            cx.ui.popup = None;
        }
        if valid && cx.focused && self.events.len() < 32 {
            if let Some(action) = choice.and_then(|row| menu.rows.get(row))
                .and_then(|&index| self.nodes.get(index))
                .filter(|n| n.enabled && !n.hidden && !n.filtered)
                .and_then(|n| n.action)
            {
                self.events.push_back(action.into());
                cx.ui.anims.mark_active();
            }
        }
        self.context.current = None;
    }

    pub(super) fn open_menu(&mut self, cx: &mut AppCx) {
        self.context.keyboard = None;
        let Some((source, at)) = self.context.request.take() else { return };
        let node = &self.nodes[source];
        let Some(menu) = node.menu else { return };
        let owner = id2(cx.id("native.menu"), cx.id(&node.id));
        let language = cx.settings.language;
        let mut rows = Vec::new();
        let mut items = Vec::new();
        for (i, n) in self.nodes.iter().enumerate() {
            if n.tag != "menuitem" || n.menu != Some(menu) || n.hidden || n.filtered { continue; }
            let label = if language == Language::English {
                n.english.as_deref().unwrap_or(&n.label)
            } else { &n.label };
            let mut item = MenuItem::new(label, n.icon.or(n.decor.leading));
            item.disabled = !n.enabled || label.trim().is_empty();
            item.checked = n.active;
            item.color = n.color.map(|t| t.resolve(&cx.ui.theme));
            item.icon_color = n.decor.icon_color.map(|t| t.resolve(&cx.ui.theme));
            items.push(item);
            rows.push(i);
        }
        if !items.iter().any(|item| !item.disabled) { return; }
        let width = self.nodes[menu].fixed_width.unwrap_or(220.);
        // Results from an unmounted scene must not survive a new invocation.
        cx.ui.take_popup_result(owner);
        cx.ui.open_keyboard_popup(owner, at, width, items);
        cx.ui.keep_app_popup();
        self.context.current = Some(Open { owner, source, rows, valid: true, language });
    }
}
