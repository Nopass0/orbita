//! Logical positions always count Unicode scalars. Soft line breaks are
//! display-only. Index only continuations so short rows share the fast path.
use crate::{gfx::text::Fonts, tokens::TextStyle};
use alloc::{string::String, vec::Vec};
use core::ops::Range;

/// Proportional text uses 1/16 px cells. A logical tab has one caret at
/// either end even though the renderer expands it into four spaces.
pub(super) const UNIT: f32 = 1. / 16.;

#[derive(Default)]
struct Prose {
    style: Option<TextStyle>,
    stops: Vec<Vec<u32>>,
    dirty: Option<Range<usize>>,
}

impl Prose {
    fn changed(&mut self, first: usize, old: usize, new: usize) {
        if self.style.is_none() {
            return;
        }
        self.stops
            .splice(first..=old, (first..=new).map(|_| Vec::new()));
        let mut range = first..new + 1;
        if let Some(old_range) = self.dirty.take() {
            range.start = range.start.min(old_range.start);
            if old_range.end > old {
                range.end = range.end.max(old_range.end - old + new);
            }
        }
        self.dirty = Some(range);
    }

    fn measure(&mut self, fonts: &mut Fonts, lines: &[String], range: Range<usize>) {
        let style = self.style.unwrap();
        for l in range {
            let line = &lines[l];
            if line.is_empty() {
                continue;
            }
            let tabs = line.contains('\t');
            let visible;
            let s = if tabs {
                visible = line.replace('\t', "    ");
                visible.as_str()
            } else {
                line
            };
            let xs = fonts.caret_positions(&style, s);
            let steps = &mut self.stops[l];
            steps.clear();
            steps.push(0);
            let mut index = 0;
            for ch in line.chars() {
                index += if ch == '\t' { TAB } else { 1 };
                steps.push(crate::math::round(xs[index] / UNIT) as u32);
            }
        }
    }

    fn positions(&self, l: usize) -> &[u32] {
        self.stops.get(l).map_or(&[], |v| v.as_slice())
    }
}

pub(super) type Pos = (usize, usize);
const TAB: usize = 4;
const TABBED: usize = 1 << (usize::BITS - 1);
fn stats(line: &String) -> usize {
    line.chars().count() | if line.contains('\t') { TABBED } else { 0 }
}

#[derive(Default)]
pub(super) struct Flow {
    sizes: Vec<usize>,
    chars: usize,
    cols: usize,
    extra: Vec<Pos>,
    prose: Prose,
}

impl Flow {
    pub fn new(lines: &[String]) -> Self {
        let sizes: Vec<_> = lines.iter().map(stats).collect();
        let chars = sizes.iter().map(|n| n & !TABBED).sum();
        Self {
            sizes,
            chars,
            ..Self::default()
        }
    }

    pub fn length(&self, l: usize) -> usize {
        self.sizes[l] & !TABBED
    }
    pub fn has_tabs(&self, l: usize) -> bool {
        self.sizes[l] & TABBED != 0
    }
    pub fn count(&self) -> usize {
        self.chars + self.sizes.len().saturating_sub(1)
    }
    pub fn rows(&self) -> usize {
        self.sizes.len() + self.extra.len()
    }

    pub fn byte(&self, line: &str, l: usize, c: usize) -> usize {
        let len = self.length(l);
        if c >= len {
            return line.len();
        }
        if len == line.len() {
            return c;
        }
        if c <= len / 2 {
            line.char_indices().nth(c)
        } else {
            line.char_indices().nth_back(len - c - 1)
        }
        .map_or(line.len(), |(byte, _)| byte)
    }

    pub fn cells(&self, line: &str, l: usize, range: Range<usize>) -> usize {
        let xs = self.prose.positions(l);
        if !xs.is_empty() {
            return (xs[range.end] - xs[range.start]) as usize;
        }
        if !self.has_tabs(l) {
            return range.len();
        }
        let part = &line[self.byte(line, l, range.start)..self.byte(line, l, range.end)];
        range.len() + part.bytes().filter(|c| *c == b'\t').count() * (TAB - 1)
    }

