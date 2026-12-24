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
use orbita_hw::{
    AhciDisk,
};
use orbita_std::String;
use crate::config::*;

/// Bridges the AHCI driver into the OrbitaFS sector contract.
pub(crate) struct AhciSectorDisk {
    pub(crate) inner: AhciDisk,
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
    disk: &mut AhciSectorDisk,
    ram: &mut MemoryVolume,
) {
    let report = fs.restore_mirror(disk, ram, SYNCED_TREES, generic_sync_path);
    orbita_std::println!("Orbita OS: vfs restored {} entries, {} skipped", report.saved, report.failed);
}

/// Drain one batch for the text console or serial server.
pub(crate) fn sync_ram_to_disk(
    fs: &mut OrbitaDiskFs,
    disk: &mut AhciSectorDisk,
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
    mut device: AhciSectorDisk,
) -> Option<(OrbitaDiskFs, AhciSectorDisk, u32)> {
    // A live boot must never initialize a persistent volume, even if a
    // future caller accidentally provides a physical storage handle.
    if cfg!(feature = "live-usb") {
        return None;
    }
    let sectors = device.inner.sector_count();

    let mut fs = match OrbitaDiskFs::mount_for_device(&mut device, sectors) {
        Ok(fs) => fs,
        Err(error) => {
            orbita_std::println!("Orbita OS: persistent disk unchanged ({:?}), using RAM", error);
            return None;
        }
    };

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
