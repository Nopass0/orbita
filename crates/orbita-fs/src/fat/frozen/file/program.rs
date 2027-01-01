//! A wider data command is opt-in per file, never inherited from its mount.
use super::{FatReadFile, FsError, ReadPartition, error};
use super::super::{BlockDeviceError, PairedReadPartition, SECTOR, View, pair};

pub(super) type Transfer<D> = fn(
    &mut View<'_, D>, u32, &mut [u8],
    #[cfg(feature = "protected-file-work")] &mut dyn FnMut(),
) -> bool;

impl<D: PairedReadPartition> FatReadFile<D> {
    /// Allow explicit paired requests on this handle. Does not fetch data,
    /// build a map, change normal reads or affect any other file.
    pub fn with_program_pairs(mut self) -> Self {
        self.pair = Some(pair::program::<D>);
        self
    }

    /// Allow 512 sectors only on this specific file and a capable driver.
    /// Archive reads and other program handles keep their own limits.
    #[cfg(feature = "protected-file-quad")]
    pub fn with_program_quads(mut self) -> Self {
        self.quad = D::PROGRAM_QUADS;
        self.with_program_pairs()
    }

    /// Opt only this handle into 1024-sector commands when the driver
    /// supports them. The ordinary paired and quad paths remain available.
    #[cfg(feature = "protected-file-512k")]
    pub fn with_program_512k(mut self) -> Self {
        self.program_512k = D::PROGRAM_512K;
        self.with_program_quads()
    }
}

impl<D: ReadPartition> FatReadFile<D> {
    pub(super) fn program_read<const SECTORS: usize>(
        &self, at: usize, out: &mut [u8],
        #[cfg(feature = "protected-file-work")] work: &mut dyn FnMut(),
    ) -> Result<Option<usize>, FsError> {
        self.issue::<SECTORS>(at, out, #[cfg(feature = "protected-file-work")] work)
            .inspect_err(|_| out.fill(0))
    }

    fn issue<const SECTORS: usize>(
        &self, at: usize, out: &mut [u8],
        #[cfg(feature = "protected-file-work")] work: &mut dyn FnMut(),
    ) -> Result<Option<usize>, FsError> {
        if at.checked_add(out.len()).is_none_or(|end| end > self.entry.size as usize) {
            return Err(FsError::Corrupted);
        }
        if !self.inner.live() {
            return Err(FsError::InvalidHandle);
        }
        let Some(read) = self.pair else { return Ok(None) };
        #[cfg(feature = "protected-file-quad")]
        if SECTORS == 512 && !self.quad {
            return Ok(None);
        }
        #[cfg(feature = "protected-file-512k")]
        if SECTORS == 1024 && !self.program_512k {
            return Ok(None);
        }
        let (map, mut counts, lba) = {
            let mut state = self.state.try_lock().ok_or(FsError::Busy)?;
            if let Some(error) = state.failure {
                return Err(error);
            }
            if state.busy {
                return Err(FsError::Busy);
            }
            // No speculative FAT reads. If the initial header read has not
            // already validated this entire file, use the ordinary path.
            let Some(map) = state.map.as_ref() else { return Ok(None) };
            if out.len() != SECTORS * SECTOR {
                return Ok(None);
            }
            let Some(lba) = map.contiguous_lba(at, out.len()).map_err(error)? else {
                return Ok(None);
            };
            state.busy = true;
            (state.map.take(), state.counts, lba)
        };
        // As in transfer(), the device is removed from its slot while in
        // use. No lock is held across data buffers or the status.
        let result = self.inner.access(None, |view| {
            view.metadata = false;
            let start = view.device.now_ns();
            let ok = read(view, lba, out, #[cfg(feature = "protected-file-work")] work);
            counts.command(false, SECTORS as u64, ok, start, view.device.now_ns());
            if !ok {
                view.epoch.retire();
                return Err(FsError::Device(BlockDeviceError::IoError));
            }
            if SECTORS == 256 {
                counts.pairs = counts.pairs.saturating_add(1);
            }
            #[cfg(feature = "protected-file-quad")]
            if SECTORS == 512 {
                counts.quads = counts.quads.saturating_add(1);
            }
            #[cfg(feature = "protected-file-512k")]
            if SECTORS == 1024 {
                counts.reads_512k = counts.reads_512k.saturating_add(1);
            }
            Ok(out.len())
        });
        self.finish(map, counts, result).map(Some)
    }
}
