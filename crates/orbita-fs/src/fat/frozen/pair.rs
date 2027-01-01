//! Explicitly scoped to an observed read of a frozen volume. Metadata,
//! ordinary file operations, default file handles and the usual mount
//! interface retain the 128-sector bound.
use super::{Arc, FatReadMount, FatVolume, FsError, MediaEpoch, ReadPartition, SECTOR, SectorDevice, View, error};

/// A driver that can receive multiple consecutive buffers under one status.
/// This capability is never inferred from the existence of a mount.
pub trait PairedReadPartition: ReadPartition {
    /// Opt a specific driver into larger observed archive reads. The normal
    /// read path and explicit program-file pairs retain their existing limits.
    #[cfg(feature = "protected-read-quad")]
    const ARCHIVE_QUADS: bool = false;

    /// Independently allow an explicitly enabled program handle to read
    /// exactly 512 sectors. This does not grant larger archive transfers.
    #[cfg(feature = "protected-file-quad")]
    const PROGRAM_QUADS: bool = false;

    /// Permit one exact 1024-sector program command without widening
    /// archive requests or smaller commands on any other handle.
    #[cfg(feature = "protected-file-512k")]
    const PROGRAM_512K: bool = false;

    /// Exactly 129–256 sectors (up to 512 or exactly 1024 with the respective grant)
    /// under a single read-only command. Verify the
    /// original connection and pass its current epoch to `live` between
    /// stages and before returning.
    /// As for [ReadPartition::read_with_work], work is optional and may
    /// run once even on failure. No retry, partial success or extra reads.
    fn read_pair_with_work(
        &mut self, lba: u32, out: &mut [u8], work: &mut dyn FnMut(),
        live: &dyn Fn(&Arc<MediaEpoch>) -> bool,
    ) -> bool;
}

/// Completed payload commands in one observed read. Excludes metadata.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PairedReads {
    /// Total successful payload commands, counting a pair once.
    pub commands: u64,
    /// Commands with two data transfers.
    pub pairs: u64,
    /// Commands with three or four data transfers, including a partial tail.
    #[cfg(feature = "protected-read-quad")]
    pub quads: u64,
    /// Whole payload sectors, including padding in the final sector.
    pub sectors: u64,
}

struct Paired<'a, 'b, D, const PROGRAM: bool> {
    inner: &'a mut View<'b, D>,
    reads: PairedReads,
}

// Only after a file has proved that all requested sectors belong to a single
// validated physical run. Reuse the same epoch and exact command protocol.
#[cfg(feature = "protected-file-pair")]
pub(super) fn program<D: PairedReadPartition>(
    view: &mut View<'_, D>, lba: u32, dst: &mut [u8],
    #[cfg(feature = "protected-file-work")] work: &mut dyn FnMut(),
) -> bool {
    let mut expected = PairedReads { commands: 1, ..PairedReads::default() };
    match dst.len() / SECTOR {
        256 => expected.pairs = 1,
        #[cfg(feature = "protected-file-quad")]
        512 if D::PROGRAM_QUADS => expected.quads = 1,
        #[cfg(feature = "protected-file-512k")]
        1024 if D::PROGRAM_512K => {}
        _ => return false,
    }
    expected.sectors = (dst.len() / SECTOR) as u64;
    let mut pair = Paired::<D, true> { inner: view, reads: PairedReads::default() };
    #[cfg(not(feature = "protected-file-work"))]
    let work = &mut || {};
    pair.read_sectors_with_work(lba, dst, work) && pair.reads == expected
}

impl<D: PairedReadPartition> FatReadMount<D> {
    /// Allow the first FAT32 link miss of an observed archive read to
    /// use the bounded metadata window from [Self::with_archive_links].
    /// Only payload commands count toward [PairedReads]. Both paths
    /// use the same frozen generation. Authenticate all returned data.
    #[cfg(feature = "protected-archive-links")]
    pub fn with_paired_archive_links<T>(
        &self, read: impl FnOnce(&mut FatVolume<'_>) -> Result<T, FsError>,
    ) -> Result<(T, PairedReads), FsError> {
        self.with_paired_volume(|volume| {
            volume.media.archive_links = true;
            read(volume)
        })
    }

    /// Like [Self::with_volume] but allow an observer to consume up to
    /// 256 consecutive sectors per command, or 512 for a driver explicitly
    /// supporting ARCHIVE_QUADS. A failed read retires the mount. Always
    /// authenticate the returned contents before use.
    pub fn with_paired_volume<T>(
        &self, read: impl FnOnce(&mut FatVolume<'_>) -> Result<T, FsError>,
    ) -> Result<(T, PairedReads), FsError> {
        self.inner.access(None, |inner| {
            let sectors = inner.epoch.sectors;
            let mut pair = Paired::<D, false> { inner, reads: PairedReads::default() };
            let mut volume = FatVolume::mount(&mut pair).map_err(error)?;
            if volume.media.volume_sectors > sectors {
                return Err(FsError::Unsupported);
            }
            let result = read(&mut volume)?;
            Ok((result, pair.reads))
        })
    }
}

impl<D: PairedReadPartition, const PROGRAM: bool> SectorDevice for Paired<'_, '_, D, PROGRAM> {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
        self.inner.read_sector(lba, out)
    }

    fn read_sectors(&mut self, lba: u32, out: &mut [u8]) -> bool {
        self.inner.read_sectors(lba, out)
    }

    fn write_sector(&mut self, _: u32, _: &[u8; SECTOR]) -> bool {
        false
    }

    fn preferred_read_sectors(&self) -> usize {
        #[cfg(feature = "protected-read-quad")]
        if !PROGRAM && D::ARCHIVE_QUADS {
            return 512;
        }
        #[cfg(feature = "protected-file-quad")]
        if PROGRAM && D::PROGRAM_QUADS {
            return 512;
        }
        256
    }

    fn read_sectors_with_work(&mut self, lba: u32, out: &mut [u8], work: &mut dyn FnMut()) -> bool {
        let count = out.len() / SECTOR;
        if count <= 128 {
            if !self.inner.read_sectors_with_work(lba, out, work) {
                out.fill(0);
                return false;
            }
        } else {
            let epoch = self.inner.epoch;
            let allowed = count <= self.preferred_read_sectors();
            #[cfg(feature = "protected-file-512k")]
            let allowed = allowed || (PROGRAM && D::PROGRAM_512K && count == 1024);
            if !allowed || !out.len().is_multiple_of(SECTOR)
                || lba.checked_add(count as u32).is_none_or(|end| end > epoch.sectors)
                || !self.inner.current()
            {
                out.fill(0);
                return false;
            }
            let live = |current: &Arc<MediaEpoch>| epoch.live() && Arc::ptr_eq(current, epoch);
            if !self.inner.device.read_pair_with_work(lba, out, work, &live)
                || !self.inner.current()
            {
                epoch.retire();
                out.fill(0);
                return false;
            }
            if count <= 256 {
                self.reads.pairs += 1;
            }
            #[cfg(feature = "protected-read-quad")]
            if (257..=512).contains(&count) {
                self.reads.quads += 1;
            }
        }
        self.reads.commands += 1;
        self.reads.sectors += count as u64;
        true
    }
}
