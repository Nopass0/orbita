//! Literal, non-overlapping search in logical lines. Positions always refer
//! to the original string, even when the lower-case form has a different size.
use super::{Document, TextEdit, flow::Pos, history::MAX_BYTES};
use alloc::{string::String, vec, vec::Vec};

const LIMIT: usize = 16_384;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Find,
    Replace,
    Line,
}

#[derive(Default)]
pub(super) struct Search {
    pub mode: Option<Mode>,
    pub field: TextEdit,
    pub replacement: TextEdit,
    pub line: TextEdit,
    pub case: bool,
    pub focus: bool,
    pub limited: bool,
    pub hits: Vec<Pos>,
    needle: String,
    length: usize,
    key: Option<(u64, u64, bool)>,
}

impl Search {
    pub fn begin(&mut self, doc: &Document, mode: Mode) {
        self.mode = Some(mode);
        self.focus = true;
        if mode == Mode::Line {
            self.line = TextEdit::new(&alloc::format!("{}", doc.cur.0 + 1));
            self.line.anchor = 0;
        } else {
            if let Ok(text) = doc.selected_text(1024)
                && !text.is_empty()
                && !text.contains(['\t', '\n'])
            {
                self.field.set(&text);
            }
            self.field.cursor = self.field.text.chars().count();
            self.field.anchor = 0;
        }
    }

    pub fn update(&mut self, doc: &Document) -> bool {
        let key = (doc.number, doc.generation, self.case);
        if self.key == Some(key) && self.field.text == self.needle {
            return false;
        }
        self.needle.clone_from(&self.field.text);
        self.key = Some(key);
        self.hits.clear();
        self.limited = false;
        let case = self.case;
        let fold = |ch: char| {
            if case {
                ch
            } else {
                ch.to_lowercase().next().unwrap_or(ch)
            }
        };
        let pattern: Vec<_> = self.needle.chars().map(fold).collect();
        self.length = pattern.len();
        if pattern.is_empty() {
            return true;
        }
        // Prefix fallback keeps repeated-prefix input linear, including a
        // pasted expression close to the clipboard size limit.
        let mut back = vec![0; self.length];
        let advance = |mut n: usize, ch: char, fallback: &[usize]| {
            while n > 0 && pattern[n] != ch {
                n = fallback[n - 1];
            }
            n + usize::from(pattern[n] == ch)
        };
        for i in 1..self.length {
            back[i] = advance(back[i - 1], pattern[i], &back);
        }
        for (l, line) in doc.lines.iter().enumerate() {
            if doc.line_len(l) < self.length {
                continue;
            }
            let mut n = 0;
            for (i, ch) in line.chars().enumerate() {
                n = advance(n, fold(ch), &back);
                if n == self.length {
                    if self.hits.len() == LIMIT {
                        self.limited = true;
                        return true;
                    }
                    self.hits.push((l, i + 1 - self.length));
                    n = 0;
                }
            }
        }
        true
    }

