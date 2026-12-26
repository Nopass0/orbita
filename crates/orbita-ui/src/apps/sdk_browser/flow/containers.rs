//! Iterative block and multi-column flow. The process sent bounded, nested
//! run ranges, so no DOM, recursive layout or style parsing occurs here.
use super::*;
use document::Block;

pub(in crate::apps::sdk_browser) struct Decoration {
    pub rect: Rect,
    pub index: usize,
    pub after: usize,
}

struct Open {
    index: usize,
    left: f32,
    width: f32,
    row_top: f32,
    row_bottom: f32,
    next_child: usize,
    columns: usize,
}

/// The decoder checks nesting and order before handing a page to the view.
pub(super) struct Containers<'a> {
    blocks: &'a [Block],
    open: Vec<Open>,
    cursor: usize,
    children: Vec<usize>,
    scale: f32,
    pub parallel: bool,
}

fn resolved(value: i16, available: f32, scale: f32) -> f32 {
    if value < 0 {
        -value as f32 * available * 0.01
    } else if value > 0 {
        value as f32 * scale
    } else {
        available
    }
}

impl<'a> Containers<'a> {
    pub fn new(page: &'a Page, styles: &Styles) -> Self {
        let blocks = if styles.author {
            page.appearance.blocks.as_slice()
        } else {
            &[]
        };
        let mut children = Vec::new();
        if blocks.iter().any(|b| b.columns == 1) {
            let mut parents = Vec::<usize>::new();
            for (i, b) in blocks.iter().enumerate() {
                while parents.last().is_some_and(|&p| blocks[p].end <= b.start) {
                    parents.pop();
                }
                if let Some(&p) = parents.last() {
                    children[p] += 1;
                }
                children.push(0);
                parents.push(i);
            }
        }
        Self {
            blocks,
            children,
            scale: styles.scale,
            open: Vec::new(),
            cursor: 0,
            parallel: false,
        }
    }

    pub fn ends(&self, run: usize) -> bool {
        self.open
            .last()
            .is_some_and(|f| self.blocks[f.index].end as usize == run)
            || self
                .blocks
                .get(self.cursor)
                .is_some_and(|b| b.start as usize == run)
    }

    pub fn advance(&mut self, flow: &mut Flow, run: usize) {
        while let Some(frame) = self.open.last()
            && self.blocks[frame.index].end as usize <= run
        {
            self.close(flow);
        }
        while self
            .blocks
            .get(self.cursor)
            .is_some_and(|b| b.start as usize == run)
        {
            self.enter(flow);
            self.cursor += 1;
        }
    }

    fn enter(&mut self, flow: &mut Flow) {
        flow.next(0.);
        let parent_left = flow.left;
        let parent_width = flow.width;
        if let Some(frame) = self.open.last_mut()
            && frame.columns > 1
        {
            let col = frame.next_child % frame.columns;
            let count = frame.columns as f32;
            let spacing =
                (self.blocks[frame.index].gap as f32 * self.scale).min(flow.width / count * 0.5);
            if frame.next_child == 0 {
                frame.row_top = flow.top;
            } else if col == 0 {
                frame.row_top = frame.row_bottom + spacing;
            }
            flow.width = ((flow.width - (count - 1.) * spacing) / count).max(1.);
            flow.left += col as f32 * (flow.width + spacing);
            flow.top = frame.row_top;
            frame.next_child += 1;
            self.parallel = true;
        }
        let b = self.blocks[self.cursor];
        let scale = self.scale;
        let outer = b.margin.map(|n| n as f32 * scale);
        let margin_left = outer[3].min(flow.width * 0.4);
        let available = (flow.width - margin_left - outer[1].min(flow.width * 0.4)).max(1.);
        let width = available
            .min(resolved(b.width, available, scale))
            .min(resolved(b.max_width, available, scale))
            .max(1.);
        let left = flow.left
            + margin_left
            + if b.center {
                (available - width) * 0.5
            } else {
                0.
            };
        flow.top += outer[0];
        flow.decorations.push(Decoration {
            index: self.cursor,
            rect: Rect::new(left, flow.top, width, 0.),
            after: self.cursor + 1,
        });
        let stroke = b.stroke as f32 * scale;
        let insets = b.padding.map(|n| n as f32 * scale + stroke);
        let inside_left = insets[3].min(width * 0.44);
        flow.left = left + inside_left;
        flow.width = (width - inside_left - insets[1].min(width * 0.44)).max(1.);
        flow.top += insets[0];
        let columns = match b.columns {
            1 => self.children[self.cursor].clamp(1, 16),
            n => n as usize,
        };
        // At extreme zoom or on narrow displays, retain at least one em
        // of usable space per column after gaps and wrap the rest.
        let fit = ((flow.width / (16. * scale)) as usize).max(1);
        self.open.push(Open {
            index: self.cursor,
            left: parent_left,
            width: parent_width,
            row_top: flow.top,
            row_bottom: flow.top,
            next_child: 0,
            columns: columns.min(fit),
        });
    }

    fn close(&mut self, flow: &mut Flow) {
        let Some(frame) = self.open.pop() else {
            return;
        };
        let b = self.blocks[frame.index];
        flow.next(0.);
        let decoration = &mut flow.decorations[frame.index];
        let inner_bottom = (b.padding[2] as f32 + b.stroke as f32) * self.scale;
        flow.top = (flow.top.max(frame.row_bottom) + inner_bottom)
            .max(decoration.rect.y + b.height as f32 * self.scale);
        decoration.rect.h = (flow.top - decoration.rect.y).max(0.);
        decoration.after = self.cursor;
        flow.top += b.margin[2] as f32 * self.scale;
        flow.left = frame.left;
        flow.width = frame.width;
        if let Some(parent) = self.open.last_mut() {
            parent.row_bottom = parent.row_bottom.max(flow.top);
        }
    }
}
