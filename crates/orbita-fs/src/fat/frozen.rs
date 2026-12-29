//! Keep one opened partition, its writer exclusion and its live media
//! identity together. This mechanism does not grant execute permission or
//! authenticate hostile hardware. The storage owner must enforce the
//! [ReadPartition] contract before selecting this path.
use super::{FatDirEntry, FatError, FatFileMap, FatVolume, SECTOR, SectorDevice};
use crate::{BlockDeviceError, FileSource, FsError};
use alloc::{sync::Arc, vec::Vec};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use spin::Mutex;

const FROZEN: usize = usize::MAX;

/// One connected partition incarnation. Allocate a fresh object on each
/// attachment, media change or remount. All writable opens, including a
/// persistent profile, must share this exact gate for the whole device.
pub struct MediaEpoch {
    sectors: u32,
    retired: AtomicBool,
    use_count: AtomicUsize,
}

impl MediaEpoch {
    /// Bind the capacity of a previously verified partition in 512-byte
    /// sectors. A capacity alone does not certify read-only access.
    pub fn new(sectors: u32) -> Arc<Self> {
        Arc::new(Self {
            sectors,
            retired: AtomicBool::new(false),
            use_count: AtomicUsize::new(0),
        })
    }

    /// Retire this generation before removing or replacing the device.
    /// Old open files can never rebind, even on an identical replacement.
    pub fn retire(&self) {
        self.retired.store(true, Ordering::Release);
    }

    fn live(&self) -> bool {
        !self.retired.load(Ordering::Acquire)
    }

    /// Reserve an already authorized writer before any mutation is
    /// possible. This token does not itself provide a write interface.
    pub fn reserve_writer(self: &Arc<Self>) -> Result<Writer, FsError> {
        self.use_count.try_update(Ordering::AcqRel, Ordering::Acquire, |count| {
            (count < FROZEN - 1).then(|| count + 1)
        }).map_err(|_| FsError::Busy)?;
        let reservation = Writer(self.clone());
        if !self.live() {
            return Err(FsError::InvalidHandle);
        }
        Ok(reservation)
    }
}

/// Retain across every duplicate until the last outstanding write has
/// finished. No reader can freeze this generation while a writer exists.
#[must_use]
pub struct Writer(Arc<MediaEpoch>);

impl Drop for Writer {
    fn drop(&mut self) {
        self.0.use_count.fetch_sub(1, Ordering::AcqRel);
    }
}

/// A trusted, previously selected physical partition. The driver must
/// return the same [MediaEpoch] only while the medium cannot change behind
/// its back. Refuse ambiguous identity, mutable media and unavailable
/// change detection. Every access path must honor the same writer gate.
pub trait ReadPartition: Send {
    /// No I/O or locking. Return None on loss of identity or read-only
    /// guarantees. Retire the old epoch immediately on a change event.
    fn current(&self) -> Option<&Arc<MediaEpoch>>;

    /// Exactly one bounded transfer, at most 128 sectors. All LBAs are
    /// partition-relative. Never retry on a replacement device.
    fn read(&mut self, lba: u32, out: &mut [u8]) -> bool;
}

/// A read-only mount with exclusive ownership of the transport.
pub struct FatReadMount<D> {
    inner: Arc<Owner<D>>,
}

struct Owner<D> {
    epoch: Arc<MediaEpoch>,
    slot: Mutex<Option<D>>,
}

impl<D> Drop for Owner<D> {
    fn drop(&mut self) {
        drop(self.slot.get_mut().take());
        self.epoch.use_count.store(0, Ordering::Release);
    }
}

impl<D: ReadPartition> FatReadMount<D> {
    /// Freeze the physical owner before the first metadata read.
    pub fn new(device: D) -> Result<Self, FsError> {
        let epoch = device.current().cloned().ok_or(FsError::Unsupported)?;
        if epoch.sectors == 0 || !epoch.live() {
            return Err(FsError::InvalidHandle);
        }
        epoch.use_count.compare_exchange(0, FROZEN, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| FsError::Busy)?;
        let inner = Arc::new(Owner { epoch, slot: Mutex::new(Some(device)) });
        inner.access(|_| Ok(()))?;
        Ok(Self { inner })
    }

