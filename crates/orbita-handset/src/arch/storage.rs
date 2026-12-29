//! Private OrbitaFS volume. A disk without a recognized superblock stays
//! untouched, including disks with an unsupported OrbitaFS revision.
use super::{
    accounts::{Record, store},
    bus::{Memory, Port},
};
use orbita_fs::{
    MemoryVolume,
    diskfs::{OrbitaDiskFs, ReadFileError, SECTOR, SectorDevice},
};
use orbita_ui::shell::accounts::MAX_STORE;
use virtio_drivers::device::blk::VirtIOBlk;

pub struct Disk(VirtIOBlk<Memory, Port>);

impl Disk {
    fn range(&self, lba: u32, len: usize) -> bool {
        len != 0
            && len.is_multiple_of(SECTOR)
            && u64::from(lba)
                .checked_add((len / SECTOR) as u64)
                .is_some_and(|end| end <= self.0.capacity())
    }
}

impl SectorDevice for Disk {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
        self.read_sectors(lba, out)
    }
    fn write_sector(&mut self, lba: u32, data: &[u8; SECTOR]) -> bool {
        self.write_sectors(lba, data)
    }
    fn read_sectors(&mut self, lba: u32, out: &mut [u8]) -> bool {
        self.range(lba, out.len()) && self.0.read_blocks(lba as usize, out).is_ok()
    }
    fn write_sectors(&mut self, lba: u32, data: &[u8]) -> bool {
        self.range(lba, data.len())
            && !self.0.readonly()
            && self.0.write_blocks(lba as usize, data).is_ok()
    }
}

#[cfg(feature = "test-android-bootstrap")]
mod frozen;

pub struct Storage(Backend);

enum Backend {
    Persistent(Persistent),
    #[cfg(feature = "test-android-bootstrap")]
    Frozen(frozen::Boot),
}

impl Storage {
    pub fn mount(port: Port) -> Option<Self> {
        let device = Disk(VirtIOBlk::new(port).ok()?);
        let capacity = device.0.capacity();
        if !(2048..=524_288).contains(&capacity) {
            log!("ARM64 disk outside phone profile");
            return None;
        }
        if device.0.readonly() {
            // Only the fixed, read-only test attachment qualifies. An
            // ordinary writable home continues to use the existing mirror.
            #[cfg(feature = "test-android-bootstrap")]
            return frozen::Boot::mount(device, capacity as u32).map(|d| Self(Backend::Frozen(d)));
            #[cfg(not(feature = "test-android-bootstrap"))]
            {
                log!("ARM64 disk outside writable phone profile");
                return None;
            }
        }
        Persistent::mount(device, capacity).map(|d| Self(Backend::Persistent(d)))
    }

    pub fn blocks(&self) -> u64 {
        match &self.0 {
            Backend::Persistent(d) => d.blocks(),
            #[cfg(feature = "test-android-bootstrap")]
            Backend::Frozen(d) => d.fs.capacity_bytes() / 4096,
        }
    }

    pub fn restore(&mut self, vol: &mut MemoryVolume) {
        match &mut self.0 {
            Backend::Persistent(d) => d.restore(vol),
            #[cfg(feature = "test-android-bootstrap")]
            Backend::Frozen(d) => d.restore(vol),
        }
    }

    pub(super) fn read_accounts(&mut self) -> Record {
        match &mut self.0 {
            Backend::Persistent(d) => d.read_accounts(),
            #[cfg(feature = "test-android-bootstrap")]
            Backend::Frozen(d) => d.accounts(),
        }
    }

    pub(super) fn write_accounts(&mut self, bytes: &[u8]) -> bool {
        match &mut self.0 {
            Backend::Persistent(d) => d.write_accounts(bytes),
            #[cfg(feature = "test-android-bootstrap")]
            Backend::Frozen(_) => false,
        }
    }

    pub fn step(&mut self, vol: &mut MemoryVolume) {
        match &mut self.0 {
            Backend::Persistent(d) => d.step(vol),
            #[cfg(feature = "test-android-bootstrap")]
            Backend::Frozen(_) => {}
        }
    }

    #[cfg(feature = "test-android-bootstrap")]
    pub(super) fn probe_disk(&self, stage: &str) {
        if let Backend::Frozen(d) = &self.0 {
            d.trace(stage);
        }
    }
}

struct Persistent {
    fs: OrbitaDiskFs,
    device: Disk,
    commits: usize,
    failed: bool,
    stopped: bool,
}

impl Persistent {
    fn mount(mut device: Disk, capacity: u64) -> Option<Self> {
        let Ok(fs) = OrbitaDiskFs::mount_for_device(&mut device, capacity) else {
            log!("ARM64 disk not mounted, no writes");
            return None;
        };
        Some(Self {
            fs,
            device,
            commits: 0,
            failed: false,
            stopped: false,
        })
    }

    pub fn blocks(&self) -> u64 {
        self.fs.capacity_bytes() / 4096
    }

    pub fn restore(&mut self, vol: &mut MemoryVolume) {
        let result = self
            .fs
            .restore_mirror(&mut self.device, vol, &["/home"], store::mirrored);
        log!(
            "ARM64 OrbitaFS restored={} failed={}",
            result.saved,
            result.failed
        );
    }

    pub(super) fn read_accounts(&mut self) -> Record {
        if self.stopped {
            return Record::Fault;
        }
        match self
            .fs
            .read_file_checked(&mut self.device, store::PATH, MAX_STORE)
        {
            Ok(bytes) => {
                log!("ARM64 account record present");
                Record::Saved(bytes)
            }
            Err(ReadFileError::NotFound) => Record::Empty,
            Err(_) => Record::Fault,
        }
    }

    pub(super) fn write_accounts(&mut self, bytes: &[u8]) -> bool {
        if self.stopped {
            return false;
        }
        let saved = store::publish(
            &mut self.fs,
            &mut self.device,
            |disk| disk.0.flush().is_ok(),
            bytes,
            MAX_STORE,
        );
        if saved.io_failure {
            self.stopped = true;
            log!("ARM64 account disk error, write-back stopped");
        }
        if saved.published {
            log!("ARM64 account record committed");
        }
        saved.published
    }

    pub fn step(&mut self, vol: &mut MemoryVolume) {
        if self.stopped {
            return;
        }
        let result = self.fs.poll_desktop_mirror(&mut self.device, vol, 16);
        self.commits += result.saved + result.removed;
        let mut error = result.failed != 0;
        if self.commits > 0 && !result.pending {
            error |= self.device.0.flush().is_err();
            log!("ARM64 OrbitaFS batch={} flushed={}", self.commits, !error);
            self.commits = 0;
        }
        if error && !self.failed {
            log!("ARM64 disk write-back incomplete");
        }
        self.failed = error;
    }
}
