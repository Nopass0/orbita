//! One protected FAT boot volume. The ordinary persistent Session cannot
//! obtain a writable identity or open the shared USB pipes in this profile.
use super::{BootDevice, EJECT, Result, SYNC, WRITABLE, boot_partition};
use crate::usb::readonly::Endpoints;
use alloc::sync::Arc;
use core::sync::atomic::{AtomicBool, Ordering};
use orbita_arch_x86_64::smp_ap;
use orbita_fs::fat::frozen::{FatReadMount, MediaEpoch, ReadPartition};
use orbita_hw::usb_storage::ReadOnlyDisk;
use orbita_std::println;
use spin::Once;

#[cfg(feature = "desktop-csw-profile")]
pub(crate) mod csw;

static BOOT: Once<Result<(BootDevice, u32)>> = Once::new();
static OPENED: AtomicBool = AtomicBool::new(false);
static RETIRED: AtomicBool = AtomicBool::new(false);
static EPOCH: Once<Arc<MediaEpoch>> = Once::new();

/// Firmware-only. Do not keep a protocol handle or allocate before EBS.
pub(super) fn identify() {
    let boot = BOOT.call_once(|| {
        if cfg!(any(
            feature = "installed",
            feature = "live-telegram",
            feature = "live-usb-ram-only"
        )) {
            return Err("conflicting USB profile");
        }
        boot_partition(false).map(|(boot, _)| (boot, smp_ap::apic_id()))
    });
    match boot {
        Ok((boot, _)) => println!(
            "usb: protected UEFI port={} partition={} sectors={}",
            boot.port, boot.first, boot.sectors
        ),
        Err(reason) => println!("usb: protected source unavailable ({reason})"),
    }
}

/// All detach, endpoint failure, and ejection paths revoke this generation.
/// Re-enumeration, including an identical disk on the same port, cannot
/// create another one until the next boot.
pub(crate) fn retire() {
    RETIRED.store(true, Ordering::Release);
    if let Some(epoch) = EPOCH.get() {
        epoch.retire();
    }
}

/// The shell and all USB commands share the BSP. A user-requested eject
/// revokes outstanding files before the next transfer can begin.
pub(super) fn eject() -> Result<()> {
    let (_, bsp) = BOOT
        .get()
        .copied()
        .ok_or("missing protected USB identity")??;
    if !current(bsp) || EPOCH.get().is_none() {
        return Err("USB source unavailable");
    }
    retire();
    Ok(())
}

fn current(bsp: u32) -> bool {
    // identify() samples CPUID under firmware. This guard starts at open(),
    // after LGDT and LTR. Recheck the hardware table on every access.
    // The AP tables and unpublished identities cannot authorize the disk.
    #[cfg(feature = "desktop-media-gdtr")]
    let same_cpu = orbita_arch_x86_64::gdt::current_bsp_apic() == Some(bsp);
    #[cfg(not(feature = "desktop-media-gdtr"))]
    let same_cpu = smp_ap::apic_id() == bsp;
    same_cpu
        && !WRITABLE.load(Ordering::Acquire)
        && !SYNC.load(Ordering::Acquire)
        && !EJECT.load(Ordering::Acquire)
        && !RETIRED.load(Ordering::Acquire)
}

pub(crate) struct Partition {
    boot: BootDevice,
    bsp: u32,
    epoch: Arc<MediaEpoch>,
    disk: ReadOnlyDisk<Endpoints>,
}

/// After native enumeration. No FAT directory, file contents or chain map
/// are read here. The firmware geometry and native capacity must agree.
pub(crate) fn open() -> Result<FatReadMount<Partition>> {
    let (boot, bsp) = BOOT
        .get()
        .copied()
        .ok_or("missing protected USB identity")??;
    if !current(bsp) || OPENED.swap(true, Ordering::AcqRel) {
        return Err("USB source retired, busy or off BSP");
    }
    mount(boot, bsp).inspect_err(|_| retire())
}

fn mount(boot: BootDevice, bsp: u32) -> Result<FatReadMount<Partition>> {
    let disk = ReadOnlyDisk::open(Endpoints::open(boot)?)?;
    let capacity = disk.capacity();
    if boot.first == 0
        || boot.sectors == 0
        || boot
            .first
            .checked_add(boot.sectors)
            .is_none_or(|end| end > capacity)
    {
        return Err("USB partition outside device");
    }
    let epoch = EPOCH.call_once(|| MediaEpoch::new(boot.sectors)).clone();
    let partition = Partition {
        boot,
        bsp,
        epoch,
        disk,
    };
    let mount = FatReadMount::new(partition).map_err(|_| "USB freeze failed")?;
    println!(
        "usb: protected BOT capacity={capacity} partition={} sectors={} lun=0 fixed=true wp=true",
        boot.first, boot.sectors
    );
    Ok(mount)
}

