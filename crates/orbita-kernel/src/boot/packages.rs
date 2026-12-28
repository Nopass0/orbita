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

// Streaming is restricted to the boot disk and the verified Live USB view.
enum Reader {
    Regular(Box<dyn SectorDevice + Send>),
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
            Reader::Regular(_) => false,
            #[cfg(not(any(feature = "live-usb", feature = "installed")))]
            Reader::Ahci(port) => port.prepare_paired_reads(),
            #[cfg(feature = "live-telegram")]
            Reader::Usb(_) => false,
        }
    }

    /// Try the largest window before the first body read. No command is
    /// issued and a failed allocation does not consume the smaller option.
    pub(crate) fn prepare_quad_reads(&self) -> bool {
        match &mut *self.0.lock() {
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
            Reader::Regular(device) => device.read_sector(lba, out),
            #[cfg(feature = "live-telegram")]
            Reader::Usb(device) => device.read_sector(lba, out),
            #[cfg(not(any(feature = "live-usb", feature = "installed")))]
            Reader::Ahci(port) => port.read_sectors(u64::from(lba), 1, out),
        }
    }

    fn read_sectors(&mut self, lba: u32, out: &mut [u8]) -> bool {
        match &mut *self.0.lock() {
            Reader::Regular(device) => device.read_sectors(lba, out),
            #[cfg(feature = "live-telegram")]
            Reader::Usb(device) => device.read_sectors(lba, out),
            #[cfg(not(any(feature = "live-usb", feature = "installed")))]
            Reader::Ahci(port) => port.read_batch(lba, out),
        }
    }

    fn read_sectors_with_work(&mut self, lba: u32, out: &mut [u8], work: &mut dyn FnMut()) -> bool {
        match &mut *self.0.lock() {
            Reader::Regular(device) => device.read_sectors_with_work(lba, out, work),
            #[cfg(feature = "live-telegram")]
            Reader::Usb(device) => device.read_sectors_with_work(lba, out, work),
            #[cfg(not(any(feature = "live-usb", feature = "installed")))]
            Reader::Ahci(port) => port.read_batch(lba, out),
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

impl FileSource for Package {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        // Leave headroom for the directory, UI and error handling. The
        // actual payload allocation in FAT remains fallible on fragmentation.
        let size = (self.entry.size as usize).div_ceil(512) * 512;
        if crate::ALLOCATOR.stats().free_bytes < size.saturating_add(8 << 20) {
            return Err(FsError::NoSpace);
        }
        #[cfg(feature = "test-kit")]
        let started_us = (crate::gui::now_s() * 1_000_000.) as u64;
        let mut disk = self.disk.clone();
        let mut fat = FatVolume::mount(&mut disk).map_err(|_| FsError::Corrupted)?;
        let bytes = fat
            .read_file_matching(&self.path, &self.entry)
            .map_err(|_| FsError::Corrupted)?;
        #[cfg(feature = "test-kit")]
        let fetched_us = (crate::gui::now_s() * 1_000_000.) as u64;
        // The embedded Live/Setup payload is immutable. A removable or
        // externally backed disk could change without its metadata changing.
        // Pin the first version's digest. This is a consistency check only,
        // never authority to bypass the package loader or signature checks.
        #[cfg(not(any(feature = "live-usb", feature = "installed")))]
        {
            use sha2::{Digest, Sha256};
            let digest: [u8; 32] = Sha256::digest(&bytes).into();
            if *self.digest.call_once(|| digest) != digest {
                return Err(FsError::Corrupted);
            }
        }
        #[cfg(feature = "test-kit")]
        {
            let checked_us = (crate::gui::now_s() * 1_000_000.) as u64;
            orbita_platform::log_line_fmt(format_args!(
                "packages: acquisition bytes={} cluster={} read_us={} finish_us={}",
                bytes.len(), self.entry.first_cluster,
                fetched_us.saturating_sub(started_us), checked_us.saturating_sub(fetched_us)
            ));
        }
        #[cfg(feature = "test-kit")]
        orbita_platform::log_line_fmt(format_args!(
            "packages: read on demand bytes={} cluster={}",
            bytes.len(),
            self.entry.first_cluster,
        ));
        Ok(Arc::new(bytes))
    }
}
