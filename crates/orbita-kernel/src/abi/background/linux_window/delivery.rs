//! Opening a desktop package is a foreground operation. Only a handle to
//! the original read-only transport is kept before the first launch.
use super::{ART, MemoryVolume, PACKAGE, Session, Source, Telegram, WindowIcon, check,
            log_line, log_line_fmt, monotonic_ms, port, preparing};
use alloc::{boxed::Box, sync::Arc};
use orbita_fs::{FsError, diskfs::SectorDevice, fat::FatVolume};
use orbita_linux_abi::profile::TelegramReader;
use spin::Mutex;

type Disk = Arc<Mutex<Box<dyn Transport>>>;

// Keep the streamed path private to the dedicated AHCI boot volume.
// USB and installed media retain their existing sector and lifetime rules.
trait Transport: Send {
    fn device(&mut self) -> &mut dyn SectorDevice;

    fn next(
        &mut self, lba: u32, reader: &mut TelegramReader,
    ) -> Result<Option<Telegram>, &'static str> {
        read_sectors(self.device(), lba, reader)
    }
}

fn read_sectors(
    disk: &mut dyn SectorDevice, lba: u32, reader: &mut TelegramReader,
) -> Result<Option<Telegram>, &'static str> {
    reader.push(|chunk| {
        disk.read_sectors(lba, chunk).then_some(()).ok_or("boot file read failed")
    })
}

struct Ordinary<D>(D);

impl<D: SectorDevice + Send> Transport for Ordinary<D> {
    fn device(&mut self) -> &mut dyn SectorDevice {
        &mut self.0
    }
}

#[derive(Clone)]
struct Medium {
    disk: Disk,
    path: &'static str,
    busy: fn() -> bool,
    block_reads: bool,
}

#[derive(Clone)]
enum Delivery {
    Disk(Medium),
    Checked(Telegram),
}

static DELIVERY: Mutex<Option<Delivery>> = Mutex::new(None);

/// Bind the boot medium, not a path in the writable namespace. The actual
/// FAT lookup, all reservations and every payload read happen on request.
pub(crate) fn register<D: SectorDevice + Send + 'static>(
    disk: D, path: &'static str, busy: fn() -> bool,
) {
    bind(Ordinary(disk), path, busy, false);
}

/// Only the dedicated AHCI boot disk opts in to larger body reads. Other
/// users of the same controller retain their normal request size.
#[cfg(not(any(feature = "live-usb", feature = "installed")))]
pub(crate) fn register_disk(disk: crate::disk::SystemDisk) {
    struct BootDisk(orbita_hw::AhciDisk);

    impl Transport for BootDisk {
        fn device(&mut self) -> &mut dyn SectorDevice {
            self
        }

        fn next(
            &mut self, lba: u32, reader: &mut TelegramReader,
        ) -> Result<Option<Telegram>, &'static str> {
            if reader.bytes_read() == 0 {
                // Authenticate the table and reserve the complete destination
                // before accepting any streamed body sectors.
                return read_sectors(self, lba, reader);
            }
            reader.push_stream(|bytes, work, receive| {
                self.0.stream_batch(lba, bytes, work, receive)
            })
        }
    }

    impl SectorDevice for BootDisk {
        fn read_sector(&mut self, lba: u32, out: &mut [u8; 512]) -> bool {
            self.0.read_sectors(u64::from(lba), 1, out)
        }

        fn read_sectors(&mut self, lba: u32, out: &mut [u8]) -> bool {
            self.0.read_batch(lba, out)
        }

        fn write_sector(&mut self, _: u32, _: &[u8; 512]) -> bool {
            false
        }
    }

    match disk {
        crate::disk::SystemDisk::Ahci(port) => bind(BootDisk(port), PACKAGE, || false, true),
        other => register(other, PACKAGE, || false),
    }
}

fn bind<D: Transport + 'static>(
    disk: D, path: &'static str, busy: fn() -> bool, block_reads: bool,
) {
    let mut slot = DELIVERY.lock();
    if slot.is_none() {
        *slot = Some(Delivery::Disk(Medium {
            disk: Arc::new(Mutex::new(Box::new(disk))), path, busy, block_reads,
        }));
        log_line("linux: Telegram launch source registered");
    }
}

// A download, symlink or user mount cannot supersede the firmware-selected
// medium. Do not copy the volume or mutate the saved USB session on launch.
pub(super) fn available(fs: &MemoryVolume) -> bool {
    DELIVERY.lock().is_some() && matches!(fs.stat_path_nofollow(PACKAGE), Err(FsError::NotFound))
}

