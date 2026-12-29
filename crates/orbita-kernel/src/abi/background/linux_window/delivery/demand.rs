//! The firmware-selected AHCI package only. Directory and body reads are
//! relative to a checked contiguous FAT extent. A short or failed command
//! is terminal. No unverified tree can enter the regular delivery cache.
use super::super::{Channel, Report, desktop, network};
use super::{ART, Medium, Session, Source, Stream, WindowIcon, log_line_fmt, monotonic_ms, port};
use alloc::boxed::Box;
use orbita_fs::{MemoryVolume, diskfs::SectorDevice};
use orbita_linux_abi::runtime::wayland::ParkedDesktop;
mod transfer;
use orbita_linux_abi::profile::{LibraryLaunch, LibraryTraffic, TelegramSectors};

pub(super) struct Read {
    launch: Option<Box<LibraryLaunch<Sectors>>>,
    transfers: Counts,
}

impl Read {
    pub(super) fn select(medium: &Medium, spare: u64) -> Option<Self> {
        if cfg!(any(
            feature = "parallel-quantum",
            feature = "test-pinned-rx"
        )) || medium.stream != Some(Stream::Ahci)
            || spare < (if cfg!(feature = "test-demand-sector") { 171 } else { 170 }) << 20
        {
            return None;
        }
        Some(Self {
            launch: None,
            transfers: Counts::default(),
        })
    }
}

#[derive(Default, Clone)]
struct Counts(alloc::sync::Arc<spin::Mutex<Completed>>);

#[derive(Clone, Copy, Default)]
struct Completed {
    commands: u64,
    bytes: u64,
    #[cfg(feature = "test-demand-sector")]
    extended: u64,
}

struct Sectors {
    medium: Medium,
    root: u64,
    first: u64,
    len: u64,
    transfers: Counts,
}

impl Sectors {
    fn issue(&mut self, lba: u32, dst: &mut [u8]) -> bool {
        #[cfg(feature = "test-demand-sector")]
        if dst.len() == transfer::SECTOR_BLOCK {
            return self.medium.disk.read_sector_block(lba, dst);
        }
        self.medium.disk.read_sectors(lba, dst)
    }
}

impl TelegramSectors for Sectors {
    fn file_len(&mut self) -> Result<u64, &'static str> {
        self.active()
            .then_some(self.len)
            .ok_or("inactive library root")
    }

    fn active(&self) -> bool {
        desktop::library_root() == Some(self.root)
    }

    fn read_sectors(&mut self, offset: u64, dst: &mut [u8]) -> Result<usize, &'static str> {
        let extended = cfg!(feature = "test-demand-sector");
        transfer::read(self.first, self.len, offset, dst, extended, |lba, part| {
            if !self.active() || (self.medium.busy)() || !self.issue(lba, part)
                || (extended && !self.active())
            {
                return Err("library medium failed");
            }
            let mut counters = self.transfers.0.lock();
            counters.commands = counters.commands.saturating_add(1);
            counters.bytes = counters.bytes.saturating_add(part.len() as u64);
            #[cfg(feature = "test-demand-sector")]
            if part.len() == transfer::SECTOR_BLOCK {
                counters.extended = counters.extended.saturating_add(1);
            }
            Ok(())
        })
    }
}

// Retain no access to the device or user memory in diagnostic counters.
pub(in crate::abi::background::linux_window) struct Counters {
    logical: LibraryTraffic,
    transfers: Counts,
}

impl Counters {
    pub(in crate::abi::background::linux_window) fn report(
        &self,
        phase: &str,
        output: &mut Report,
    ) {
        let (requests, requested) = self.logical.reads();
        let totals = *self.transfers.0.lock();
        let (commands, bytes) = (totals.commands, totals.bytes);
        #[cfg(feature = "test-demand-sector")]
        output.line(format_args!("linux: Telegram sector {phase} extended={}", totals.extended));
        output.line(format_args!(
            "linux: Telegram demand {phase} requests={requests} requested_bytes={requested} packages_reads={commands} completed_bytes={bytes}"
        ));
        #[cfg(feature = "test-demand-primary")]
        {
            let (pages, reads, fetches, issued) = self.logical.primary();
            output.line(format_args!(
                "linux: Telegram primary {phase} pages={pages} read_faults={reads} fetch_faults={fetches} requested_bytes={issued}"
            ));
        }
        #[cfg(feature = "test-demand-readonly")]
        {
            let (pages, reads) = self.logical.readonly();
            #[cfg(feature = "test-demand-block")]
            {
                let distinct = self.logical.distinct_readonly_pages().unwrap_or(u64::MAX);
                output.line(format_args!(
                    "linux: Telegram readonly {phase} pages={pages} read_faults={reads} distinct={distinct}"
                ));
            }
            #[cfg(not(feature = "test-demand-block"))]
            output.line(format_args!(
                "linux: Telegram readonly {phase} pages={pages} read_faults={reads}"
            ));
        }
        #[cfg(feature = "test-demand-primary")]
        {
            let [blocks, repeated, bytes, io, verify, publish, fault, peak] = self.logical.paging();
            output.line(format_args!(
                "linux: Telegram paging {phase} blocks={blocks} repeated={repeated} reread_bytes={bytes} read_us={io} verify_us={verify} publish_us={publish} fault_us={fault} peak_fault_us={peak}"
            ));
        }
        #[cfg(feature = "test-demand-window512")]
        {
            let (active, peak, released, elapsed) = self.logical.window();
            output.line(format_args!(
                "linux: Telegram window {phase} active_blocks={active} peak_blocks={peak} released_blocks={released} trim_us={elapsed}"
            ));
        }
        #[cfg(feature = "test-demand-cluster")]
        {
            let (batches, pages, maximum) = self.logical.clusters();
            output.line(format_args!(
                "linux: Telegram cluster {phase} batches={batches} pages={pages} max_pages={maximum}"
            ));
        }
        #[cfg(feature = "test-demand-reuse")]
        {
            let (faults, pages) = self.logical.reuse();
            output.line(format_args!(
                "linux: Telegram reuse {phase} faults={faults} pages={pages}"
            ));
        }
        #[cfg(feature = "test-demand-borrow")]
        {
            let (faults, pages, joined) = self.logical.borrowed();
            output.line(format_args!(
                "linux: Telegram borrow {phase} faults={faults} pages={pages} joined={joined}"
            ));
        }
    }
}

