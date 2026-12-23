//! Retained line wrapping. Reflow depends on content, width and zoom only.

use super::{Problem, document::Document};
use crate::{
    geom::{Rect, Vec2},
    gfx::{Paint, text::Fonts},
    tokens::TextStyle,
    ui::{CursorKind, Ui, id2},
};
use alloc::vec::Vec;
use core::ops::Range;

pub(super) struct Fragment {
    pub span: usize,
    pub range: Range<usize>,
    pub bounds: Rect,
    text: TextStyle,
}

#[derive(Default)]
pub(super) struct Layout {
    pub fragments: Vec<Fragment>,
    width: f32,
    zoom: u16,
    pub height: f32,
}

impl Layout {
    pub fn changed(&self, width: f32, zoom: u16) -> bool {
        self.width != width || self.zoom != zoom
    }
    pub fn reflow(
        &mut self,
        doc: &Document,
        fonts: &mut Fonts,
        width: f32,
        zoom: u16,
    ) -> Result<(), Problem> {
        if !self.changed(width, zoom) {
            return Ok(());
        }
        let scale = zoom as f32 / 100.;
        self.fragments.clear();
        let (mut x, mut y, mut height) = (0., 0., 0.);
        for (idx, span) in doc.spans.iter().enumerate() {
            let mut text = span.style.text;
            text.size *= scale;
            text.line *= scale;
            if let Some(gap) = span.break_before
                && !self.fragments.is_empty()
            {
                y += height + gap * scale;
                height = 0.;
                x = 0.;
            }
            let offsets = fonts.caret_positions(&text, &span.content);
            // Keep a byte cursor beside the glyph cursor. A separate table
            // of (usize, char) for every byte of plain text costs up to 4 MiB.
            let (mut start, mut byte) = (0, 0);
            while byte < span.content.len() {
                let (mut end, mut next) = (start, byte);
                let mut space = None;
                let mut newline = false;
                for ch in span.content[byte..].chars() {
                    if ch == '\n' {
                        newline = true;
                        break;
                    }
                    if offsets[end + 1] - offsets[start] + x > width {
                        if let Some(cut) = space {
                            (end, next) = cut;
                        } else if x > 0. {
                            // Retry this word at the start of the next row.
                            end = start;
                            next = byte;
                        } else if end == start {
                            // Even the first glyph is wider than the viewport.
                            end += 1;
                            next += ch.len_utf8();
                        }
                        break;
                    }
                    end += 1;
                    next += ch.len_utf8();
                    if ch.is_whitespace() {
                        space = Some((end, next));
                    }
                }
                height = height.max(text.line);
                if end > start {
                    let w = offsets[end] - offsets[start];
                    if self.fragments.len() >= 8192 {
                        return Err(Problem::Limit);
                    }
                    self.fragments.push(Fragment {
                        span: idx,
                        range: byte..next,
                        bounds: Rect::new(x, y, w, text.line),
                        text,
                    });
                    x += w;
                }
                start = end + usize::from(newline);
                byte = next + usize::from(newline);
                if next < span.content.len() {
                    y += height;
                    x = 0.;
                    height = 0.;
                }
            }
        }
        self.width = width;
        self.zoom = zoom;
        self.height = y + height;
        Ok(())
    }

    pub fn draw(
        &self,
        ui: &mut Ui,
        scope: u64,
        doc: &Document,
        area: Rect,
        offset: f32,
        found: Option<usize>,
    ) -> Option<usize> {
        let mut link = None;
        let t = ui.theme;
        let start = self
            .fragments
            .partition_point(|f| f.bounds.y < offset - 120.);
        for (i, f) in self.fragments.iter().enumerate().skip(start) {
            let r = f.bounds.translate(Vec2::new(area.x, area.y - offset));
            if r.y >= area.bottom() {
                break;
            }
            if r.bottom() < area.y {
                continue;
            }
            let span = &doc.spans[f.span];
            let style = span.style;
            if let Some(bg) = style.background {
                ui.p.rect(r, 2., Paint::Solid(bg));
            }
            if found == Some(i) {
                ui.p.rect(r, 3., Paint::Solid(t.selection_bg));
            }
            let mut color = style.color.unwrap_or(t.ink);
            if let Some(target) = style.link {
                let resp = ui.interact(id2(scope, 1000 + i as u64), r);
                color = style.color.unwrap_or(t.accent_text);
                if resp.hovered {
                    ui.cursor = CursorKind::Hand;
                    color = color.mix(t.ink, 0.24);
                    ui.show_tooltip(&doc.links[target], r);
                }
                if resp.clicked {
                    link = Some(target);
                }
            }
            if style.underline {
                ui.p.rect(
                    Rect::new(r.x, r.bottom() - 2., r.w, 1.),
                    0.,
                    Paint::Solid(color.fade(0.65)),
                );
            }
            ui.p.text(
                Vec2::new(r.x, r.y),
                &f.text,
                &span.content[f.range.clone()],
                color,
            );
        }
        link
    }
}
