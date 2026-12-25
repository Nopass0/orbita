//! Visible rows, caret, selection and pointer hit testing share a single
//! column map. Screen wrapping never inserts line breaks into the document.
use super::{AppCx, EditorApp, search::Mode};
use crate::{
    geom::{Rect, Vec2},
    gfx::Paint,
    math,
    tokens::text,
    ui::{CursorKind, FloatExt, id2},
};
use alloc::format;

impl EditorApp {
    pub(super) fn canvas(&mut self, cx: &mut AppCx, area: Rect) {
        if area.h < 1. || area.w < 1. {
            return;
        }
        let d = cx.ui.views.editor;
        let t = cx.ui.theme;
        let view = self.appearance(cx.ui);
        let style = view.style;
        let line_h = style.line;
        let cw = if view.prose {
            super::flow::UNIT
        } else {
            cx.ui.p.measure(&style, "M").max(1.)
        };
        let pad = view.pad.min(area.h * 0.16);
        let gutter = if view.numbers {
            let digits = format!("{}", self.lines.len()).len().max(2);
            19. + digits as f32 * cx.ui.p.measure(&text::MONO_SM, "M")
        } else {
            0.
        };
        let (_, body) = area.inset_xy(0., pad).split_left(view.pad + gutter);
        let columns = (((body.w - view.pad.max(14.)) / cw) as usize).max(1);
        self.page_rows = ((body.h / line_h) as usize).saturating_sub(1).max(1);
        {
            let doc = &mut self.tabs[self.active];
            if doc.flow.layout(
                &doc.lines,
                if view.wrap { columns } else { 0 },
                view.prose.then_some(style),
                &mut cx.ui.p.fonts,
            ) {
                doc.reveal_cursor = true;
                doc.goal = None;
            }
        }
        let cursor_row = self.flow.row(self.cur);
        let (_, span) = self.flow.segment(cursor_row);
        let caret = self
            .flow
            .cells(&self.lines[self.cur.0], self.cur.0, span.start..self.cur.1);
        if self.reveal_cursor {
            self.reveal_cursor = false;
            let y = cursor_row as f32 * line_h;
            if y < self.scroll {
                self.scroll = y;
            } else if y + line_h > self.scroll + body.h {
                self.scroll = y + line_h - body.h;
            }
        }
        self.first_column = if view.wrap {
            0
        } else {
            self.first_column
                .min(caret)
                .max(caret.saturating_sub(columns))
        };
        let start = self.first_column;
        let sid = id2(cx.id("scroll"), self.number);
        let tid = id2(cx.id("text"), self.number);
        let editable = self.prompt.is_none();
        let height = self.flow.rows() as f32 * line_h;
        cx.ui.p.rect(area, 0., Paint::Solid(d.page.color(t)));
        let off = cx.ui.scroll(sid, body, height, &mut self.scroll);
        if editable {
            let resp = cx.ui.interact(tid, area);
            if resp.hovered {
                cx.ui.cursor = CursorKind::Text;
            }
            let m = cx.ui.mouse;
            let touch = cx.ui.touch;
            if resp.pressed {
                self.word_down = resp.double_clicked;
            }
            let press = if touch {
                resp.clicked && !cx.ui.panning()
            } else {
                resp.pressed
            };
            if press || (!touch && resp.down && !self.word_down) {
                if touch && press && !self.read_only {
                    cx.ui.show_keyboard = true;
                }
                cx.ui.focus = None;
                let row = math::clamp(
                    (m.y - body.y + off) / line_h,
                    0.,
                    (self.flow.rows() - 1) as f32,
                ) as usize;
                let (l, span) = self.flow.segment(row);
                let cells = start + math::round((m.x - body.x) / cw).max(0.) as usize;
                let col = self.flow.hit(&self.lines[l], l, span, cells);
                if view.numbers && m.x < body.x - 4. {
                    self.cur = if l + 1 < self.lines.len() {
                        (l + 1, 0)
                    } else {
                        (l, self.line_len(l))
                    };
                    self.anchor = Some((l, 0));
                    self.word_down = true;
                } else if self.word_down {
                    self.select_word(l, col);
                } else {
                    self.move_to((l, col), !press || cx.ui.input.mods.shift);
                }
                self.reveal_cursor = true;
            }
            if resp.right_clicked && !cx.ui.panning() {
                self.popup(cx, "edit", m);
            }
        }
        let cursor_row = self.flow.row(self.cur);
        let selection = self.selection();
        let first = (off / line_h) as usize;
        let end = (first + (body.h / line_h) as usize + 2).min(self.flow.rows());
        let has_find = matches!(self.search.mode, Some(Mode::Find | Mode::Replace));
        let syntax = if view.highlight { self.syntax() } else { None };
        cx.ui.push_clip(area, 0.);
        for row in first..end {
            let (l, span) = self.flow.segment(row);
            let line = &self.lines[l];
            let y = body.y + row as f32 * line_h - off;
            let current = row == cursor_row;
            if current && cx.focused && d.current > 0. {
                cx.ui.p.rect(
                    Rect::new(area.x, y, area.w, line_h),
                    0.,
                    Paint::Solid(t.accent_soft.fade(d.current)),
                );
            }
            let col = self.flow.hit(line, l, span.clone(), start);
            let to = self.flow.hit(line, l, col..span.end, columns);
            if view.numbers && span.start == 0 {
                let ink = if l == self.cur.0 {
                    t.accent_text
                } else {
                    t.ink_faint
                };
                cx.ui.p.text_in(
                    Rect::new(area.x + 4., y, body.x - area.x - 22., line_h),
                    &text::MONO_SM,
                    &format!("{}", l + 1),
                    ink,
                    1.,
                );
            }
            let mut highlight = |lo: usize, hi: usize, eol: bool, color| {
                let lo = lo.max(col);
                let hi = hi.min(to);
                let extra = usize::from(eol && to == self.line_len(l))
                    * if view.prose {
                        (style.size * 0.4 / cw) as usize
                    } else {
                        1
                    };
                if lo <= hi && lo < hi + extra {
                    let x = self.flow.cells(line, l, col..lo);
                    let w = self.flow.cells(line, l, lo..hi) + extra;
                    cx.ui.p.rect(
                        Rect::new(body.x + x as f32 * cw, y, w as f32 * cw, line_h),
                        2.,
                        Paint::Solid(color),
                    );
                }
            };
            if has_find {
                for hit in self.search.ranges(l).take_while(|hit| hit.start < to) {
                    if hit.end > col {
                        highlight(hit.start, hit.end, false, t.term_yellow.with_alpha(0.34));
                    }
                }
            }
            if let Some(((a, from), (b, last))) =
                selection.filter(|((a, _), (b, _))| (*a..=*b).contains(&l))
            {
                highlight(
                    if l == a { from } else { 0 },
                    if l == b { last } else { to },
                    l != b,
                    t.selection_bg,
                );
            }
            let piece = &line[self.byte(l, col)..self.byte(l, to)];
            let visual;
            let slice = if self.flow.has_tabs(l) {
                visual = piece.replace('\t', "    ");
                visual.as_str()
            } else {
                piece
            };
            let origin = Vec2::new(body.x, y);
            if let Some(syntax) = syntax {
                syntax.paint(cx.ui, origin, &style, cw, slice);
            } else {
                cx.ui.p.text(origin, &style, slice, t.ink);
            }
        }
        if cx.focused
            && editable
            && !self.read_only
            && !self.find_focused(cx)
            && (first..end).contains(&cursor_row)
        {
            if cx.ui.look.animations {
                cx.ui.anims.mark_active();
            }
            if (cx.ui.now / 1.1).fract_f() < 0.56 || !cx.ui.look.animations || self.reveal_cursor {
                let (l, span) = self.flow.segment(cursor_row);
                let offset = self.flow.cells(&self.lines[l], l, span.start..self.cur.1);
                let x = body.x + offset.saturating_sub(start) as f32 * cw;
                let y = body.y + cursor_row as f32 * line_h - off;
                cx.ui.p.rect(
                    Rect::new(x, y + 2., 2., line_h - 4.),
                    1.,
                    Paint::Solid(t.accent_text),
                );
            }
        }
        cx.ui.pop_clip();
    }
}
