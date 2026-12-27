//! Verified, seek-free reads from the optional prepared profile medium.
//! A short, pinned table binds the source catalog and the hash of each block.
//! Nothing reaches Store::tar before the block containing it is authenticated.
use super::{Artifact, Store, finish_root, packages};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Error, ErrorKind, Read},
    time::Instant,
};

const CHUNK: usize = 256 << 10;
const LIMIT: usize = 384 << 20;
const PIN: &str = include_str!("../../../../crates/orbita-linux-abi/profiles/telegram.lock");

fn invalid() -> Error {
    Error::new(
        ErrorKind::InvalidData,
        "prepared profile verification failed",
    )
}

fn catalog(files: impl Iterator<Item = Artifact>) -> [u8; 32] {
    let mut hash = Sha256::new();
    for item in files {
        hash.update(format!("{} {} {}\n", item.id, item.bytes, item.sha));
    }
    hash.finalize().into()
}

struct Blocks<R> {
    source: R,
    table: Vec<u8>,
    next: usize,
    left: usize,
    buf: Vec<u8>,
    offset: usize,
}

impl<R: Read> Blocks<R> {
    fn new(mut source: R, bytes: u64, pin: &str, expected: [u8; 32]) -> io::Result<Self> {
        let (size, hash) = pin.trim().split_once(' ').ok_or_else(invalid)?;
        let size = size.parse::<usize>().map_err(|_| invalid())?;
        if size == 0 || size > LIMIT || !size.is_multiple_of(512) {
            return Err(invalid());
        }
        let n = 48 + 32 * size.div_ceil(CHUNK);
        if (size + n) as u64 != bytes {
            return Err(invalid());
        }
        let mut table = vec![0; n];
        source.read_exact(&mut table)?;
        if &table[..8] != b"ORBRDY01"
            || table[8..16] != (size as u64).to_le_bytes()
            || table[16..48] != expected
            || format!("{:x}", Sha256::digest(&table)) != hash
        {
            return Err(invalid());
        }
        Ok(Self {
            source,
            table,
            next: 48,
            left: size,
            buf: Vec::new(),
            offset: 0,
        })
    }
}

impl<R: Read> Read for Blocks<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        if self.offset == self.buf.len() {
            if self.left == 0 {
                return Ok(0);
            }
            let n = CHUNK.min(self.left);
            self.buf.resize(n, 0);
            // A failed read can never expose partially verified data on retry.
            self.offset = n;
            self.source.read_exact(&mut self.buf)?;
            if Sha256::digest(&self.buf)[..] != self.table[self.next..self.next + 32] {
                return Err(invalid());
            }
            self.next += 32;
            self.left -= n;
            self.offset = 0;
        }
        let n = out.len().min(self.buf.len() - self.offset);
        out[..n].copy_from_slice(&self.buf[self.offset..self.offset + n]);
        self.offset += n;
        Ok(n)
    }
}

pub(super) fn telegram() -> Result<Option<Store>, String> {
    let start = Instant::now();
    let file = match File::open("/pkg/telegram.ready") {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("open prepared profile: {e}")),
    };
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    let input =
        Blocks::new(file, size, PIN, catalog(packages("telegram"))).map_err(|e| e.to_string())?;
    let mut fs = Store::new();
    fs.tar(input)?;
    finish_root(&mut fs, "telegram")?;
    println!(
        "elf: ready profile=telegram count={} bytes={size} mount_us={}",
        packages("telegram").count(),
        start.elapsed().as_micros(),
    );
    Ok(Some(fs))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(body: &[u8]) -> (Vec<u8>, String) {
        let mut bytes = b"ORBRDY01".to_vec();
        bytes.extend_from_slice(&(body.len() as u64).to_le_bytes());
        bytes.extend_from_slice(&[3; 32]);
        for chunk in body.chunks(CHUNK) {
            bytes.extend_from_slice(&Sha256::digest(chunk));
        }
        let pin = format!("{} {:x}", body.len(), Sha256::digest(&bytes));
        bytes.extend_from_slice(body);
        (bytes, pin)
    }

    #[test]
    fn an_incomplete_or_changed_block_never_reaches_the_parser() {
        let mut payload = vec![7; CHUNK + 512];
        payload[CHUNK] = 9;
        let (mut bytes, pin) = image(&payload);
        let n = bytes.len() as u64;
        let mut complete = Blocks::new(bytes.as_slice(), n, &pin, [3; 32]).unwrap();
        let mut out = vec![0; CHUNK + 1];
        complete.read_exact(&mut out).unwrap();
        assert_eq!(out, payload[..CHUNK + 1]);
        let mut tail = Vec::new();
        complete.read_to_end(&mut tail).unwrap();
        assert_eq!(tail, payload[CHUNK + 1..]);
        *bytes.last_mut().unwrap() ^= 1;
        for src in [bytes.as_slice(), &bytes[..bytes.len() - 1]] {
            let mut bad = Blocks::new(src, n, &pin, [3; 32]).unwrap();
            bad.read_exact(&mut out[..CHUNK]).unwrap();
            let mut untouched = [112; 8];
            assert!(bad.read(&mut untouched).is_err());
            assert!(bad.read(&mut untouched).is_err());
            assert_eq!(untouched, [112; 8]);
        }
    }

    #[test]
    fn catalog_identity_table_pin_and_external_length_are_required() {
        let (mut bytes, pin) = image(&[0; 512]);
        let size = bytes.len() as u64;
        assert!(Blocks::new(bytes.as_slice(), size, &pin, [4; 32]).is_err());
        assert!(Blocks::new(bytes.as_slice(), size + 1, &pin, [3; 32]).is_err());
        assert!(Blocks::new(bytes.as_slice(), size - 1, &pin, [3; 32]).is_err());
        for bad in ["", "512", "0 bad", "513 bad", "405000192 bad"] {
            assert!(Blocks::new(bytes.as_slice(), size, bad, [3; 32]).is_err());
        }
        bytes[48] ^= 1;
        assert!(Blocks::new(bytes.as_slice(), size, &pin, [3; 32]).is_err());
    }

    #[test]
    #[ignore = "set ORBITA_TELEGRAM_PREPARED to a local prepared profile"]
    fn actual_profile_mounts_without_network_or_foreign_execution() {
        let path = std::env::var_os("ORBITA_TELEGRAM_PREPARED").unwrap();
        let file = File::open(path).unwrap();
        let bytes = file.metadata().unwrap().len();
        let image = Blocks::new(file, bytes, PIN, catalog(packages("telegram"))).unwrap();
        let mut tree = Store::new();
        tree.tar(image).unwrap();
        finish_root(&mut tree, "telegram").unwrap();
        assert_eq!(tree.file("/Telegram/Telegram").unwrap().len(), 279_234_536);
        assert!(tree.file("/lib64/ld-linux-x86-64.so.2").is_ok());
        assert!(tree.file("/test.args").is_err());
        assert!(tree.file("/debug.trace").is_err());
    }
}
