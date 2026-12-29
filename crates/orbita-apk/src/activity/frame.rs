//! Root FrameLayout with text, buttons, vertical columns and one ScrollView.
//! An event updates only this Activity's transactional state. The renderer
//! receives cells in paint order and resolves pointer ownership in reverse.
use super::*;
use crate::resources::{FrameParams, Visibility};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Layer {
    id: usize,
    insets: [u16; 4],
    center: bool,
    scroll: bool,
    wrap: bool,
    pub(super) visible: bool,
}

impl State {
    pub(super) fn frame_visibility(&mut self, call: Call, args: &[Value]) -> Result<Option<Value>> {
        let target = args.first().ok_or(Bad)?.object()?;
        let (root, mut params) = self.object(target)?.frame.ok_or(Error::Framework)?;
        // Detached inflation can prepare a subtree before publication.
        // Replaced roots no longer carry this right.
        if (self.content != Some(root)
            && !self.fragments.mounted(root)
            && !self.object(root)?.detached)
            || !self.created
            || self.pending.is_some()
            || target == root
        {
            return Err(Error::Framework);
        }
        match (call, args) {
            (Call::GetVisibility, [_]) => Ok(Some(Value::Int(match params.visibility {
                Visibility::Visible => 0,
                Visibility::Invisible => 4,
                Visibility::Gone => 8,
            }))),
            (Call::SetVisibility, [_, Value::Int(value)]) => {
                params.visibility = Visibility::parse(*value as u32).map_err(|_| Bad)?;
                self.objects[target].frame = Some((root, params));
                Ok(None)
            }
            _ => Err(Bad),
        }
    }

    // The XML reader constrains the hierarchy. Check ownership and shape
    // again when projecting a committed screen, before issuing any events.
    pub(super) fn frame_order(
        &self,
        root: usize,
        order: &mut Vec<(usize, Option<Layer>)>,
    ) -> Result<()> {
        let mut seen = [false; NODES];
        let mut visit = |index: usize| -> Result<(&Object, FrameParams)> {
            let object = self.object(index)?;
            let (owner, params) = object.frame.ok_or(Bad)?;
            if owner != root || core::mem::replace(seen.get_mut(index).ok_or(Bad)?, true) {
                return Err(Bad);
            }
            Ok((object, params))
        };
        let (host, _) = visit(root)?;
        let mut scrolling = false;
        for &id in &host.children {
            let (mut group, mut style) = visit(id)?;
            let scroll = group.kind == Node::Scroll;
            let mut visible = style.visibility == Visibility::Visible;
            if style.visibility == Visibility::Gone {
                continue;
            }
            if scroll {
                let [column] = group.children.as_slice() else {
                    return Err(Bad);
                };
                if core::mem::replace(&mut scrolling, true) {
                    return Err(Bad);
                }
                (group, style) = visit(*column)?;
                if group.kind != Node::Column {
                    return Err(Bad);
                }
                if style.visibility == Visibility::Gone {
                    continue;
                }
                visible &= style.visibility == Visibility::Visible;
            }
            let column = group.kind == Node::Column;
            let mut push = |index, object: &Object, item: FrameParams| -> Result<()> {
                if !matches!(object.kind, Node::Text | Node::Button) || !object.children.is_empty()
                {
                    return Err(Bad);
                }
                if item.visibility != Visibility::Gone {
                    order.push((
                        index,
                        Some(Layer {
                            id,
                            insets: if column { group.padding } else { [0; 4] },
                            center: column && style.center,
                            scroll,
                            wrap: item.wrap_width,
                            visible: visible && item.visibility == Visibility::Visible,
                        }),
                    ));
                }
                Ok(())
            };
            if column {
                for &index in &group.children {
                    let (object, item) = visit(index)?;
                    push(index, object, item)?;
                }
            } else {
                push(id, group, style)?;
            }
        }
        Ok(())
    }
}

