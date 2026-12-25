//! Reflow the output only on a write or a width change. UTF-8 offsets
//! point into the original lines, so reflow doesn't duplicate the log.
use super::{Line, Scrollback, Tone, prompt};
use alloc::{string::String, vec::Vec};

#[derive(Clone, Copy, Debug)]
pub(super) struct Row {
    pub line: usize,
    pub start: usize,
    pub end: usize,
    bytes: (usize, usize),
}

#[derive(Default)]
pub(super) struct Columns {
    key: Option<(u64, usize)>,
    pub rows: Vec<Row>,
    prompts: Vec<(String, usize)>,
}

impl Columns {
    pub fn reflow(&mut self, lines: &Scrollback, width: usize) {
        let key = Some((lines.1, width));
        if self.key == key {
            return;
        }
        self.key = key;
        self.rows.clear();
        self.prompts.clear();
        for (line, source) in lines.iter().enumerate() {
            let p = if source.tone == Tone::Prompt {
                prompt(&source.cwd)
            } else {
                String::new()
            };
            let len = p.chars().count();
            self.prompts.push((p, len));
            let mut start = 0;
            let mut from = 0;
            let mut end = len;
            while end >= start + width {
                self.rows.push(Row {
                    line,
                    start,
                    end: start + width,
                    bytes: (0, 0),
                });
                start += width;
            }
            // byte offset 'to' is emitted only at a character boundary.
            for (at, c) in source.text.char_indices() {
                end += 1;
                if end == start + width {
                    let to = at + c.len_utf8();
                    self.rows.push(Row {
                        line,
                        start,
                        end,
                        bytes: (from, to),
                    });
                    from = to;
                    start = end;
                }
            }
            if start != end || end == 0 {
                self.rows.push(Row {
                    line,
                    start,
                    end,
                    bytes: (from, source.text.len()),
                });
            }
        }
    }

    pub fn row_number(&self, (line, col): (usize, usize)) -> usize {
        self.rows
            .partition_point(|r| (r.line, r.start) <= (line, col))
            .saturating_sub(1)
    }

    pub fn prompt(&self, i: usize) -> (&str, usize) {
        let (text, len) = &self.prompts[i];
        (text, *len)
    }

    pub fn text<'a>(&self, row: Row, lines: &'a [Line]) -> &'a str {
        &lines[row.line].text[row.bytes.0..row.bytes.1]
    }
}

/// Words include paths and the punctuation used in host names and package
/// versions. Adjacent whitespace can be selected separately.
pub(super) fn word(text: &str, at: usize) -> (usize, usize) {
    let group = |c: char| {
        if c.is_whitespace() {
            0
        } else if c.is_alphanumeric() || "_./:@-~".contains(c) {
            1
        } else {
            2
        }
    };
    let target = at.min(text.chars().count().saturating_sub(1));
    let mut start = 0;
    let mut prev = None;
    let mut count = 0;
    for (i, c) in text.chars().enumerate() {
        let k = group(c);
        if prev != Some(k) {
            if i > target {
                return (start, i);
            }
            start = i;
            prev = Some(k);
        }
        count = i + 1;
    }
    (start, count)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_utf8_boundaries_survive_prompt_wrap_and_mutations() {
        let mut data = Scrollback::default();
        data.push(Line {
            cwd: "/home/user/Я Ω".into(),
            text: "π=3.14".into(),
            tone: Tone::Prompt,
        });
        data.push(Line {
            cwd: String::new(),
            text: "".into(),
            tone: Tone::Dim,
        });
        let mut layout = Columns::default();
        for width in 1..42 {
            layout.reflow(&data, width);
            let first: String = layout.rows.iter().map(|r| layout.text(*r, &data)).collect();
            assert_eq!(first, data[0].text);
            let total = layout.prompt(0).1 + first.chars().count();
            assert_eq!(layout.rows.len(), total.div_ceil(width) + 1);
            assert_eq!(layout.row_number((0, total - 1)), (total - 1) / width);
            data[0].text.push('ё');
        }
        layout.reflow(&data, 41);
        assert_eq!(
            layout.rows[layout.rows.len() - 2].end,
            layout.prompt(0).1 + data[0].text.chars().count()
        );
        assert_eq!(word("cd ~/Путь-v1.4 &&", 8), (3, 14));
        assert_eq!(word("", 1), (0, 0));
    }
}
