//! Read-only handles to the original package medium. Directory entries can
//! be published before reading their contents. All users of a transport share
//! one lock, including the optional streaming desktop application reader.
use alloc::{boxed::Box, string::String, sync::Arc, vec::Vec};
use orbita_fs::{
    FileSource, FsError, MemoryVolume,
    diskfs::SectorDevice,
    fat::{FatDirEntry, FatVolume},
};
use spin::Mutex;

mod transfer;
#[cfg(any(feature = "test-source-desktop", feature = "desktop-usb-files"))]
pub(crate) mod desktop;

// Streaming is restricted to the boot disk and the verified Live USB view.
enum Reader {
    Regular(Box<dyn SectorDevice + Send>),
    #[cfg(all(feature = "test-source-desktop-disk", not(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))))]
    Leased,
    #[cfg(not(any(feature = "live-usb", feature = "installed")))]
    Ahci(Box<orbita_hw::AhciDisk>),
    #[cfg(feature = "live-telegram")]
    Usb(Box<dyn crate::live::session::source::UsbPartition>),
}

/// Which transport may deliver completed requests on this handle.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stream {
    Ahci,
    #[cfg(feature = "live-telegram")]
    Usb,
}

#[derive(Clone)]
pub(crate) struct Packages(Arc<Mutex<Reader>>);

impl Packages {
    pub(crate) fn new<D: SectorDevice + Send + 'static>(device: D) -> Self {
        Self(Arc::new(Mutex::new(Reader::Regular(Box::new(device)))))
    }

    #[cfg(feature = "live-telegram")]
    pub(crate) fn from_usb(
        device: impl crate::live::session::source::UsbPartition + 'static,
    ) -> Self {
        Self(Arc::new(Mutex::new(Reader::Usb(Box::new(device)))))
    }

    #[cfg(not(any(feature = "live-usb", feature = "installed")))]
    pub(crate) fn from_boot(disk: crate::disk::SystemDisk) -> Self {
        match disk {
            crate::disk::SystemDisk::Ahci(port) => {
                Self(Arc::new(Mutex::new(Reader::Ahci(Box::new(port)))))
            }
            other => Self::new(other),
        }
    }

    pub(crate) fn stream_kind(&self) -> Option<Stream> {
        match &*self.0.lock() {
            #[cfg(all(feature = "test-source-desktop-disk", not(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))))]
            Reader::Leased => None,
            Reader::Regular(_) => None,
            #[cfg(not(any(feature = "live-usb", feature = "installed")))]
            Reader::Ahci(_) => Some(Stream::Ahci),
            #[cfg(feature = "live-telegram")]
            Reader::Usb(_) => Some(Stream::Usb),
        }
    }

    /// Reserve a larger window only on explicit request from a running
    /// foreground reader. Registration and ordinary file reads never opt in.
    pub(crate) fn prepare_paired_reads(&self) -> bool {
        match &mut *self.0.lock() {
            #[cfg(all(feature = "test-source-desktop-disk", not(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))))]
            Reader::Leased => false,
            Reader::Regular(_) => false,
            #[cfg(not(any(feature = "live-usb", feature = "installed")))]
            Reader::Ahci(port) => port.prepare_paired_reads(),
            #[cfg(feature = "live-telegram")]
            Reader::Usb(_) => false,
        }
    }

    /// Reserve only on the already-selected physical transport.
    #[cfg(feature = "test-paired-buffer")]
    pub(crate) fn reserve_paired_buffer(&self) -> Option<Vec<u16>> {
        #[cfg(not(any(feature = "live-usb", feature = "installed")))]
        if let Reader::Ahci(port) = &*self.0.lock() {
            return port.reserve_paired_buffer();
        }
        None
    }

    #[cfg(feature = "test-paired-buffer")]
    pub(crate) fn exchange_paired_buffer(
        &self,
        lba: u32,
        work: &mut dyn FnMut(),
        receive: &mut dyn FnMut(&mut Vec<u16>) -> bool,
    ) -> bool {
        #[cfg(not(any(feature = "live-usb", feature = "installed")))]
        if let Reader::Ahci(port) = &mut *self.0.lock() {
            return port.exchange_paired_buffer(lba, work, receive);
        }
        let _ = (lba, work, receive);
        false
    }

    /// Copy a completed 513-sector disk command. Never substitute another
    /// transport or retry part of a failed command.
    #[cfg(feature = "test-demand-sector")]
    pub(crate) fn read_sector_block(&self, lba: u32, out: &mut [u8]) -> bool {
        #[cfg(not(any(feature = "live-usb", feature = "installed")))]
        if let Reader::Ahci(port) = &mut *self.0.lock() {
            return port.read_sector_block(lba, out);
        }
        let _ = (lba, out);
        false
    }

    /// Try the largest window before the first body read. No command is
    /// issued and a failed allocation does not consume the smaller option.
    pub(crate) fn prepare_quad_reads(&self) -> bool {
        match &mut *self.0.lock() {
            #[cfg(all(feature = "test-source-desktop-disk", not(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))))]
            Reader::Leased => false,
            Reader::Regular(_) => false,
            #[cfg(not(any(feature = "live-usb", feature = "installed")))]
            Reader::Ahci(port) => port.prepare_quad_reads(),
            #[cfg(feature = "live-telegram")]
            Reader::Usb(_) => false,
        }
    }

    pub(crate) fn stream(
        &self,
        lba: u32,
        bytes: usize,
        work: &mut dyn FnMut(),
        receive: &mut dyn FnMut(&[u8]) -> bool,
    ) -> bool {
        #[cfg(not(any(feature = "live-usb", feature = "installed")))]
        if let Reader::Ahci(port) = &mut *self.0.lock() {
            return port.stream_batch(lba, bytes, work, receive);
        }
        #[cfg(feature = "live-telegram")]
        if let Reader::Usb(device) = &mut *self.0.lock() {
            return device.stream(lba, bytes, work, receive);
        }
        let _ = (lba, bytes, work, receive);
        false
    }

    /// Keep a private handle to the boot device even when the path is
    /// renamed in RAM. The file source never consults the mutable namespace.
    pub(crate) fn attach(
        &self,
        fs: &mut MemoryVolume,
        path: &str,
        entry: &FatDirEntry,
    ) -> Result<(), FsError> {
        fs.install_source(
            path,
            entry.size as usize,
            Arc::new(Package {
                disk: self.clone(),
                path: String::from(path),
                entry: entry.clone(),
                #[cfg(not(any(feature = "live-usb", feature = "installed")))]
                digest: spin::Once::new(),
            }),
        )
    }
}