impl View {
    /// INVISIBLE cells reserve their measured space. GONE cells are
    /// completely absent from the projection.
    pub fn is_visible(&self) -> bool {
        self.frame.is_none_or(|cell| cell.visible)
    }
    pub fn frame_insets(&self) -> [u16; 4] {
        self.frame.map_or([0; 4], |cell| cell.insets)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Cell {
    bounds: [f32; 4],
    scroll: bool,
    visible: bool,
    blocks: bool,
}

/// Measured cells are local to one card. Their indices are the Activity's
/// view indices, so an obscured lower layer never receives a duplicate tap.
#[derive(Default)]
pub struct FrameLayout {
    size: [f32; 2],
    content: f32,
    cells: Vec<Cell>,
}

impl Activity {
    /// Stacked text and button layers fill this Activity's viewport.
    pub fn has_frame_layout(&self) -> bool {
        self.views.first().is_some_and(|v| v.frame.is_some())
    }
}

impl FrameLayout {
    /// Measure every layer from the same origin. The caller supplies the
    /// preferred wrap width and row height (including vertical padding).
    /// Reusing the layout keeps the cell allocation between frames.
    pub fn measure(
        &mut self,
        app: &Activity,
        size: [f32; 2],
        inset: f32,
        gap: f32,
        measure: impl FnMut(&View, bool) -> [f32; 2],
    ) -> bool {
        if !app.has_frame_layout() {
            self.cells.clear();
            self.content = 0.;
            return false;
        }
        self.place(&app.views, size, inset, gap, measure);
        true
    }

    pub(super) fn place(
        &mut self,
        views: &[View],
        size: [f32; 2],
        inset: f32,
        gap: f32,
        mut measure: impl FnMut(&View, bool) -> [f32; 2],
    ) {
        let [width, height] = size;
        let cells = &mut self.cells;
        cells.clear();
        cells.reserve(views.len());
        let mut content = height;
        let mut rest = views;
        while let Some(layer) = rest.first().and_then(|v| v.frame) {
            let count = rest
                .iter()
                .take_while(|v| v.frame.is_some_and(|l| l.id == layer.id))
                .count();
            let (rows, next) = rest.split_at(count);
            rest = next;
            let [left, top, right, bottom] = layer.insets.map(f32::from);
            let available = (width - 2. * inset - left - right).max(1.);
            let start = cells.len();
            let mut y = inset + top;
            for view in rows {
                let wrap = view.frame.is_some_and(|l| l.wrap);
                let [preferred, h] = measure(view, wrap);
                let [l, t, r, b] = view.padding.map(f32::from);
                let w = if wrap {
                    (preferred + l + r).clamp(1., available)
                } else {
                    available
                };
                let x = inset
                    + left
                    + if layer.center {
                        (available - w) * 0.5
                    } else {
                        0.
                    };
                cells.push(Cell {
                    bounds: [x + l, y + t, (w - l - r).max(0.), (h - t - b).max(0.)],
                    visible: view.is_visible(),
                    scroll: layer.scroll,
                    blocks: view.kind == Widget::Button || view.interactive || view.long_press,
                });
                y += h + gap;
            }
            let extent = y - gap + inset + bottom;
            if layer.scroll && cells[start..].iter().any(|cell| cell.visible) {
                content = content.max(extent);
            }
            if layer.center {
                let offset = (height - extent).max(0.) * 0.5;
                for cell in &mut cells[start..] {
                    cell.bounds[1] += offset;
                }
            }
        }
        self.size = size;
        self.content = content;
    }

    /// Height of the single scrollable layer. Siblings remain anchored.
    pub fn content_height(&self) -> f32 {
        self.content
    }

    /// [left, top, width, height] in card-local coordinates, before clipping.
    pub fn bounds(&self, index: usize, offset: f32) -> Option<[f32; 4]> {
        let cell = self.cells.get(index).filter(|cell| cell.visible)?;
        let mut bounds = cell.bounds;
        if cell.scroll {
            bounds[1] -= offset.clamp(0., (self.content - self.size[1]).max(0.));
        }
        Some(bounds)
    }

    /// The last clickable child drawn at the pointer owns input. A disabled
    /// button consumes its hit area, but cannot itself dispatch a listener.
    pub fn hit(&self, x: f32, y: f32, offset: f32) -> Option<usize> {
        if !(0.0..self.size[0]).contains(&x) || !(0.0..self.size[1]).contains(&y) {
            return None;
        }
        (0..self.cells.len()).rev().find(|&index| {
            self.cells[index].blocks
                && self.bounds(index, offset).is_some_and(|[left, top, w, h]| {
                    x >= left && y >= top && x < left + w && y < top + h
                })
        })
    }
}
