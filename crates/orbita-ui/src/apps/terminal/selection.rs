//! Unicode character positions and clipboard extraction for terminal scrollback.

use alloc::string::String;
use crate::clipboard::MAX_TEXT_BYTES;
use super::{Line, Tone, prompt};

pub(super) type Position = (usize, usize);

/// Inclusive anchor and exclusive end, independent of visual wrapping.
#[derive(Clone, Copy)]
pub(super) struct OutputSelection {
    pub(super) anchor: Position,
    pub(super) cursor: Position,
}

impl OutputSelection {
    /// Returns ordered logical endpoints for a nonempty selection.
    pub(super) fn range(self) -> Option<(Position, Position)> {
        (self.anchor != self.cursor).then(|| (self.anchor.min(self.cursor), self.anchor.max(self.cursor)))
    }

    /// Intersects the selection with a visual row's character range.
    pub(super) fn row(self, line: usize, start: usize, end: usize) -> Option<(usize, usize)> {
        let (a, b) = self.range()?;
        if line < a.0 || line > b.0 {
            return None;
        }
        let lo = if line == a.0 { start.max(a.1) } else { start };
        let hi = if line == b.0 { end.min(b.1) } else { end };
        (lo < hi).then_some((lo, hi))
    }

    /// Copies the selected displayed characters, preserving logical line
    /// breaks. Rejects rather than truncates beyond the clipboard limit.
    pub(super) fn text(self, lines: &[Line]) -> Option<String> {
        let (a, b) = self.range()?;
        let mut out = String::new();
        for (index, line) in lines.get(a.0..=b.0)?.iter().enumerate() {
            let row = a.0 + index;
            let prefix = if line.tone == Tone::Prompt { prompt(&line.cwd) } else { String::new() };
            let start = if row == a.0 { a.1 } else { 0 };
            let limit = if row == b.0 { b.1.saturating_sub(start) } else { usize::MAX };
            if row != a.0 {
                if out.len() == MAX_TEXT_BYTES {
                    return None;
                }
                out.push('\n');
            }
            for c in prefix.chars().chain(line.text.chars()).skip(start).take(limit) {
                if out.len() + c.len_utf8() > MAX_TEXT_BYTES {
                    return None;
                }
                out.push(c);
            }
        }
        Some(out)
    }
}

/// Maps a wrapped row and rounded visual column to the editable text.
/// The prompt is excluded and mouse positions past the end clamp safely.
pub(super) fn input_column(row: usize, col: usize, cols: usize, prefix: usize, len: usize) -> usize {
    row.saturating_mul(cols).saturating_add(col.min(cols))
        .saturating_sub(prefix).min(len)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reverse_selection_copies_unicode_and_logical_line_break() {
        let lines = [
            Line { text: "ноль".into(), tone: Tone::Normal, cwd: String::new() },
            Line { text: "строка".into(), tone: Tone::Normal, cwd: String::new() },
        ];
        let s = OutputSelection { anchor: (1, 3), cursor: (0, 1) };
        assert_eq!(s.row(0, 0, 2), Some((1, 2)));
        assert_eq!(s.row(0, 2, 4), Some((2, 4)));
        assert_eq!(s.text(&lines).as_deref(), Some("оль\nстр"));
    }

    #[test]
    fn clipboard_rejects_oversized_selection_and_hit_test_excludes_prompt() {
        let line = Line { text: "я".repeat(MAX_TEXT_BYTES), tone: Tone::Normal, cwd: String::new() };
        assert_eq!(OutputSelection { anchor: (0, 0), cursor: (0, MAX_TEXT_BYTES) }.text(&[line]), None);
        assert_eq!(input_column(0, 2, 10, 5, 12), 0);
        assert_eq!(input_column(1, 4, 10, 5, 12), 9);
        assert_eq!(input_column(3, 7, 10, 5, 12), 12);
    }
}
