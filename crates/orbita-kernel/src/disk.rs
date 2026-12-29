//! Persistent storage: AHCI sector device, OrbitaFS disk init, and RAM<->disk VFS sync.


extern crate alloc;

use alloc::vec::Vec;
use alloc::vec;
use alloc::format;
use orbita_fs::{
    BlockAddress, BlockDevice, BlockDeviceError, BlockDeviceGeometry, BlockDeviceInfo,
    BlockDeviceStats, BlockResponse, BlockSize, MemoryVolume,
};
use orbita_fs::diskfs::{OrbitaDiskFs, manual_packages};
#[cfg(not(feature = "live-usb"))]
use orbita_hw::AhciDisk;
use orbita_std::String;
use crate::config::*;

/// Selected at boot. Only the direct VM entry can attach the virtual volume.
pub(crate) enum SystemDisk {
    // In the live profile the storage driver is absent by construction.
    #[cfg(not(feature = "live-usb"))]
    Ahci(AhciDisk),
    #[cfg(all(feature = "installed", not(feature = "live-usb")))]
    Installed(alloc::boxed::Box<SystemDisk>, orbita_fs::provision::Extent),
    OrbitaVm,
}

/// Read-only adapter used only while authenticating linked system files.
/// Installed volumes retain their ordinary checked partition translation.
/// No DMA window is exposed to the filesystem, command or reader.
#[cfg(all(feature = "test-source-disk", not(feature = "desktop-source-window")))]
pub(crate) struct LinkedReader<'a>(pub(crate) &'a mut SystemDisk);

#[cfg(all(feature = "test-source-disk", not(feature = "desktop-source-window")))]
impl orbita_fs::diskfs::SectorDevice for LinkedReader<'_> {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; 512]) -> bool {
        self.0.read_sector(lba, out)
    }

    fn write_sector(&mut self, _: u32, _: &[u8; 512]) -> bool {
        false
    }

    fn preferred_read_sectors(&self) -> usize {
        match self.0 {
            #[cfg(not(feature = "live-usb"))]
            SystemDisk::Ahci(_) => AhciDisk::BATCH_SECTORS,
            _ => 64,
        }
    }

    fn read_sectors_with_work(
        &mut self, lba: u32, out: &mut [u8], work: &mut dyn FnMut(),
    ) -> bool {
        if !orbita_fs::diskfs::transfer_fits(lba, out.len()) { return false; }
        #[cfg(not(feature = "live-usb"))]
        if let SystemDisk::Ahci(disk) = self.0 {
            return disk.read_batch_with_work(lba, out, work);
        }
        self.0.read_sectors_with_work(lba, out, work)
    }
}

/// Creates the standard system tree on a fresh volume.
pub(crate) fn seed_system_layout<D: orbita_fs::diskfs::SectorDevice>(
    fs: &mut OrbitaDiskFs,
    device: &mut D,
) {
    // /boot — startup binaries and loader config.
    let _ = fs.write_file(device, "/boot/loader.cfg", b"timeout=0\ndefault=orbita\n");
    let _ = fs.write_file(
        device,
        "/boot/orbita-loader",
        b"ORBEXEC\0\x01\0\0boot loader stage (placeholder payload)\n",
    );
    // /bin — system binaries.
    let _ = fs.write_file(
        device,
        "/bin/orbita-init",
        b"ORBEXEC\0\x01\x01system init (placeholder payload)\n",
    );
    let _ = fs.write_file(
        device,
        "/bin/orbita-shell",
        b"ORBEXEC\0\x01\x02interactive shell (placeholder payload)\n",
    );
    // /lib — shared libraries.
    let _ = fs.write_file(device, "/lib/liborbita-fs.orbl", b"ORBLIB\0\x01filesystem services\n");
    let _ = fs.write_file(device, "/lib/liborbita-net.orbl", b"ORBLIB\0\x02network services\n");
    let _ = fs.write_file(device, "/lib/liborbita-ui.orbl", b"ORBLIB\0\x03ui services\n");
    // /etc — the live system configuration.
    if fs.read_file(device, ORBITA_CONF).is_none() {
        let _ = fs.write_file(device, ORBITA_CONF, orbita_conf_default().as_bytes());
    }
}

/// Trees that are user-writable and synced RAM -> disk.
pub(crate) const SYNCED_TREES: &[&str] = &["/etc", "/home", "/var", "/root"];

/// Private disk record for the built-in keyboard layout. Its bytes are read
/// only by the desktop's bounded configuration path.
pub(crate) const KEYBOARD_LAYOUT_PATH: &str = "/etc/orbita-keyboard-layout.dat";

/// Private login record. Never expose it through the shell or RAM mirror.
pub(crate) const ACCOUNTS_PATH: &str = "/.orbita-accounts.dat";

/// Bounded desktop preferences, kept out of the generic file mirror.
pub(crate) const PROFILE_PATH: &str = "/etc/orbita-desktop.dat";

/// Versioned desktop wallpaper record; never copied through the generic mirror.
pub(crate) const WALLPAPER_PATH: &str = "/etc/orbita-wallpaper.dat";


