use super::*;
use orbita_office::book::{Cell, Value};

impl View {
    fn formula_bar(&mut self, r: Rect, page: &Page) {
        let surface = self.tone("surface");
        let primary = self.tone("green");
        self.fill(r, 10, surface);
        let at = page.state.cell;
        self.label(
            Rect::new(r.x + 8, r.y, 91, r.h),
            &at.to_string(),
            19,
            primary,
            true,
            true,
        );
        self.fill(
            Rect::new(r.x + 99, r.y + 8, 1, r.h - 16),
            0,
            self.tone("edge"),
        );
        self.label(
            Rect::new(r.x + 105, r.y, 40, r.h),
            "fx",
            19,
            self.tone("muted"),
            true,
            true,
        );
        let edit = Rect::new(r.x + 152, r.y, r.w - 162, r.h);
        let source = page.text();
        let cursor = page.state.pos.head;
        let editing = page.draft.is_some();
        let mut first = 0;
        let mut w = source
            .chars()
            .take(cursor)
            .map(|c| self.font.advance(18, c))
            .sum::<f32>();
        for c in source.chars().take(cursor) {
            if w <= f32::from(edit.w - 12) {
                break;
            }
            first += 1;
            w -= self.font.advance(18, c);
        }
        let visible: String = source.chars().skip(first).take(512).collect();
        let mut pen = f32::from(edit.x);
        let (lo, hi) = page.state.pos.range();
        let mut n = first;
        for c in visible.chars() {
            if pen >= f32::from(edit.right()) {
                break;
            }
            let step = self.font.advance(18, c);
            let x = pen.round() as u16;
            let right = ((pen + step).round() as u16).min(edit.right());
            let block = Rect::new(x, edit.y, right.saturating_sub(x), edit.h);
            if editing && (lo..hi).contains(&n) {
                self.fill(block, 0, self.tone("highlight"));
            }
            self.hits.push((block, Hit::Text(n)));
            n += 1;
            pen += step;
        }
        let end = (pen.round() as u16).min(edit.right());
        self.hits.push((
            Rect::new(end, edit.y, edit.right() - end, edit.h),
            Hit::Text(n),
        ));
        if visible.is_empty() && !editing {
            let placeholder =
                self.lang("Введите значение или формулу", "Enter a value or a formula");
            self.label(edit, placeholder, 17, self.tone("muted"), false, false);
        } else {
            self.label(edit, &visible, 18, self.scene.root().color, false, false);
            if editing {
                self.fill(
                    Rect::new(edit.x + w.round() as u16, edit.y + 8, 2, edit.h - 16),
                    1,
                    primary,
                );
            }
        }
    }

