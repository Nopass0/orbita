//! Opening a desktop package is a foreground operation. Only a handle to
//! the original read-only transport is kept before the first launch.
use super::{ART, MemoryVolume, PACKAGE, Session, Source, Telegram, WindowIcon, check,
            log_line, log_line_fmt, monotonic_ms, port, preparing};
use crate::boot::packages::{Packages, Stream};
use orbita_fs::{FsError, diskfs::SectorDevice, fat::FatVolume};
use orbita_linux_abi::profile::TelegramReader;
use spin::Mutex;

#[cfg(feature = "test-kit")]
mod body;
#[cfg(feature = "test-demand-libraries")]
mod demand;
#[cfg(feature = "test-demand-libraries")]
pub(super) use demand::Counters;

#[derive(Clone)]
struct Medium {
    disk: Packages,
    path: &'static str,
    busy: fn() -> bool,
    stream: Option<Stream>,
}

#[derive(Clone)]
enum Delivery {
    Disk(Medium),
    Checked(Telegram),
}

static DELIVERY: Mutex<Option<Delivery>> = Mutex::new(None);

/// Bind the boot medium, not a path in the writable namespace. The actual
/// FAT lookup, all reservations and every payload read happen on request.
pub(crate) fn register(disk: Packages, path: &'static str, busy: fn() -> bool) {
    let stream = disk.stream_kind();
    let mut slot = DELIVERY.lock();
    if slot.is_none() {
        *slot = Some(Delivery::Disk(Medium {
            disk, path, busy, stream,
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
    let reader = if medium.stream == Some(Stream::Ahci) && spare >= (101 << 20) {
        TelegramReader::with_block_reads()
    } else {
        TelegramReader::new()
    };
    #[cfg(all(feature = "test-pinned-rx", not(feature = "parallel-quantum")))]
    let reader = if spare >= (101 << 20) { reader.align_primary() } else { reader };
    Ok(Source::Reading(Reading {
        #[cfg(feature = "test-demand-libraries")]
        demand: demand::Read::select(&medium, spare),
        medium, len, first: None, reader, parallel: false, posted: false,
        #[cfg(feature = "test-kit")]
        body: body::Transfers::default(),
    }))
}

pub(super) fn remember(source: &Telegram) {
    debug_assert!(source.complete());
    *DELIVERY.lock() = Some(Delivery::Checked(source.clone()));
}

pub(super) struct Reading {
    medium: Medium,
    #[cfg(feature = "test-demand-libraries")]
    demand: Option<demand::Read>,
    len: u64,
    first: Option<u64>,
    reader: TelegramReader,
    parallel: bool,
    posted: bool,
    #[cfg(feature = "test-kit")]
    body: body::Transfers,
}

impl Reading {
    pub(super) fn can_read_header(&self) -> bool {
        #[cfg(feature = "test-demand-libraries")]
        if self.demand.is_some() {
            return false;
        }
        self.medium.stream == Some(Stream::Ahci) && self.reader.bytes_read() == 0
    }

    fn locate(&mut self) -> Result<u64, &'static str> {
        if let Some(first) = self.first {
            return Ok(first);
        }
        log_line_fmt(format_args!(
            "linux: Telegram package read path={} bytes={}", self.medium.path, self.len
        ));
        let mut volume = FatVolume::mount(&mut self.medium.disk).map_err(|_| "cannot mount boot medium")?;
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
        // Authenticate the table and reserve the complete destination
        // before accepting any streamed body sectors.
        #[cfg(feature = "test-paired-buffer")]
        let exchanged = self.parallel && self.medium.stream == Some(Stream::Ahci)
            && self.reader.try_paired_buffer(self.posted, |work, receive| {
                self.body.measure_pair(super::desktop::now_us, work, receive, |work, receive| {
                    self.medium.disk.exchange_paired_buffer(lba, work, receive)
                })
            })?;
        #[cfg(not(feature = "test-paired-buffer"))]
        let exchanged = false;
        let result = if exchanged {
            // One complete nonterminal pair was accepted. Keep the same
            // dispatch cadence, without issuing a second device request.
            None
        } else if initial {
            self.reader.push(|chunk| {
                self.medium.disk.read_sectors(lba, chunk).then_some(()).ok_or("boot file read failed")
            })?
        } else if let Some(stream) = self.medium.stream {
            let transfer = |bytes, work: &mut dyn FnMut(), receive: &mut dyn FnMut(&[u8]) -> bool| {
                #[cfg(feature = "test-kit")]
                {
                    self.body.measure(super::desktop::now_us, work, receive, |work, receive| {
                        self.medium.disk.stream(lba, bytes, work, receive)
                    })
                }
                #[cfg(not(feature = "test-kit"))]
                {
                    self.medium.disk.stream(lba, bytes, work, receive)
                }
            };
            // Only the verified boot partition can select USB. A failed
            // command is terminal, with no second read or fallback.
            match stream {
                Stream::Ahci => self.reader.push_stream_after_dispatch(self.posted, transfer)?,
                #[cfg(feature = "live-telegram")]
                Stream::Usb => self.reader.push_usb_stream(transfer)?,
            }
        } else {
            self.reader.push_during_read(|chunk, work| {
                self.medium.disk.read_sectors_with_work(lba, chunk, work)
            })?
        };
        #[cfg(feature = "test-kit")]
        if initial {
            log_line_fmt(format_args!(
                "linux: Telegram first sectors bytes={}", self.reader.bytes_read()
            ));
        }
        if result.is_none() && self.medium.stream == Some(Stream::Ahci) {
            if initial {
                // Both the pinned table and the entire destination have been
                // reserved. Leave space for the normal launch and AHCI DMA.
                let workers = orbita_arch_x86_64::smp_ap::online_workers() as usize;
                let free = crate::ALLOCATOR.stats().free_bytes;
                if workers == 0 && orbita_arch_x86_64::smp_ap::online_cores() == 1
                    && free >= (101 << 20)
                {
                    let quad = cfg!(feature = "test-quad") && free >= (102 << 20)
                        && self.reader.enable_quad_stream(|| self.medium.disk.prepare_quad_reads());
                    if !quad {
                        self.reader.enable_paired_stream(|| self.medium.disk.prepare_paired_reads());
                    }
                } else if workers != 0 {
                    let paired = if cfg!(feature = "test-single-read") {
                        Some(false)
                    } else if cfg!(feature = "test-shared-read") {
                        Some(true)
                    } else {
                        None
                    };
                    if let Some(source) = self.reader.enable_ahci_overlap(
                        workers, free, paired, || self.medium.disk.prepare_paired_reads(),
                    ) {
                        self.parallel = true;
                        #[cfg(feature = "test-paired-buffer")]
                        if workers == 1 && paired.is_none() && free >= (104 << 20) {
                            self.reader.enable_paired_buffer(|| self.medium.disk.reserve_paired_buffer());
                        }
                        check::share(source);
                    }
                }
            } else {
                self.posted = check::dispatch(self.reader.pending_checks());
            }
        }
        Ok(result)
    }
}

impl Session {
    /// Called only from the same BSP turn that owns the application's bridge.
    /// Drop the partial allocation on close and yield to USB profile writes.
    pub(super) fn read_medium(
        &mut self, header_only: bool, _volume: &mut MemoryVolume,
    ) -> Result<(), &'static str> {
        let Source::Reading(read) = &mut self.source else {
            return Err("missing application reader");
        };
        #[cfg(feature = "test-demand-libraries")]
        if read.demand.is_some() {
            return self.read_libraries(_volume);
        }
        let began = monotonic_ms();
        loop {
            if (read.medium.busy)() {
                self.wake = monotonic_ms().saturating_add(1);
                return Ok(());
            }
            let next = read.next()?;
            #[cfg(feature = "test-kit")]
            if read.body.commands != 0 {
                self.launch.begin_reading(read.body.first);
            }
            if let Some(profile) = next {
                let received = read.reader.bytes_read();
                let early = read.reader.verified_blocks();
                let parallel = read.parallel;
                let inline = parallel.then(|| read.reader.inline_overlap_blocks());
                #[cfg(feature = "test-kit")]
                if let Some(stream) = read.medium.stream {
                    match stream {
                        Stream::Ahci => log_line_fmt(format_args!(
                            "linux: Telegram AHCI body commands={} paired={} quads={} bytes={}",
                            read.body.commands, read.body.paired, read.body.quads, read.body.bytes
                        )),
                        #[cfg(feature = "live-telegram")]
                        Stream::Usb => log_line_fmt(format_args!(
                            "linux: Telegram USB body commands={} bytes={}",
                            read.body.commands, read.body.bytes
                        )),
                    }
                    #[cfg(feature = "test-paired-buffer")]
                    if let Some(counters) = read.reader.paired_buffer_stats() {
                        log_line_fmt(format_args!("linux: Telegram paired buffers {counters}"));
                    }
                    log_line_fmt(format_args!("linux: Telegram body us {}", read.body));
                    self.launch.finish_reading(read.body.last);
                }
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
                self.check = check::Check::start(&profile, early, inline);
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
