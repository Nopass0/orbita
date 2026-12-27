use super::{FatDirEntry, FatError, FatKind, FatVolume, SECTOR};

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

        // next_cluster keeps the most recent FAT sector, so the linear walk
        // reads at most one sector per 256 FAT16 entries or 128 FAT32 entries.
        for cluster in first..last {
            if self.next_cluster(cluster)? != Some(cluster + 1) {
                return Err(FatError::BadClusterChain);
            }
        }
        if self.next_cluster(last)?.is_some() {
            return Err(FatError::BadClusterChain);
        }
        Ok((lba, expected_bytes))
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
