//! Read the single kernel-pinned worker resource directly. The worker cannot
//! select a file, directory, interpreter or host library at runtime.
use super::Store;
use flate2::bufread::GzDecoder;
use std::io::{self, BufRead, BufReader, Read};

const NAMES: &str = include_str!("server.paths");
const STATIC: &str = include_str!("server-15.paths");
const BLOCK: usize = 512;
const COMPRESSED: u64 = 64 << 20;
const EXPANDED: usize = 192 << 20;
const ITEM: usize = 64 << 20;
use orbita_sdk::abi::nr::SCRIPT_BUNDLE_CHUNK;

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

struct Resource<F> {
    offset: u64,
    next: F,
}

impl<F: FnMut(u64, &mut [u8]) -> io::Result<usize>> Read for Resource<F> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let available = (COMPRESSED + 1 - self.offset) as usize;
        let room = available.min(buf.len()).min(SCRIPT_BUNDLE_CHUNK);
        let n = (self.next)(self.offset, &mut buf[..room])?;
        if n > room || self.offset + n as u64 > COMPRESSED {
            return Err(invalid());
        }
        self.offset += n as u64;
        Ok(n)
    }
}

fn octal(data: &[u8]) -> io::Result<usize> {
    let word = data.split(|v| *v == 0).next().ok_or_else(invalid)?;
    if word.is_empty() || !word.iter().all(|c| matches!(c, b'0'..=b'7')) {
        return Err(invalid());
    }
    usize::from_str_radix(std::str::from_utf8(word).map_err(|_| invalid())?, 8)
        .map_err(|_| invalid())
}

fn length(header: &[u8; BLOCK], expected: &str) -> io::Result<usize> {
    let sum: usize = header
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            if (148..156).contains(&i) {
                32
            } else {
                usize::from(c)
            }
        })
        .sum();
    if expected.len() >= 100
        || header[..expected.len()] != *expected.as_bytes()
        || header[expected.len()..100].iter().any(|&b| b != 0)
        || header[156] != b'0'
        || header[157..257].iter().any(|&b| b != 0)
        || !header[257..].starts_with(b"ustar\0")
        || header[345..500].iter().any(|&b| b != 0)
        || octal(&header[148..156])? != sum
    {
        return Err(invalid());
    }
    octal(&header[124..136])
}

pub(super) fn load(next: impl FnMut(u64, &mut [u8]) -> io::Result<usize>) -> io::Result<Store> {
    let resource = Resource { offset: 0, next };
    let mut input = GzDecoder::new(BufReader::with_capacity(SCRIPT_BUNDLE_CHUNK, resource));
    let mut fs = Store::new();
    let mut total = 0;
    let mut header = [0; BLOCK];
    let mut names = NAMES.lines();
    let mut index = 0;
    while let Some(mut name) = names.next() {
        input.read_exact(&mut header)?;
        // Only the program and loader are common. Never accept a mix of
        // libraries from the two complete, independently pinned sets.
        if index == 2 {
            let mut compact = STATIC.lines().skip(2);
            let third = compact.next().ok_or_else(invalid)?;
            if header.starts_with(third.as_bytes()) {
                names = STATIC.lines();
                name = names.nth(2).ok_or_else(invalid)?;
            }
        }
        index += 1;
        let len = length(&header, name)?;
        if !(64..=ITEM).contains(&len) || len > EXPANDED - total {
            return Err(invalid());
        }
        total += len;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(len)
            .map_err(|_| io::ErrorKind::OutOfMemory)?;
        bytes.resize(len, 0);
        input.read_exact(&mut bytes)?;
        if &bytes[..7] != b"\x7fELF\x02\x01\x01" || &bytes[16..20] != b"\x03\x00\x3e\x00" {
            return Err(invalid());
        }
        let pad = (BLOCK - len % BLOCK) % BLOCK;
        input.read_exact(&mut header[..pad])?;
        if header[..pad].iter().any(|&b| b != 0) {
            return Err(invalid());
        }
        fs.insert(&format!("/{name}"), bytes);
    }
    // Consume the trailer including CRC and reject a second stream, partial
    // records or any hidden member (especially test.args or debug.trace).
    let mut zeros = Vec::new();
    input.by_ref().take(12 * 1024 + 1).read_to_end(&mut zeros)?;
    if !(2 * BLOCK..=12 * 1024).contains(&zeros.len())
        || zeros.len() % BLOCK != 0
        || zeros.iter().any(|&b| b != 0)
        || !input.into_inner().fill_buf()?.is_empty()
    {
        return Err(invalid());
    }
    Ok(fs)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn select_only_at_the_first_distinct_path() {
        assert_eq!(NAMES.lines().count(), 20);
        assert_eq!(STATIC.lines().count(), 6);
        assert!(NAMES.lines().take(2).eq(STATIC.lines().take(2)));
        assert_ne!(NAMES.lines().nth(2), STATIC.lines().nth(2));
    }

    #[test]
    fn workers_never_load_invalid_or_trailing_paths() {
        let mut record = [0; 512];
        record[..7].copy_from_slice(b"home/v8");
        record[124..136].copy_from_slice(b"00000000100\0");
        record[156] = b'0';
        record[257..263].copy_from_slice(b"ustar\0");
        let finish = |data: &mut [u8; 512]| {
            data[148..156].fill(32);
            let sum: usize = data.iter().map(|&b| usize::from(b)).sum();
            data[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        };
        finish(&mut record);
        assert_eq!(length(&record, "home/v8").unwrap(), 64);
        for name in ["home/v", "test.args", "debug.trace", "../home/v8"] {
            assert!(length(&record, name).is_err());
        }
        record[345] = b'x';
        finish(&mut record);
        assert!(length(&record, "home/v8").is_err());
        record[345] = 0;
        record[156] = b'2';
        finish(&mut record);
        assert!(length(&record, "home/v8").is_err());
        assert!(load(|_, b| Ok(b.len() + 1)).is_err());
        assert!(load(|_, _| Ok(0)).is_err());
    }

    #[test]
    #[ignore = "requires ORBITA_V8_BUNDLE from scripts/v8-fixture.py --worker"]
    fn real_worker_archive_decodes_without_executing_an_external_file() {
        let path = std::env::var_os("ORBITA_V8_BUNDLE").unwrap();
        let mut input = std::fs::File::open(path).unwrap();
        let mut seen = 0;
        let root = load(|at, b| {
            assert_eq!(at, seen);
            assert!(b.len() <= SCRIPT_BUNDLE_CHUNK);
            let n = input.read(b)?;
            seen += n as u64;
            Ok(n)
        })
        .unwrap();
        let names = if root.file("/lib/x86_64-linux-gnu/libnode.so.115").is_ok() {
            NAMES
        } else {
            STATIC
        };
        let entry = root.file("/home/v8").unwrap();
        let image = crate::image::Image::parse(&entry).unwrap();
        assert_eq!(
            image.interpreter.as_deref(),
            Some("/lib64/ld-linux-x86-64.so.2")
        );
        for path in names.lines() {
            assert!(root.file(&format!("/{path}")).unwrap().len() > 64);
        }
        for path in ["/debug.trace", "/test.args"] {
            assert!(root.file(path).is_err());
        }
    }
}
