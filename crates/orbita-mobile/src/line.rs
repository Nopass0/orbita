//! Incremental text protocol decoder. A truncated or overlong line never
//! turns its suffix into an unsolicited event.

pub(crate) struct Lines {
    bytes: [u8; 256],
    len: usize,
    invalid: bool,
}
impl Default for Lines {
    fn default() -> Self {
        Self {
            bytes: [0; 256],
            len: 0,
            invalid: false,
        }
    }
}

impl Lines {
    pub fn feed(&mut self, b: u8) -> Option<&str> {
        if matches!(b, b'\r' | b'\n') {
            let len = core::mem::take(&mut self.len);
            if core::mem::take(&mut self.invalid) || len == 0 {
                return None;
            }
            return core::str::from_utf8(&self.bytes[..len])
                .ok()
                .map(str::trim)
                .filter(|l| !l.is_empty());
        }
        if self.len == self.bytes.len() || (b.is_ascii_control() && b != b'\t') {
            self.invalid = true;
        } else {
            self.bytes[self.len] = b;
            self.len += 1;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn discards_entire_malformed_lines_and_handles_partial_utf8() {
        let mut l = Lines::default();
        for b in [b'a'; 257].into_iter().chain(*b"RING\r\nA\0RING\n\xffOK\r") {
            assert_eq!(l.feed(b), None);
        }
        for &b in " +COPS: 0,0,\"Сеть\",7 ".as_bytes() {
            assert_eq!(l.feed(b), None)
        }
        assert_eq!(l.feed(b'\r'), Some("+COPS: 0,0,\"Сеть\",7"));
        assert_eq!(l.feed(b'\n'), None);
    }
}
