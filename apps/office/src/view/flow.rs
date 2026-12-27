//! Text measurement, line breaking and pointer mapping share one buffer.
//! A glyph keeps only a style index, even for long, heavily formatted imports.
use super::*;
use crate::edit::Pos;
use orbita_office::document::Align;

#[derive(Clone, Copy)]
pub(super) struct Pen {
    pub size: u16,
    pub color: Color,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

#[derive(Clone, Copy)]
struct Glyph {
    ch: char,
    width: u16,
    pen: u16,
}

#[derive(Clone, Copy)]
struct Line {
    at: u32,
    len: u16,
    height: u16,
    width: u16,
    align: Align,
    quote: bool,
    last: bool,
}

pub(super) struct Flow {
    offset: usize,
    width: u16,
    pens: Vec<Pen>,
    glyphs: Vec<Glyph>,
    lines: Vec<Line>,
    start: usize,
}

pub(super) struct Editing {
    pub pos: Pos,
    pub caret: Color,
    pub selection: Color,
}

impl Flow {
    pub fn new(width: u16, offset: usize) -> Self {
        Self {
            width,
            offset,
            pens: vec![],
            glyphs: vec![],
            lines: vec![],
            start: 0,
        }
    }

    pub fn push(&mut self, view: &View, text: &str, pen: Pen) {
        let font = if pen.bold { &view.bold } else { &view.font };
        let index = self.pens.len() as u16;
        self.pens.push(pen);
        self.glyphs.extend(text.chars().map(|ch| {
            let width = match ch {
                '\n' => 0,
                '\t' => pen.size * 2,
                c => font.advance(pen.size, c).round().max(1.) as u16,
            };
            Glyph {
                ch,
                width,
                pen: index,
            }
        }));
    }

    pub fn next_paragraph(&mut self) {
        self.glyphs.push(Glyph {
            ch: '\n',
            width: 0,
            pen: 0,
        });
        self.start = self.glyphs.len();
    }

