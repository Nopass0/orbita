use super::{FatDirEntry, FatError, FatKind, FatVolume, SECTOR};
use alloc::vec::Vec;

// Stay inside the ordinary 64 KiB transport limit. A metadata lookup
// must not claim the optional AHCI streaming window before the header.
const FAT_BATCH_SECTORS: u32 = 128;
const SMALL_BATCH_SECTORS: u32 = 16;

impl FatVolume<'_> {
    /// Locate a nonempty, contiguous FAT16 or FAT32 file using only directory
    /// and FAT sectors. The returned pair is the first 512-byte sector relative
    /// to the mounted device and the exact file length, excluding padding.
    ///
    /// The length must equal `expected_bytes`. Every link, including the final
    /// end-of-chain marker, is checked before returning a range. Keep the medium
    /// unchanged while using it and validate file contents separately.
    pub fn contiguous_extent(
        &mut self,
        path: &str,
        expected_bytes: u64,
    ) -> Result<(u64, u64), FatError> {
        if self.kind == FatKind::Fat12 {
            return Err(FatError::UnsupportedGeometry);
        }
        if expected_bytes == 0 || expected_bytes > u64::from(u32::MAX) {
            return Err(FatError::BadClusterChain);
        }
        let file = self.extent_file(path)?;
        if u64::from(file.size) != expected_bytes {
            return Err(FatError::BadClusterChain);
        }

        let first = file.first_cluster;
        let cluster_bytes = self.sectors_per_cluster * SECTOR as u64;
        let count = expected_bytes.div_ceil(cluster_bytes);
        let last =
            u32::try_from(u64::from(first) + count - 1).map_err(|_| FatError::BadClusterChain)?;
        // Mount counts only whole clusters inside the BPB volume. With a
        // consecutive chain, checking both endpoints covers the entire run.
        if !self.is_data_cluster(first) || !self.is_data_cluster(last) {
            return Err(FatError::BadClusterChain);
        }
        let lba = self.cluster_lba(first);
        let last_sector = lba + (expected_bytes - 1) / SECTOR as u64;
        u32::try_from(last_sector).map_err(|_| FatError::BadClusterChain)?;

        self.check_extent_chain(first, last)?;
        Ok((lba, expected_bytes))
    }

    fn check_extent_chain(&mut self, first: u32, last: u32) -> Result<(), FatError> {
        let per_sector = match self.kind {
            FatKind::Fat16 => 256,
            FatKind::Fat32 => 128,
            FatKind::Fat12 => return Err(FatError::UnsupportedGeometry),
        };
        // Mount proved the active FAT covers every data cluster. Both
        // endpoints are valid, so even the last batch stays in that copy.
        let final_sector = last / per_sector;
        let end = self.fat_start_lba.checked_add(u64::from(final_sector))
            .filter(|&lba| lba < self.root_dir_lba)
            .ok_or(FatError::BadClusterChain)?;
        u32::try_from(end).map_err(|_| FatError::BadClusterChain)?;

        // Reuse a sector already fetched by directory traversal. Small
        // ranges and allocation failures keep the ordinary cached walk.
        let mut cluster = first;
        let mut batch = Vec::new();
        let mut sectors = (final_sector - first / per_sector + 1).min(FAT_BATCH_SECTORS);
        while sectors > 1 {
            let bytes = sectors as usize * SECTOR;
            if batch.try_reserve_exact(bytes).is_ok() {
                batch.resize(bytes, 0);
                break;
            }
            if sectors <= SMALL_BATCH_SECTORS {
                break;
            }
            sectors = SMALL_BATCH_SECTORS;
        }
        while cluster <= last {
            let sector = cluster / per_sector;
            let lba = self.fat_start_lba + u64::from(sector);
            let count = if self.cache_lba == lba || batch.is_empty() {
                1
            } else {
                (final_sector - sector + 1).min(sectors)
            };
            if count > 1 && !self.device.read_sectors(lba as u32, &mut batch[..count as usize * SECTOR]) {
                return Err(FatError::Io);
            }
            // Only publish complete reads to the one-sector cache. Decode
            // links through next_cluster so FAT32 masking and EOC checks
            // stay identical for directory and file chains.
            for index in 0..count {
                if count > 1 {
                    let start = index as usize * SECTOR;
                    self.cache.copy_from_slice(&batch[start..start + SECTOR]);
                    self.cache_lba = lba + u64::from(index);
                }
                let until = ((sector + index + 1) * per_sector).min(last + 1);
                for current in cluster..until {
                    if self.next_cluster(current)? != (current < last).then_some(current + 1) {
                        return Err(FatError::BadClusterChain);
                    }
                }
                cluster = until;
            }
        }
        Ok(())
    }

    fn extent_file(&mut self, path: &str) -> Result<FatDirEntry, FatError> {
        if path.ends_with('/') {
            return Err(FatError::NotFound);
        }
        let mut directory = None;
        let mut parts = path.split('/').filter(|part| !part.is_empty()).peekable();
        while let Some(name) = parts.next() {
            let want_dir = parts.peek().is_some();
            let mut found = None;
            self.visit_directory(directory, |entry| {
                if found.is_none()
                    && entry.is_dir == want_dir
                    && entry.name.eq_ignore_ascii_case(name)
                {
                    found = Some(entry);
                }
            })?;
            let entry = found.ok_or(FatError::NotFound)?;
            if !want_dir {
                return Ok(entry);
            }
            directory = Some(entry.first_cluster);
        }
        Err(FatError::NotFound)
    }
}

#[cfg(test)]
mod tests;