impl SectorDevice for Packages {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; 512]) -> bool {
        match &mut *self.0.lock() {
            #[cfg(all(feature = "test-source-desktop-disk", not(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))))]
            Reader::Leased => false,
            Reader::Regular(device) => device.read_sector(lba, out),
            #[cfg(feature = "live-telegram")]
            Reader::Usb(device) => device.read_sector(lba, out),
            #[cfg(not(any(feature = "live-usb", feature = "installed")))]
            Reader::Ahci(port) => port.read_sectors(u64::from(lba), 1, out),
        }
    }

    fn read_sectors(&mut self, lba: u32, out: &mut [u8]) -> bool {
        match &mut *self.0.lock() {
            #[cfg(all(feature = "test-source-desktop-disk", not(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))))]
            Reader::Leased => false,
            Reader::Regular(device) => device.read_sectors(lba, out),
            #[cfg(feature = "live-telegram")]
            Reader::Usb(device) => device.read_sectors(lba, out),
            #[cfg(not(any(feature = "live-usb", feature = "installed")))]
            Reader::Ahci(port) => port.read_batch(lba, out),
        }
    }

    #[cfg(not(any(feature = "live-usb", feature = "installed")))]
    fn preferred_read_sectors(&self) -> usize {
        match &*self.0.lock() {
            #[cfg(all(feature = "test-source-desktop-disk", not(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))))]
            Reader::Leased => 1,
            Reader::Regular(device) => device.preferred_read_sectors(),
            Reader::Ahci(_) => orbita_hw::AhciDisk::BATCH_SECTORS,
        }
    }

    fn read_sectors_with_work(&mut self, lba: u32, out: &mut [u8], work: &mut dyn FnMut()) -> bool {
        match &mut *self.0.lock() {
            #[cfg(all(feature = "test-source-desktop-disk", not(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))))]
            Reader::Leased => false,
            Reader::Regular(device) => device.read_sectors_with_work(lba, out, work),
            #[cfg(feature = "live-telegram")]
            Reader::Usb(device) => device.read_sectors_with_work(lba, out, work),
            #[cfg(not(any(feature = "live-usb", feature = "installed")))]
            Reader::Ahci(port) => port.read_batch_with_work(lba, out, work),
        }
    }

    fn write_sector(&mut self, _: u32, _: &[u8; 512]) -> bool {
        false
    }
}

struct Package {
    disk: Packages,
    path: String,
    entry: FatDirEntry,
    #[cfg(not(any(feature = "live-usb", feature = "installed")))]
    digest: spin::Once<[u8; 32]>,
}

