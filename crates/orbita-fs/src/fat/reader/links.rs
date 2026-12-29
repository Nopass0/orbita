//! One short-lived FAT32 window for an observed read on a frozen volume.
//! The span is a hint about metadata locality, never a map of file data.
use super::{FatError, FatVolume, Mode, SECTOR, Vec};
use crate::fat::FatKind;
use alloc::collections::TryReserveError;

const ENTRIES: u64 = (SECTOR / 4) as u64;

pub(super) struct Window {
    lba: u64,
    sectors: usize,
    bytes: Vec<u8>,
}

impl Window {
    pub(super) fn reserve(
        volume: &FatVolume<'_>,
        mode: &Mode,
        cluster: u32,
        clusters: usize,
        reserve: impl FnOnce(&mut Vec<u8>, usize) -> Result<(), TryReserveError>,
    ) -> Option<Self> {
        let media = &volume.media;
        if !media.archive_links
            || !matches!(mode, Mode::Observed)
            || media.kind != FatKind::Fat32
            || clusters < 2
        {
            return None;
        }
        // The last data cluster needs no successor in an observed read.
        // mount() checked the entry count against one FAT and selected the
        // active copy even when mirroring is disabled. Exclude spare sectors.
        let last =
            (u64::from(cluster) + clusters as u64 - 2).min(u64::from(media.total_clusters) + 1);
        let mut lba = media.fat_start_lba + u64::from(cluster) / ENTRIES;
        if lba == media.cache_lba {
            lba += 1;
        }
        let end = media.fat_start_lba + last / ENTRIES + 1;
        let limit = volume.device.preferred_read_sectors().clamp(1, 128);
        let sectors = ((end - lba) as usize).min(limit);
        if sectors < 2 {
            return None;
        }
        let mut bytes = Vec::new();
        reserve(&mut bytes, sectors * SECTOR).ok()?;
        Some(Self {
            lba,
            sectors,
            bytes,
        })
    }

    // Only a real link miss triggers I/O. FileCursor drops this window on
    // the first fragmented link, and next_cluster still decodes every entry.
    pub(super) fn prime(
        &mut self,
        volume: &mut FatVolume<'_>,
        cluster: u32,
    ) -> Result<(), FatError> {
        let media = &mut volume.media;
        let sector = media.fat_start_lba + u64::from(cluster) / ENTRIES;
        if media.cache_lba == sector
            || sector < self.lba
            || sector >= self.lba + self.sectors as u64
        {
            return Ok(());
        }
        if self.bytes.is_empty() {
            self.bytes.resize(self.sectors * SECTOR, 0);
            let start = u32::try_from(self.lba).map_err(|_| FatError::BadClusterChain)?;
            if !volume.device.read_sectors(start, &mut self.bytes) {
                return Err(FatError::Io);
            }
        }
        let offset = (sector - self.lba) as usize * SECTOR;
        media
            .cache
            .copy_from_slice(&self.bytes[offset..offset + SECTOR]);
        media.cache_lba = sector;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
