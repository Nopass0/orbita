//! A bounded, byte-at-a-time line editor for the local serial console.
//! Never execute a partial command after a UART overrun or line overflow.
use alloc::{string::String, vec::Vec};

const MAX_LINE: usize = 1024;

/// One action for the terminal to render or dispatch.
#[derive(Debug, Eq, PartialEq)]
pub enum Action {
    /// No output or action this time.
    None,
    /// Echo one byte back to the operator.
    Echo(u8),
    /// Erase the previous code point.
    Erase,
    /// Control-C cancelled the current input.
    Cancel,
    /// Discard invalid, overlong, or incomplete input.
    Discard,
    /// Execute a complete, UTF-8 validated command.
    Submit(String),
}

/// Serial line state retained between network service rounds.
#[derive(Default)]
pub struct SerialInput {
    bytes: Vec<u8>,
    discard: bool,
    last_cr: bool,
}

impl SerialInput {
    /// Accept a byte or a UART data-loss indication. CRLF is one delimiter.
    pub fn push(&mut self, byte: Option<u8>) -> Action {
        let Some(byte) = byte else {
            self.discard = true;
            self.last_cr = false;
            return Action::None;
        };
        let crlf = self.last_cr && byte == b'\n';
        self.last_cr = byte == b'\r';
        match byte {
            3 => {
                self.discard = false;
                self.bytes.clear();
                Action::Cancel
            }
            b'\n' if crlf => Action::None,
            b'\r' | b'\n' => {
                let bytes = core::mem::take(&mut self.bytes);
                if core::mem::take(&mut self.discard) {
                    Action::Discard
                } else {
                    String::from_utf8(bytes).map_or(Action::Discard, Action::Submit)
                }
            }
            _ if self.discard => Action::None,
            8 | 127 => {
                if self.bytes.is_empty() {
                    return Action::None;
                }
                while self.bytes.pop().is_some_and(|b| b & 0xc0 == 0x80) {}
                Action::Erase
            }
            _ if self.bytes.len() >= MAX_LINE || (byte < 32 && byte != b'\t') => {
                self.discard = true;
                Action::None
            }
            _ => {
                self.bytes.push(byte);
                Action::Echo(byte)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_erase_and_crlf() {
        let mut input = SerialInput::default();
        for b in "echo мир!".bytes() {
            assert_eq!(input.push(Some(b)), Action::Echo(b));
        }
        assert_eq!(input.push(Some(8)), Action::Erase);
        assert_eq!(input.push(Some(127)), Action::Erase);
        assert_eq!(
            input.push(Some(13)),
            Action::Submit(String::from("echo ми"))
        );
        assert_eq!(input.push(Some(10)), Action::None);
        assert_eq!(input.push(Some(8)), Action::None);
    }

    #[test]
    fn never_submit_a_damaged_prefix_or_suffix() {
        let mut input = SerialInput::default();
        for b in [None, Some(0xff), Some(0x1b)] {
            input.push(Some(b'a'));
            input.push(b);
            input.push(Some(b'b'));
            assert_eq!(input.push(Some(10)), Action::Discard);
        }
        for _ in 0..=MAX_LINE {
            input.push(Some(b'a'));
        }
        assert_eq!(input.push(Some(10)), Action::Discard);
        input.push(None);
        assert_eq!(input.push(Some(3)), Action::Cancel);
        input.push(Some(b'c'));
        assert_eq!(input.push(Some(10)), Action::Submit(String::from("c")));
    }
}