    pub fn ranges(&self, line: usize) -> impl Iterator<Item = core::ops::Range<usize>> + '_ {
        let start = self.hits.partition_point(|p| p.0 < line);
        self.hits[start..]
            .iter()
            .take_while(move |pos| pos.0 == line)
            .map(|&(_, col)| col..col + self.length)
    }

    pub fn current(&self, d: &Document) -> Option<usize> {
        let (a, b) = d.selection()?;
        (b == (a.0, a.1 + self.length))
            .then(|| self.hits.binary_search(&a).ok())
            .flatten()
    }

    pub fn step(&mut self, d: &mut Document, reverse: bool, restart: bool) {
        self.update(d);
        let len = self.hits.len();
        if len == 0 {
            return;
        }
        let i = if restart {
            let pos = d.selection().map_or(d.cur, |s| s.0);
            self.hits.partition_point(|x| *x < pos) % len
        } else if let Some(i) = self.current(d) {
            (i + if reverse { len - 1 } else { 1 }) % len
        } else {
            let k = self.hits.partition_point(|p| *p < d.cur);
            (k + if reverse { len - 1 } else { 0 }) % len
        };
        let (line, col) = self.hits[i];
        d.anchor = Some((line, col));
        d.cur = (line, col + self.length);
        d.reveal_cursor = true;
    }

    pub fn go_to(&self, d: &mut Document) -> bool {
        let Ok(l) = self.line.text.trim().parse::<usize>() else {
            return false;
        };
        if !(1..=d.lines.len()).contains(&l) {
            return false;
        }
        d.move_to((l - 1, 0), false);
        d.reveal_cursor = true;
        true
    }

    pub fn replace_one(&mut self, d: &mut Document) {
        self.update(d);
        if d.read_only {
            return;
        }
        if self.current(d).is_some() {
            d.replace(self.replacement.text.clone());
        }
        self.step(d, false, false);
    }

    // Select only the range that will change. A single Undo must always
    // restore an entire batch, so refuse an oversized operation up front.
    pub fn replace_all(&mut self, d: &mut Document) -> Result<usize, ()> {
        self.update(d);
        let len = self.hits.len();
        if d.read_only || len == 0 {
            return Ok(0);
        }
        if self.limited || self.replacement.text.len().saturating_mul(len) > MAX_BYTES {
            return Err(());
        }
        let (first, from) = self.hits[0];
        let (last, col) = self.hits[len - 1];
        let end = (last, col + self.length);
        let before = (d.anchor, d.cur);
        d.anchor = Some((first, from));
        d.cur = end;
        let result = self.batch(d);
        let Some(text) = result else {
            (d.anchor, d.cur) = before;
            return Err(());
        };
        d.replace(text);
        self.update(d);
        Ok(len)
    }

    fn batch(&self, d: &Document) -> Option<String> {
        let old = d.selected_text(MAX_BYTES).ok()?;
        let mut remaining = MAX_BYTES - old.len();
        let mut result = String::new();
        let (first, from) = self.hits[0];
        for (offset, line) in old.split('\n').enumerate() {
            let mut chars = line.chars();
            let mut start = if offset == 0 { from } else { 0 };
            if offset != 0 {
                remaining = remaining.checked_sub(1)?;
                result.push('\n');
            }
            for hit in self.ranges(first + offset) {
                let part = chars.as_str();
                if hit.start > start {
                    chars.nth(hit.start - start - 1)?;
                }
                let part = &part[..part.len() - chars.as_str().len()];
                remaining = remaining.checked_sub(part.len() + self.replacement.text.len())?;
                result.push_str(part);
                result.push_str(&self.replacement.text);
                chars.nth(self.length - 1)?;
                start = hit.end;
            }
            remaining = remaining.checked_sub(chars.as_str().len())?;
            result.push_str(chars.as_str());
        }
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{apps::editor::EditorApp, system::NullSystem};

    #[test]
    fn unicode_nonoverlap_wraparound_replace_and_single_undo() {
        let mut e = EditorApp::new(None, &mut NullSystem);
        e.insert("Ω🙂 ОРБИТА x орбита\n 🌙\nорБита 123");
        let mut s = Search::default();
        s.field.set("орбита");
        s.step(&mut e, false, false);
        assert_eq!(s.hits, [(0, 3), (0, 12), (2, 0)]);
        assert_eq!(s.current(&e), Some(0));
        s.step(&mut e, true, false);
        assert_eq!(s.current(&e), Some(2));
        s.case = true;
        s.step(&mut e, true, false);
        assert_eq!(s.hits, [(0, 12)]);
        s.case = false;
        s.replacement.set("Y");
        assert_eq!(s.replace_all(&mut e), Ok(3));
        assert_eq!(e.lines.join("\n"), "Ω🙂 Y x Y\n 🌙\nY 123");
        e.undo();
        assert_eq!(e.lines.join("\n"), "Ω🙂 ОРБИТА x орбита\n 🌙\nорБита 123");
        s.replacement.set("");
        s.step(&mut e, false, true);
        s.replace_one(&mut e);
        assert_eq!(s.hits.len(), 2);
        assert_eq!(s.current(&e), Some(0));
    }

    #[test]
    fn cached_per_tab_and_replacement_is_atomic_at_history_budget() {
        let mut e = EditorApp::new(None, &mut NullSystem);
        e.insert("aaa aaa");
        let mut s = Search::default();
        s.field.set("aa");
        assert!(s.update(&e));
        assert!(!s.update(&e));
        assert_eq!(s.hits, [(0, 0), (0, 4)]);
        e.open_tab(None, &mut NullSystem);
        e.insert("aa");
        assert!(s.update(&e));
        assert_eq!(s.hits, [(0, 0)]);
        s.replacement.set(&"B".repeat(MAX_BYTES));
        let old = (e.cur, e.anchor);
        assert_eq!(s.replace_all(&mut e), Err(()));
        assert_eq!(old, (e.cur, e.anchor));
        assert_eq!(e.lines[0], "aa");
        e.insert(&"a".repeat(LIMIT * 2));
        s.replacement.set("b");
        assert_eq!(s.replace_all(&mut e), Err(()));
        assert!(s.limited);
    }
}
