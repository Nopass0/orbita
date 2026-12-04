//! Persistent storage: AHCI sector device, OrbitaFS disk init, and RAM<->disk VFS sync.


extern crate alloc;

use alloc::vec::Vec;
use alloc::vec;
use alloc::format;
use orbita_fs::{
    BlockAddress, BlockDevice, BlockDeviceError, BlockDeviceGeometry, BlockDeviceInfo,
    BlockDeviceStats, BlockResponse, BlockSize, MemoryVolume,
};
use orbita_fs::diskfs::{MountError, OrbitaDiskFs};
use orbita_hw::{
    AhciDisk,
};
use orbita_std::String;
use crate::config::*;
use crate::println;

/// Bridges the AHCI driver into the OrbitaFS sector contract.
pub(crate) struct AhciSectorDisk {
    pub(crate) inner: AhciDisk,
    last_synced_revision: Option<u64>,
    user_sync_ready: bool,
}

impl AhciSectorDisk {
    pub(crate) fn new(inner: AhciDisk) -> Self {
        Self { inner, last_synced_revision: None, user_sync_ready: false }
    }

    /// Applies queued moves and deletes before any direct user file write.
    pub(crate) fn sync_user_namespace(
        &mut self,
        fs: &mut OrbitaDiskFs,
        ram: &mut MemoryVolume,
    ) -> Result<(), orbita_fs::FsError> {
        if !self.user_sync_ready {
            return Err(orbita_fs::FsError::ReadOnly);
        }
        fs.sync_memory_namespace(self, ram)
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

/// Restores persistent files and directory structure into the shell volume.
pub(crate) fn load_persistent_into_ram(
    fs: &OrbitaDiskFs,
    disk: &mut AhciSectorDisk,
    ram: &mut MemoryVolume,
) {
    match fs.restore_memory_tracked(disk, ram, SYNCED_TREES) {
        Ok(()) => disk.user_sync_ready = true,
        Err(error) => println!("Orbita OS: vfs restore incomplete; user disk sync disabled: {error:?}"),
    };
}

/// True for files under a tree backed by the persistent disk.
pub(crate) fn is_persistent_path(path: &str) -> bool {
    SYNCED_TREES.iter().any(|tree| path.strip_prefix(tree).is_some_and(|tail| tail.starts_with('/')))
}

/// Persists changed RAM files back to OrbitaFS. Failed writes are retried
/// by the next sync.
pub(crate) fn sync_ram_to_disk(
    fs: &mut OrbitaDiskFs,
    disk: &mut AhciSectorDisk,
    ram: &mut MemoryVolume,
) -> usize {
    let revision = ram.revision();
    if !disk.user_sync_ready || disk.last_synced_revision == Some(revision) {
        return 0;
    }
    if let Err(error) = disk.sync_user_namespace(fs, ram) {
        println!("Orbita OS: vfs namespace sync failed: {error:?}");
        return 0;
    }
    let mut written = 0;
    let mut failed = false;
    for tree in SYNCED_TREES {
        match fs.sync_memory_tree(disk, ram, tree) {
            Ok(count) => written += count,
            Err(count) => {
                println!("Orbita OS: vfs sync: {count} failed writes under {tree}");
                failed = true;
            }
        }
    }
    if !failed {
        disk.last_synced_revision = Some(revision);
    }
    written
}

/// Mounts (or formats on first boot) OrbitaFS on the persistent disk that
/// the `ahci-storage` driver bound during boot.
pub(crate) fn init_persistent_disk(
    mut device: AhciSectorDisk,
) -> Option<(OrbitaDiskFs, AhciSectorDisk, u32)> {
    let sectors = device.inner.sector_count();

    let mut fs = match OrbitaDiskFs::mount(&mut device) {
        Ok(fs) => fs,
        Err(MountError::NotFormatted) => {
            // Only format a blank disk, never an unknown or damaged format.
            use orbita_fs::diskfs::SectorDevice;
            let mut header = [0; orbita_fs::diskfs::SECTOR];
            if !device.read_sector(0, &mut header) || header.iter().any(|&byte| byte != 0) {
                println!("Orbita OS: refusing to format unrecognized disk");
                return None;
            }
            let blocks = sectors.min(u32::MAX as u64) as u32;
            if OrbitaDiskFs::format(&mut device, blocks).is_err() {
                return None;
            }
            OrbitaDiskFs::mount(&mut device).ok()?
        }
        Err(error) => {
            println!("Orbita OS: disk mount failed: {error:?}");
            return None;
        }
    };

    // Boot counter: read, increment, write back.
    let boots = fs
        .read_file(&mut device, "/boot/counter")
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .and_then(|text| text.trim().parse::<u32>().ok())
        .unwrap_or(0)
        + 1;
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