/// Keep disk-owned package bytes and desktop settings out of RAM mirroring.
pub(crate) fn generic_sync_path(path: &str) -> bool {
    #[cfg(all(feature = "keyboard-candidate-probe", not(feature = "live-usb"), not(feature = "keyboard-installed-persist")))]
    if path == crate::keyboard_candidate::PATH {
        return false;
    }

    path != manual_packages::DIRECTORY
        && path != "/var/lib/orbita/pkg/installed.txt"
        && path != "/apps"
        && path != crate::appearance::PATH
        && path != KEYBOARD_LAYOUT_PATH
        && path != ACCOUNTS_PATH
        && path != PROFILE_PATH
        && path != WALLPAPER_PATH
        && path != orbita_abi::keyboard_layout::preference::InstalledPreference::PATH
}

/// Restore files and directories once. Only successful imports become
/// eligible for deletion when the user edits the workspace.
pub(crate) fn load_persistent_into_ram(
    fs: &mut OrbitaDiskFs,
    disk: &mut SystemDisk,
    ram: &mut MemoryVolume,
) {
    let report = fs.restore_mirror(disk, ram, SYNCED_TREES, generic_sync_path);
    orbita_std::println!("Orbita OS: vfs restored {} entries, {} skipped", report.saved, report.failed);
}

/// Drain one batch for the text console or serial server.
pub(crate) fn sync_ram_to_disk(
    fs: &mut OrbitaDiskFs,
    disk: &mut SystemDisk,
    ram: &MemoryVolume,
) -> usize {
    let result = fs.flush_mirror(disk, ram);
    if result.failed > 0 {
        orbita_std::println!("Orbita OS: vfs sync deferred {} entries",result.failed);
    }
    result.saved + result.removed
}

/// Mounts a previously provisioned OrbitaFS disk. The AHCI port alone is
/// never permission to initialize a disk, including on the first boot.
pub(crate) fn init_persistent_disk(
    mut device: SystemDisk,
) -> Option<(OrbitaDiskFs, SystemDisk, u32)> {
    // A live boot must never initialize a persistent volume, even if a
    // future caller accidentally provides a physical storage handle.
    if cfg!(feature = "live-usb") {
        return None;
    }
    let sectors = device.sectors();

    let mut fs = match OrbitaDiskFs::mount_for_device(&mut device, sectors) {
        Ok(fs) => fs,
        Err(error) => {
            orbita_std::println!("Orbita OS: persistent disk unchanged ({:?}), using RAM", error);
            return None;
        }
    };

    #[cfg(all(feature = "installed", not(feature = "live-usb")))]
    {
        // No boot-counter or layout writes if the provisioning record is
        // absent. A deliberate account disable still persists a valid record.
        let record = fs.read_file_checked(
            &mut device, ACCOUNTS_PATH, orbita_ui::shell::accounts::MAX_STORE,
        ).ok()?;
        let record = zeroize::Zeroizing::new(record);
        if record.len() < 16 {
            return None;
        }
    }

    // Boot counter: read, increment, write back.
    let boots = fs
        .read_file(&mut device, "/boot/counter")
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .and_then(|text| text.trim().parse::<u32>().ok())
        .unwrap_or(0)
        .saturating_add(1);
    let counter_text = format!("{boots}");
    if !fs.write_file(&mut device, "/boot/counter", counter_text.as_bytes()) {
        return None;
    }

    Some((fs, device, boots))
}

pub(crate) struct BootstrapRamDisk {
    block_size: BlockSize,
    data: Vec<u8>,
    stats: BlockDeviceStats,
}

impl BootstrapRamDisk {
    pub(crate) fn new(block_size: BlockSize, block_count: u64) -> Self {
        Self {
            block_size,
            data: vec![0; block_size.0 as usize * block_count as usize],
            stats: BlockDeviceStats::default(),
        }
    }
}

impl BlockDeviceInfo for BootstrapRamDisk {
    fn geometry(&self) -> BlockDeviceGeometry {
        BlockDeviceGeometry {
            block_size: self.block_size,
            block_count: (self.data.len() / self.block_size.0 as usize) as u64,
        }
    }

    fn stats(&self) -> BlockDeviceStats {
        self.stats
    }
}

impl BlockDevice for BootstrapRamDisk {
    fn read_blocks(
        &mut self,
        start: BlockAddress,
        blocks: u64,
        dst: &mut [u8],
    ) -> Result<BlockResponse, BlockDeviceError> {
        let block_size = self.block_size.0 as usize;
        let offset = start.0 as usize * block_size;
        let len = blocks as usize * block_size;
        if offset + len > self.data.len() || dst.len() < len {
            return Err(BlockDeviceError::OutOfBounds);
        }
        dst[..len].copy_from_slice(&self.data[offset..offset + len]);
        self.stats.read_ops += 1;
        Ok(BlockResponse {
            completed_blocks: blocks,
        })
    }

