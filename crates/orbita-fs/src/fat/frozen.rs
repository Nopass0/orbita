//! Keep one opened partition, its writer exclusion and its live media
//! identity together. This mechanism does not grant execute permission or
//! authenticate hostile hardware. The storage owner must enforce the
//! [ReadPartition] contract before selecting this path.
use super::{FatDirEntry, FatError, FatFileMap, FatVolume, SECTOR, SectorDevice};
use crate::{BlockDeviceError, FileSource, FsError};
use alloc::{sync::Arc, vec::Vec};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use spin::Mutex;

mod file;
#[cfg(feature = "protected-read-pair")]
mod pair;
#[cfg(feature = "protected-read-pair")]
pub use pair::{PairedReadPartition, PairedReads};
pub use file::{FatReadFile, ReadCounts};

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

    /// Same bounds and identity requirements as [Self::read]. A DMA
    /// driver can run bounded, device-independent work once after issuing
    /// the request. It can also skip it or fail after invoking it. The
    /// callback must not publish unverified data or access the device.
    fn read_with_work(&mut self, lba: u32, out: &mut [u8], _work: &mut dyn FnMut()) -> bool {
        self.read(lba, out)
    }

    /// Monotonic time in ns, or None for a device without a calibrated
    /// clock. The driver must not issue storage I/O to obtain this sample.
    fn now_ns(&self) -> Option<u64> { None }
}

/// A read-only mount with exclusive ownership of the transport.
pub struct FatReadMount<D> {
    inner: Arc<Owner<D>>,
}

pub(crate) struct Owner<D> {
    epoch: Arc<MediaEpoch>,
    slot: Mutex<Option<D>>,
    #[cfg(feature = "resource-table")]
    data_links: Mutex<Option<super::map::VerifiedLinks>>,
}

impl<D> Drop for Owner<D> {
    fn drop(&mut self) {
        drop(self.slot.get_mut().take());
        self.epoch.use_count.store(0, Ordering::Release);
    }
}

impl<D> Clone for FatReadMount<D> {
    fn clone(&self) -> Self {
        Self { inner: self.inner.clone() }
    }
}

impl<D: ReadPartition> FatReadMount<D> {
    /// Freeze the physical owner before the first metadata read.
    pub fn new(device: D) -> Result<Self, FsError> {
        let inner = Owner::freeze(device)?;
        Ok(Self { inner })
    }

    /// Recheck a literal path and the selected directory entry, checking
    /// all chain ownership before returning a file. Reads only metadata.
    pub fn open(&self, path: &str, entry: &FatDirEntry) -> Result<FatReadFile<D>, FsError> {
        let file = self.deferred(path, entry)?;
        file.index()?;
        Ok(file)
    }

    /// Bind an existing directory selection to this generation without
    /// issuing I/O. Check all chains on the first nonempty range request.
    pub fn deferred(&self, path: &str, entry: &FatDirEntry) -> Result<FatReadFile<D>, FsError> {
        if !self.is_live() {
            return Err(FsError::InvalidHandle);
        }
        let rest = path.strip_prefix('/').ok_or(FsError::InvalidPath)?;
        if path.len() > 4096 || rest.split('/').count() > 64
            || rest.split('/').any(|p| matches!(p, "" | "." | "..") || p.contains(['\\', '\0']))
            || rest.rsplit('/').next() != Some(entry.name.as_str())
        {
            return Err(FsError::InvalidPath);
        }
        if entry.is_dir || entry.size == 0 {
            return Err(FsError::Corrupted);
        }
        Ok(FatReadFile::new(self.inner.clone(), path, entry))
    }

    /// Bind immutable data with a shared, lazy snapshot of the mirrored
    /// allocation table. No transport work or table allocation on admission.
    /// Every file still checks its exact name, length and all chain owners.
    /// This snapshot cannot cross a frozen mount, epoch or changed BPB.
    #[cfg(feature = "resource-table")]
    pub fn deferred_data(&self, path: &str, entry: &FatDirEntry) -> Result<FatReadFile<D>, FsError> {
        let mut file = self.deferred(path, entry)?;
        file.shared_links = true;
        Ok(file)
    }

    /// Bind an immutable index and its separate payload to the same
    /// protected mount. Both descriptors start without a map. The first
    /// read can retain verified mirrored FAT links for the other handle.
    /// Each map still validates its own path, entry and all chain owners.
    /// Callers must authenticate the index and every payload they use.
    #[cfg(feature = "resource-table")]
    pub fn deferred_data_pair(
        &self, index: (&str, &FatDirEntry), payload: (&str, &FatDirEntry),
    ) -> Result<(FatReadFile<D>, FatReadFile<D>), FsError> {
        if index.1.first_cluster < 2 || payload.1.first_cluster < 2
            || index.1.first_cluster == payload.1.first_cluster
            || index.0.eq_ignore_ascii_case(payload.0)
        {
            return Err(FsError::Corrupted);
        }
        let index = self.deferred_data(index.0, index.1)?;
        let payload = self.deferred_data(payload.0, payload.1)?;
        Ok((index, payload))
    }

    /// Check this connection without opening the partition or reading a sector.
    pub fn is_live(&self) -> bool {
        self.inner.live()
    }

