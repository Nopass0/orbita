//! Non-removable, write-protected VirtIO block on the ARM test board.
//! This mode never writes a credential, flushes the disk or creates a
//! mirror. Session edits only affect the RAM tree.
use super::{Disk, MAX_STORE, MemoryVolume, ReadFileError, Record, SECTOR, SectorDevice, store};
use alloc::sync::Arc;
use core::sync::atomic::{AtomicUsize, Ordering};
use orbita_fs::{
    diskfs::frozen::FrozenOrbitaFs,
    fat::frozen::{MediaEpoch, ReadPartition},
};

pub(super) struct Fixed {
    disk: Disk,
    epoch: Arc<MediaEpoch>,
    sectors: Arc<AtomicUsize>,
    capacity: u32,
}

impl ReadPartition for Fixed {
    fn current(&self) -> Option<&Arc<MediaEpoch>> {
        (self.disk.0.readonly() && self.disk.0.capacity() == u64::from(self.capacity))
            .then_some(&self.epoch)
    }

    fn read(&mut self, lba: u32, out: &mut [u8]) -> bool {
        if self.current().is_none() || !self.disk.read_sectors(lba, out) {
            return false;
        }
        self.sectors.fetch_add(out.len() / SECTOR, Ordering::Relaxed);
        true
    }
}

pub(super) struct Boot {
    pub(super) fs: FrozenOrbitaFs<Fixed>,
    sectors: Arc<AtomicUsize>,
}

impl Boot {
    pub(super) fn mount(disk: Disk, capacity: u32) -> Option<Self> {
        let sectors = Arc::new(AtomicUsize::new(0));
        let fixed = Fixed {
            disk,
            capacity,
            epoch: MediaEpoch::new(capacity),
            sectors: sectors.clone(),
        };
        let fs = FrozenOrbitaFs::mount(fixed).ok()?;
        let boot = Self { fs, sectors };
        boot.trace("mounted");
        Some(boot)
    }

    pub(super) fn trace(&self, stage: &str) {
        let sectors = self.sectors.load(Ordering::Relaxed);
        log!("ARM64 frozen home stage={stage} sectors={sectors}");
    }

    pub(super) fn restore(&self, vol: &mut MemoryVolume) {
        let result = self.fs.restore(vol, &["/home"], store::mirrored, 1);
        log!("ARM64 frozen tree entries={} failed={}", result.saved, result.failed);
        self.trace("restored");
    }

    pub(super) fn accounts(&self) -> Record {
        match self.fs.read_file_checked(store::PATH, MAX_STORE) {
            Ok(bytes) => Record::Saved(bytes),
            Err(ReadFileError::NotFound) => Record::Empty,
            Err(_) => Record::Fault,
        }
    }
}