    pub fn hit(&self, line: &str, l: usize, range: Range<usize>, cells: usize) -> usize {
        let xs = self.prose.positions(l);
        if !xs.is_empty() {
            let pos = xs[range.start].saturating_add(cells as u32);
            let span = &xs[range.start..=range.end];
            let k = span.partition_point(|x| *x < pos);
            if k == 0 || k == span.len() {
                return if k == 0 { range.start } else { range.end };
            }
            return range.start + k - usize::from(pos - span[k - 1] < span[k] - pos);
        }
        if !self.has_tabs(l) {
            return (range.start + cells).min(range.end);
        }
        let mut left = cells;
        let part = &line[self.byte(line, l, range.start)..self.byte(line, l, range.end)];
        for (k, ch) in part.chars().enumerate() {
            let n = if ch == '\t' { TAB } else { 1 };
            if left < n {
                return range.start + k + usize::from(left * 2 >= n);
            }
            left -= n;
        }
        range.end
    }

    pub fn row(&self, pos: Pos) -> usize {
        pos.0 + self.extra.partition_point(|x| *x <= pos)
    }

    pub fn segment(&self, row: usize) -> (usize, Range<usize>) {
        let mut lo = 0;
        let mut hi = self.extra.len();
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.extra[mid].0 + mid < row {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let l = row - lo;
        let start = if lo != 0 && self.extra[lo - 1].0 == l {
            self.extra[lo - 1].1
        } else {
            0
        };
        let end = if lo < self.extra.len() && self.extra[lo].0 == l {
            self.extra[lo].1
        } else {
            self.length(l)
        };
        (l, start..end)
    }

    pub fn layout(
        &mut self,
        lines: &[String],
        cols: usize,
        style: Option<TextStyle>,
        fonts: &mut Fonts,
    ) -> bool {
        let changed = self.prose.style != style;
        if changed {
            self.prose = Prose::default();
            self.cols = usize::MAX;
            if style.is_some() {
                self.prose.style = style;
                self.prose.stops.resize_with(lines.len(), Vec::new);
                self.prose.dirty = Some(0..lines.len());
            }
        }
        if let Some(range) = self.prose.dirty.take() {
            self.prose.measure(fonts, lines, range.clone());
            if self.cols == cols {
                self.rewrap(lines, range);
                return false;
            }
        }
        self.configure(lines, cols)
    }

    pub fn configure(&mut self, lines: &[String], cols: usize) -> bool {
        if self.cols == cols {
            return false;
        }
        self.cols = cols;
        self.extra.clear();
        if cols > 0 {
            for (l, line) in lines.iter().enumerate() {
                if self.sizes[l] > cols || self.prose.style.is_some() {
                    Self::wrap(line, l, cols, self.prose.positions(l), &mut self.extra);
                }
            }
        }
        true
    }

    pub fn changed(&mut self, lines: &[String], start: Pos, end: Pos, cur: Pos, tabbed: bool) {
        let l = start.0;
        if end.0 == l && cur.0 == l && !tabbed {
            self.chars = self.chars - end.1 + cur.1;
            self.sizes[l] = self.sizes[l] - end.1 + cur.1;
        } else {
            for n in self
                .sizes
                .splice(l..=end.0, lines[l..=cur.0].iter().map(stats))
            {
                self.chars -= n & !TABBED;
            }
            for k in l..=cur.0 {
                self.chars += self.length(k);
            }
        }
        self.prose.changed(l, end.0, cur.0);
        if self.cols == 0 {
            return;
        }
        let a = self.extra.partition_point(|x| x.0 < l);
        let b = self.extra.partition_point(|x| x.0 <= end.0);
        if end.0 != cur.0 {
            for entry in &mut self.extra[b..] {
                entry.0 = entry.0 - end.0 + cur.0;
            }
        }
        self.extra.drain(a..b);
        if self.prose.style.is_none() {
            self.rewrap(lines, l..cur.0 + 1);
        }
    }

    fn rewrap(&mut self, lines: &[String], range: Range<usize>) {
        let a = self.extra.partition_point(|x| x.0 < range.start);
        let b = self.extra.partition_point(|x| x.0 < range.end);
        let mut added = Vec::new();
        for k in range {
            if self.sizes[k] > self.cols || self.prose.style.is_some() {
                Self::wrap(&lines[k], k, self.cols, self.prose.positions(k), &mut added);
            }
        }
        self.extra.splice(a..b, added);
    }

    fn wrap(line: &str, l: usize, cols: usize, xs: &[u32], extra: &mut Vec<Pos>) {
        let mut last_space = None;
        let mut span = 0;
        for (col, ch) in line.chars().enumerate() {
            let w = if !xs.is_empty() {
                (xs[col + 1] - xs[col]) as usize
            } else if ch == '\t' {
                TAB
            } else {
                1
            };
            if span > 0 && span + w > cols {
                if let Some((after, used)) = last_space.take() {
                    extra.push((l, after));
                    span -= used;
                    if span != 0 && span + w > cols {
                        extra.push((l, col));
                        span = 0;
                    }
                } else {
                    extra.push((l, col));
                    span = 0;
                }
            }
            span += w;
            if ch.is_whitespace() {
                last_space = Some((col + 1, span));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::EditorApp;
    use super::*;
    use crate::system::NullSystem;
    #[test]
    fn proportional_text_uses_font_positions_even_after_splitting_lines() {
        let mut fonts = Fonts::new();
        let style = crate::tokens::text::BODY_LG;
        let mut app = EditorApp::new(None, &mut NullSystem);
        app.insert("Широкие буквы и iiii\nA\tB\nМарс\n\n");
        let d = &mut *app;
        for i in 0..50 {
            let lines = d.lines.len();
            let l = i % lines;
            d.move_to((l, d.line_len(l) / 2), false);
            d.insert(["W", "я", "   x", "\t", "Ж\nabcд\n"][i % 5]);
            if i % 4 == 3 {
                d.undo();
            }
            d.flow.layout(&d.lines, 1800, Some(style), &mut fonts);
            let mut check = Flow::new(&d.lines);
            check.layout(&d.lines, 1800, Some(style), &mut fonts);
            assert_eq!(d.flow.prose.stops, check.prose.stops);
            assert_eq!(d.flow.extra, check.extra);
            for (l, line) in d.lines.iter().enumerate() {
                let len = d.line_len(l);
                for n in 0..=len {
                    let x = d.flow.cells(line, l, 0..n);
                    assert_eq!(d.flow.hit(line, l, 0..len, x), n);
                }
            }
        }
    }

    #[test]
    fn whitespace_tabs_trailing_empty_and_long_words() {
        let lines = alloc::vec!["abc defghij".into(), "я\t🙂".into(), "".into()];
        let mut s = Flow::new(&lines);
        s.configure(&lines, 5);
        assert_eq!(s.extra, [(0, 4), (0, 9), (1, 2)]);
        assert_eq!(s.segment(1), (0, 4..9));
        assert_eq!(s.segment(5), (2, 0..0));
        assert_eq!(s.row((1, 2)), 4);
        assert_eq!(s.cells(&lines[1], 1, 0..2), 5);
        assert_eq!(s.hit(&lines[1], 1, 0..3, 5), 2);
        assert_eq!(s.byte(&lines[1], 1, 2), 3);
    }

    #[test]
    fn incremental_wrap_matches_rebuild_after_range_edits_and_undo() {
        let mut app = EditorApp::new(None, &mut NullSystem);
        app.insert("абвгде ≈≈≈≈\n\nx y test!\t12\nabc1234567890\n");
        let d = &mut *app;
        d.flow.configure(&d.lines, 6);
        for i in 0..240 {
            let rows = d.lines.len();
            let a = i * 3 % rows;
            let b = (i * 7 + 1) % rows;
            d.anchor = Some((a, i * 11 % (1 + d.line_len(a))));
            d.cur = (b, i * 13 % (1 + d.line_len(b)));
            d.insert(["あ\n", "тест 2 3\t", "🙂🙂🙂🙂🙂\n\nab", "ORBITA", "\tX"][i % 5]);
            if i % 3 == 0 {
                d.undo();
            }
            if i % 7 == 0 {
                d.redo();
            }
            let mut check = Flow::new(&d.lines);
            check.configure(&d.lines, 6);
            assert_eq!(d.flow.extra, check.extra);
            assert_eq!(d.flow.sizes, check.sizes);
            assert_eq!(d.flow.count(), d.lines.join("\n").chars().count());
            for k in 0..check.rows() {
                let (l, s) = check.segment(k);
                assert_eq!(check.row((l, s.start)), k);
            }
        }
    }
}
