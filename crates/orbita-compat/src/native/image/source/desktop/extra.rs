//! Admission token for one separately indexed, immutable system volume.
//! The memory owner verifies each actual page against this exact index.
use super::{Arc, Error, Result, Vec};
use orbita_fs::FileSource;
use sha2::{Digest, Sha256};

const fn pin(text: &[u8]) -> (usize, [u8; 32]) {
    let mut n = 0;
    let mut bytes = 0;
    while n < 8 && text[n].is_ascii_digit() {
        bytes = 10 * bytes + (text[n] - b'0') as usize;
        n += 1;
    }
    assert!(text[0] != b'0' && text[n] == b' ' && bytes > 0 && bytes % 512 == 0);
    n += 1;
    let mut digest = [0; 32];
    let mut i = 0;
    while i < 64 {
        let digit = match text[n + i] {
            c @ b'0'..=b'9' => c - b'0',
            c @ b'a'..=b'f' => c - b'a' + 10,
            _ => panic!("invalid supplement digest"),
        };
        digest[i / 2] = (digest[i / 2] << 4) | digit;
        i += 1;
    }
    n += 64;
    if text[n] == b'\r' {
        n += 1;
    }
    assert!(text[n] == b'\n' && text.len() == n + 1);
    (bytes, digest)
}

const VOLUME: (usize, [u8; 32]) = pin(include_bytes!(
    "../../../../../profiles/source-desktop-extra.lock"
));
const INDEX: (usize, [u8; 32]) = pin(include_bytes!(
    "../../../../../profiles/source-desktop-extra-index.lock"
));

/// Size of the supplemental system archive, independent of desktop.tar.
pub const EXTRA_BYTES: usize = VOLUME.0;
/// Size of the separately authenticated directory and page hashes.
pub const EXTRA_INDEX_BYTES: usize = INDEX.0;

const _: () = assert!(EXTRA_BYTES <= 16 << 20 && EXTRA_INDEX_BYTES <= 256 << 10
    && 48 + EXTRA_BYTES.div_ceil(4096) * 32 < EXTRA_INDEX_BYTES);

/// Only this authenticated pair can authorize the additional reader IDs.
#[derive(Clone)]
pub struct DesktopSupplement {
    archive: Arc<dyn FileSource>,
    index: Arc<Vec<u8>>,
}

impl DesktopSupplement {
    /// Check the exact immutable index, its bound archive digest and length.
    /// The payload stays unread until requested by the private process.
    pub fn new(archive: Arc<dyn FileSource>, index: Arc<Vec<u8>>) -> Result<Self> {
        let pair = Self { archive, index };
        let bytes = &pair.index[..];
        if bytes.len() != EXTRA_INDEX_BYTES
            || !pair.available()
            || Sha256::digest(bytes)[..] != INDEX.1
            || &bytes[..8] != b"ORBSDI01"
            || bytes[8..12] != (EXTRA_BYTES as u32).to_le_bytes()
            || bytes[12..16] != 4096u32.to_le_bytes()
            || bytes[16..48] != VOLUME.1
            || !pair.available()
        {
            return Err(Error::Dynamic);
        }
        Ok(pair)
    }

    pub(super) fn available(&self) -> bool {
        self.archive.range_len() == Some(EXTRA_BYTES) && !self.archive.range_failed()
    }

    /// Original range source. The caller must recheck identity and owner.
    pub fn archive(&self) -> &Arc<dyn FileSource> {
        &self.archive
    }

    /// Exact index allocation authenticated by the compiled pin.
    pub fn index(&self) -> &Arc<Vec<u8>> {
        &self.index
    }
}
