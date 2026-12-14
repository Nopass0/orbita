//! Bounded plain-text scrollback. This is not an ANSI/VT interpreter.

use crate::control::TextFilter;
use std::collections::VecDeque;

const HARD_LINES: usize = 4096;
const HARD_LINE_BYTES: usize = 4096;

/// A live line and an independently bounded queue of completed lines.
///
/// Each row keeps Unicode scalar values, not layout cells or graphemes.
/// CRLF produces one line break; a standalone CR returns the cursor to the
/// start for simple progress messages. This model stores no clipboard data.
///
/// ```
/// use terminal_session_probe::scrollback::Scrollback;
/// let mut scrollback = Scrollback::new(2, 256).unwrap();
/// scrollback.push(b"setup\r\nready");
/// assert_eq!(scrollback.lines().collect::<Vec<_>>(), ["setup"]);
/// assert_eq!(scrollback.current().collect::<String>(), "ready");
/// ```
pub struct Scrollback {
    closed: VecDeque<String>,
    current: Vec<char>,
    byte_len: usize,
    at: usize,
    lines_cap: usize,
    line_bytes_cap: usize,
    filter: TextFilter,
}

impl Scrollback {
    /// Create scrollback with at most `lines` closed rows of `bytes` UTF-8
    /// bytes each, plus the current row. Zero and values over 4096 are invalid.
    pub fn new(lines: usize, bytes: usize) -> Option<Self> {
        if !(1..=HARD_LINES).contains(&lines) || !(1..=HARD_LINE_BYTES).contains(&bytes) {
            return None;
        }
        Some(Self {
            closed: VecDeque::new(),
            current: Vec::new(),
            byte_len: 0,
            at: 0,
            lines_cap: lines,
            line_bytes_cap: bytes,
            filter: TextFilter::default(),
        })
    }

    /// Feed one arbitrary byte chunk; preserve incomplete UTF-8 for the next.
    /// Strips supported 7-bit CSI and control strings without interpreting
    /// their payload. Plain LF, CR, BS and HT retain their normal meaning.
    pub fn push(&mut self, bytes: &[u8]) {
        let mut filter = core::mem::take(&mut self.filter);
        filter.push(bytes, |c| self.character(c));
        self.filter = filter;
    }

    /// Flush any partial UTF-8 at end of stream without committing the live row.
    pub fn finish(&mut self) {
        let mut filter = core::mem::take(&mut self.filter);
        filter.finish(|c| self.character(c));
    }

    /// Borrow completed rows from oldest to newest.
    pub fn lines(&self) -> impl DoubleEndedIterator<Item = &str> + ExactSizeIterator {
        self.closed.iter().map(String::as_str)
    }

