//! An ORBTREE1 snapshot made of metadata and immutable, shared file bodies.
//! The exact byte sequence is identical to the flat encoding. The bank cache
//! only skips a full aligned block after proving the same Arc allocation and
//! the same file offset were written to that bank in this mount.

use super::{Result, SECTOR, crc32, update_crc};
use alloc::{
    sync::{Arc, Weak},
    vec::Vec,
};

pub(super) const BLOCK: usize = 32 * 1024;

struct Part {
    start: usize,
    data: Body,
}

enum Body {
    Metadata(Vec<u8>),
    File(Arc<Vec<u8>>),
}

impl Part {
    fn bytes(&self) -> &[u8] {
        match &self.data {
            Body::Metadata(bytes) => bytes,
            Body::File(bytes) => bytes,
        }
    }
}

/// Immutable, serialized Live tree. Large file contents remain shared with
/// the in-memory filesystem until the write finishes.
#[derive(Default)]
pub struct Snapshot {
    parts: Vec<Part>,
    length: usize,
}

impl Snapshot {
    /// Size of the exact ORBTREE1 representation, without sector padding.
    pub fn len(&self) -> usize {
        self.length
    }

    /// Whether the serialized tree is empty.
    pub fn is_empty(&self) -> bool {
        self.length == 0
    }

    pub(super) fn flat(bytes: Vec<u8>) -> Result<Self> {
        let mut value = Self::default();
        value.push(Body::Metadata(bytes))?;
        Ok(value)
    }

    fn push(&mut self, data: Body) -> Result<()> {
        self.parts
            .try_reserve(1)
            .map_err(|_| "USB profile out of memory")?;
        let part = Part {
            start: self.length,
            data,
        };
        self.length = self
            .length
            .checked_add(part.bytes().len())
            .ok_or("USB profile full")?;
        self.parts.push(part);
        Ok(())
    }

    pub(crate) fn extend(&mut self, bytes: &[u8]) -> Result<()> {
        if !matches!(self.parts.last().map(|p| &p.data), Some(Body::Metadata(_))) {
            self.push(Body::Metadata(Vec::new()))?;
        }
        let Body::Metadata(out) = &mut self.parts.last_mut().unwrap().data else {
            unreachable!()
        };
        out.try_reserve(bytes.len())
            .map_err(|_| "USB profile out of memory")?;
        out.extend_from_slice(bytes);
        self.length += bytes.len();
        Ok(())
    }

    pub(crate) fn share(&mut self, bytes: &Arc<Vec<u8>>) -> Result<()> {
        self.push(Body::File(Arc::clone(bytes)))
    }

    pub(crate) fn flatten(self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        out.try_reserve_exact(self.length)
            .map_err(|_| "USB profile out of memory")?;
        for part in self.parts {
            out.extend_from_slice(part.bytes());
        }
        Ok(out)
    }

    /// Fill one full transfer window, zero the last sector tail, and advance
    /// the running checksum. Returns true only for a reusable bank block.
    pub(super) fn fill(
        &self,
        at: usize,
        dst: &mut [u8],
        rolling: &mut u32,
        cache: &mut Option<WrittenBlock>,
    ) -> bool {
        let i = self.parts.partition_point(|part| part.start <= at) - 1;
        let part = &self.parts[i];
        let offset = at - part.start;
        if dst.len() == BLOCK
            && let Body::File(body) = &part.data
            && let Some(block) = body.get(offset..offset + BLOCK)
        {
            if let Some(old) = cache.as_ref()
                && old.offset == offset
                && old
                    .body
                    .upgrade()
                    .is_some_and(|last| Arc::ptr_eq(&last, body))
            {
                *rolling = append_block(*rolling, old.crc);
                return true;
            }
            let crc = crc32(block);
            *rolling = append_block(*rolling, crc);
            *cache = Some(WrittenBlock {
                body: Arc::downgrade(body),
                offset,
                crc,
            });
            dst.copy_from_slice(block);
            return false;
        }

        *cache = None;
        let n = (self.length - at).min(dst.len());
        debug_assert_eq!(n.next_multiple_of(SECTOR), dst.len());
        let mut copied = 0;
        for part in &self.parts[i..] {
            let start = (at + copied) - part.start;
            let input = &part.bytes()[start..];
            let count = input.len().min(n - copied);
            dst[copied..copied + count].copy_from_slice(&input[..count]);
            copied += count;
            if copied == n {
                break;
            }
        }
        debug_assert_eq!(copied, n);
        dst[n..].fill(0);
        *rolling = update_crc(*rolling, &dst[..n]);
        false
    }
}

