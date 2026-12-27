//! Bounded reads of installed images. Only the launch path can use a hot
//! version. Ordinary reads still inspect the disk, including after errors.
use super::super::bit_set;
use super::*;
use alloc::{sync::Arc, vec};

const RUN: usize = 64;
const HOT_BYTES: usize = 4 * 1024 * 1024;

/// A single immutable, committed file version, scoped to this mount.
pub(in crate::diskfs) struct Cached {
    pub(in crate::diskfs) slot: usize,
    version: u64,
    bytes: Arc<Vec<u8>>,
}

impl<D: SectorDevice> ManualPackageStore<'_, D> {
    pub(super) fn remember(&mut self, slot: usize, bytes: Arc<Vec<u8>>) {
        if bytes.capacity() <= HOT_BYTES {
            self.fs.manual_cache = Some(Cached {
                slot,
                version: self.fs.versions[slot],
                bytes,
            });
        }
    }

    /// Look up an installed image for launch. Every publication and unlink
    /// evicts the affected slot. The loader must still validate the executable,
    /// its identity and the caller's permissions on every launch.
    pub fn load_for_launch(
        &mut self,
        name: PackageName<'_>,
    ) -> Result<Option<Arc<Vec<u8>>>, Error> {
        let Some(slot) = self.fs.resolve_index(&name.path()) else {
            return Ok(None);
        };
        if let Some(cached) = &self.fs.manual_cache
            && cached.slot == slot
            && cached.version == self.fs.versions[slot]
        {
            return Ok(Some(cached.bytes.clone()));
        }
        let image = Arc::new(self.read_image(self.fs.inodes[slot])?);
        self.remember(slot, image.clone());
        Ok(Some(image))
    }

    /// Read the exact stored bytes directly from disk, validating file kind,
    /// length and chain. An absent key is distinct from a damaged record.
    pub fn load(&mut self, name: PackageName<'_>) -> Result<Option<Vec<u8>>, Error> {
        let Some(slot) = self.fs.resolve_index(&name.path()) else {
            return Ok(None);
        };
        let result = self.read_image(self.fs.inodes[slot]);
        if result.is_err() {
            self.fs.evict_manual(slot);
        }
        result.map(Some)
    }

    fn allocated(&self, block: u32) -> bool {
        block >= self.fs.data_start_block
            && block < self.fs.total_blocks
            && !bit_set(&self.fs.bitmap, block as usize)
    }

    // Never return speculative bytes. Only the verified successor of the
    // preceding block may contribute payload. A fragment or failed read-ahead
    // shrinks the window, so heavily fragmented chains have bounded overhead.
    fn read_image(&mut self, inode: Inode) -> Result<Vec<u8>, Error> {
        if inode.kind != INODE_KIND_FILE {
            return Err(Error::InvalidRecord);
        }
        let length = inode.size as usize;
        if !(1..=MAX_IMAGE_BYTES).contains(&length) {
            return Err(Error::InvalidLength);
        }
        let blocks = length.div_ceil(BLOCK_PAYLOAD);
        if blocks > (self.fs.total_blocks - self.fs.data_start_block) as usize {
            return Err(Error::InvalidRecord);
        }
        let mut out = Vec::new();
        out.try_reserve_exact(length).map_err(|_| Error::Storage)?;
        let mut window = RUN.min(blocks);
        let mut buf = vec![0u8; window * SECTOR];
        let mut block = inode.first_block;
        while out.len() < length {
            if !self.allocated(block) {
                return Err(Error::InvalidRecord);
            }
            let start = block;
            let cap = window.min((length - out.len()).div_ceil(BLOCK_PAYLOAD));
            let mut count = 1;
            while count < cap
                && start
                    .checked_add(count as u32)
                    .is_some_and(|b| self.allocated(b))
            {
                count += 1;
            }
            if !self.device.read_sectors(start, &mut buf[..count * SECTOR]) {
                if count == 1
                    || !self
                        .device
                        .read_sector(start, (&mut buf[..SECTOR]).try_into().unwrap())
                {
                    return Err(Error::Storage);
                }
                count = 1;
                window = 1;
            }
            for sector in buf[..count * SECTOR].as_chunks::<SECTOR>().0 {
                let take = BLOCK_PAYLOAD.min(length - out.len());
                out.extend_from_slice(&sector[8..8 + take]);
                let next = u32::try_from(u64::from_le_bytes(sector[..8].try_into().unwrap()))
                    .map_err(|_| Error::InvalidRecord)?;
                let sequential = block.checked_add(1) == Some(next);
                block = next;
                if !sequential {
                    window = 1;
                    break;
                }
                window = (window * 2).min(RUN);
            }
        }
        if block != 0 {
            return Err(Error::InvalidRecord);
        }
        Ok(out)
    }
}