    pub fn finish(&mut self, align: Align, quote: bool, min_size: u16, gap: u16) {
        let width = self.width.saturating_sub(if quote { 26 } else { 0 }).max(1);
        let mut at = self.start;
        loop {
            let mut end = at;
            let mut next = at;
            let mut used = 0;
            let mut space = None;
            while let Some(g) = self.glyphs.get(end) {
                if g.ch == '\n' {
                    next = end + 1;
                    break;
                }
                if end > at && used + g.width > width {
                    if let Some(word) = space {
                        end = word;
                    }
                    next = end;
                    break;
                }
                used += g.width;
                end += 1;
                next = end;
                if g.ch.is_whitespace() {
                    space = Some(end);
                }
            }
            let slice = &self.glyphs[at..end];
            let size = slice
                .iter()
                .map(|g| self.pens[usize::from(g.pen)].size)
                .max()
                .unwrap_or(min_size);
            let last = end == self.glyphs.len();
            self.lines.push(Line {
                at: at as u32,
                len: (end - at) as u16,
                width: slice.iter().map(|g| g.width).sum(),
                height: size + size / 3 + if last { gap } else { 0 },
                last: last || next > end,
                align,
                quote,
            });
            if last {
                break;
            }
            at = next;
        }
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    fn caret_line(&self, cursor: usize) -> usize {
        self.lines
            .partition_point(|l| self.offset + l.at as usize <= cursor)
            .saturating_sub(1)
    }

    pub fn first(&self, previous: usize, cursor: usize, height: u16) -> usize {
        let active = self.caret_line(cursor);
        let mut first = active;
        let mut used = self.lines[active].height;
        // Scroll only when the next visual row no longer fits. Do not
        // rescan all skipped rows on End or select-all in a large file.
        while first > previous {
            used += self.lines[first - 1].height;
            if used > height {
                break;
            }
            first -= 1;
        }
        first
    }

    /// Return the index directly after the final painted line.
    pub fn draw(&self, view: &mut View, r: Rect, first: usize, edit: Option<Editing>) -> usize {
        let mut y = r.y;
        let mut last = first;
        let active = edit.as_ref().map(|e| self.caret_line(e.pos.head));
        let mut caret = None;
        for (index, line) in self.lines.iter().enumerate().skip(first) {
            let h = line.height;
            if y + h > r.bottom() {
                break;
            }
            let offset = self.offset + line.at as usize;
            let end = offset + usize::from(line.len);
            let items = &self.glyphs[line.at as usize..line.at as usize + usize::from(line.len)];
            let base = r.x + if line.quote { 26 } else { 0 };
            let spare = r.right().saturating_sub(base + line.width);
            let mut x = base
                + match line.align {
                    Align::Left | Align::Justify => 0,
                    Align::Center => spare / 2,
                    Align::Right => spare,
                };
            let mut spaces = if line.align == Align::Justify && !line.last {
                items
                    .iter()
                    .rev()
                    .skip_while(|g| g.ch == ' ')
                    .filter(|g| g.ch == ' ')
                    .count() as u16
            } else {
                0
            };
            let mut extra = spare;
            if line.quote {
                view.fill(Rect::new(r.x, y, 4, h), 1, view.tone("blue"));
            }
            if edit.is_some() {
                view.hits.push((Rect::new(r.x, y, r.w, h), Hit::Text(end)));
                view.hits
                    .push((Rect::new(r.x, y, x - r.x, h), Hit::Text(offset)));
            }
            for (i, g) in items.iter().enumerate() {
                let pen = self.pens[usize::from(g.pen)];
                let k = offset + i;
                let mut w = g.width;
                if g.ch == ' ' && spaces > 0 {
                    let add = extra / spaces;
                    extra -= add;
                    w += add;
                    spaces -= 1;
                }
                if let Some(e) = &edit {
                    let a = w.div_ceil(2);
                    view.hits.push((Rect::new(x, y, a, h), Hit::Text(k)));
                    view.hits
                        .push((Rect::new(x + a, y, w - a, h), Hit::Text(k + 1)));
                    let (lo, hi) = e.pos.range();
                    if lo <= k && k < hi {
                        view.fill(Rect::new(x, y, w, h), 0, e.selection);
                    }
                    if Some(index) == active && e.pos.head == k {
                        caret = Some((x, y, h));
                    }
                }
                if g.ch != '\t' {
                    let rect =
                        Rect::new(x, y, r.right().saturating_sub(x).min(w + pen.size / 4), h);
                    let style = Style {
                        rect,
                        font: pen.size,
                        color: pen.color,
                        ..Default::default()
                    };
                    let font = if pen.bold {
                        &mut view.bold
                    } else {
                        &mut view.font
                    };
                    font.draw_run(
                        &mut view.frame,
                        style,
                        g.ch.encode_utf8(&mut [0; 4]),
                        pen.italic,
                        pen.underline,
                    );
                }
                x += w;
            }
            if let Some(e) = &edit
                && Some(index) == active
                && e.pos.head == end
            {
                caret = Some((x, y, h));
            }
            y += h;
            last = index + 1;
        }
        if let (Some((x, y, h)), Some(e)) = (caret, edit) {
            view.fill(Rect::new(x.min(r.right() - 2), y + 3, 2, h - 6), 1, e.caret);
        }
        last
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wrapped_lines_break_at_words_and_preserve_empty_rows_and_unicode_offsets() {
        let mut v = View::new(Appearance::default()).unwrap();
        let width = "Лёд Л"
            .chars()
            .map(|ch| v.bold.advance(21, ch).round() as u16)
            .sum();
        let mut f = Flow::new(width, 10);
        f.push(
            &v,
            "Лёд Лёд Лёд\n\n",
            Pen {
                size: 21,
                color: rgb(0),
                bold: true,
                italic: false,
                underline: false,
            },
        );
        f.finish(Align::Left, false, 21, 0);
        let starts: Vec<_> = f.lines.iter().map(|l| l.at).collect();
        assert_eq!(starts, vec![0, 4, 8, 12, 13]);
        assert_eq!(f.first(0, 23, 56), 3);
        assert_eq!(f.first(3, 10, 56), 0);
        let e = Editing {
            pos: Pos {
                anchor: 14,
                head: 14,
            },
            caret: rgb(0),
            selection: rgb(0xffffff),
        };
        f.draw(&mut v, Rect::new(20, 0, width, 200), 0, Some(e));
        assert_eq!(v.hit(20, 30), Some(Hit::Text(14)));
        assert_eq!(v.hit(30, 114), Some(Hit::Text(23)));
    }
}
