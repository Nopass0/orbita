//! Private OrbitaFS volume. A disk without a recognized superblock stays
//! untouched, including disks with an unsupported OrbitaFS revision.
use super::bus::{Memory, Port};
use orbita_fs::{
    MemoryVolume,
    diskfs::{OrbitaDiskFs, SECTOR, SectorDevice},
};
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

pub struct Storage {
    fs: OrbitaDiskFs,
    device: Disk,
    commits: usize,
    failed: bool,
}

impl Storage {
    pub fn mount(port: Port) -> Option<Self> {
        let mut device = Disk(VirtIOBlk::new(port).ok()?);
        let capacity = device.0.capacity();
        if !(2048..=524_288).contains(&capacity) || device.0.readonly() {
            log!("ARM64 disk outside writable phone profile");
            return None;
        }
        let Ok(fs) = OrbitaDiskFs::mount_for_device(&mut device, capacity) else {
            log!("ARM64 disk not mounted, no writes");
            return None;
        };
        Some(Self {
            fs,
            device,
            commits: 0,
            failed: false,
        })
    }

    pub fn blocks(&self) -> u64 {
        self.fs.capacity_bytes() / 4096
    }

    pub fn restore(&mut self, vol: &mut MemoryVolume) {
        let result = self
            .fs
            .restore_mirror(&mut self.device, vol, &["/home"], |p| {
                p == "/home" || p == "/home/user" || p.starts_with("/home/user/")
            });
        log!(
            "ARM64 OrbitaFS restored={} failed={}",
            result.saved,
            result.failed
        );
    }

    pub fn step(&mut self, vol: &mut MemoryVolume) {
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
