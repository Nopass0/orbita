//! Read-only view of the USB partition that supplied the EFI image.
//! Only the BSP issues BOT commands. Other CPUs can process completed data.
use super::{BootDevice, Device, Disk, EJECT, Endpoints, Result, SYNC, Stick, boot_partition};
use core::sync::atomic::{AtomicBool, Ordering};
use orbita_arch_x86_64::smp_ap;
use orbita_fs::{diskfs::SectorDevice, portable::SECTOR};
use orbita_std::println;
use spin::{Mutex, Once};

const MAX_TRANSFER: usize = 64 * 1024;
static BOOT: Once<Result<(BootDevice, u32)>> = Once::new();
static SAVING: AtomicBool = AtomicBool::new(false);
static RETIRED: AtomicBool = AtomicBool::new(false);

/// Called before ExitBootServices. Retain only the parsed path, partition
/// geometry and CPU ID. This needs neither a writable medium nor a profile.
pub(crate) fn identify() {
    let result =
        BOOT.call_once(|| boot_partition(false).map(|(boot, _)| (boot, smp_ap::apic_id())));
    if let Err(reason) = result {
        println!("usb: boot partition unavailable ({reason})");
    }
}

struct Transport {
    boot: BootDevice,
    disk: Mutex<Disk<Endpoints>>,
}

// Keep one command tag sequence and one offline/pending flag for both
// consumers. A failed handshake or a bad CSW must never cause a new open
// on the same pair of bulk endpoints.
static TRANSPORT: Once<Result<Transport>> = Once::new();

/// Share the verified endpoints with the optional persistent profile.
pub(super) fn attach(boot: BootDevice) -> Result<&'static Mutex<Disk<Endpoints>>> {
    if RETIRED.load(Ordering::Acquire) {
        return Err("USB retired");
    }
    let transport = TRANSPORT
        .call_once(|| {
            Ok(Transport {
                boot,
                disk: Mutex::new(Disk::open(Endpoints(0))?),
            })
        })
        .as_ref()
        .map_err(|e| *e)?;
    if transport.boot != boot {
        return Err("USB partition changed");
    }
    Ok(&transport.disk)
}

/// Publish the profile's reservation across successive desktop turns.
pub(super) fn saving(active: bool) {
    SAVING.store(active, Ordering::Release);
}

/// Revoke all outstanding partition views after ejection or a save failure.
pub(super) fn retire() {
    RETIRED.store(true, Ordering::Release);
}

fn check_reader(bsp: u32) -> Result<()> {
    if smp_ap::apic_id() != bsp {
        return Err("USB reads require BSP");
    }
    if RETIRED.load(Ordering::Acquire) {
        return Err("USB retired");
    }
    if busy() {
        return Err("USB boot partition busy");
    }
    Ok(())
}

/// Retry on a subsequent BSP turn while the profile has priority. A retired
/// medium fails reads permanently instead of leaving a launch waiting forever.
pub(crate) fn busy() -> bool {
    !RETIRED.load(Ordering::Acquire)
        && (SAVING.load(Ordering::Acquire)
            || SYNC.load(Ordering::Acquire)
            || EJECT.load(Ordering::Acquire))
}

/// Open the verified boot partition after native xHCI enumeration. Sector
/// zero is the partition boot sector, never the MBR or GPT of the stick.
pub(crate) fn open() -> Result<impl SectorDevice + Send + 'static> {
    let (boot, bsp) = BOOT
        .get()
        .copied()
        .ok_or("missing boot partition identity")??;
    check_reader(bsp)?;
    let mut disk = Stick::open(boot)?;
    Partition::new(
        boot.first,
        boot.sectors,
        disk.sectors(),
        move |at, buf, work| {
            check_reader(bsp)?;
            // IDs are never reused. Even a reconnect on the same port cannot
            // receive a tail of a read started on the original device.
            if crate::usb::disks() != 1 {
                return Err("USB boot partition unavailable");
            }
            match work {
                Some(work) => disk.disk().read_with_work(at, buf, work),
                None => disk.read(at, buf),
            }
        },
    )
}

// Expose only a read callback. Neither the FAT reader nor the application
// gets a handle to the writable transport.
struct Partition<R> {
    first: u32,
    sectors: u32,
    read: R,
}

impl<R: FnMut(u32, &mut [u8], Option<&mut dyn FnMut()>) -> Result<()>> Partition<R> {
    fn new(first: u32, sectors: u32, capacity: u32, read: R) -> Result<Self> {
        if first == 0 || sectors == 0 || first.checked_add(sectors).is_none_or(|end| end > capacity)
        {
            return Err("USB partition outside device");
        }
        Ok(Self {
            first,
            sectors,
            read,
        })
    }

