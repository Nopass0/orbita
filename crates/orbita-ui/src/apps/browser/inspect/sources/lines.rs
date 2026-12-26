//! One byte offset per 32 lines, including files made entirely of newlines.
//! Drawing a viewport starts from its nearest slab, never from line one.
use alloc::{sync::Arc, vec::Vec};

const SLAB: usize = 32;

fn next(text: &str) -> (&str, Option<&str>) {
    let Some(pos) = text.find(['\n', '\r', '\u{2028}', '\u{2029}']) else {
        return (text, None);
    };
    let rest = &text[pos..];
    let bytes = if rest.starts_with("\r\n") {
        2
    } else if rest.as_bytes()[0].is_ascii() {
        1
    } else {
        3
    };
    (&text[..pos], Some(&rest[bytes..]))
}

#[derive(Default)]
pub(super) struct Lines {
    text: Arc<str>,
    offsets: Vec<u32>,
    pub len: usize,
}

impl Lines {
    pub fn index(text: Arc<str>) -> Self {
        let mut offsets = Vec::new();
        let mut len = 0usize;
        let mut tail = Some(text.as_ref());
        while let Some(rest) = tail {
            if len.is_multiple_of(SLAB) {
                offsets.push((text.len() - rest.len()) as u32);
            }
            len += 1;
            tail = next(rest).1;
        }
        Self { text, offsets, len }
    }

    pub fn from(&self, index: usize) -> impl Iterator<Item = &str> {
        let mut tail = self
            .offsets
            .get(index / SLAB)
            .map(|i| &self.text[*i as usize..]);
        core::iter::from_fn(move || {
            let (line, rest) = next(tail?);
            tail = rest;
            Some(line)
        })
        .skip(index % SLAB)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_script_line_numbers_follow_ecmascript_and_bound_index_memory() {
        let raw = "first\r\nдва\r3\u{2028}4\u{2029}\n";
        let lines = Lines::index(Arc::from(raw));
        assert!(lines.from(0).eq(["first", "два", "3", "4", "", ""]));
        assert!(lines.from(2).eq(["3", "4", "", ""]));
        let lines = Lines::index(Arc::from("\n".repeat(1024) + "end"));
        assert_eq!(lines.len, 1025);
        assert_eq!(lines.offsets.len(), 33);
        assert!(lines.from(1022).eq(["", "", "end"]));
        assert_eq!(lines.from(1025).next(), None);
    }
}