    /// Copy-free traversal of the current row's Unicode scalar values.
    pub fn current(&self) -> impl Iterator<Item = char> + ExactSizeIterator + '_ {
        self.current.iter().copied()
    }

    /// Change the live row in response to a decoded character.
    fn character(&mut self, c: char) {
        match c {
            '\n' => self.newline(),
            '\r' => self.at = 0,
            '\u{8}' => self.at = self.at.saturating_sub(1),
            '\t' => self.tab(),
            _ if !c.is_control() => self.put(c),
            _ => {}
        }
    }

    /// Advance to the next eight-scalar stop without overwriting existing text.
    /// Only extend the live row when the stop is beyond its end and fits.
    fn tab(&mut self) {
        let target = self.at + (8 - self.at % 8);
        self.at = target.min(self.current.len());
        while self.at < target && self.byte_len < self.line_bytes_cap {
            self.put(' ');
        }
    }

    /// Insert or overwrite one codepoint without going beyond the byte cap.
    fn put(&mut self, c: char) {
        let replaced = self.current.get(self.at).map_or(0, |old| old.len_utf8());
        let bytes = self.byte_len - replaced + c.len_utf8();
        if bytes > self.line_bytes_cap {
            return;
        }
        if self.at == self.current.len() {
            self.current.push(c);
        } else {
            self.current[self.at] = c;
        }
        self.byte_len = bytes;
        self.at += 1;
    }

    /// Close one row and evict the single oldest row when the queue is full.
    fn newline(&mut self) {
        if self.closed.len() == self.lines_cap {
            self.closed.pop_front();
        }
        self.closed.push_back(self.current.iter().collect());
        self.current.clear();
        self.byte_len = 0;
        self.at = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunked_utf8_crlf_and_progress_do_not_drop_previous_rows() {
        let mut s = Scrollback::new(5, 100).unwrap();
        for b in "Начало\r\n1%\r9%\n🧪 done".as_bytes().chunks(2) {
            s.push(b);
        }
        assert_eq!(s.lines().collect::<Vec<_>>(), ["Начало", "9%"]);
        assert_eq!(s.current().collect::<String>(), "🧪 done");
    }

    #[test]
    fn bounds_preserve_utf8_and_evict_oldest_rows() {
        assert!(Scrollback::new(4097, 4).is_none());
        let mut s = Scrollback::new(2, 4).unwrap();
        s.push("old\n🧪A\nёж🧪\n".as_bytes());
        assert_eq!(s.lines().collect::<Vec<_>>(), ["🧪", "ёж"]);
    }

    #[test]
    fn little_cursor_operations_can_overwrite_but_not_leak_control_bytes() {
        let mut s = Scrollback::new(4, 32).unwrap();
        s.push(b"abc\x08!\0\tX");
        assert_eq!(s.current().collect::<String>(), "ab!     X");
    }

    #[test]
    fn horizontal_tab_after_cr_preserves_the_text_it_passes() {
        let input = "abcдefghij\r\tZ\nlive".as_bytes();
        for split in 0..=input.len() {
            let mut s = Scrollback::new(2, 32).unwrap();
            s.push(&input[..split]);
            s.push(&input[split..]);
            assert_eq!(s.lines().collect::<Vec<_>>(), ["abcдefghZj"], "{split}");
            assert_eq!(s.current().collect::<String>(), "live", "{split}");
        }
    }

    #[test]
    fn horizontal_tab_never_fills_or_erases_past_the_byte_cap() {
        let mut s = Scrollback::new(1, 6).unwrap();
        s.push("ёжx\r\tZ".as_bytes());
        assert_eq!(s.current().collect::<String>(), "ёжx ");
        assert_eq!(s.current().map(char::len_utf8).sum::<usize>(), 6);
        s.push(b"\x08X");
        assert_eq!(s.current().collect::<String>(), "ёжxX");
    }

    #[test]
    fn an_overwide_overwrite_neither_advances_the_cursor_nor_changes_history() {
        let input = "old\nёж\nABCD\r🧪Z\x08Y\n🧪".as_bytes();
        // Neither the byte cap nor control handling depends on a read boundary.
        for split in 0..=input.len() {
            let mut s = Scrollback::new(2, 4).unwrap();
            s.push(&input[..split]);
            s.push(&input[split..]);
            s.finish();
            assert_eq!(s.lines().collect::<Vec<_>>(), ["ёж", "YBCD"], "{split}");
            assert_eq!(s.current().collect::<String>(), "🧪", "{split}");
        }
    }

    #[test]
    fn eof_partial_utf8_is_flushed_once_and_does_not_commit_a_row() {
        let mut s = Scrollback::new(1, 4).unwrap();
        s.push(b"old\nA\xf0\x9f");
        s.finish();
        s.finish();
        assert_eq!(s.lines().collect::<Vec<_>>(), ["old"]);
        assert_eq!(s.current().collect::<String>(), "A\u{fffd}");
    }

    #[test]
    fn replacing_a_multibyte_scalar_releases_capacity_in_the_same_row() {
        let input = "🧪x\rABёжZ\nnext".as_bytes();
        for step in 1..=input.len() {
            let mut s = Scrollback::new(2, 6).unwrap();
            for bytes in input.chunks(step) {
                s.push(bytes);
            }
            assert_eq!(s.lines().collect::<Vec<_>>(), ["ABёж"], "{step}");
            assert_eq!(s.current().collect::<String>(), "next", "{step}");
        }
    }

    #[test]
    fn hard_limits_are_inclusive_and_keep_the_newest_complete_rows() {
        assert!(Scrollback::new(0, 1).is_none());
        assert!(Scrollback::new(1, 0).is_none());
        assert!(Scrollback::new(HARD_LINES + 1, 1).is_none());
        assert!(Scrollback::new(1, HARD_LINE_BYTES + 1).is_none());
        let mut s = Scrollback::new(HARD_LINES, HARD_LINE_BYTES).unwrap();
        for i in 0..HARD_LINES + 3 {
            s.push(format!("{i}\n").as_bytes());
        }
        assert_eq!(s.lines().len(), HARD_LINES);
        assert_eq!(s.lines().next(), Some("3"));
        assert_eq!(s.lines().next_back(), Some((HARD_LINES + 2).to_string().as_str()));

        for _ in 0..HARD_LINE_BYTES / '🧪'.len_utf8() {
            s.push("🧪".as_bytes());
        }
        s.push(b"x");
        assert_eq!(s.current().map(char::len_utf8).sum::<usize>(), HARD_LINE_BYTES);
        assert!(s.current().all(|c| c == '🧪'));
        assert_eq!(s.lines().len(), HARD_LINES);
    }

}
