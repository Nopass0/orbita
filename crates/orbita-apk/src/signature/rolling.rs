//! Incremental Android v2 content verification. Keep the 1 MiB Android
//! chunk framing even when a caller yields in the middle of a chunk.
//! The caller owns the same immutable snapshot for the entire check.
use super::{CHUNK, Digest, Invalid, Layout, Result, Sha256, Sha512, Signature, Vec};

const SLICE: usize = CHUNK / 4;

pub(super) struct Check {
    start: usize,
    zip: Layout,
    tail: Vec<u8>,
    section: usize,
    offset: usize,
    expected: Vec<u8>,
    certificate: [u8; 32],
    state: Algorithm,
}

enum Algorithm {
    Sha256(Hashes<Sha256>),
    Sha512(Hashes<Sha512>),
}

struct Hashes<D> {
    outer: D,
    inner: D,
}

impl<D: Digest> Hashes<D> {
    fn new(count: u32) -> Self {
        let mut outer = D::new();
        outer.update([0x5a]);
        outer.update(count.to_le_bytes());
        Self {
            outer,
            inner: D::new(),
        }
    }

    fn update(&mut self, part: &[u8], offset: usize, n: usize) {
        if offset == 0 {
            self.inner.update([0xa5]);
            self.inner.update((part.len() as u32).to_le_bytes());
        }
        self.inner.update(&part[offset..offset + n]);
        if offset + n == part.len() {
            let hash = core::mem::replace(&mut self.inner, D::new()).finalize();
            self.outer.update(hash);
        }
    }

    fn matches(&mut self, expected: &[u8]) -> bool {
        &core::mem::replace(&mut self.outer, D::new()).finalize()[..] == expected
    }
}

impl Check {
    pub(super) fn new(
        bytes: &[u8],
        zip: Layout,
        start: usize,
        expected: &[u8],
        certificate: [u8; 32],
    ) -> Result<Self> {
        let mut tail = Vec::from(bytes.get(zip.eocd..).ok_or(Invalid)?);
        let offset = u32::try_from(start).map_err(|_| Invalid)?;
        tail.get_mut(16..20)
            .ok_or(Invalid)?
            .copy_from_slice(&offset.to_le_bytes());
        let lengths = [
            bytes.get(..start).ok_or(Invalid)?.len(),
            bytes.get(zip.central..zip.eocd).ok_or(Invalid)?.len(),
            tail.len(),
        ];
        let count = u32::try_from(
            lengths
                .into_iter()
                .map(|n| n.div_ceil(CHUNK))
                .sum::<usize>(),
        )
        .map_err(|_| Invalid)?;
        let state = match expected.len() {
            32 => Algorithm::Sha256(Hashes::new(count)),
            64 => Algorithm::Sha512(Hashes::new(count)),
            _ => return Err(Invalid),
        };
        Ok(Self {
            start,
            zip,
            tail,
            expected: Vec::from(expected),
            certificate,
            section: 0,
            offset: 0,
            state,
        })
    }

    /// Process at most one slice. Only return a signer after the complete
    /// signed payload, central directory and corrected EOCD have matched.
    pub(super) fn step(&mut self, bytes: &[u8]) -> Option<Signature> {
        loop {
            let section = match self.section {
                0 => bytes.get(..self.start),
                1 => bytes.get(self.zip.central..self.zip.eocd),
                2 => Some(self.tail.as_slice()),
                _ => break,
            };
            let Some(section) = section else {
                return Some(Invalid);
            };
            if self.offset == section.len() {
                self.section += 1;
                self.offset = 0;
                continue;
            }
            let start = self.offset / CHUNK * CHUNK;
            let part = &section[start..section.len().min(start + CHUNK)];
            let offset = self.offset - start;
            let n = SLICE.min(part.len() - offset);
            match &mut self.state {
                Algorithm::Sha256(h) => h.update(part, offset, n),
                Algorithm::Sha512(h) => h.update(part, offset, n),
            }
            self.offset += n;
            return None;
        }
        let matches = match &mut self.state {
            Algorithm::Sha256(h) => h.matches(&self.expected),
            Algorithm::Sha512(h) => h.matches(&self.expected),
        };
        Some(if matches {
            Signature::V2(self.certificate)
        } else {
            Invalid
        })
    }
}