fn physical(first: u32, sectors: u32, lba: u32, len: usize) -> Option<u32> {
    if !(512..=65536).contains(&len) || len % 512 != 0 {
        return None;
    }
    let end = lba.checked_add((len / 512) as u32)?;
    if end > sectors || first.checked_add(end).is_none() {
        return None;
    }
    first.checked_add(lba)
}

impl Partition {
    #[cfg(not(any(feature = "desktop-usb-csw", feature = "desktop-csw-profile")))]
    fn command(&mut self, at: u32, dst: &mut [u8], work: Option<&mut dyn FnMut()>) -> bool {
        match work {
            Some(work) => self.disk.read_with_work(at, dst, work),
            None => self.disk.read(at, dst),
        }.is_ok()
    }

    #[cfg(any(feature = "desktop-usb-csw", feature = "desktop-csw-profile"))]
    fn command(&mut self, at: u32, dst: &mut [u8], work: Option<&mut dyn FnMut()>) -> bool {
        let bsp = self.bsp;
        let clock = || {
            if cfg!(feature = "desktop-csw-profile") {
                (crate::gui::now_s() * 1_000_000_000.) as u64
            } else {
                0
            }
        };
        let Ok(_completed) = self.disk.read_csw(
            at, dst, work, cfg!(feature = "desktop-usb-csw"), &|| current(bsp), clock,
        ) else { return false };
        #[cfg(feature = "desktop-csw-profile")]
        csw::note(_completed);
        true
    }

    fn transfer(&mut self, lba: u32, dst: &mut [u8], work: Option<&mut dyn FnMut()>) -> bool {
        let at = physical(self.boot.first, self.boot.sectors, lba, dst.len());
        if let Some(at) = at
            && current(self.bsp)
            && self.command(at, dst, work)
            && current(self.bsp)
        {
            return true;
        }
        retire();
        dst.fill(0);
        false
    }
}

impl ReadPartition for Partition {
    fn current(&self) -> Option<&Arc<MediaEpoch>> {
        current(self.bsp).then_some(&self.epoch)
    }

    fn read(&mut self, lba: u32, dst: &mut [u8]) -> bool {
        self.transfer(lba, dst, None)
    }

    fn read_with_work(&mut self, lba: u32, dst: &mut [u8], work: &mut dyn FnMut()) -> bool {
        self.transfer(lba, dst, Some(work))
    }

    fn now_ns(&self) -> Option<u64> {
        let time = (crate::gui::now_s() * 1_000_000_000.) as u64;
        (time != 0).then_some(time)
    }
}

#[cfg(any(feature = "desktop-usb-pair", feature = "desktop-r128"))]
fn physical_pair(first: u32, sectors: u32, lba: u32, len: usize) -> Option<u32> {
    let head = physical(first, sectors, lba, 65536)?;
    physical(first, sectors, lba.checked_add(128)?, len.checked_sub(65536)?)?;
    Some(head)
}

#[cfg(any(feature = "desktop-usb-quad", feature = "desktop-tcp-quad"))]
fn physical_quad(first: u32, sectors: u32, lba: u32, len: usize) -> Option<u32> {
    let head = physical_pair(first, sectors, lba, 131072)?;
    let next = lba.checked_add(256)?;
    let rest = len.checked_sub(131072)?;
    if rest <= 65536 {
        physical(first, sectors, next, rest)?;
    } else {
        physical_pair(first, sectors, next, rest)?;
    }
    Some(head)
}

#[cfg(feature = "desktop-tcp-512k")]
fn physical_512k(first: u32, sectors: u32, lba: u32, len: usize) -> Option<u32> {
    if len != 524288 {
        return None;
    }
    // Check both halves in the same partition, including the last LBA.
    let head = physical_quad(first, sectors, lba, 262144)?;
    let tail = physical_quad(first, sectors, lba.checked_add(512)?, 262144)?;
    (head.checked_add(512)? == tail).then_some(head)
}

#[cfg(any(feature = "desktop-usb-pair", feature = "desktop-r128"))]
impl orbita_fs::fat::frozen::PairedReadPartition for Partition {
    #[cfg(feature = "desktop-usb-quad")]
    const ARCHIVE_QUADS: bool = true;
    #[cfg(feature = "desktop-tcp-quad")]
    const PROGRAM_QUADS: bool = true;
    #[cfg(feature = "desktop-tcp-512k")]
    const PROGRAM_512K: bool = true;