    fn write_blocks(
        &mut self,
        start: BlockAddress,
        blocks: u64,
        src: &[u8],
    ) -> Result<BlockResponse, BlockDeviceError> {
        let block_size = self.block_size.0 as usize;
        let offset = start.0 as usize * block_size;
        let len = blocks as usize * block_size;
        if offset + len > self.data.len() || src.len() < len {
            return Err(BlockDeviceError::OutOfBounds);
        }
        self.data[offset..offset + len].copy_from_slice(&src[..len]);
        self.stats.write_ops += 1;
        Ok(BlockResponse {
            completed_blocks: blocks,
        })
    }

    fn flush(&mut self) -> Result<(), BlockDeviceError> {
        self.stats.flush_ops += 1;
        Ok(())
    }
}

impl SystemDisk {
    /// Keep the underlying disk private to the checked partition adapter.
    #[cfg(all(feature = "installed", not(feature = "live-usb")))]
    pub(crate) fn installed(disk: AhciDisk, guid: [u8; 16]) -> Result<Self, &'static str> {
        let sectors = disk.sector_count();
        let mut raw = alloc::boxed::Box::new(Self::Ahci(disk));
        let area = orbita_fs::provision::Layout::installed(&mut *raw, sectors, guid)
            .and_then(|layout| layout.data())
            .ok_or("ahci: boot ESP or mirrored GPT mismatch")?;
        Ok(Self::Installed(raw, area))
    }

    pub(crate) fn sectors(&self) -> u64 {
        match self {
            #[cfg(not(feature = "live-usb"))]
            Self::Ahci(disk) => disk.sector_count(),
            #[cfg(all(feature = "installed", not(feature = "live-usb")))]
            Self::Installed(_, area) => u64::from(area.sectors()),
            Self::OrbitaVm => u64::from(crate::vm::input(orbita_proto::vm::SECTORS)),
        }
    }
    pub(crate) fn medium(&self) -> String {
        match self {
            #[cfg(not(feature = "live-usb"))]
            Self::Ahci(disk) => disk.storage_kind().label(),
            #[cfg(all(feature = "installed", not(feature = "live-usb")))]
            Self::Installed(raw, _) => raw.medium(),
            Self::OrbitaVm => String::from("orbita-vm-block"),
        }
    }
}
impl orbita_fs::diskfs::SectorDevice for SystemDisk {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; 512]) -> bool {
        match self {
            #[cfg(not(feature = "live-usb"))]
            Self::Ahci(d) => d.read_sectors(lba as u64, 1, out),
            #[cfg(all(feature = "installed", not(feature = "live-usb")))]
            Self::Installed(raw, area) => area.view(raw.as_mut()).read_sector(lba, out),
            Self::OrbitaVm => crate::vm::transfer(lba, out, false),
        }
    }

    fn write_sector(&mut self, lba: u32, data: &[u8; 512]) -> bool {
        match self {
            #[cfg(not(feature = "live-usb"))]
            Self::Ahci(d) => d.write_sectors(lba as u64, 1, data),
            #[cfg(all(feature = "installed", not(feature = "live-usb")))]
            Self::Installed(raw, area) => area.view(raw.as_mut()).write_sector(lba, data),
            Self::OrbitaVm => crate::vm::transfer(lba, &mut { *data }, true),
        }
    }

    fn write_sectors(&mut self, lba: u32, data: &[u8]) -> bool {
        if !orbita_fs::diskfs::transfer_fits(lba, data.len()) { return false; }
        match self {
            #[cfg(not(feature = "live-usb"))]
            Self::Ahci(inner) => data.chunks(8 * 512).enumerate().all(|(i, chunk)| {
                inner.write_sectors(lba as u64 + i as u64 * 8, (chunk.len() / 512) as u16, chunk)
            }),
            #[cfg(all(feature = "installed", not(feature = "live-usb")))]
            Self::Installed(raw, area) => area.view(raw.as_mut()).write_sectors(lba, data),
            Self::OrbitaVm => data.chunks_exact(512).enumerate().all(|(i, sector)| {
                u32::try_from(i).ok().and_then(|delta| lba.checked_add(delta))
                    .is_some_and(|n| self.write_sector(n, sector.try_into().unwrap()))
            }),
        }
    }

    /// Retain AHCI's bounded multi-sector path. The virtual disk uses its
    /// own 512-byte mailbox regardless of the host block size.
    fn read_sectors(&mut self, lba: u32, out: &mut [u8]) -> bool {
        if !orbita_fs::diskfs::transfer_fits(lba, out.len()) { return false; }
        match self {
            #[cfg(not(feature = "live-usb"))]
            Self::Ahci(inner) => out.chunks_mut(AhciDisk::READ_SECTORS * 512).enumerate().all(|(i, chunk)| {
                let start = lba as u64 + (i * AhciDisk::READ_SECTORS) as u64;
                inner.read_sectors(start, (chunk.len() / 512) as u16, chunk)
            }),
            #[cfg(all(feature = "installed", not(feature = "live-usb")))]
            Self::Installed(raw, area) => area.view(raw.as_mut()).read_sectors(lba, out),
            Self::OrbitaVm => out.chunks_exact_mut(512).enumerate().all(|(i, sector)| {
                u32::try_from(i).ok().and_then(|delta| lba.checked_add(delta))
                    .is_some_and(|n| self.read_sector(n, sector.try_into().unwrap()))
            }),
        }
    }
}