impl Session {
    pub(super) fn read_libraries(&mut self, volume: &mut MemoryVolume) -> Result<(), &'static str> {
        let Source::Reading(read) = &mut self.source else {
            return Err("missing desktop source");
        };
        if (read.medium.busy)() {
            self.wake = monotonic_ms().saturating_add(1);
            return Ok(());
        }
        let root = desktop::library_root().ok_or("unexpected library root")?;
        // Allocate on this foreground request, before any large disk operation.
        // Do not silently change policies in a measurement if reservation fails.
        #[cfg(feature = "test-demand-sector")]
        if read.first.is_none() && !read.medium.disk.prepare_paired_reads() {
            return Err("missing extended sector window");
        }
        let first = read.locate()?;
        let state = read.demand.as_mut().ok_or("missing library launch")?;
        if state.launch.is_none() {
            let disk = Sectors {
                medium: read.medium.clone(),
                root,
                first,
                len: read.len,
                transfers: state.transfers.clone(),
            };
            self.launch.begin_reading(desktop::now_us());
            #[cfg(feature = "test-demand-block")]
            let open = LibraryLaunch::open_block(disk);
            #[cfg(all(feature = "test-demand-window512", not(feature = "test-demand-block")))]
            let open = LibraryLaunch::open_window512(disk);
            #[cfg(all(feature = "test-demand-cluster", not(feature = "test-demand-window512")))]
            let open = LibraryLaunch::open_cluster(disk);
            #[cfg(all(feature = "test-demand-readonly", not(feature = "test-demand-cluster")))]
            let open = LibraryLaunch::open_readonly(disk);
            #[cfg(all(feature = "test-demand-primary", not(feature = "test-demand-readonly")))]
            let open = LibraryLaunch::open_primary(disk);
            #[cfg(not(feature = "test-demand-primary"))]
            let open = LibraryLaunch::open(disk);
            let launch = open.map_err(|e| {
                log_line_fmt(format_args!("linux: library inventory failed: {e}"));
                "library inventory failed"
            })?;
            let totals = *state.transfers.0.lock();
            let (commands, bytes) = (totals.commands, totals.bytes);
            #[cfg(feature = "test-demand-sector")]
            log_line_fmt(format_args!("linux: Telegram sector inventory extended={}", totals.extended));
            log_line_fmt(format_args!(
                "linux: Telegram demand inventory packages_reads={commands} completed_bytes={bytes}"
            ));
            state.launch = Some(Box::new(launch));
            return Ok(());
        }

        let launch = state.launch.as_mut().ok_or("missing library inventory")?;
        let started = monotonic_ms();
        while !launch.step()? {
            if monotonic_ms().saturating_sub(started) >= 5 {
                let progress = launch.progress() / 5;
                if progress > self.progress {
                    self.progress = progress;
                    let percent = progress * 5;
                    port(|b| {
                        b.labels
                            .set("loaded", &alloc::format!("{}", percent as u16 * 10));
                        b.labels.set("percent", &alloc::format!("{percent}%"));
                    });
                }
                return Ok(());
            }
        }

        let launch = state.launch.take().ok_or("lost library source")?;
        self.launch.finish_reading(desktop::now_us());
        let counters = Counters {
            logical: launch.traffic(),
            transfers: state.transfers.clone(),
        };
        let icon = launch
            .icon()
            .and_then(WindowIcon::parse)
            .ok_or("invalid original Telegram icon")?;
        *ART.lock() = Some(icon.clone());
        port(|b| {
            b.notifications = super::super::super::Outbox::new(Channel::Telegram);
            b.telegram_tcp = self.tcp.then(network::Grant::default);
            b.stage_icon(icon)
        })
        .filter(|v| *v)
        .ok_or("cannot bind Telegram resources")?;
        counters.report("loading", &mut Report::default());
        let dial = if self.tcp {
            Some(
                orbita_linux_abi::kernel::tcp::stack::connect::<network::Network>
                    as orbita_linux_abi::kernel::tcp::Connect,
            )
        } else {
            None
        };
        let app = if let Some(folder) = self.telegram_home.take() {
            launch.launch_in(folder, volume)
        } else {
            launch.launch(dial).map(ParkedDesktop::isolated)
        }.map_err(|e| {
            log_line_fmt(format_args!("linux: library desktop failed: {e}"));
            "cannot open library desktop"
        })?;
        counters.report("mapped", &mut Report::default());
        self.source = Source::Libraries(counters);
        self.install_telegram(app)
    }
}
