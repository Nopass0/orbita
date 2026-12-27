//! Bounded D-Bus v1 little-endian wire format for the x86-64 guest.
//! No forwarding of descriptors, peer-supplied sender names or blobs.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use super::Result;

pub(super) const MAX_WIRE: usize = 512 << 10;
const MAX_HEADER: usize = 4096;

/// Read a complete record or request more stream bytes. Reject oversized
/// records as soon as the fixed header is available.
pub(super) fn length(buf: &[u8]) -> Result<Option<usize>> {
    if buf.len() < 16 {
        return Ok(None);
    }
    if buf[0] != b'l' || !(1..=4).contains(&buf[1]) || buf[3] != 1 {
        return Err(());
    }
    let header = word(&buf[12..]) as usize;
    let body = word(&buf[4..]) as usize;
    if header > MAX_HEADER || body > MAX_WIRE - (16 + header).next_multiple_of(8) {
        return Err(());
    }
    let end = (16 + header).next_multiple_of(8) + body;
    Ok((buf.len() >= end).then_some(end))
}

fn word(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes[..4].try_into().unwrap())
}

#[derive(Default)]
pub(super) struct Message<'a> {
    pub(super) path: &'a str,
    pub(super) interface: &'a str,
    pub(super) member: &'a str,
    pub(super) dest: &'a str,
    pub(super) signature: &'a str,
    pub(super) serial: u32,
    pub(super) reply: u32,
    pub(super) body: &'a [u8],
    pub(super) kind: u8,
    pub(super) silent: bool,
}

impl<'a> Message<'a> {
    pub(super) fn parse(buf: &'a [u8]) -> Result<Self> {
        if length(buf)? != Some(buf.len()) {
            return Err(());
        }
        let end = 16 + word(&buf[12..]) as usize;
        let mut message = Self {
            serial: word(&buf[8..]),
            kind: buf[1],
            silent: buf[2] & 1 != 0,
            body: &buf[end.next_multiple_of(8)..],
            ..Default::default()
        };
        if message.serial == 0 || buf[end..end.next_multiple_of(8)].iter().any(|&b| b != 0) {
            return Err(());
        }
        let mut fields = Reader::new(&buf[16..end]);
        let mut seen = 0_u16;
        while !fields.done() {
            fields.align(8)?;
            let tag = fields.take(1)?[0];
            if !(1..=9).contains(&tag) || seen & (1 << tag) != 0 {
                return Err(());
            }
            seen |= 1 << tag;
            match (tag, fields.signature()?) {
                (1, "o") => message.path = fields.string()?,
                (2, "s") => message.interface = fields.string()?,
                (3, "s") => message.member = fields.string()?,
                (4 | 7, "s") => {
                    fields.string()?;
                }
                (5, "u") => message.reply = fields.u32()?,
                (6, "s") => message.dest = fields.string()?,
                (8, "g") => message.signature = fields.signature()?,
                (9, "u") if fields.u32()? == 0 => {}
                _ => return Err(()),
            }
        }
        if message.kind == 1 && (message.path.is_empty() || message.member.is_empty()) {
            return Err(());
        }
        Ok(message)
    }
}

pub(super) struct Reader<'a> {
    bytes: &'a [u8],
    cursor: usize,
}

impl<'a> Reader<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, cursor: 0 }
    }
    pub(super) fn done(&self) -> bool {
        self.cursor == self.bytes.len()
    }
    pub(super) fn align(&mut self, n: usize) -> Result<()> {
        let padding = self.cursor.next_multiple_of(n) - self.cursor;
        if self.take(padding)?.iter().any(|&b| b != 0) {
            return Err(());
        }
        Ok(())
    }
    pub(super) fn take(&mut self, size: usize) -> Result<&'a [u8]> {
        let data = self
            .bytes
            .get(self.cursor..)
            .and_then(|s| s.get(..size))
            .ok_or(())?;
        self.cursor += size;
        Ok(data)
    }
    pub(super) fn u32(&mut self) -> Result<u32> {
        self.align(4)?;
        Ok(word(self.take(4)?))
    }
    fn text(&mut self, n: usize) -> Result<&'a str> {
        let data = self.take(n)?;
        if self.take(1)? != [0] || data.contains(&0) {
            return Err(());
        }
        core::str::from_utf8(data).map_err(|_| ())
    }
    pub(super) fn signature(&mut self) -> Result<&'a str> {
        let n = usize::from(self.take(1)?[0]);
        self.text(n)
    }
    pub(super) fn string(&mut self) -> Result<&'a str> {
        let n = self.u32()? as usize;
        self.text(n)
    }
    /// Arrays have a byte count *excluding* the initial element padding.
    pub(super) fn array(&mut self, alignment: usize) -> Result<Reader<'a>> {
        let n = self.u32()? as usize;
        self.align(alignment)?;
        Ok(Reader::new(self.take(n)?))
    }
}

#[derive(Default)]
pub(super) struct Writer(pub(super) Vec<u8>);

impl Writer {
    pub(super) fn align(&mut self, n: usize) {
        self.0.resize(self.0.len().next_multiple_of(n), 0);
    }
    pub(super) fn u32(&mut self, n: u32) {
        self.align(4);
        self.0.extend(n.to_le_bytes());
    }
    pub(super) fn string(&mut self, value: &str) {
        self.u32(value.len() as u32);
        self.0.extend_from_slice(value.as_bytes());
        self.0.push(0);
    }
    pub(super) fn strings(&mut self, items: &[&str]) {
        let start = self.0.len().next_multiple_of(4);
        self.u32(0);
        for value in items {
            self.string(value);
        }
        self.patch(start, (self.0.len() - start - 4) as u32);
    }
    /// The first dictionary entry starts on an 8-byte boundary. The
    /// element padding is not included in the array byte count.
    pub(super) fn dictionary(&mut self, write: impl FnOnce(&mut Self)) {
        let offset = self.0.len().next_multiple_of(4);
        self.u32(0);
        self.align(8);
        let start = self.0.len();
        write(self);
        self.patch(offset, (self.0.len() - start) as u32);
    }
    pub(super) fn signature(&mut self, sig: &str) {
        self.0.push(sig.len() as u8);
        self.0.extend_from_slice(sig.as_bytes());
        self.0.push(0);
    }
    fn patch(&mut self, offset: usize, n: u32) {
        self.0[offset..offset + 4].copy_from_slice(&n.to_le_bytes());
    }
    pub(super) fn header(kind: u8, serial: u32) -> Self {
        let mut out = Writer(vec![b'l', kind, 1, 1]);
        out.u32(0);
        out.u32(serial);
        out.u32(0);
        out
    }
    pub(super) fn field(&mut self, tag: u8, value: &str) {
        self.align(8);
        self.0.push(tag);
        self.signature(match tag {
            1 => "o",
            8 => "g",
            _ => "s",
        });
        if tag == 8 {
            self.signature(value);
        } else {
            self.string(value);
        }
    }
    pub(super) fn reply(&mut self, to: u32) {
        self.align(8);
        self.0.push(5);
        self.signature("u");
        self.u32(to);
    }
    pub(super) fn finish(mut self, signature: &str, body: Writer) -> Vec<u8> {
        if !signature.is_empty() {
            self.field(8, signature);
        }
        self.patch(4, body.0.len() as u32);
        self.patch(12, (self.0.len() - 16) as u32);
        self.align(8);
        self.0.extend(body.0);
        self.0
    }
}
