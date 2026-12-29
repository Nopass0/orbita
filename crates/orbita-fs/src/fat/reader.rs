//! Incremental and whole-file reads share a single FAT walk, buffer and
//! observer pipeline. There is no device request in flight between steps.
use super::{FatDirEntry, FatError, FatVolume, Media, Observer, SECTOR, SectorDevice};
use alloc::vec::Vec;

#[cfg(feature = "protected-archive-links")]
mod links;

/// A checked, single-use reader on a stable, read-only FAT device.
/// Drop it to cancel. The device, cache and any partial data are then released.
pub struct FatReader<D: SectorDevice> {
    active: Option<Active<D>>,
}

struct Active<D> {
    disk: D,
    media: Media,
    file: FileCursor,
}

impl<D: SectorDevice> FatReader<D> {
    /// Recheck the path and original entry, then reserve a single destination.
    /// No file data is read until [Self::step]. The caller must keep the
    /// medium unchanged and still verify the contents before use.
    pub fn open(mut disk: D, path: &str, expected: &FatDirEntry) -> Result<Self, FatError> {
        let mut volume = FatVolume::mount(&mut disk)?;
        let entry = volume.find_file(path, Some(expected))?;
        let file = FileCursor::new(&volume, entry, Mode::Checked)?;
        let media = volume.media;
        Ok(Self {
            active: Some(Active { disk, media, file }),
        })
    }

    /// Read at most `max_bytes` of payload sectors, rounded down to a multiple
    /// of 512 (at least one sector for a nonempty file). FAT metadata reads
    /// are additional. Return `None` if another step is needed or the exact,
    /// unpadded file after verifying its end-of-chain marker.
    ///
    /// The observer receives completed bytes once, in order. A pending block
    /// can be delivered during the next step's first request (`true` while
    /// inside the driver). Never access this device from the observer. Discard
    /// all observations on cancellation or error. Success and errors close
    /// the reader, and any later step returns [FatError::ReaderClosed].
    pub fn step(
        &mut self,
        max_bytes: usize,
        observe: &mut dyn FnMut(&[u8], bool),
    ) -> Result<Option<Vec<u8>>, FatError> {
        let Active {
            mut disk,
            media,
            mut file,
        } = self.active.take().ok_or(FatError::ReaderClosed)?;
        let mut volume = FatVolume {
            device: &mut disk,
            media,
        };
        if file.advance(&mut volume, max_bytes, Some(observe))? {
            return Ok(Some(file.out));
        }
        let media = volume.media;
        self.active = Some(Active { disk, media, file });
        Ok(None)
    }
}

impl FatVolume<'_> {
    pub(super) fn read_matching(
        &mut self,
        path: &str,
        expected: Option<&FatDirEntry>,
        observer: Option<&mut Observer<'_>>,
    ) -> Result<Vec<u8>, FatError> {
        let entry = self.find_file(path, expected)?;
        let mode = if observer.is_some() {
            Mode::Observed
        } else {
            Mode::Plain
        };
        let mut file = FileCursor::new(self, entry, mode)?;
        file.advance(self, usize::MAX, observer)?;
        Ok(file.out)
    }
}

// Whole-file calls historically stop at the directory length. A staged
// launch also requires an exact chain with no trailing allocation.
enum Mode {
    Plain,
    Observed,
    Checked,
}

struct FileCursor {
    out: Vec<u8>,
    observed: usize,
    size: usize,
    padded: usize,
    cluster: u32,
    within: usize,
    checkpoint: u32,
    run_bytes: usize,
    strict: bool,
    #[cfg(feature = "protected-archive-links")]
    links: Option<links::Window>,
}

