//! Bounded reads of installed images. Only the launch path can use a hot
//! version. Ordinary reads still inspect the disk, including after errors.
use super::super::read::ChainError;
use super::*;
use alloc::sync::Arc;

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

    fn read_image(&mut self, inode: Inode) -> Result<Vec<u8>, Error> {
        if inode.kind != INODE_KIND_FILE {
            return Err(Error::InvalidRecord);
        }
        let length = inode.size as usize;
        if !(1..=MAX_IMAGE_BYTES).contains(&length) {
            return Err(Error::InvalidLength);
        }
        self.fs
            .read_chain(self.device, &inode)
            .map_err(|error| match error {
                ChainError::Invalid => Error::InvalidRecord,
                ChainError::Storage | ChainError::Allocation => Error::Storage,
            })
    }
}