    fn read(&mut self, lba: u32, out: &mut [u8], mut work: Option<&mut dyn FnMut()>) -> bool {
        if out.is_empty() {
            return true;
        }
        // Validate the entire request before the first transfer. The verified
        // exclusive end fits in u32 even when the last chunk ends exactly there.
        if !out.len().is_multiple_of(SECTOR)
            || lba > self.sectors
            || out.len() / SECTOR > (self.sectors - lba) as usize
        {
            return false;
        }
        let mut at = self.first + lba;
        for chunk in out.chunks_mut(MAX_TRANSFER) {
            if (self.read)(at, chunk, work.take()).is_err() {
                return false;
            }
            at += (chunk.len() / SECTOR) as u32;
        }
        true
    }
}

impl<R: FnMut(u32, &mut [u8], Option<&mut dyn FnMut()>) -> Result<()>> SectorDevice
    for Partition<R>
{
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
        self.read_sectors(lba, out)
    }

    fn read_sectors(&mut self, lba: u32, out: &mut [u8]) -> bool {
        self.read(lba, out, None)
    }

    fn read_sectors_with_work(&mut self, lba: u32, out: &mut [u8], work: &mut dyn FnMut()) -> bool {
        self.read(lba, out, Some(work))
    }

    fn write_sector(&mut self, _: u32, _: &[u8; SECTOR]) -> bool {
        false
    }

    fn write_sectors(&mut self, _: u32, _: &[u8]) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unexpected(_: u32, _: &mut [u8], _: Option<&mut dyn FnMut()>) -> Result<()> {
        panic!("unexpected USB transfer")
    }

    #[test]
    fn reject_invalid_geometry_and_whole_requests_before_io() {
        for (start, count, size) in [
            (0, 1, 1),
            (1, 0, 1),
            (2048, 2, 2049),
            (u32::MAX, 1, u32::MAX),
        ] {
            assert!(Partition::new(start, count, size, unexpected).is_err());
        }
        let mut disk = Partition::new(2048, 128, 2176, unexpected).unwrap();
        let mut buf = [0; MAX_TRANSFER + SECTOR];
        for (lba, bytes) in [
            (0, 513),
            (0, buf.len()),
            (1, MAX_TRANSFER),
            (128, SECTOR),
            (u32::MAX, SECTOR),
        ] {
            assert!(!disk.read_sectors(lba, &mut buf[..bytes]));
            assert!(!disk.read_sectors_with_work(lba, &mut buf[..bytes], &mut || panic!()));
        }
        assert!(disk.read_sectors(u32::MAX, &mut []));
        assert!(!disk.write_sector(0, &[0; SECTOR]));
        assert!(!disk.write_sectors(0, &buf[..MAX_TRANSFER]));
    }

    #[test]
    fn native_chunks_end_at_the_last_sector() {
        let mut calls = 0;
        let mut disk = Partition::new(u32::MAX - 258, 258, u32::MAX, |at, data, work| {
            assert_eq!(at, u32::MAX - 257 + calls * 128);
            assert_eq!(data.len(), if calls == 2 { SECTOR } else { MAX_TRANSFER });
            assert_eq!(work.is_some(), calls == 0);
            if let Some(work) = work {
                work();
            }
            calls += 1;
            Ok(())
        })
        .unwrap();
        let mut done = 0;
        assert!(
            disk.read_sectors_with_work(1, &mut [0; 2 * MAX_TRANSFER + SECTOR], &mut || done += 1)
        );
        assert_eq!(done, 1);
        assert_eq!(calls, 3);
    }

    #[test]
    fn sector_zero_is_the_partition_start_and_errors_stop_the_request() {
        let mut calls = 0;
        let mut disk = Partition::new(2048, 256, 4096, |at, buf, work| {
            assert!(work.is_none());
            assert_eq!(at, 2048);
            calls += 1;
            if buf.len() == SECTOR {
                buf[0] = 123;
                return Ok(());
            }
            Err("short USB data")
        })
        .unwrap();
        let mut boot = [0; SECTOR];
        assert!(disk.read_sector(0, &mut boot));
        assert_eq!(boot[0], 123);
        assert!(!disk.read_sectors(0, &mut [0; 2 * MAX_TRANSFER]));
        assert_eq!(calls, 2);
    }
}
