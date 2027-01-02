//! The private display and clients use the little-endian x86-64 Wayland ABI.
//! The stream may split a header, a string, or a group of requests.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use super::Result;

pub(super) struct Request<'a> {
    pub id: u32,
    pub opcode: u16,
    tail: &'a [u8],
}

impl<'a> Request<'a> {
    pub fn read(input: &'a [u8]) -> Result<Option<(Self, usize)>> {
        let Some(header) = input.get(..8) else {
            return Ok(None);
        };
        let id = u32::from_le_bytes(header[..4].try_into().unwrap());
        let opcode = u16::from_le_bytes(header[4..6].try_into().unwrap());
        let size = u16::from_le_bytes(header[6..].try_into().unwrap()) as usize;
        if size < 8 || size % 4 != 0 || id == 0 {
            return Err("invalid Wayland header");
        }
        Ok(input
            .get(8..size)
            .map(|tail| (Self { id, opcode, tail }, size)))
    }

    pub fn word(&mut self) -> Result<u32> {
        let (value, rest) = self.tail.split_first_chunk::<4>().ok_or("missing word")?;
        self.tail = rest;
        Ok(u32::from_le_bytes(*value))
    }

    #[cfg(all(feature = "source-origin", not(feature = "tools")))]
    pub fn nullable_string(&mut self) -> Result<Option<&'a str>> {
        if self.tail.starts_with(&[0; 4]) {
            self.word()?;
            return Ok(None);
        }
        self.string().map(Some)
    }

    pub fn string(&mut self) -> Result<&'a str> {
        let len = self.word()? as usize;
        if !(1..=4096).contains(&len) || self.tail.len() < len.next_multiple_of(4) {
            return Err("invalid Wayland string length");
        }
        let bytes = &self.tail[..len - 1];
        if self.tail[len - 1] != 0 || bytes.contains(&0) {
            return Err("invalid Wayland string terminator");
        }
        self.tail = &self.tail[len.next_multiple_of(4)..];
        core::str::from_utf8(bytes).map_err(|_| "invalid Wayland string")
    }

    pub fn done(&self) -> Result<()> {
        if self.tail.is_empty() {
            Ok(())
        } else {
            Err("unexpected Wayland arguments")
        }
    }
}

pub(super) enum Arg<'a> {
    Word(u32),
    Text(&'a str),
}

/// Server events have a short, fixed set of fields. No untrusted count
/// participates in extending the send buffer.
pub(super) fn event(out: &mut Vec<u8>, id: u32, opcode: u16, fields: &[Arg<'_>]) -> Result<()> {
    let base = out.len();
    if base >= super::MAX_STREAM {
        return Err("Wayland reply limit");
    }
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(&opcode.to_le_bytes());
    out.extend_from_slice(&[0; 2]);
    for field in fields {
        match field {
            Arg::Word(n) => out.extend_from_slice(&n.to_le_bytes()),
            Arg::Text(text) => {
                let size = text.len() + 1;
                out.extend_from_slice(&(size as u32).to_le_bytes());
                out.extend_from_slice(text.as_bytes());
                out.resize(out.len() + size.next_multiple_of(4) - text.len(), 0);
            }
        }
    }
    let len = u16::try_from(out.len() - base).map_err(|_| "oversized Wayland event")?;
    out[base + 6..base + 8].copy_from_slice(&len.to_le_bytes());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Arg::*, *};

    #[test]
    fn fragments_alignment_and_trailing_data() {
        let mut stream = Vec::new();
        event(&mut stream, 3, 2, &[Word(7), Text("wl_output"), Word(2)]).unwrap();
        for n in 0..stream.len() {
            assert!(Request::read(&stream[..n]).unwrap().is_none());
        }
        let end = stream.len();
        event(&mut stream, 1, 1, &[Word(3)]).unwrap();
        let (mut r, used) = Request::read(&stream).unwrap().unwrap();
        assert_eq!((r.id, r.opcode, used), (3, 2, end));
        assert_eq!(r.word(), Ok(7));
        assert_eq!(r.string(), Ok("wl_output"));
        assert_eq!(r.word(), Ok(2));
        r.done().unwrap();
        let (extra, _) = Request::read(&stream[used..]).unwrap().unwrap();
        assert!(extra.done().is_err());
    }

    #[test]
    fn bad_lengths_and_unterminated_names_fail_closed() {
        for size in [0, 4, 7, 9, 65535u16] {
            let mut h = [0u8; 8];
            h[0] = 1;
            h[6..].copy_from_slice(&size.to_le_bytes());
            assert!(Request::read(&h).is_err());
        }
        let mut s = Vec::new();
        event(&mut s, 2, 1, &[Text("abc")]).unwrap();
        s[15] = 1;
        assert!(Request::read(&s).unwrap().unwrap().0.string().is_err());
        s[8..12].fill(255);
        assert!(Request::read(&s).unwrap().unwrap().0.string().is_err());
    }
}