    /// Recheck a literal path and the selected directory entry, checking
    /// all chain ownership before returning a file. Reads only metadata.
    pub fn open(&self, path: &str, entry: &FatDirEntry) -> Result<FatReadFile<D>, FsError> {
        let rest = path.strip_prefix('/').ok_or(FsError::InvalidPath)?;
        if path.len() > 4096 || rest.split('/').count() > 64
            || rest.split('/').any(|p| matches!(p, "" | "." | "..") || p.contains(['\\', '\0']))
            || rest.rsplit('/').next() != Some(entry.name.as_str())
        {
            return Err(FsError::InvalidPath);
        }
        let map = self.inner.access(|view| {
            let capacity = u64::from(view.epoch.sectors);
            let mut volume = FatVolume::mount(view)?;
            if u64::from(volume.media.volume_sectors) > capacity {
                return Err(FatError::UnsupportedGeometry);
            }
            volume.map_file(path, entry)
        })?;
        Ok(FatReadFile { map, inner: self.inner.clone() })
    }

    /// Permanently invalidate this mount and every file it issued.
    pub fn retire(&self) {
        self.inner.epoch.retire();
    }
}

/// One immutable file. Dropping a directory entry or the mount handle
/// does not release its reservation until the final open file closes.
pub struct FatReadFile<D> {
    map: FatFileMap,
    inner: Arc<Owner<D>>,
}

impl<D: ReadPartition> FileSource for FatReadFile<D> {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        Err(FsError::Unsupported)
    }

    fn range_len(&self) -> Option<usize> {
        Some(self.map.len())
    }

    fn range_failed(&self) -> bool {
        let epoch = &self.inner.epoch;
        if let Some(slot) = self.inner.slot.try_lock()
            && let Some(device) = slot.as_ref()
            && device.current().is_none_or(|e| !Arc::ptr_eq(epoch, e))
        {
            epoch.retire();
        }
        !epoch.live()
    }

    fn read_at(&self, offset: usize, out: &mut [u8]) -> Result<usize, FsError> {
        if offset.checked_add(out.len()).is_none_or(|end| end > self.map.len()) {
            return Err(FsError::Corrupted);
        }
        let result = self.inner.access(|view| self.map.read_at(view, offset, out));
        if result.is_err() {
            out.fill(0);
        }
        result
    }
}

impl<D: ReadPartition> Owner<D> {
    fn access<T>(&self, work: impl FnOnce(&mut View<'_, D>) -> Result<T, FatError>) -> Result<T, FsError> {
        if !self.epoch.live() {
            return Err(FsError::InvalidHandle);
        }
        // Move the device out of its slot. A conflicting or recursive call
        // observes Busy. No spinlock is held during any sector transfer.
        let mut device = self.slot.try_lock().and_then(|mut slot| slot.take()).ok_or(FsError::Busy)?;
        let mut view = View { epoch: &self.epoch, device: &mut device };
        let result = if view.current() { work(&mut view) } else { Err(FatError::Io) };
        // Retire before returning the port so another reader cannot race
        // a failed command or continue on a newly attached medium.
        if !view.current() || matches!(result, Err(FatError::Io)) {
            self.epoch.retire();
        }
        *self.slot.lock() = Some(device);
        if !self.epoch.live() {
            return Err(FsError::Device(BlockDeviceError::IoError));
        }
        result.map_err(|failure| match failure {
            FatError::NotFound => FsError::NotFound,
            FatError::UnsupportedGeometry => FsError::Unsupported,
            _ => FsError::Corrupted,
        })
    }
}

struct View<'a, D> {
    epoch: &'a Arc<MediaEpoch>,
    device: &'a mut D,
}

impl<D: ReadPartition> View<'_, D> {
    fn current(&self) -> bool {
        self.epoch.live() && self.device.current().is_some_and(|e| Arc::ptr_eq(e, self.epoch))
    }
}

impl<D: ReadPartition> SectorDevice for View<'_, D> {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
        self.read_sectors(lba, out)
    }

    fn read_sectors(&mut self, lba: u32, out: &mut [u8]) -> bool {
        let count = out.len() / SECTOR;
        if !out.len().is_multiple_of(SECTOR) || !(1..=128).contains(&count)
            || lba.checked_add(count as u32).is_none_or(|end| end > self.epoch.sectors)
            || !self.current()
        {
            return false;
        }
        let ok = self.device.read(lba, out);
        self.current() && ok
    }

    fn write_sector(&mut self, _: u32, _: &[u8; SECTOR]) -> bool {
        false
    }
}

#[cfg(test)]
mod tests;