    pub(super) fn grid(&mut self, r: Rect, page: &mut Page) {
        self.formula_bar(Rect::new(r.x + 18, r.y + 10, r.w - 36, 40), page);
        let File::Book(book) = &page.state.file else {
            return;
        };
        let sheet = &book.sheets[page.state.index];
        let mut calc = sheet.calculate();
        let primary = self.tone("green");
        let edge = self.tone("edge");
        let head = self.tone("surface");
        let ink = self.scene.root().color;
        let muted = self.tone("muted");
        let selected = self.tone("highlight");
        let row_h = 34;
        let rows = (r.h - 105) / row_h;
        let index_w = 78;
        let cols = (r.w - index_w - 36) / 119;
        let col_w = (r.w - index_w - 36) / cols;
        let active = page.state.cell;
        let range = page.cells();
        let (first, last) = range.map_or((active, active), |r| (r.first(), r.last()));
        let key = page.sort_column().unwrap_or(active.column);
        page.row = page
            .row
            .min(active.row)
            .max((active.row + 1).saturating_sub(u32::from(rows)));
        page.column = page
            .column
            .min(active.column)
            .max((active.column + 1).saturating_sub(cols));
        let x = r.x + (r.w - index_w - col_w * cols) / 2;
        let y = r.y + 59;
        let grid = Rect::new(x, y, index_w + col_w * cols, (rows + 1) * row_h);
        self.fill(grid, 8, edge);
        self.fill(grid.inset(1), 7, head);
        self.label(Rect::new(x, y, index_w, row_h), "#", 16, muted, true, true);
        for col in 0..cols {
            let c = page.column + col;
            let area = Rect::new(x + index_w + col * col_w, y, col_w, row_h);
            if (first.column..=last.column).contains(&c) {
                self.fill(area.inset(1), 3, selected);
            }
            self.label(
                area,
                &Address::label(c),
                17,
                if c == key { primary } else { muted },
                true,
                true,
            );
        }
        let mut highlight = None;
        for row in 0..rows {
            let n = page.row + u32::from(row);
            let line = Rect::new(x, y + (row + 1) * row_h, index_w, row_h);
            if (first.row..=last.row).contains(&n) {
                self.fill(line.inset(1), 3, selected);
            }
            self.label(
                line,
                &n.to_string(),
                16,
                if n == active.row { primary } else { muted },
                true,
                true,
            );
            self.fill(Rect::new(x + 1, line.y, grid.w - 2, 1), 0, edge);
            for col in 0..cols {
                let at = Address {
                    row: n,
                    column: page.column + col,
                };
                let cell = Rect::new(x + index_w + col_w * col, line.y, col_w, row_h);
                self.hits.push((cell, Hit::Cell(at)));
                if at == active || range.is_some_and(|r| r.contains(at)) {
                    self.fill(cell.inset(1), 0, selected);
                    if at == active {
                        highlight = Some(cell);
                    }
                }
                let (text, formula, val) = if at == active
                    && let Some(draft) = &page.draft
                {
                    // A newly proposed formula belongs to an empty cell and
                    // must be visible before Enter, as in the formula bar.
                    (draft.clone(), draft.starts_with('='), Value::Blank)
                } else if let Some(src) = sheet.cells.get(&at) {
                    let val = calc.value(at);
                    (val.to_string(), matches!(src, Cell::Formula(_)), val)
                } else {
                    continue;
                };
                let mut color = if formula { primary } else { ink };
                if matches!(val, Value::Error(_)) {
                    color = self.tone("warning");
                }
                let font = if formula { &self.bold } else { &self.font };
                let width = font.measure(18, &text).ceil() as u16;
                let align = if matches!(val, Value::Number(_)) && width < cell.w - 20 {
                    cell.w - 10 - width
                } else {
                    10
                };
                self.label(
                    Rect::new(cell.x + align, cell.y, cell.w - align - 6, cell.h),
                    &text,
                    18,
                    color,
                    formula,
                    false,
                );
            }
        }
        for col in 0..cols {
            self.fill(
                Rect::new(x + index_w + col * col_w, y + 1, 1, grid.h - 2),
                0,
                edge,
            );
        }
        if let Some(range) = range {
            let (a, b) = (range.first(), range.last());
            let left = x + index_w + a.column.saturating_sub(page.column) * col_w;
            let top = y + row_h + a.row.saturating_sub(page.row) as u16 * row_h;
            let right = x + index_w + (b.column + 1 - page.column).min(cols) * col_w;
            let bottom = y + row_h + (b.row + 1 - page.row).min(u32::from(rows)) as u16 * row_h;
            // Off-screen edges stay open to signal a larger selection.
            if a.column >= page.column {
                self.fill(Rect::new(left, top, 2, bottom - top), 0, primary);
            }
            if a.row >= page.row {
                self.fill(Rect::new(left, top, right - left, 2), 0, primary);
            }
            if b.column < page.column + cols {
                self.fill(Rect::new(right - 2, top, 2, bottom - top), 0, primary);
            }
            if b.row < page.row + u32::from(rows) {
                self.fill(Rect::new(left, bottom - 2, right - left, 2), 0, primary);
            }
        }
        if let Some(area) = highlight {
            self.fill(Rect::new(area.x, area.y, area.w, 2), 0, primary);
            self.fill(Rect::new(area.x, area.y, 2, area.h), 0, primary);
            self.fill(Rect::new(area.right() - 2, area.y, 2, area.h), 0, primary);
            self.fill(Rect::new(area.x, area.bottom() - 2, area.w, 2), 0, primary);
            self.fill(
                Rect::new(area.right() - 4, area.bottom() - 4, 7, 7),
                2,
                primary,
            );
        }
    }
}