/// A weak reference keeps the allocation identity unique without holding
/// obsolete file contents. Arc::make_mut detaches on a weak observer.
pub(super) struct WrittenBlock {
    pub(super) body: Weak<Vec<u8>>,
    pub(super) offset: usize,
    pub(super) crc: u32,
}

// CRC32 concatenation for one fixed-length block. Precompute the linear
// operation of shifting an existing CRC by BLOCK zero bytes at compile time.
// This is only the existing ORBSNAP1 media-corruption checksum.
const fn apply(columns: &[u32; 32], mut n: u32) -> u32 {
    let mut out = 0;
    while n != 0 {
        out ^= columns[n.trailing_zeros() as usize];
        n &= n - 1;
    }
    out
}

const fn advance_block() -> [u32; 32] {
    let mut op = [0; 32];
    op[0] = 0xedb88320;
    let mut i = 1;
    while i < 32 {
        op[i] = 1 << (i - 1);
        i += 1;
    }
    let mut bits = 1;
    while bits < BLOCK * 8 {
        let prev = op;
        let mut j = 0;
        while j < 32 {
            op[j] = apply(&prev, prev[j]);
            j += 1;
        }
        bits *= 2;
    }
    assert!(bits == BLOCK * 8);
    op
}

pub(super) fn append_block(previous: u32, block: u32) -> u32 {
    const ADVANCE: [u32; 32] = advance_block();
    apply(&ADVANCE, previous) ^ block
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn crc_is_identical_to_a_flat_snapshot_including_partial_last_sector() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        let mut snapshot = Snapshot::default();
        let mut file = Arc::new(
            (0..BLOCK * 4 + 15)
                .map(|n| (n * 17) as u8)
                .collect::<Vec<_>>(),
        );
        snapshot.extend(b"meta").unwrap();
        snapshot.share(&file).unwrap();
        snapshot.extend(b"tail").unwrap();
        let expected = [b"meta".as_slice(), &file, b"tail"].concat();
        Arc::make_mut(&mut file)[0] ^= 1;
        assert_ne!(file[0], expected[4]);
        let mut cache = Vec::new();
        cache.resize_with(expected.len().div_ceil(BLOCK), || None);
        for pass in 0..2 {
            let mut checksummed = 0;
            let mut skipped = 0;
            for (n, bytes) in expected.chunks(BLOCK).enumerate() {
                let mut out = vec![0xa5; bytes.len().next_multiple_of(SECTOR)];
                if snapshot.fill(n * BLOCK, &mut out, &mut checksummed, &mut cache[n]) {
                    skipped += 1;
                } else {
                    assert_eq!(&out[..bytes.len()], bytes);
                    assert!(out[bytes.len()..].iter().all(|v| *v == 0));
                }
            }
            assert_eq!(checksummed, crc32(&expected));
            assert_eq!(skipped, pass * 3);
        }
        assert_eq!(snapshot.flatten().unwrap(), expected);
    }

    #[test]
    fn cache_requires_an_identical_immutable_file_at_the_same_offset() {
        let mut file = Arc::new(vec![0xaa; BLOCK * 2]);
        let mut out = vec![0; BLOCK];
        let mut cache = None;
        let mut read = |offset, file: &Arc<Vec<u8>>| {
            let mut snap = Snapshot::default();
            snap.share(file).unwrap();
            snap.fill(offset, &mut out, &mut 0, &mut cache)
        };
        assert!(!read(0, &file));
        assert!(read(0, &file));
        assert!(!read(BLOCK, &file));
        Arc::make_mut(&mut file)[BLOCK] = 7;
        assert!(!read(BLOCK, &file));
        assert_eq!(out[0], 7);
    }
}