pub(super) fn open(fs: &MemoryVolume) -> Result<Source, &'static str> {
    if !available(fs) {
        return Err("missing or shadowed boot profile");
    }
    let medium = match DELIVERY.lock().clone().ok_or("missing boot profile")? {
        Delivery::Checked(profile) => return Ok(Source::Telegram(profile)),
        Delivery::Disk(medium) => medium,
    };
    let len = Telegram::volume_len()?;
    let spare = (crate::ALLOCATOR.stats().free_bytes as u64).saturating_sub(len);
    if spare < (100 << 20) {
        return Err("insufficient heap for optional desktop volume");
    }
    // Preserve the launch reserve even after adding a DMA window. The
    // driver can fall back if fragmentation prevents the allocation.
    let reader = if medium.block_reads && spare >= (101 << 20) {
        TelegramReader::with_block_reads()
    } else {
        TelegramReader::new()
    };
    Ok(Source::Reading(Reading {
        medium, len, first: None, reader, parallel: false,
    }))
}

pub(super) fn remember(source: &Telegram) {
    debug_assert!(source.complete());
    *DELIVERY.lock() = Some(Delivery::Checked(source.clone()));
}

pub(super) struct Reading {
    medium: Medium,
    len: u64,
    first: Option<u64>,
    reader: TelegramReader,
    parallel: bool,
}

impl Reading {
    pub(super) fn can_read_header(&self) -> bool {
        self.medium.block_reads && self.reader.bytes_read() == 0
    }

    fn locate(&mut self) -> Result<u64, &'static str> {
        if let Some(first) = self.first {
            return Ok(first);
        }
        log_line_fmt(format_args!(
            "linux: Telegram package read path={} bytes={}", self.medium.path, self.len
        ));
        let mut disk = self.medium.disk.lock();
        let mut volume = FatVolume::mount(disk.device()).map_err(|_| "cannot mount boot medium")?;
        let (first, _) = volume.contiguous_extent(self.medium.path, self.len)
            .map_err(|_| "invalid or fragmented desktop package")?;
        self.first = Some(first);
        Ok(first)
    }

    fn next(&mut self) -> Result<Option<Telegram>, &'static str> {
        let first = self.locate()?;
        // contiguous_extent has already bounded the last sector to u32.
        let lba = u32::try_from(first + self.reader.bytes_read() / 512)
            .map_err(|_| "invalid boot file offset")?;
        let initial = self.reader.bytes_read() == 0;
        let result = self.medium.disk.lock().next(lba, &mut self.reader)?;
        #[cfg(feature = "test-kit")]
        if initial {
            log_line_fmt(format_args!(
                "linux: Telegram first sectors bytes={}", self.reader.bytes_read()
            ));
        }
        if result.is_none() && self.medium.block_reads {
            if initial {
                // Both the pinned table and the entire destination have been
                // reserved. Leave space for the normal launch and AHCI DMA.
                let workers = orbita_arch_x86_64::smp_ap::online_workers() as usize;
                if workers != 0 && crate::ALLOCATOR.stats().free_bytes >= (102 << 20)
                    && let Some(source) = self.reader.enable_overlap(workers)
                {
                    self.parallel = true;
                    check::share(source);
                }
            } else {
                check::dispatch(self.reader.pending_checks());
            }
        }
        Ok(result)
    }
}

impl Session {
    /// Called only from the same BSP turn that owns the application's bridge.
    /// Drop the partial allocation on close and yield to USB profile writes.
    pub(super) fn read_medium(&mut self, header_only: bool) -> Result<(), &'static str> {
        let Source::Reading(read) = &mut self.source else {
            return Err("missing application reader");
        };
        let began = monotonic_ms();
        loop {
            if (read.medium.busy)() {
                self.wake = monotonic_ms().saturating_add(1);
                return Ok(());
            }
            if let Some(profile) = read.next()? {
                let received = read.reader.bytes_read();
                let early = read.reader.verified_blocks();
                let parallel = read.parallel;
                #[cfg(feature = "test-kit")]
                if early != 0 && !parallel {
                    log_line_fmt(format_args!(
                        "linux: Telegram DMA verification prefix={}", early
                    ));
                }
                log_line_fmt(format_args!("linux: Telegram desktop table pinned bytes={} elapsed_ms={}",
                    received, self.elapsed()));
                // Only this bounded, independently hashed PNG may be shown
                // before full verification. It is not a trusted program.
                let icon = profile.launcher_icon().and_then(WindowIcon::parse)
                    .ok_or("invalid original Telegram icon")?;
                *ART.lock() = Some(icon);
                self.progress = 0;
                self.check = check::Check::start(&profile, early, parallel);
                preparing(&profile, self.tcp, self.seconds)?;
                self.source = Source::Telegram(profile);
                return Ok(());
            }
            if header_only {
                return Ok(());
            }
            let progress = (read.reader.bytes_read() * 20 / read.len) as u8;
            if progress > self.progress {
                self.progress = progress;
                let percent = progress * 5;
                port(|b| {
                    b.labels.set("loaded", &alloc::format!("{}", percent as u16 * 10));
                    b.labels.set("percent", &alloc::format!("{percent}%"));
                });
            }
            if monotonic_ms().saturating_sub(began) >= 5 {
                return Ok(());
            }
        }
    }
}
