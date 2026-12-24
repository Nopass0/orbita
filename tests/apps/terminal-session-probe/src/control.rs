//! Discard a small set of terminal framing controls from plain-text previews.
//!
//! This is intentionally not a terminal emulator. There are no effects on
//! the host, cursor, color, clipboard, window title or terminal settings.

use crate::output::Decoder;

#[derive(Clone, Copy, Default)]
enum State {
    #[default]
    Text,
    Escape,
    Csi,
    String { osc: bool, escaped: bool },
}

/// UTF-8 stream decoder with constant-space filtering for 7-bit CSI and
/// OSC/DCS/SOS/PM/APC strings. Ordinary display text can cross reads.
#[derive(Default)]
pub(crate) struct TextFilter {
    state: State,
    decoder: Decoder,
}

impl TextFilter {
    /// Filter and decode a chunk. CSI final bytes end the command. Strings
    /// end at ST, or BEL for OSC. CR/LF and CAN/SUB recover from broken controls.
    pub(crate) fn push(&mut self, bytes: &[u8], mut emit: impl FnMut(char)) {
        for &byte in bytes {
            match self.state {
                State::Text => self.text(byte, &mut emit),
                State::Escape => match byte {
                    b'[' => self.state = State::Csi,
                    b']' | b'P' | b'X' | b'^' | b'_' => {
                        self.state = State::String { osc: byte == b']', escaped: false };
                    }
                    _ => self.text(byte, &mut emit),
                },
                State::Csi => match byte {
                    0x40..=0x7e | 0x18 | 0x1a => self.state = State::Text,
                    b'\r' | b'\n' | 0x1b => self.text(byte, &mut emit),
                    _ => {} // Payload is never buffered or passed to the host.
                },
                State::String { osc, escaped } => match byte {
                    b'\\' if escaped => self.state = State::Text,
                    0x07 if osc => self.state = State::Text,
                    0x18 | 0x1a => self.state = State::Text,
                    b'\r' | b'\n' => self.text(byte, &mut emit),
                    other => self.state = State::String { osc, escaped: other == 0x1b },
                },
            }
        }
    }

    /// Flush partial UTF-8 and discard an unfinished control at EOF.
    pub(crate) fn finish(&mut self, emit: impl FnMut(char)) {
        self.state = State::Text;
        self.decoder.finish(emit);
    }

    fn text(&mut self, byte: u8, emit: &mut impl FnMut(char)) {
        if byte == 0x1b {
            self.decoder.finish(emit);
            self.state = State::Escape;
        } else {
            self.state = State::Text;
            self.decoder.push(core::slice::from_ref(&byte), emit);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(bytes: &[u8], step: usize) -> String {
        let mut filter = TextFilter::default();
        let mut result = String::new();
        for chunk in bytes.chunks(step) {
            filter.push(chunk, |c| result.push(c));
        }
        filter.finish(|c| result.push(c));
        result
    }

    #[test]
    fn fragmented_sequences_and_unicode_do_not_leak_control_payloads() {
        let bytes = "Готово\x1b[38;5;16m🧪\x1b[0m\x1b]0;title\x07\x1bPlong\x07value\x1b\\\nnext".as_bytes();
        for split in 1..=bytes.len() {
            assert_eq!(decode(bytes, split), "Готово🧪\nnext", "{split}");
        }
    }

    #[test]
    fn broken_controls_cannot_buffer_or_swallow_later_lines() {
        let mut bytes = b"a\x1b]".to_vec();
        bytes.extend(core::iter::repeat_n(b'S', 65536));
        bytes.extend_from_slice(b"\nnext\x1b[1\x18!\x1b]unfinished");
        assert_eq!(decode(&bytes, 17), "a\nnext!");
    }

    #[test]
    fn escaping_between_utf8_fragments_does_not_join_codepoints() {
        assert_eq!(decode(b"\xe2\x1b[0m\x82\xac\x1bz", 1), "\u{fffd}\u{fffd}\u{fffd}z");
    }

    #[test]
    fn cancelling_or_finishing_a_control_allows_the_next_stream_to_start_cleanly() {
        let first = b"A\x1b]ignored\x1aB\x1bPdiscarded\x18C\x1b[31\x1b]unfinished";
        for size in 1..=first.len() {
            let mut f = TextFilter::default();
            let mut result = String::new();
            for chunk in first.chunks(size) {
                f.push(chunk, |c| result.push(c));
            }
            f.finish(|c| result.push(c));
            f.finish(|_| panic!("double finish"));
            f.push("🧪".as_bytes(), |c| result.push(c));
            assert_eq!(result, "ABC🧪", "{size}");
        }
    }

}
