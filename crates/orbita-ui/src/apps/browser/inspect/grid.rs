//! Native CSS Grid overlay. The counts describe observed item starts,
//! never inferred empty tracks. Scroll and animations use the same
//! document-space projection as the page.
use super::super::{Document, Layout, css::Placement, layout::MAX_GRID_BOXES};
use super::*;
use taffy::prelude::Display;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::apps::browser) struct Summary {
    pub items: usize,
    pub columns: usize,
    pub rows: usize,
    pub overflow: usize,
}

fn cells<'a>(
    doc: &'a Document,
    layout: &'a Layout,
    root: usize,
) -> impl Iterator<Item = (usize, Rect, bool)> + 'a {
    let content = layout.boxes[root].content;
    (root + 1..doc.boxes[root].end).filter_map(move |i| {
        let item = &doc.boxes[i];
        if item.parent != root
            || matches!(item.decor.position, Placement::Absolute | Placement::Fixed)
        {
            return None;
        }
        let r = layout.boxes[i].bounds;
        if r.is_empty() {
            return None;
        }
        let outside = r.x < content.x - 0.5
            || r.y < content.y - 0.5
            || r.right() > content.right() + 0.5
            || r.bottom() > content.bottom() + 0.5;
        Some((i, r, outside))
    })
}

fn active(doc: &Document, root: usize) -> bool {
    let item = &doc.boxes[root];
    item.layout.display == Display::Grid && item.end.saturating_sub(root) <= MAX_GRID_BOXES
}

pub(in crate::apps::browser) fn summarize(
    doc: &Document,
    layout: &Layout,
    root: usize,
) -> Option<Summary> {
    if doc.boxes.len() != layout.boxes.len() || !active(doc, root) {
        return None;
    }
    let mut summary = Summary::default();
    let mut columns = Vec::new();
    let mut rows = Vec::new();
    for (_, r, outside) in cells(doc, layout, root) {
        summary.items += 1;
        summary.overflow += usize::from(outside);
        columns.push((r.x * 2.) as i32);
        rows.push((r.y * 2.) as i32);
    }
    columns.sort_unstable();
    rows.sort_unstable();
    columns.dedup();
    rows.dedup();
    summary.columns = columns.len();
    summary.rows = rows.len();
    Some(summary)
}

#[derive(Default)]
pub(super) struct Overlay {
    root: Option<usize>,
    enabled: bool,
    opacity: f32,
    start: f64,
    from: f32,
    cached: Option<(Rect, u16, Summary)>,
}

impl Overlay {
    pub fn bind(&mut self, doc: &Document, mut selected: Option<usize>) {
        self.cached = None;
        while let Some(i) = selected {
            if active(doc, i) {
                self.root = Some(i);
                return;
            }
            selected = (doc.boxes[i].parent < i).then_some(doc.boxes[i].parent);
        }
        *self = Self::default();
    }

    pub fn toggle(&mut self, ui: &mut Ui) -> bool {
        if self.root.is_none() {
            return false;
        }
        self.enabled = !self.enabled;
        self.from = self.opacity;
        self.start = ui.now;
        ui.anims.mark_active();
        true
    }

    pub fn control(&mut self, ui: &mut Ui, id: u64, tab: &Tab, area: Rect) -> Rect {
        let Some(root) = self.root else { return area };
        let Some(geo) = tab.layout.boxes.get(root) else {
            return area;
        };
        let height = if ui.touch { 48. } else { 40. };
        if area.h < height + 14. || area.w < 132. {
            return area;
        }
        let (head, rest) = area.split_top(height);
        let row = head.inset_xy(8., 2.);
        let (caption, switch) = row.inset_xy(8., 0.).split_right(56.);
        let (icon, label) = caption.split_left(25.);
        let t = ui.theme;
        let l = tab.language;
        let hit = ui.interact(id2(id, 1), caption);
        if hit.hovered {
            ui.cursor = CursorKind::Hand;
            ui.show_tooltip(
                l.text(
                    "Показать границы элементов Grid  Ctrl+Shift+G",
                    "Toggle grid item outlines  Ctrl+Shift+G",
                ),
                caption,
            );
        }
        let hover = ui.hover_t(id2(id, 2), hit.hovered);
        ui.p.rect(
            row,
            10.,
            Paint::Solid(t.accent.fade(0.045 + 0.055 * hover + 0.05 * self.opacity)),
        );
        ui.icon(Icon::IGrid, icon.center_box(16., 16.), t.accent_text);
        let mut on = self.enabled;
        ui.toggle(id2(id, 3), switch.center_box(44., 26.), &mut on);
        if (on != self.enabled || hit.clicked) && !ui.panning() {
            self.toggle(ui);
        }
        if !self.enabled {
            ui.p.text_in(
                label,
                &text::LABEL_MD,
                l.text("Показать сетку", "Show grid"),
                t.ink,
                0.,
            );
            return rest;
        }
        let zoom = tab.layout.zoom();
        let summary = match self.cached {
            Some((content, z, data)) if content == geo.content && z == zoom => data,
            _ => {
                let Some(data) = summarize(&tab.document, &tab.layout, root) else {
                    return rest;
                };
                self.cached = Some((geo.content, zoom, data));
                data
            }
        };
        let message = format!(
            "Grid  {} × {}  ·  {}",
            summary.columns, summary.rows, summary.items
        );
        let label = if summary.overflow != 0 {
            let (label, alert) = label.split_right(44.);
            ui.p.text_in(
                alert,
                &text::LABEL_MD,
                &format!("! {}", summary.overflow),
                t.danger,
                1.,
            );
            label
        } else {
            label
        };
        ui.p.text_in(label, &text::LABEL_MD, &message, t.accent_text, 0.);
        rest
    }

    pub fn draw(&mut self, ui: &mut Ui, tab: &Tab, view: Rect, delta: Vec2) {
        if !self.enabled && self.opacity <= 0. {
            return;
        }
        let Some(root) = self.root else { return };
        let duration = ui.views.browser.inspect_motion;
        let k = if ui.look.animations && duration > 0. {
            (((ui.now - self.start) as f32) / duration).clamp(0., 1.)
        } else {
            1.
        };
        self.opacity =
            self.from + (u8::from(self.enabled) as f32 - self.from) * k * k * (3. - 2. * k);
        if k < 1. {
            ui.anims.mark_active();
        }
        for (i, bounds, outside) in cells(&tab.document, &tab.layout, root) {
            let geo = &tab.layout.boxes[i];
            let transform = tab.layout.project(&tab.motion, i, tab.visible_scroll);
            let mut r = transform.apply(bounds);
            if let Some(clip) = geo.clip {
                let clip = tab
                    .layout
                    .project(&tab.motion, geo.clip_parent, tab.visible_scroll)
                    .apply(clip);
                r = r.intersect(&clip);
            }
            let r = r.translate(delta).intersect(&view);
            if r.is_empty() {
                continue;
            }
            let tint = if outside {
                ui.theme.danger
            } else {
                ui.theme.accent
            };
            let tint = tint.fade(self.opacity);
            ui.p.rect_ex(r, 2.0.into(), Paint::Solid(tint.fade(0.065)), 1.5, tint);
        }
    }
}