    fn read_pair_with_work(
        &mut self,
        lba: u32,
        dst: &mut [u8],
        work: &mut dyn FnMut(),
        live: &dyn Fn(&Arc<MediaEpoch>) -> bool,
    ) -> bool {
        let bsp = self.bsp;
        let active = || current(bsp) && live(&self.epoch);
        let mut read = || {
            let (first, sectors) = (self.boot.first, self.boot.sectors);
            #[cfg(feature = "desktop-tcp-512k")]
            if dst.len() == 524288 {
                return physical_512k(first, sectors, lba, dst.len()).is_some_and(|at| {
                    self.disk.read_512k_with_work(at, dst, work, &active).is_ok()
                });
            }
            #[cfg(any(feature = "desktop-usb-quad", feature = "desktop-tcp-quad"))]
            if dst.len() > 131072 {
                return physical_quad(first, sectors, lba, dst.len()).is_some_and(|at| {
                    self.disk.read_quad_with_work(at, dst, work, &active).is_ok()
                });
            }
            physical_pair(first, sectors, lba, dst.len()).is_some_and(|at| {
                self.disk.read_pair_with_work(at, dst, work, &active).is_ok()
            })
        };
        if active() && read() && active() {
            return true;
        }
        retire();
        dst.fill(0);
        false
    }
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "desktop-tcp-512k")]
    #[test]
    fn eight_buffers_fit_one_command_only_inside_the_partition() {
        use super::physical_512k;
        assert_eq!(physical_512k(2048, 65536, 64512, 524288), Some(66560));
        assert_eq!(physical_512k(2048, 65536, 64513, 524288), None);
        assert_eq!(physical_512k(2048, 1023, 0, 524288), None);
        assert_eq!(physical_512k(0, u32::MAX, u32::MAX - 512, 524288), None);
        assert_eq!(physical_512k(u32::MAX - 1022, 1024, 0, 524288), None);
        for len in [0, 262144, 524287, 524289, 1025 * 512, usize::MAX] {
            assert_eq!(physical_512k(2048, 65536, 0, len), None);
        }
    }

    #[cfg(any(feature = "desktop-usb-pair", feature = "desktop-r128"))]
    #[test]
    fn both_legs_must_fit_the_same_boot_partition() {
        use super::physical_pair;
        assert_eq!(physical_pair(2048, 65536, 65280, 131072), Some(67328));
        assert_eq!(physical_pair(2048, 65536, 65407, 129 * 512), Some(67455));
        assert_eq!(physical_pair(2048, 65536, 65281, 131072), None);
        assert_eq!(physical_pair(2048, 65536, 65408, 129 * 512), None);
        for len in [0, 65536, 65537, 131071, 131073, 257 * 512, usize::MAX] {
            assert_eq!(physical_pair(2048, 65536, 0, len), None);
        }
        assert_eq!(physical_pair(2048, u32::MAX, u32::MAX - 128, 131072), None);
        assert_eq!(physical_pair(u32::MAX - 128, 256, 0, 131072), None);
    }

    #[cfg(any(feature = "desktop-usb-quad", feature = "desktop-tcp-quad"))]
    #[test]
    fn every_stage_must_fit_one_boot_partition_before_a_quad_command() {
        use super::physical_quad;
        for sectors in [257, 384, 385, 480, 511, 512] {
            let last = 65536 - sectors;
            let len = sectors as usize * 512;
            assert_eq!(physical_quad(2048, 65536, last, len), Some(2048 + last));
            assert_eq!(physical_quad(2048, 65536, last + 1, len), None);
            assert_eq!(physical_quad(0, u32::MAX, u32::MAX - sectors + 1, len), None);
            assert_eq!(physical_quad(u32::MAX - sectors + 1, sectors, 0, len), None);
        }
        for len in [0, 131072, 131073, 262143, 262145, 513 * 512, usize::MAX] {
            assert_eq!(physical_quad(2048, 65536, 0, len), None);
        }
    }

    use super::physical;

    #[test]
    fn sector_reads_are_partition_relative_and_one_command_only() {
        assert_eq!(physical(2048, 65536, 0, 512), Some(2048));
        assert_eq!(physical(2048, 65536, 65535, 512), Some(67583));
        assert_eq!(physical(2048, 65536, 65408, 65536), Some(67456));
        assert_eq!(physical(2048, 65536, 65409, 65536), None);
        for len in [0, 511, 513, 65537, usize::MAX] {
            assert_eq!(physical(2048, 65536, 0, len), None);
        }
        assert_eq!(physical(2048, 65536, u32::MAX, 512), None);
        assert_eq!(physical(u32::MAX, 1, 0, 512), None);
    }
}
