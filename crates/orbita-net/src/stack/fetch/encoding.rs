//! HTTP content coding, applied after transfer framing. A poll can produce
//! at most one small output block, even for highly compressible responses.
use alloc::{boxed::Box, vec::Vec};
use miniz_oxide::{
    DataFormat, MZFlush, MZStatus,
    inflate::stream::{InflateState, inflate},
};

mod brotli;

const BLOCK: usize = 16 * 1024;
const LIMIT: usize = 4 * 1024 * 1024;
const BAD: &str = "Повреждены сжатые данные HTTP";
const LARGE: &str = "После распаковки ответ превышает 4 МиБ";

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub(super) enum Coding {
    Identity,
    Gzip,
    Deflate,
    Brotli,
}

impl Coding {
    pub(super) fn parse(name: &str) -> Result<Self, &'static str> {
        if name.eq_ignore_ascii_case("gzip") || name.eq_ignore_ascii_case("x-gzip") {
            Ok(Self::Gzip)
        } else if name.eq_ignore_ascii_case("deflate") {
            Ok(Self::Deflate)
        } else if name.eq_ignore_ascii_case("br") {
            Ok(Self::Brotli)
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
fn gzip(
    bytes: &[u8],
    limit: usize,
    large: &'static str,
) -> Result<(usize, usize, Gzip), &'static str> {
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
    if size > limit {
        return Err(large);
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

enum Stream {
    Deflate(Box<InflateState>),
    Brotli(Box<brotli::Decoder>),
}

pub(super) struct Inflating {
    stream: Stream,
    input: Vec<u8>,
    pos: usize,
    end: usize,
    gzip: Option<Gzip>,
    limit: usize,
    large: &'static str,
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
    pub(super) fn new(
        input: Vec<u8>,
        coding: Coding,
        script: Option<usize>,
    ) -> Result<Self, &'static str> {
        let (limit, large) = script.map_or((LIMIT, LARGE), |n| {
            (
                n.min(orbita_web::LARGE_CLASSIC_SCRIPT_BYTES),
                super::decode::SCRIPT_LARGE,
            )
        });
        let (pos, end, stream, gzip) = match coding {
            Coding::Gzip => {
                let (pos, end, data) = gzip(&input, limit, large)?;
                (
                    pos,
                    end,
                    Stream::Deflate(InflateState::new_boxed(DataFormat::Raw)),
                    Some(data),
                )
            }
            Coding::Deflate => (
                0,
                input.len(),
                Stream::Deflate(InflateState::new_boxed(DataFormat::Zlib)),
                None,
            ),
            Coding::Brotli => (
                0,
                input.len(),
                Stream::Brotli(brotli::Decoder::new(&input, script)?),
                None,
            ),
            Coding::Identity => return Err(BAD),
        };
        if end == pos {
            return Err(BAD);
        }
        Ok(Self {
            stream,
            input,
            pos,
            end,
            gzip,
            limit,
            large,
        })
    }

    pub(super) fn wire_size(&self) -> usize {
        self.input.len()
    }

    pub(super) fn step(&mut self, out: &mut Vec<u8>) -> Result<bool, &'static str> {
        let at = out.len();
        let end = self.end.min(self.pos + BLOCK);
        let input = &self.input[self.pos..end];
        // At the exact limit, consume a final marker or checksum without
        // growing the output buffer for the one-byte overflow probe.
        let mut probe = [0];
        let buffer = if at == self.limit {
            &mut probe[..]
        } else {
            let cap = self.limit.checked_sub(at).ok_or(self.large)?.min(BLOCK);
            if out.capacity() < at + cap {
                // The document can have a non-power-of-two budget left.
                let target = (at + cap).next_power_of_two().min(self.limit);
                out.try_reserve_exact(target - at).map_err(|_| {
                    if self.large == super::decode::SCRIPT_LARGE {
                        "Недостаточно памяти для ответа HTTP"
                    } else {
                        self.large
                    }
                })?;
            }
            out.resize(at + cap, 0);
            &mut out[at..]
        };
        let result = match &mut self.stream {
            Stream::Brotli(decoder) => decoder.advance(input, buffer, self.limit),
            Stream::Deflate(stream) => {
                let r = inflate(stream, input, buffer, MZFlush::None);
                let (read, written) = (r.bytes_consumed, r.bytes_written);
                match r.status {
                    Ok(MZStatus::StreamEnd) => Ok((read, written, true)),
                    Ok(MZStatus::Ok) if read + written > 0 => Ok((read, written, false)),
                    _ => Err(BAD),
                }
            }
        };
        let (read, written, done) = match result {
            Ok(values) => values,
            Err(e) => {
                out.truncate(at);
                // Brotli also enforces its own absolute output limit.
                return Err(if e == LARGE { self.large } else { e });
            }
        };
        self.pos += read;
        if at + written > self.limit {
            return Err(self.large);
        }
        out.truncate(at + written);
        if let Some(data) = &mut self.gzip {
            data.checksum.update(&out[at..]);
        }
        if !done {
            return Ok(false);
        }
        if self.pos != self.end {
            return Err(BAD);
        }
        if let Some(data) = self.gzip.take()
            && (out.len() != data.size || data.checksum.finalize() != data.expected)
        {
            return Err(BAD);
        }
        Ok(true)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use alloc::vec;
    use miniz_oxide::deflate::{compress_to_vec, compress_to_vec_zlib};

    // Multi-MiB cases intentionally use the real, process-wide 16 MiB
    // history budget. Running unrelated fixtures concurrently can exhaust
    // it before a case reaches the decoded-size boundary it is testing.
    extern crate std;

    pub(in crate::stack::fetch) fn large_brotli_case() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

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
        let mut stream = Inflating::new(bytes, coding, None)?;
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
    fn brotli_module_matches_the_uncompressed_qemu_fixture() {
        let wire = include_bytes!("../../../../../scripts/fixtures/web/pier.mjs.br");
        let source = include_bytes!("../../../../../scripts/fixtures/web/pier.mjs");
        // `core.autocrlf` may materialize this text fixture with CRLF on
        // Windows, while the compressed bytes intentionally carry LF. Keep
        // the assertion about decompression content independent of checkout
        // line-ending policy.
        let mut expected = Vec::with_capacity(source.len());
        let mut at = 0;
        while at < source.len() {
            if source[at] == b'\r' && source.get(at + 1) == Some(&b'\n') {
                at += 1;
            }
            expected.push(source[at]);
            at += 1;
        }
        assert_eq!(unpack(wire.to_vec(), Coding::Brotli).unwrap(), expected);
    }

    #[test]
    fn brotli_reads_short_windows_and_full_blocks_without_publishing_extra_bytes() {
        assert_eq!(Coding::parse("Br"), Ok(Coding::Brotli));
        assert_eq!(unpack(vec![0x3b], Coding::Brotli).unwrap(), b"");
        // WBITS 22, a single uncompressed meta-block (65536 bytes) and
        // an empty last block. Input must span five separate calls.
        let input: Vec<u8> = (0..65536).map(|i| (i % 251) as u8).collect();
        let mut encoded = vec![0x8b, 0xff, 0xff];
        encoded.extend_from_slice(&input);
        encoded.push(3);
        assert_eq!(unpack(encoded.clone(), Coding::Brotli).unwrap(), input);
        for n in [0, 1, 2, 3, BLOCK, BLOCK * 2, BLOCK * 4, encoded.len() - 1] {
            assert_eq!(unpack(encoded[..n].to_vec(), Coding::Brotli), Err(BAD));
        }
        encoded.push(0);
        assert_eq!(unpack(encoded, Coding::Brotli), Err(BAD));
    }

    #[test]
    fn standard_wide_brotli_streams_still_require_exact_framing() {
        for header in [0x1d, 0x1f] {
            // libbrotli quality 4, WBITS 23 and 24, four output blocks.
            let mut encoded = vec![header, 255, 255, 0, 36, 194, 226, 177, 64, 114, 239, 1, 0];
            let out = unpack(encoded.clone(), Coding::Brotli).unwrap();
            assert_eq!(out.len(), 4 * BLOCK);
            assert!(out.iter().all(|&byte| byte == b'a'));
            assert_eq!(unpack(encoded[..12].to_vec(), Coding::Brotli), Err(BAD));
            encoded.push(0);
            assert_eq!(unpack(encoded, Coding::Brotli), Err(BAD));
        }
    }

    #[test]
    fn standard_wide_brotli_regrowth_keeps_nonfinal_blocks_under_budget() {
        let _budget = large_brotli_case();
        // libbrotli quality 4. Flush 1 MiB of 'a', flush 1.25 MiB of 'b',
        // then finish with 'x'. No individual block reaches 2 MiB, but
        // their history needs a 4 MiB ring before the final block arrives.
        for head in [0xad, 0xaf] {
            let input = vec![
                head, 255, 255, 7, 64, 34, 44, 30, 11, 36, 247, 254, 193, 0, 252, 255, 159,
                0, 64, 66, 44, 30, 11, 32, 247, 126, 194, 0, 0, 0, 8, 120, 3,
            ];
            let clear = unpack(input, Coding::Brotli).unwrap();
            let (first, rest) = clear.split_at(1 << 20);
            assert!(first.iter().all(|&b| b == b'a'));
            let (second, last) = rest.split_at(5 << 18);
            assert!(second.iter().all(|&b| b == b'b'));
            assert_eq!(last, b"x");
        }
    }

    #[test]
    fn brotli_exactly_four_mib_and_one_byte_over() {
        let _budget = large_brotli_case();
        // RFC 7932 streams for repeated ASCII 'a' at quality 4 with LGWIN 22.
        let exact = vec![
            155, 255, 255, 63, 0, 36, 194, 226, 177, 64, 114, 239, 127, 0,
        ];
        let longer = vec![155, 0, 0, 64, 0, 36, 194, 226, 177, 64, 116, 239, 127, 0];
        let bytes = unpack(exact, Coding::Brotli).unwrap();
        assert_eq!(bytes.len(), LIMIT);
        assert_eq!(bytes.capacity(), LIMIT);
        assert!(bytes.iter().all(|&c| c == b'a'));
        assert_eq!(unpack(longer, Coding::Brotli), Err(LARGE));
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
