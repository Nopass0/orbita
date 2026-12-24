//! RIFF/AVI with a Motion JPEG video stream. Padded chunks, nested rec
//! lists and interleaved audio are handled without loading the whole file.
use super::{Codec, Error, Index, Rate, Reader, Result};
use std::io::{Read, Seek, SeekFrom};

#[derive(Clone, Copy)]
enum List {
    Root,
    Header,
    Stream(u8),
    Movie,
}

struct Parser {
    streams: u8,
    video: Option<[u8; 2]>,
    index: Index,
}

fn word(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes[..4].try_into().unwrap())
}

pub(super) fn index(reader: &mut Reader, len: u32) -> Result<Index> {
    let mut head = [0; 12];
    reader.read_exact(&mut head)?;
    let end = word(&head[4..]).checked_add(8).ok_or(Error::Invalid)?;
    if &head[8..] != b"AVI " || end > len || end < 12 { return Err(Error::Invalid); }
    let mut parser = Parser {
        streams: 0,
        video: None,
        index: Index { frames: Vec::new(), codec: Codec::Jpeg, rate: Rate::new(25, 1)? },
    };
    parser.list(reader, 12, end, List::Root, 0)?;
    if parser.video.is_none() { return Err(Error::Codec); }
    Ok(parser.index)
}

impl Parser {
    fn list(&mut self, r: &mut Reader, mut pos: u32, end: u32, list: List, depth: u32) -> Result<()> {
        if depth > 8 { return Err(Error::Invalid); }
        while pos < end {
            if end - pos < 8 { return Err(Error::Invalid); }
            r.seek(SeekFrom::Start(u64::from(pos)))?;
            let mut head = [0; 8];
            r.read_exact(&mut head)?;
            let len = word(&head[4..]);
            let data = pos + 8;
            if len > end - data { return Err(Error::Invalid); }
            pos = data + len + (len & 1);
            match (&head[..4], list) {
                (b"LIST", _) if len >= 4 => {
                    let mut tag = [0; 4];
                    r.read_exact(&mut tag)?;
                    let child = match (&tag, list) {
                        (b"hdrl", List::Root) => List::Header,
                        (b"strl", List::Header) if self.streams < 100 => {
                            self.streams += 1;
                            List::Stream(self.streams - 1)
                        }
                        (b"movi", List::Root) | (b"rec ", List::Movie) => List::Movie,
                        _ => continue,
                    };
                    self.list(r, data + 4, data + len, child, depth + 1)?;
                }
                (b"avih", List::Header) if len >= 4 => {
                    let mut micros = [0; 4];
                    r.read_exact(&mut micros)?;
                    if let Ok(rate) = Rate::new(1_000_000, word(&micros)) {
                        self.index.rate = rate;
                    }
                }
                (b"strh", List::Stream(id)) if len >= 28 && self.video.is_none() => {
                    let mut h = [0; 28];
                    r.read_exact(&mut h)?;
                    if &h[..4] != b"vids" { continue; }
                    let codec = &h[4..8];
                    if ![b"MJPG", b"JPEG", b"dmb1", b"MJPA"].iter().any(|s| codec.eq_ignore_ascii_case(*s)) {
                        continue;
                    }
                    self.video = Some([b'0' + id / 10, b'0' + id % 10]);
                    if let Ok(rate) = Rate::new(word(&h[24..]), word(&h[20..])) {
                        self.index.rate = rate;
                    }
                }
                (id, List::Movie)
                    if self.video.as_ref().is_some_and(|stream| id.starts_with(stream))
                        && matches!(&id[2..], b"dc" | b"db") =>
                {
                    if len > 0 {
                        self.index.push(data, len)?;
                    } else if let Some(prev) = self.index.frames.last().copied() {
                        // A zero-size video chunk repeats the previous frame.
                        self.index.push(prev.start, prev.len)?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}
