//! Decode text carried by incremental terminal reads.

/// A bounded UTF-8 decoder. Incomplete characters survive read boundaries;
/// malformed bytes produce visible replacement characters, not lost text.
#[derive(Default)]
pub struct Decoder {
    pending: [u8; 4],
    len: usize,
}

impl Decoder {
    /// Pass through decoded characters from this read.
    /// `bytes` can end mid-codepoint; `emit` is called only for complete
    /// characters or known malformed input. The decoder allocates nothing.
    pub fn push(&mut self, bytes: &[u8], mut emit: impl FnMut(char)) {
        for byte in bytes.iter().copied() {
            self.pending[self.len] = byte;
            self.len += 1;
            self.consume(&mut emit);
        }
    }

    /// Finish one stream at EOF, replacing an incomplete trailing character.
    /// A second call emits nothing.
    pub fn finish(&mut self, mut emit: impl FnMut(char)) {
        if self.len != 0 {
            self.len = 0;
            emit(char::REPLACEMENT_CHARACTER);
        }
    }

    /// Emit valid prefixes, drop known bad sequences and retain only a suffix
    /// that could be completed by a later read.
    fn consume(&mut self, emit: &mut impl FnMut(char)) {
        while self.len != 0 {
            let buffer = &self.pending[..self.len];
            match core::str::from_utf8(buffer) {
                Ok(text) => {
                    text.chars().for_each(&mut *emit);
                    self.len = 0;
                }
                Err(error) => {
                    let valid = error.valid_up_to();
                    let prefix = core::str::from_utf8(&buffer[..valid]).expect("validated prefix");
                    prefix.chars().for_each(&mut *emit);
                    if let Some(bad) = error.error_len() {
                        emit(char::REPLACEMENT_CHARACTER);
                        self.discard(valid + bad);
                    } else {
                        self.discard(valid);
                        break;
                    }
                }
            }
        }
    }

    /// Remove a consumed prefix from the current four-byte staging array.
    fn discard(&mut self, count: usize) {
        self.pending.copy_within(count..self.len, 0);
        self.len -= count;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_chunk_sizes_match_host_lossy_decoding() {
        for bytes in [
            &b"plain"[..],
            "Строка 🧪¹".as_bytes(),
            &b"\xf0\x9f\x8f\xbf\xe2\x82X\xc0\xaf\xf0\x9f"[..],
            &b"\xff\x80\xee\x83\xbf\xed\xa0\x80"[..],
        ] {
            for size in 1..=bytes.len() {
                let mut state = Decoder::default();
                let mut output = String::new();
                for part in bytes.chunks(size) {
                    state.push(part, |c| output.push(c));
                }
                state.finish(|c| output.push(c));
                state.finish(|_| panic!("double EOF output"));
                assert_eq!(output, String::from_utf8_lossy(bytes));
            }
        }
    }
}
