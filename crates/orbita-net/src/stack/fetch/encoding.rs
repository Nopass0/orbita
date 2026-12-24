//! HTTP content coding, applied after transfer framing. A poll can produce
//! at most one small output block, even for highly compressible responses.
use alloc::{boxed::Box, vec::Vec};
use miniz_oxide::{
    DataFormat, MZFlush, MZStatus,
    inflate::stream::{InflateState, inflate},
};

const BLOCK: usize = 16 * 1024;
const LIMIT: usize = 4 * 1024 * 1024;
const BAD: &str = "Повреждены сжатые данные HTTP";
const LARGE: &str = "После распаковки ответ превышает 4 МиБ";

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub(super) enum Coding {
    Identity,
    Gzip,
    Deflate,
}

impl Coding {
    pub(super) fn parse(name: &str) -> Result<Self, &'static str> {
        if name.eq_ignore_ascii_case("gzip") || name.eq_ignore_ascii_case("x-gzip") {
            Ok(Self::Gzip)
        } else if name.eq_ignore_ascii_case("deflate") {
            Ok(Self::Deflate)
        } else if name.eq_ignore_ascii_case("identity") {
            Ok(Self::Identity)
        } else {
            Err("Неизвестный способ сжатия HTTP")
        }
    }
}

struct Gzip {
    checksum: crc32fast::Hasher,
    expected: u32,
    size: usize,
}

fn u16_le(bytes: &[u8], offset: usize) -> Result<usize, &'static str> {
    Ok(u16::from_le_bytes(
        bytes
            .get(offset..offset + 2)
            .ok_or(BAD)?
            .try_into()
            .unwrap(),
    ) as usize)
}

// RFC 1952. Do not allocate from the unauthenticated length in the footer.
// One member per response. Optional metadata is bounded and never used as
// a filename or rendered to the user.
fn gzip(bytes: &[u8]) -> Result<(usize, usize, Gzip), &'static str> {
    if bytes.len() < 20 || bytes[..3] != [31, 139, 8] || bytes[3] & 0xe0 != 0 {
        return Err(BAD);
    }
    let end = bytes.len() - 8;
    let flags = bytes[3];
    let header = &bytes[..end.min(BLOCK)];
    let mut pos = 10;
    if flags & 4 != 0 {
        pos += 2 + u16_le(header, pos)?;
    }
    for bit in [8, 16] {
        if flags & bit != 0 {
            pos += header
                .get(pos..)
                .ok_or(BAD)?
                .iter()
                .position(|b| *b == 0)
                .ok_or(BAD)?
                + 1;
        }
    }
    if flags & 2 != 0 {
        let expected = u16_le(header, pos)?;
        if crc32fast::hash(&header[..pos]) as u16 as usize != expected {
            return Err(BAD);
        }
        pos += 2;
    }
    if pos > header.len() || pos >= end {
        return Err(BAD);
    }
    let expected = u32::from_le_bytes(bytes[end..end + 4].try_into().unwrap());
    let size = u32::from_le_bytes(bytes[end + 4..].try_into().unwrap()) as usize;
    if size > LIMIT {
        return Err(LARGE);
    }
    Ok((
        pos,
        end,
        Gzip {
            checksum: crc32fast::Hasher::new(),
            expected,
            size,
        },
    ))
}

pub(super) struct Inflating {
    stream: Box<InflateState>,
    input: Vec<u8>,
    pos: usize,
    end: usize,
    gzip: Option<Gzip>,
}

impl core::fmt::Debug for Inflating {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Inflating")
            .field("position", &self.pos)
            .field("end", &self.end)
            .finish()
    }
}