impl Package {
    #[cfg(feature = "test-kit")]
    fn report(
        &self, len: usize, started_us: u64, fetched_us: u64,
        #[cfg(all(feature = "package-pipeline", not(any(feature = "live-usb", feature = "installed"))))]
        monitor: (usize, usize),
    ) {
        let checked_us = (crate::gui::now_s() * 1_000_000.) as u64;
        #[cfg(all(feature = "package-pipeline", not(any(feature = "live-usb", feature = "installed"))))]
        orbita_platform::log_line_fmt(format_args!(
            "packages: pipeline bytes={} cluster={} callback_bytes={}",
            monitor.0, self.entry.first_cluster, monitor.1
        ));
        orbita_platform::log_line_fmt(format_args!(
            "packages: acquisition bytes={} cluster={} read_us={} finish_us={} begin_us={}",
            len, self.entry.first_cluster,
            fetched_us.saturating_sub(started_us), checked_us.saturating_sub(fetched_us), started_us
        ));
        orbita_platform::log_line_fmt(format_args!(
            "packages: read on demand bytes={} cluster={}",
            len,
            self.entry.first_cluster,
        ));
    }

    fn check_space(&self) -> Result<(), FsError> {
        // Leave headroom for the directory, UI and error handling. The
        // actual payload allocation in FAT remains fallible on fragmentation.
        let size = (self.entry.size as usize).div_ceil(512) * 512;
        if crate::ALLOCATOR.stats().free_bytes < size.saturating_add(8 << 20) {
            return Err(FsError::NoSpace);
        }
        Ok(())
    }
}

impl FileSource for Package {
    fn begin(self: Arc<Self>) -> Result<Option<Box<dyn orbita_fs::FileRead>>, FsError> {
        // Small packages keep their synchronous admission and diagnostics.
        if self.entry.size <= 512 * 1024 {
            return Ok(None);
        }
        Ok(Some(Box::new(transfer::Read::new(self))))
    }

    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        self.check_space()?;
        #[cfg(feature = "test-kit")]
        let started_us = (crate::gui::now_s() * 1_000_000.) as u64;
        let mut disk = self.disk.clone();
        let mut fat = FatVolume::mount(&mut disk).map_err(|_| FsError::Corrupted)?;
        #[cfg(all(feature = "test-source-desktop-volume", feature = "package-pipeline",
                  not(any(feature = "live-usb", feature = "installed"))))]
        if self.path == desktop::LIBRARIES {
            let pending = orbita_linux_abi::DesktopTransfer::read(&mut fat, &self.entry)?;
            #[cfg(feature = "test-kit")]
            let fetched_us = (crate::gui::now_s() * 1_000_000.) as u64;
            #[cfg(feature = "test-kit")]
            let monitor = (self.entry.size as usize, pending.callback_bytes());
            let bytes = pending.finish(&self.digest)?;
            #[cfg(feature = "test-kit")]
            self.report(bytes.len(), started_us, fetched_us, monitor);
            return Ok(bytes);
        }
        #[cfg(any(not(feature = "package-pipeline"), feature = "live-usb", feature = "installed"))]
        let bytes = fat
            .read_file_matching(&self.path, &self.entry)
            .map_err(|_| FsError::Corrupted)?;
        #[cfg(all(feature = "package-pipeline", feature = "test-kit",
                  not(any(feature = "live-usb", feature = "installed"))))]
        let mut monitor = (0usize, 0usize);
        #[cfg(all(feature = "package-pipeline", not(any(feature = "live-usb", feature = "installed"))))]
        let (bytes, hasher) = {
            use sha2::{Digest, Sha256};
            let mut digest = Sha256::new();
            let bytes = fat
                .read_file_matching_observed(&self.path, &self.entry, &mut |part, _active| {
                    // Only previously completed file bytes. No allocation,
                    // storage access or publication while the port is locked.
                    digest.update(part);
                    #[cfg(feature = "test-kit")]
                    {
                        monitor.0 += part.len();
                        if _active {
                            monitor.1 += part.len();
                        }
                    }
                })
                .map_err(|_| FsError::Corrupted)?;
            #[cfg(feature = "test-kit")]
            {
                if monitor.0 != bytes.len() {
                    return Err(FsError::Corrupted);
                }
            }
            (bytes, digest)
        };
        #[cfg(feature = "test-kit")]
        let fetched_us = (crate::gui::now_s() * 1_000_000.) as u64;
        // The embedded Live/Setup payload is immutable. A removable or
        // externally backed disk could change without its metadata changing.
        // Pin the first version's digest. This is a consistency check only,
        // never authority to bypass the package loader or signature checks.
        #[cfg(not(any(feature = "live-usb", feature = "installed")))]
        {
            use sha2::Digest;
            #[cfg(not(feature = "package-pipeline"))]
            let digest: [u8; 32] = sha2::Sha256::digest(&bytes).into();
            #[cfg(feature = "package-pipeline")]
            let digest: [u8; 32] = hasher.finalize().into();
            if *self.digest.call_once(|| digest) != digest {
                return Err(FsError::Corrupted);
            }
        }
        #[cfg(feature = "test-kit")]
        self.report(
            bytes.len(), started_us, fetched_us,
            #[cfg(all(feature = "package-pipeline", not(any(feature = "live-usb", feature = "installed"))))]
            monitor,
        );
        Ok(Arc::new(bytes))
    }
}
