//! Move the sole port out of the shared slot before issuing a command.
//! Only the firmware-selected secondary QEMU AHCI device is eligible.
use super::{DiskCounts, FsError, Packages, SectorDevice};
use super::super::super::Reader;

fn eligible(device: &Reader) -> bool {
    match device {
        #[cfg(not(any(feature = "installed", feature = "live-usb")))]
        Reader::Ahci(port) => port.is_emulated_disk() && port.port() == 1 && port.sector_count() == super::SECTORS,
        _ => false,
    }
}

pub(super) fn matches(disk: &Packages) -> bool {
    eligible(&disk.0.lock())
}

pub(super) struct Port<'a> {
    owner: &'a Packages,
    device: Reader,
    counts: &'a mut DiskCounts,
    metadata: bool,
}

impl<'a> Port<'a> {
    pub(super) fn take(owner: &'a Packages, counts: &'a mut DiskCounts) -> Result<Self, FsError> {
        let mut slot = owner.0.try_lock().ok_or(FsError::Busy)?;
        if !eligible(&slot) {
            return Err(FsError::PermissionDenied);
        }
        let device = core::mem::replace(&mut *slot, Reader::Leased);
        Ok(Self { owner, device, counts, metadata: true })
    }

    // None is a refusal before the first command. Any actual device
    // failure, including a short PRDBC, revokes the archive version.
    #[cfg(feature = "test-source-archive-batch")]
    pub(super) fn archive(&mut self, lba: u32, out: &mut [u8]) -> Result<bool, FsError> {
        #[cfg(not(any(feature = "installed", feature = "live-usb")))]
        if let Reader::Ahci(port) = &mut self.device {
            let n = out.len() / 512;
            if self.metadata || !out.len().is_multiple_of(512)
                || n <= orbita_hw::AhciDisk::READ_SECTORS || n > orbita_hw::AhciDisk::BATCH_SECTORS
                || u64::from(lba) + n as u64 > super::SECTORS
            {
                return Err(FsError::Corrupted);
            }
            let start = crate::gui::between::now_ns();
            let Some(ok) = port.try_read_one_batch(lba, out) else { return Ok(false) };
            self.counts.command(false, n as u64, ok, start, crate::gui::between::now_ns());
            return if ok { Ok(true) } else { Err(FsError::Device(orbita_fs::BlockDeviceError::IoError)) };
        }
        let _ = (lba, out);
        Err(FsError::PermissionDenied)
    }

    pub(super) fn payload(&mut self, extents: usize) {
        self.metadata = false;
        self.counts.extents = extents as u64;
    }
}

impl Drop for Port<'_> {
    fn drop(&mut self) {
        core::mem::swap(&mut *self.owner.0.lock(), &mut self.device);
    }
}

impl SectorDevice for Port<'_> {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; 512]) -> bool {
        self.read_sectors(lba, out)
    }

    fn read_sectors(&mut self, lba: u32, out: &mut [u8]) -> bool {
        #[cfg(not(any(feature = "installed", feature = "live-usb")))]
        if let Reader::Ahci(port) = &mut self.device {
            let n = out.len() / 512;
            if !out.len().is_multiple_of(512) || !(1..=orbita_hw::AhciDisk::READ_SECTORS).contains(&n)
                || u64::from(lba) + n as u64 > super::SECTORS
            {
                return false;
            }
            // read_sectors submits exactly one DMA. Time the device call
            // alone, including unsuccessful commands and excluding parsing.
            let start = crate::gui::between::now_ns();
            let ok = port.read_sectors(u64::from(lba), n as u16, out);
            self.counts.command(self.metadata, n as u64, ok, start, crate::gui::between::now_ns());
            return ok;
        }
        let _ = (lba, out);
        false
    }

    fn write_sector(&mut self, _: u32, _: &[u8; 512]) -> bool {
        false
    }
}