    /// Use the same frozen partition for directory discovery or an
    /// independently authenticated system volume. No command in this
    /// operation is charged to an individual deferred file.
    pub fn with_volume<T>(
        &self, read: impl FnOnce(&mut FatVolume<'_>) -> Result<T, FsError>,
    ) -> Result<T, FsError> {
        self.inner.access(None, |view| read(&mut view.volume()?))
    }

    /// Like [Self::with_volume], allowing each observed file to batch a
    /// bounded run of FAT32 sectors on its first link cache miss. No
    /// metadata survives the file read. Authenticate all returned data.
    #[cfg(feature = "protected-archive-links")]
    pub fn with_archive_links<T>(
        &self, read: impl FnOnce(&mut FatVolume<'_>) -> Result<T, FsError>,
    ) -> Result<T, FsError> {
        self.inner.access(None, |view| {
            let mut volume = view.volume()?;
            volume.media.archive_links = true;
            read(&mut volume)
        })
    }

    /// Permanently invalidate this mount and every file it issued.
    pub fn retire(&self) {
        self.inner.retire();
    }
}

fn error(failure: FatError) -> FsError {
    match failure {
        FatError::NotFound => FsError::NotFound,
        FatError::UnsupportedGeometry => FsError::Unsupported,
        FatError::Io => FsError::Device(BlockDeviceError::IoError),
        _ => FsError::Corrupted,
    }
}

impl<D: ReadPartition> Owner<D> {
    pub(crate) fn freeze(device: D) -> Result<Arc<Self>, FsError> {
        let epoch = device.current().cloned().ok_or(FsError::Unsupported)?;
        if epoch.sectors == 0 || !epoch.live() {
            return Err(FsError::InvalidHandle);
        }
        epoch.use_count.compare_exchange(0, FROZEN, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| FsError::Busy)?;
        let inner = Arc::new(Owner {
            epoch, slot: Mutex::new(Some(device)),
            #[cfg(feature = "resource-table")]
            data_links: Mutex::new(None),
        });
        inner.access(None, |_| Ok(()))?;
        Ok(inner)
    }

    pub(crate) fn sectors(&self) -> u32 {
        self.epoch.sectors
    }

    pub(crate) fn retire(&self) {
        self.epoch.retire();
        #[cfg(feature = "resource-table")]
        {
            let saved = self.data_links.lock().take();
            drop(saved);
        }
    }

    pub(crate) fn inspect<T>(
        &self, work: impl FnOnce(&mut View<'_, D>) -> Result<T, FsError>,
    ) -> Result<T, FsError> {
        self.access(None, work)
    }

    pub(crate) fn live(&self) -> bool {
        if let Some(slot) = self.slot.try_lock()
            && let Some(device) = slot.as_ref()
            && device.current().is_none_or(|e| !Arc::ptr_eq(&self.epoch, e))
        {
            self.retire();
        }
        self.epoch.live()
    }

    fn access<T>(
        &self, counts: Option<&mut ReadCounts>,
        work: impl FnOnce(&mut View<'_, D>) -> Result<T, FsError>,
    ) -> Result<T, FsError> {
        if !self.epoch.live() {
            return Err(FsError::InvalidHandle);
        }
        // Move the device out of its slot. A conflicting or recursive call
        // observes Busy. No spinlock is held during any sector transfer.
        let mut device = self.slot.try_lock().and_then(|mut slot| slot.take()).ok_or(FsError::Busy)?;
        let mut view = View { epoch: &self.epoch, device: &mut device, counts, metadata: true };
        let result = if view.current() { work(&mut view) } else { Err(FsError::InvalidHandle) };
        // Retire before returning the port so another reader cannot race
        // a failed command or continue on a newly attached medium.
        if !view.current() {
            self.retire();
        }
        *self.slot.lock() = Some(device);
        if !self.epoch.live() {
            return Err(FsError::Device(BlockDeviceError::IoError));
        }
        result
    }
}

pub(crate) struct View<'a, D> {
    epoch: &'a Arc<MediaEpoch>,
    device: &'a mut D,
    counts: Option<&'a mut ReadCounts>,
    metadata: bool,
}

impl<D: ReadPartition> View<'_, D> {
    fn volume(&mut self) -> Result<FatVolume<'_>, FsError> {
        let sectors = self.epoch.sectors;
        let volume = FatVolume::mount(self).map_err(error)?;
        if volume.media.volume_sectors > sectors {
            return Err(FsError::Unsupported);
        }
        Ok(volume)
    }

    fn current(&self) -> bool {
        self.epoch.live() && self.device.current().is_some_and(|e| Arc::ptr_eq(e, self.epoch))
    }
}

impl<D: ReadPartition> View<'_, D> {
    fn transfer(
        &mut self,
        lba: u32,
        out: &mut [u8],
        work: Option<&mut dyn FnMut()>,
    ) -> bool {
        let count = out.len() / SECTOR;
        if !out.len().is_multiple_of(SECTOR) || !(1..=128).contains(&count)
            || lba.checked_add(count as u32).is_none_or(|end| end > self.epoch.sectors)
            || !self.current()
        {
            return false;
        }
        let start = self.counts.as_ref().and_then(|_| self.device.now_ns());
        let ok = match work {
            Some(work) => self.device.read_with_work(lba, out, work),
            None => self.device.read(lba, out),
        };
        if let Some(counts) = self.counts.as_deref_mut() {
            counts.command(self.metadata, count as u64, ok, start, self.device.now_ns());
        }
        if !self.current() || !ok {
            self.epoch.retire();
            return false;
        }
        true
    }
}

impl<D: ReadPartition> SectorDevice for View<'_, D> {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
        self.read_sectors(lba, out)
    }

    fn read_sectors(&mut self, lba: u32, out: &mut [u8]) -> bool {
        self.transfer(lba, out, None)
    }

    fn read_sectors_with_work(&mut self, lba: u32, out: &mut [u8], work: &mut dyn FnMut()) -> bool {
        self.transfer(lba, out, Some(work))
    }

    fn write_sector(&mut self, _: u32, _: &[u8; SECTOR]) -> bool {
        false
    }
}

#[cfg(test)]
mod tests;