impl FileCursor {
    fn new(volume: &FatVolume<'_>, entry: FatDirEntry, mode: Mode) -> Result<Self, FatError> {
        let size = entry.size as usize;
        let cluster = entry.first_cluster;
        let strict = matches!(mode, Mode::Checked);
        let cluster_bytes = volume.media.sectors_per_cluster as usize * SECTOR;
        if size.div_ceil(cluster_bytes) > volume.media.total_clusters as usize
            || (size > 0 && !volume.is_data_cluster(cluster))
            || (size == 0 && strict && cluster != 0)
        {
            return Err(FatError::BadClusterChain);
        }
        let batch = match mode {
            Mode::Plain => 64 * 1024,
            _ => volume.device.preferred_read_sectors().clamp(1, 512) * SECTOR,
        };
        let padded = size.checked_next_multiple_of(SECTOR).ok_or(FatError::Io)?;
        let mut out = Vec::new();
        out.try_reserve_exact(padded).map_err(|_| FatError::Io)?;
        Ok(Self {
            out,
            observed: 0,
            size,
            padded,
            cluster,
            within: 0,
            checkpoint: cluster,
            run_bytes: (batch / cluster_bytes).max(1) * cluster_bytes,
            strict,
            #[cfg(feature = "protected-archive-links")]
            links: links::Window::reserve(
                volume, &mode, cluster, size.div_ceil(cluster_bytes), Vec::try_reserve_exact,
            ),
        })
    }

    // Preserve the byte offset on a split cluster. Consume each link only
    // once, including at fragmentation, transfer and step boundaries.
    fn next_run(
        &mut self,
        volume: &mut FatVolume<'_>,
        limit: usize,
    ) -> Result<(u32, usize), FatError> {
        let start = volume.cluster_lba(self.cluster) + (self.within / SECTOR) as u64;
        let lba = u32::try_from(start).map_err(|_| FatError::BadClusterChain)?;
        let cluster_bytes = volume.media.sectors_per_cluster as usize * SECTOR;
        let mut bytes = 0;
        loop {
            let take = (limit - bytes).min(cluster_bytes - self.within);
            self.within += take;
            bytes += take;
            if self.out.len() + bytes == self.padded {
                if self.strict && volume.next_cluster(self.cluster)?.is_some() {
                    return Err(FatError::BadClusterChain);
                }
                break;
            }
            if self.within < cluster_bytes {
                break;
            }
            let previous = self.cluster;
            #[cfg(feature = "protected-archive-links")]
            if let Some(links) = &mut self.links {
                links.prime(volume, previous)?;
            }
            let next = volume
                .next_cluster(previous)?
                .ok_or(FatError::BadClusterChain)?;
            if !volume.is_data_cluster(next) || next == self.checkpoint {
                return Err(FatError::BadClusterChain);
            }
            // As for directory chains, reject short cycles early with
            // constant memory. The file length bounds the entire walk.
            if (self.out.len() + bytes).is_power_of_two() {
                self.checkpoint = next;
            }
            self.cluster = next;
            self.within = 0;
            #[cfg(feature = "protected-archive-links")]
            if next != previous + 1 {
                self.links = None;
            }
            if bytes == limit || next != previous + 1 {
                break;
            }
        }
        Ok((lba, bytes))
    }

    fn advance(
        &mut self,
        volume: &mut FatVolume<'_>,
        max_bytes: usize,
        mut observer: Option<&mut Observer<'_>>,
    ) -> Result<bool, FatError> {
        let mut budget = (max_bytes / SECTOR * SECTOR).min(self.padded - self.out.len());
        if budget == 0 && self.size != 0 {
            return Err(FatError::InvalidBudget);
        }
        while budget > 0 {
            let cursor = self.out.len();
            let (lba, bytes) = self.next_run(volume, budget.min(self.run_bytes))?;
            // Initialize only the next destination. A driver can finish
            // hashing the *previous* prefix while this one is in flight.
            self.out.resize(cursor + bytes, 0);
            if let Some(visit) = &mut observer {
                let (prefix, target) = self.out.split_at_mut(cursor);
                let mut pending = (self.observed < cursor).then_some(&prefix[self.observed..]);
                let ok = volume.device.read_sectors_with_work(lba, target, &mut || {
                    if let Some(bytes) = pending.take() {
                        visit(bytes, true);
                    }
                });
                if !ok {
                    return Err(FatError::Io);
                }
                if let Some(bytes) = pending {
                    visit(bytes, false);
                }
                self.observed = cursor;
            } else if !volume.device.read_sectors(lba, &mut self.out[cursor..]) {
                return Err(FatError::Io);
            }
            budget -= bytes;
        }
        if self.out.len() < self.padded {
            return Ok(false);
        }
        self.out.truncate(self.size);
        if let Some(visit) = observer
            && self.observed < self.size
        {
            visit(&self.out[self.observed..], false);
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests;
