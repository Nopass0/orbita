//! Read-only, independently compressed blocks for a build-time FAT volume.
//! The format is internal to the EFI build. It is not accepted as an
//! untrusted ZIP archive or as an installation package. LBAs always refer
//! to the original, uncompressed 512-byte sectors.
use alloc::{boxed::Box, vec, vec::Vec};
mod branch;
mod shared;
pub use shared::pack_shared;

const MAGIC: &[u8; 8] = b"ORBVOL01";
const SECTOR: usize = 512;
const BLOCK: usize = 1 << 20;
const HEADER: usize = 12;

/// Bound the uncompressed volume, index length and per-read CPU work.
pub const MAX_BYTES: usize = 128 << 20;

fn valid(size: usize) -> bool {
    (SECTOR..=MAX_BYTES).contains(&size) && size.is_multiple_of(SECTOR)
}

/// Encode an immutable FAT delivery in the host build. The offset table
/// ends with an explicit sentinel, so every compressed block has a length.
pub fn pack(image: &[u8]) -> Option<Vec<u8>> {
    if !valid(image.len()) {
        return None;
    }
    let n = image.len().div_ceil(BLOCK);
    let mut out = vec![0u8; HEADER + (n + 1) * 4];
    out[..8].copy_from_slice(MAGIC);
    out[8..12].copy_from_slice(&(image.len() as u32).to_le_bytes());
    for (i, chunk) in image.chunks(BLOCK).enumerate() {
        let start = out.len() as u32;
        let at = HEADER + i * 4;
        out[at..at + 4].copy_from_slice(&start.to_le_bytes());
        out.extend_from_slice(&miniz_oxide::deflate::compress_to_vec_zlib(chunk, 8));
    }
    let at = HEADER + n * 4;
    let end = out.len() as u32;
    out[at..at + 4].copy_from_slice(&end.to_le_bytes());
    Some(out)
}

/// Read-only cache with two fixed blocks for ordinary packages or up to
/// six shared blocks on a volume with repeated library content.
pub struct Volume<'a> {
    encoded: &'a [u8],
    bytes: usize,
    first: Vec<u8>,
    recent: Option<(usize, Vec<u8>)>,
    shared: Option<Box<shared::View<'a>>>,
}

fn word(input: &[u8], start: usize) -> Option<usize> {
    Some(u32::from_le_bytes(input.get(start..start + 4)?.try_into().ok()?) as usize)
}

impl<'a> Volume<'a> {
    /// Validate the complete, monotonic index without allocating data pages.
    /// Each payload has a zlib integrity check on its first read.
    pub fn open(encoded: &'a [u8]) -> Option<Self> {
        if encoded.starts_with(shared::MAGIC) || encoded.starts_with(shared::FILTERED) {
            return Some(Self {
                encoded, bytes: word(encoded, 12)?, first: Vec::new(), recent: None,
                shared: Some(Box::new(shared::View::open(encoded)?)),
            });
        }
        if !encoded.starts_with(MAGIC) {
            return None;
        }
        let bytes = word(encoded, 8)?;
        if !valid(bytes) {
            return None;
        }
        let n = bytes.div_ceil(BLOCK);
        let mut previous = HEADER + (n + 1) * 4;
        if word(encoded, HEADER)? != previous {
            return None;
        }
        for index in 1..=n {
            let at = word(encoded, HEADER + index * 4)?;
            let len = at.checked_sub(previous)?;
            if !(6..=BLOCK + 65536).contains(&len) {
                return None;
            }
            previous = at;
        }
        if previous != encoded.len() {
            return None;
        }
        Some(Self {
            encoded,
            bytes,
            first: Vec::new(),
            recent: None,
            shared: None,
        })
    }

    fn inflate(&self, index: usize) -> Option<Vec<u8>> {
        let cursor = HEADER + index * 4;
        let start = word(self.encoded, cursor)?;
        let end = word(self.encoded, cursor + 4)?;
        let size = (self.bytes - index * BLOCK).min(BLOCK);
        let block = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(
            self.encoded.get(start..end)?,
            size,
        )
        .ok()?;
        (block.len() == size).then_some(block)
    }

    /// Borrow one complete verified sector. A failed read leaves the
    /// previous cached block intact and never returns its contents for a
    /// different LBA.
    pub fn sector(&mut self, lba: u32) -> Option<&[u8; 512]> {
        let at = (lba as usize).checked_mul(SECTOR)?;
        if at >= self.bytes {
            return None;
        }
        if let Some(shared) = &mut self.shared {
            return shared.sector(at);
        }
        let index = at / BLOCK;
        let data = if index == 0 {
            if self.first.is_empty() {
                self.first = self.inflate(0)?;
            }
            &self.first
        } else {
            if self.recent.as_ref().is_none_or(|(i, _)| *i != index) {
                self.recent = Some((index, self.inflate(index)?));
            }
            &self.recent.as_ref()?.1
        };
        let within = at % BLOCK;
        data.get(within..within + SECTOR)?.try_into().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn random_access_does_not_mix_metadata_tail_and_replaced_cache() {
        let image: Vec<u8> = (0..BLOCK * 2 + SECTOR)
            .map(|i| (i.wrapping_mul(13) / 257) as u8)
            .collect();
        let blob = pack(&image).unwrap();
        let mut view = Volume::open(&blob).unwrap();
        assert_eq!(view.first.len(), 0);
        let chunk = (BLOCK / SECTOR) as u32;
        for lba in [
            chunk,
            0,
            chunk + 1,
            chunk - 1,
            2 * chunk,
            1,
            2 * chunk - 1,
            0,
        ] {
            let at = lba as usize * SECTOR;
            assert_eq!(
                view.sector(lba).unwrap().as_slice(),
                &image[at..at + SECTOR]
            );
        }
        assert!(view.sector(2 * chunk + 1).is_none());
        assert!(view.sector(u32::MAX).is_none());
    }
    #[test]
    fn bad_index_or_declared_size_and_short_or_expanding_streams_are_rejected() {
        assert!(pack(&[]).is_none());
        assert!(pack(&[0; 513]).is_none());
        let data = pack(&[8; 1024]).unwrap();
        for end in 0..data.len() {
            assert!(Volume::open(&data[..end]).is_none());
        }
        for index in [0, 11, 12, 16] {
            let mut broken = data.clone();
            broken[index] ^= 0x80;
            assert!(Volume::open(&broken).is_none());
        }
        for size in [512u32, 1536] {
            let mut broken = data.clone();
            broken[8..12].copy_from_slice(&size.to_le_bytes());
            assert!(Volume::open(&broken).unwrap().sector(0).is_none());
        }
    }
    #[test]
    fn bad_block_does_not_poison_a_verified_neighbor() {
        let mut data = pack(&vec![42; 2 * BLOCK + SECTOR]).unwrap();
        *data.last_mut().unwrap() ^= 1;
        let mut view = Volume::open(&data).unwrap();
        assert_eq!(view.sector(2048), Some(&[42; 512]));
        assert!(view.sector(4096).is_none());
        assert_eq!(view.sector(2048), Some(&[42; 512]));
        assert_eq!(view.sector(0), Some(&[42; 512]));
    }
}