impl Inflating {
    pub(super) fn new(input: Vec<u8>, coding: Coding) -> Result<Self, &'static str> {
        let (pos, end, format, gzip) = match coding {
            Coding::Gzip => {
                let (pos, end, data) = gzip(&input)?;
                (pos, end, DataFormat::Raw, Some(data))
            }
            Coding::Deflate => (0, input.len(), DataFormat::Zlib, None),
            Coding::Identity => return Err(BAD),
        };
        if end == pos {
            return Err(BAD);
        }
        Ok(Self {
            stream: InflateState::new_boxed(format),
            input,
            pos,
            end,
            gzip,
        })
    }

    pub(super) fn wire_size(&self) -> usize {
        self.input.len()
    }

    pub(super) fn step(&mut self, out: &mut Vec<u8>) -> Result<bool, &'static str> {
        let at = out.len();
        let end = self.end.min(self.pos + BLOCK);
        // One extra byte permits detection of output beyond the limit,
        // even when the footer or a reported Content-Length was dishonest.
        let cap = (LIMIT - at + 1).min(BLOCK);
        out.try_reserve(cap).map_err(|_| LARGE)?;
        out.resize(at + cap, 0);
        let result = inflate(
            &mut self.stream,
            &self.input[self.pos..end],
            &mut out[at..],
            MZFlush::None,
        );
        self.pos += result.bytes_consumed;
        out.truncate(at + result.bytes_written);
        if out.len() > LIMIT {
            return Err(LARGE);
        }
        if let Some(data) = &mut self.gzip {
            data.checksum.update(&out[at..]);
        }
        match result.status {
            Ok(MZStatus::StreamEnd) if self.pos == self.end => {
                if let Some(data) = self.gzip.take()
                    && (out.len() != data.size || data.checksum.finalize() != data.expected)
                {
                    return Err(BAD);
                }
                Ok(true)
            }
            Ok(MZStatus::Ok) if result.bytes_consumed + result.bytes_written > 0 => Ok(false),
            _ => Err(BAD),
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use alloc::vec;
    use miniz_oxide::deflate::{compress_to_vec, compress_to_vec_zlib};

    pub(in crate::stack::fetch) fn packed(plain: &[u8]) -> Vec<u8> {
        let mut v = vec![31, 139, 8, 30, 0, 0, 0, 0, 0, 255, 3, 0, 4, 5, 6];
        v.extend_from_slice(b"title.html\0test\0");
        v.extend_from_slice(&(crc32fast::hash(&v) as u16).to_le_bytes());
        v.extend_from_slice(&compress_to_vec(plain, 6));
        v.extend_from_slice(&crc32fast::hash(plain).to_le_bytes());
        v.extend_from_slice(&(plain.len() as u32).to_le_bytes());
        v
    }

    fn unpack(bytes: Vec<u8>, coding: Coding) -> Result<Vec<u8>, &'static str> {
        let mut stream = Inflating::new(bytes, coding)?;
        let mut out = Vec::new();
        for _ in 0..600 {
            let before = out.len();
            let done = stream.step(&mut out)?;
            assert!(out.len() - before <= BLOCK);
            if done {
                return Ok(out);
            }
        }
        panic!("decompression failed to make progress")
    }

    #[test]
    fn gzip_metadata_and_deflate_decode_in_bounded_steps() {
        for n in [0, 1, BLOCK - 1, BLOCK, BLOCK + 1, 240_007] {
            let input: Vec<u8> = (0..n)
                .map(|i| ((i.wrapping_mul(173) ^ (i >> 6)) % 251) as u8)
                .collect();
            assert_eq!(unpack(packed(&input), Coding::Gzip).unwrap(), input);
            assert_eq!(
                unpack(compress_to_vec_zlib(&input, 4), Coding::Deflate).unwrap(),
                input
            );
        }
    }

    #[test]
    fn truncation_extra_bytes_and_failed_checksums_are_errors() {
        let input = "строка\n".repeat(300);
        for (wire, coding) in [
            (packed(input.as_bytes()), Coding::Gzip),
            (compress_to_vec_zlib(input.as_bytes(), 3), Coding::Deflate),
        ] {
            for n in 0..wire.len() {
                assert!(unpack(wire[..n].to_vec(), coding).is_err(), "{n}");
            }
            let mut trailing = wire.clone();
            trailing.push(0);
            assert!(unpack(trailing, coding).is_err());
            let mut corrupt = wire;
            let tail = corrupt.len() - 4;
            corrupt[tail] ^= 1;
            assert!(unpack(corrupt, coding).is_err());
        }
        let good = packed(input.as_bytes());
        for index in [0, 2, 3, 10, 17, good.len() - 5] {
            let mut bad = good.clone();
            bad[index] ^= 0x80;
            assert!(unpack(bad, Coding::Gzip).is_err());
        }
    }

    #[test]
    fn bound_is_checked_even_for_forged_output_length() {
        let mut good = packed(&vec![0; LIMIT + 1]);
        assert_eq!(unpack(good.clone(), Coding::Gzip), Err(LARGE));
        let tail = good.len() - 4;
        good[tail..].fill(0);
        assert_eq!(unpack(good, Coding::Gzip), Err(LARGE));
    }
}
