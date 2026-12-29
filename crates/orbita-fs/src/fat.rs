//! Read-only FAT12/16/32 driver over any BlockDevice.
//!
//! Purpose: mount the firmware ESP (the QEMU `fat:rw` drive staged by the
//! host build) as the `/pkg` delivery channel — `.orbpkg` bundles land in
//! `target/orbita-esp/pkg/` on the host and appear inside the OS without
//! rebuilding the kernel.
//!
//! Supports: FAT12/FAT16/FAT32, 8.3 names and LFN (long file names),
//! subdirectories, files up to 4 GiB−1. Read-only by design.

use alloc::string::String;
use alloc::vec::Vec;

use crate::diskfs::SectorDevice;

mod extent;
pub mod frozen;
mod map;
mod reader;

pub use map::FatFileMap;
pub use reader::FatReader;

#[cfg(test)]
mod observed;

type Observer<'a> = dyn FnMut(&[u8], bool) + 'a;

const SECTOR: usize = 512;
const ATTR_LFN: u8 = 0x0F;
const ATTR_DIRECTORY: u8 = 0x10;
const ATTR_VOLUME_ID: u8 = 0x08;
const DIR_END: u8 = 0x00;

// A FAT long name uses at most 20 slots, carrying up to 255 UTF-16 units.
const MAX_LFN_SLOTS: usize = 20;

struct DirectoryScan {
    // One borrowed result per walk. Matching entries are copied out by
    // the caller, but unrelated names reuse the same allocation.
    entry: FatDirEntry,
    lfn: Vec<[u8; 32]>,
    overflow: bool,
    finished: bool,
}

impl DirectoryScan {
    fn new() -> Self {
        Self {
            entry: FatDirEntry {
                name: String::new(),
                is_dir: false,
                size: 0,
                first_cluster: 0,
            },
            lfn: Vec::new(),
            overflow: false,
            finished: false,
        }
    }

    fn parse_entry(&mut self, raw: &[u8; 32]) -> bool {
        let attr = raw[11];
        if raw[0] == 0xe5 || attr & ATTR_VOLUME_ID != 0 {
            return false;
        }
        let entry = &mut self.entry;
        entry.is_dir = attr & ATTR_DIRECTORY != 0;
        if entry.is_dir && (&raw[..11] == b".          " || &raw[..11] == b"..         ") {
            return false;
        }
        let hi = u16::from_le_bytes([raw[20], raw[21]]) as u32;
        let lo = u16::from_le_bytes([raw[26], raw[27]]) as u32;
        entry.first_cluster = (hi << 16) | lo;
        entry.size = u32::from_le_bytes(raw[28..32].try_into().unwrap());
        entry.name.clear();
        if !self.lfn.is_empty() && !self.overflow {
            Self::decode_lfn(&self.lfn, &mut entry.name);
        }
        // An LFN supersedes its short alias. Preserve the original fallback
        // for empty or overlong chains, including independent NT case flags.
        if entry.name.is_empty() {
            entry.name.push_str(String::from_utf8_lossy(&raw[..8]).trim_end());
            if raw[12] & 0x08 != 0 {
                entry.name.make_ascii_lowercase();
            }
            let ext = String::from_utf8_lossy(&raw[8..11]);
            let ext = ext.trim_end();
            if !ext.is_empty() {
                entry.name.push('.');
                let start = entry.name.len();
                entry.name.push_str(ext);
                if raw[12] & 0x10 != 0 {
                    entry.name[start..].make_ascii_lowercase();
                }
            }
        }
        true
    }

    fn decode_lfn(slots: &[[u8; 32]], name: &mut String) {
        // A surrogate pair may straddle two slots. Decode a single stream
        // in logical order without allocating a second UTF-16 buffer.
        const OFFSETS: [usize; 13] = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30];
        let units = slots.iter().rev().flat_map(|slot| {
            OFFSETS.into_iter().map(move |i| u16::from_le_bytes([slot[i], slot[i + 1]]))
        }).take_while(|unit| !matches!(*unit, 0 | 0xffff));
        name.extend(char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)));
    }
}

/// Why a mount/read failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FatError {
    /// The volume is not a FAT filesystem.
    NotFat,
    /// Geometry the driver does not support (yet).
    UnsupportedGeometry,
    /// Block device I/O error.
    Io,
    /// Path not found.
    NotFound,
    /// Path component is not a directory.
    NotADirectory,
    /// Cluster chain corruption (loop or invalid index).
    BadClusterChain,
    /// The reader has finished or already failed.
    ReaderClosed,
    /// A nonempty read needs space for at least one sector.
    InvalidBudget,
}

/// One directory entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FatDirEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u32,
    /// First data cluster.
    pub first_cluster: u32,
}

/// FAT flavor detected from the BPB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FatKind {
    Fat12,
    Fat16,
    Fat32,
}

/// A mounted read-only FAT volume.
pub struct FatVolume<'d> {
    device: &'d mut dyn SectorDevice,
    media: Media,
}

// Keep the mounted geometry and FAT cache independent of the borrow of
// the device. An owned reader can reborrow it for each bounded step.
struct Media {
    kind: FatKind,
    fat_start_lba: u64,
    // Zero if metadata-only maps cannot verify all FAT copies.
    map_stride: u32,
    volume_sectors: u32,
    root_dir_lba: u64,
    /// FAT12/16: entry count; FAT32: unused (root is a cluster chain).
    root_entries: usize,
    root_cluster: u32,
    data_start_lba: u64,
    sectors_per_cluster: u64,
    total_clusters: u32,
    #[cfg(feature = "protected-archive-links")]
    archive_links: bool,
    // One-FAT-sector cache for cluster traversal.
    cache_lba: u64,
    cache: Vec<u8>,
}

/// Read one 512-byte sector through the [`SectorDevice`] contract.
fn read_sector_of(device: &mut dyn SectorDevice, lba: u64, out: &mut [u8]) -> Result<(), FatError> {
    let mut sector = [0u8; SECTOR];
    let lba = u32::try_from(lba).map_err(|_| FatError::BadClusterChain)?;
    if !device.read_sector(lba, &mut sector) {
        return Err(FatError::Io);
    }
    out[..SECTOR].copy_from_slice(&sector);
    Ok(())
}

impl<'d> FatVolume<'d> {
    /// Mount the FAT volume on `device` (reads the boot sector + BPB).
    pub fn mount(device: &'d mut dyn SectorDevice) -> Result<Self, FatError> {
        // Reuse this allocation for the FAT cache after decoding the BPB.
        let mut boot = Vec::new();
        boot.try_reserve_exact(SECTOR).map_err(|_| FatError::Io)?;
        boot.resize(SECTOR, 0);
        read_sector_of(device, 0, &mut boot)?;

        if boot[510] != 0x55 || boot[511] != 0xAA {
            return Err(FatError::NotFat);
        }
        let bytes_per_sector = u16::from_le_bytes([boot[11], boot[12]]) as usize;
        if bytes_per_sector != SECTOR {
            return Err(FatError::UnsupportedGeometry);
        }
        let sectors_per_cluster = boot[13] as u64;
        if sectors_per_cluster == 0 || (sectors_per_cluster & (sectors_per_cluster - 1)) != 0 {
            return Err(FatError::UnsupportedGeometry);
        }
        let reserved_sectors = u16::from_le_bytes([boot[14], boot[15]]) as u64;
        let fat_copies = boot[16] as u64;
        let root_entries = u16::from_le_bytes([boot[17], boot[18]]) as usize;
        let total_sectors_16 = u16::from_le_bytes([boot[19], boot[20]]) as u64;
        let fat_sectors_16 = u16::from_le_bytes([boot[22], boot[23]]) as u64;
        let total_sectors_32 = u32::from_le_bytes(boot[32..36].try_into().unwrap()) as u64;
        let fat_sectors_32 = u32::from_le_bytes(boot[36..40].try_into().unwrap()) as u64;
        let total_sectors = if total_sectors_16 != 0 { total_sectors_16 } else { total_sectors_32 };
        let fat_sectors = if fat_sectors_16 != 0 { fat_sectors_16 } else { fat_sectors_32 };
        if fat_sectors == 0 || total_sectors == 0 {
            return Err(FatError::NotFat);
        }

        if reserved_sectors == 0 || fat_copies == 0 {
            return Err(FatError::UnsupportedGeometry);
        }
        let root_dir_sectors = (root_entries * 32).div_ceil(SECTOR) as u64;
        let fat_start_lba = reserved_sectors;
        let root_dir_lba = fat_start_lba + fat_copies * fat_sectors;
        let data_start_lba = root_dir_lba + root_dir_sectors;
        let data_sectors = total_sectors.checked_sub(data_start_lba)
            .filter(|&count| count >= sectors_per_cluster)
            .ok_or(FatError::UnsupportedGeometry)?;
        let total_clusters = (data_sectors / sectors_per_cluster) as u32;

        let (kind, root_cluster) = if total_clusters < 4085 {
            (FatKind::Fat12, 0)
        } else if total_clusters < 65525 {
            (FatKind::Fat16, 0)
        } else {
            let cluster = u32::from_le_bytes(boot[44..48].try_into().unwrap());
            if cluster < 2 || cluster - 2 >= total_clusters || total_clusters > 0x0fff_fff5 {
                return Err(FatError::UnsupportedGeometry);
            }
            (FatKind::Fat32, cluster)
        };
        let entries = u64::from(total_clusters) + 2;
        let bytes = match kind {
            FatKind::Fat12 => (entries * 3).div_ceil(2),
            FatKind::Fat16 => entries * 2,
            FatKind::Fat32 => entries * 4,
        };
        if bytes > fat_sectors * SECTOR as u64 {
            return Err(FatError::UnsupportedGeometry);
        }

        // When FAT32 mirroring is disabled the other copies may be stale.
        let fat_start_lba = if kind == FatKind::Fat32 && boot[40] & 0x80 != 0 {
            let active = u64::from(boot[40] & 0x0f);
            if active >= fat_copies {
                return Err(FatError::UnsupportedGeometry);
            }
            fat_start_lba + active * fat_sectors
        } else {
            fat_start_lba
        };

        Ok(Self {
            device,
            media: Media {
                kind,
                fat_start_lba,
                volume_sectors: total_sectors as u32,
                map_stride: match kind {
                    FatKind::Fat16 => fat_sectors_16 as u32,
                    // A volume with mirroring disabled can have stale
                    // copies. This stricter policy applies to maps only.
                    FatKind::Fat32 if fat_sectors_16 == 0 && total_sectors_16 == 0
                        && root_entries == 0 && boot[40..44] == [0; 4] && fat_copies <= 2 =>
                        fat_sectors_32 as u32,
                    _ => 0,
                },
                root_dir_lba,
                root_entries,
                root_cluster,
                data_start_lba,
                sectors_per_cluster,
                total_clusters,
                #[cfg(feature = "protected-archive-links")]
                archive_links: false,
                cache_lba: u64::MAX,
                cache: boot,
            },
        })
    }

    /// Detected FAT flavor (diagnostics).
    pub const fn kind(&self) -> FatKind {
        self.media.kind
    }

    fn read_sector(&mut self, lba: u64, out: &mut [u8]) -> Result<(), FatError> {
        read_sector_of(self.device, lba, out)
    }

    fn cluster_lba(&self, cluster: u32) -> u64 {
        self.media.data_start_lba + (cluster as u64 - 2) * self.media.sectors_per_cluster
    }

    fn is_data_cluster(&self, cluster: u32) -> bool {
        let reserved = match self.media.kind {
            FatKind::Fat12 => 0xff0,
            FatKind::Fat16 => 0xfff0,
            FatKind::Fat32 => 0x0fff_fff0,
        };
        cluster >= 2 && cluster < reserved && cluster - 2 < self.media.total_clusters
    }

    fn next_cluster(&mut self, cluster: u32) -> Result<Option<u32>, FatError> {
        let (fat_offset, entry_bytes): (u64, usize) = match self.media.kind {
            FatKind::Fat12 => ((cluster as u64 * 3) / 2, 2),
            FatKind::Fat16 => (cluster as u64 * 2, 2),
            FatKind::Fat32 => (cluster as u64 * 4, 4),
        };
        if !self.is_data_cluster(cluster) {
            return Err(FatError::BadClusterChain);
        }
        let sector = self.media.fat_start_lba + fat_offset / SECTOR as u64;
        let offset = (fat_offset % SECTOR as u64) as usize;
        // FAT12 entries straddling a sector boundary read both bytes from
        // two adjacent sectors; read the second lazily.
        if self.media.cache_lba != sector {
            read_sector_of(self.device, sector, &mut self.media.cache)?;
            self.media.cache_lba = sector;
        }
        let value: u64 = if offset + entry_bytes <= SECTOR {
            match entry_bytes {
                2 => u16::from_le_bytes([self.media.cache[offset], self.media.cache[offset + 1]]) as u64,
                _ => u32::from_le_bytes(self.media.cache[offset..offset + 4].try_into().unwrap()) as u64,
            }
        } else {
            // Only packed FAT12 entries can cross a sector boundary.
            // Retain the second sector for the next link in the run.
            let low = self.media.cache[offset];
            read_sector_of(self.device, sector + 1, &mut self.media.cache)?;
            self.media.cache_lba = sector + 1;
            u16::from_le_bytes([low, self.media.cache[0]]) as u64
        };
        let next = match self.media.kind {
            FatKind::Fat12 => {
                let raw = if cluster & 1 == 1 { value >> 4 } else { value & 0x0FFF };
                match raw {
                    0x000 | 0x001 | 0xFF7 => return Err(FatError::BadClusterChain),
                    0xFF8..=0xFFF => None,
                    n => Some(n as u32),
                }
            }
            FatKind::Fat16 => match value as u32 {
                0x0000 | 0x0001 | 0xFFF7 => return Err(FatError::BadClusterChain),
                0xFFF8..=0xFFFF => None,
                n => Some(n),
            },
            FatKind::Fat32 => match (value as u32) & 0x0FFF_FFFF {
                0x0000 | 0x0001 | 0x0FFF_FFF7 => return Err(FatError::BadClusterChain),
                0x0FFF_FFF8..=0x0FFF_FFFF => None,
                n => Some(n),
            },
        };
        Ok(next)
    }

    /// Iterate the clusters of a chain, calling `f(lba, sector_count)`.
    fn for_each_cluster(
        &mut self,
        first: u32,
        mut f: impl FnMut(&mut Self, u64, u64) -> Result<(), FatError>,
    ) -> Result<(), FatError> {
        let mut cluster = first;
        // Checkpoint at powers of two to detect short directory cycles
        // without walking the entire volume or retaining a visited set.
        let mut checkpoint = first;
        let mut hops = 0;
        loop {
            if !self.is_data_cluster(cluster) || hops >= self.media.total_clusters {
                return Err(FatError::BadClusterChain);
            }
            f(self, self.cluster_lba(cluster), self.media.sectors_per_cluster)?;
            hops += 1;
            match self.next_cluster(cluster)? {
                Some(next) if next == checkpoint => return Err(FatError::BadClusterChain),
                Some(next) => cluster = next,
                None => return Ok(()),
            }
            if hops.is_power_of_two() {
                checkpoint = cluster;
            }
        }
    }

    fn read_dir_sectors(
        &mut self, lba: u64, sectors: u64, visit: &mut impl FnMut(&FatDirEntry), scan: &mut DirectoryScan,
    ) -> Result<(), FatError> {
        if scan.finished {
            return Ok(());
        }
        for index in 0..sectors {
            let mut sector = [0u8; SECTOR];
            self.read_sector(lba + index, &mut sector)?;
            for raw in sector.as_chunks::<32>().0 {
                if raw[0] == DIR_END {
                    scan.finished = true;
                    return Ok(());
                }
                if raw[11] & ATTR_LFN == ATTR_LFN {
                    if scan.lfn.len() == MAX_LFN_SLOTS {
                        scan.overflow = true;
                    } else if !scan.overflow {
                        scan.lfn.push(*raw);
                    }
                } else {
                    if scan.parse_entry(raw) {
                        visit(&scan.entry);
                    }
                    scan.lfn.clear();
                    scan.overflow = false;
                }
            }
        }
        Ok(())
    }

    // Stream one directory so a lookup need only retain the matching entry.
    // None selects the root, whose location depends on the FAT flavor.
    fn visit_directory(
        &mut self, cluster: Option<u32>, mut visit: impl FnMut(&FatDirEntry),
    ) -> Result<(), FatError> {
        let mut scan = DirectoryScan::new();
        if cluster.is_some() || self.media.kind == FatKind::Fat32 {
            self.for_each_cluster(cluster.unwrap_or(self.media.root_cluster), |volume, lba, sectors| {
                volume.read_dir_sectors(lba, sectors, &mut visit, &mut scan)
            })
        } else {
            let sectors = (self.media.root_entries * 32).div_ceil(SECTOR);
            self.read_dir_sectors(self.media.root_dir_lba, sectors as u64, &mut visit, &mut scan)
        }
    }

    /// List a directory by absolute path (`/`-separated; `/` is the root).
    pub fn list_dir(&mut self, path: &str) -> Result<Vec<FatDirEntry>, FatError> {
        let mut directory = None;
        for component in path.split('/').filter(|c| !c.is_empty()) {
            let mut cluster = None;
            self.visit_directory(directory, |entry| {
                if cluster.is_none() && entry.is_dir && entry.name.eq_ignore_ascii_case(component) {
                    cluster = Some(entry.first_cluster);
                }
            })?;
            let cluster = cluster.ok_or(FatError::NotFound)?;
            if cluster == 0 {
                return Ok(Vec::new());
            }
            directory = Some(cluster);
        }
        let mut entries = Vec::new();
        self.visit_directory(directory, |entry| entries.push(entry.clone()))?;
        Ok(entries)
    }

    /// Read a whole file by absolute path.
    pub fn read_file(&mut self, path: &str) -> Result<Vec<u8>, FatError> {
        self.read_matching(path, None, None)
    }

    /// Reopen a file from a read-only boot device. Require the exact name,
    /// kind, length and starting cluster recorded by the original directory
    /// scan. Reject ambiguous paths before allocating or reading a payload.
    /// This checks the directory binding, not the integrity of the contents.
    pub fn read_file_matching(
        &mut self,
        path: &str,
        expected: &FatDirEntry,
    ) -> Result<Vec<u8>, FatError> {
        self.read_matching(path, Some(expected), None)
    }

    /// Reopen exactly as in [Self::read_file_matching] and observe completed
    /// bytes in order, once each, excluding sector padding. A true second
    /// argument means the driver invoked the callback on the next request.
    /// Never access the same device from the callback. Discard all partial
    /// results on error, including work completed during a failed request.
    pub fn read_file_matching_observed(
        &mut self,
        path: &str,
        expected: &FatDirEntry,
        observe: &mut dyn FnMut(&[u8], bool),
    ) -> Result<Vec<u8>, FatError> {
        self.read_matching(path, Some(expected), Some(observe))
    }

    // Stream each directory and retain only the requested component.
    // A checked reopen rejects ambiguous parent names as well as leaves.
    fn find_file(
        &mut self,
        path: &str,
        expected: Option<&FatDirEntry>,
    ) -> Result<FatDirEntry, FatError> {
        if path.ends_with('/') {
            return Err(FatError::NotFound);
        }
        let mut directory = None;
        let mut parts = path.split('/').filter(|part| !part.is_empty()).peekable();
        while let Some(name) = parts.next() {
            let want_dir = parts.peek().is_some();
            let mut found = None;
            let mut ambiguous = false;
            self.visit_directory(directory, |entry| {
                if entry.name.eq_ignore_ascii_case(name) {
                    if expected.is_some() && (found.is_some() || entry.is_dir != want_dir) {
                        ambiguous = true;
                    } else if found.is_none() && entry.is_dir == want_dir {
                        found = Some(entry.clone());
                    }
                }
            })?;
            let entry = found.filter(|_| !ambiguous).ok_or(FatError::NotFound)?;
            if !want_dir {
                if expected.is_some_and(|original| original != &entry) {
                    return Err(FatError::NotFound);
                }
                return Ok(entry);
            }
            if entry.first_cluster == 0 {
                return Err(FatError::NotFound);
            }
            directory = Some(entry.first_cluster);
        }
        Err(FatError::NotFound)
    }
}

#[cfg(test)]
mod geometry_tests {
    use super::*;

    // One 512-sector FAT supports 65534 data clusters. Only the boot
    // sector, first table block and first root sector exist in this fake.
    pub(super) struct SparseDisk {
        header: [u8; SECTOR],
        next: u32,
    }

    pub(super) fn disk() -> SparseDisk {
        let mut header = [0; SECTOR];
        header[11..13].copy_from_slice(&512u16.to_le_bytes());
        header[13] = 1;
        header[14] = 1;
        header[16] = 1;
        header[32..36].copy_from_slice(&(1u32 + 512 + 65530).to_le_bytes());
        header[36..40].copy_from_slice(&512u32.to_le_bytes());
        header[44] = 2;
        header[510..].copy_from_slice(&[0x55, 0xaa]);
        SparseDisk { header, next: 0x0fff_ffff }
    }

    impl SectorDevice for SparseDisk {
        fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
            match lba {
                0 => *out = self.header,
                1 => out[8..12].copy_from_slice(&self.next.to_le_bytes()),
                513 => out.fill(0),
                _ => panic!("read beyond checked directory cluster {lba}"),
            }
            true
        }
        fn write_sector(&mut self, _: u32, _: &[u8; SECTOR]) -> bool {
            panic!("mounts are read-only")
        }
    }

    struct PackageDisk {
        volume: SparseDisk,
        duplicate: bool,
        reads: usize,
    }

    impl SectorDevice for PackageDisk {
        fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
            match lba {
                513 => {
                    out.fill(0);
                    out[..11].copy_from_slice(b"COMMAND ORB");
                    out[11] = 0x20;
                    out[26] = 3;
                    out[28] = 5;
                    if self.duplicate {
                        out.copy_within(..32, 32);
                        out[32 + 12] = 24;
                    }
                }
                514 => {
                    self.reads += 1;
                    out.fill(0x55);
                    out[..5].copy_from_slice(b"first");
                }
                _ => return self.volume.read_sector(lba, out),
            }
            true
        }

        fn write_sector(&mut self, _: u32, _: &[u8; SECTOR]) -> bool {
            panic!("a package source cannot write its boot disk")
        }
    }

    #[test]
    fn deferred_read_rechecks_the_original_directory_before_fetching_payload() {
        let path = "/command.orb";
        let mut source = PackageDisk { volume: disk(), duplicate: false, reads: 0 };
        let mut volume = FatVolume::mount(&mut source).unwrap();
        let entry = volume.list_dir("/").unwrap().remove(0);
        for field in 0..4 {
            let mut changed = entry.clone();
            match field {
                0 => changed.size = u32::MAX,
                1 => changed.first_cluster += 1,
                2 => changed.name.make_ascii_lowercase(),
                _ => changed.is_dir = true,
            }
            assert_eq!(volume.read_file_matching(path, &changed), Err(FatError::NotFound));
        }
        assert_eq!(source.reads, 0);
        source.duplicate = true;
        let mut volume = FatVolume::mount(&mut source).unwrap();
        assert_eq!(volume.read_file_matching(path, &entry), Err(FatError::NotFound));
        assert_eq!(source.reads, 0);
        source.duplicate = false;
        let mut volume = FatVolume::mount(&mut source).unwrap();
        assert_eq!(volume.read_file_matching(path, &entry).unwrap(), b"first");
        assert_eq!(source.reads, 1);
    }

    #[test]
    fn short_names_preserve_fat_case_flags_when_staged_on_case_sensitive_volumes() {
        let mut raw = [0; 32];
        raw[..11].copy_from_slice(b"CODEX      ");
        raw[11] = 0x20;
        raw[12] = 0x08;
        let mut scan = DirectoryScan::new();
        assert!(scan.parse_entry(&raw));
        assert_eq!(scan.entry.name, "codex");
        raw[..11].copy_from_slice(b"TOOL    EXE");
        for (case, expected) in [(0, "TOOL.EXE"), (8, "tool.EXE"), (16, "TOOL.exe"),
                                 (24, "tool.exe"), (0xe7, "TOOL.EXE")] {
            raw[12] = case;
            assert!(scan.parse_entry(&raw));
            assert_eq!(scan.entry.name, expected);
        }
        raw[..11].copy_from_slice(b"PKG        ");
        raw[11] = ATTR_DIRECTORY;
        raw[12] = 8;
        assert!(scan.parse_entry(&raw));
        assert_eq!(scan.entry.name, "pkg");
    }

    #[test]
    fn lfn_surrogate_pair_may_span_directory_slots() {
        let mut slots = [[0xff; 32]; 2];
        let offsets = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30];
        let name = "123456789012🚀.txt";
        for (i, ch) in name.encode_utf16().chain([0]).enumerate() {
            let at = offsets[i % 13];
            slots[1 - i / 13][at..at + 2].copy_from_slice(&ch.to_le_bytes());
        }
        let mut decoded = String::new();
        DirectoryScan::decode_lfn(&slots, &mut decoded);
        assert_eq!(decoded, name);
    }

    #[test]
    fn reused_directory_result_does_not_retain_a_previous_name_or_file_identity() {
        let mut scan = DirectoryScan::new();
        let mut raw = [0; 32];
        raw[..11].copy_from_slice(b"VIEWER  EXE");
        raw[12] = 24;
        raw[26] = 9;
        raw[28] = 30;
        let mut slot = [0xff; 32];
        for (i, word) in [b'A' as u16, 0xd800, 0, b'X' as u16].into_iter().enumerate() {
            slot[1 + 2 * i..3 + 2 * i].copy_from_slice(&word.to_le_bytes());
        }
        scan.lfn.push(slot);
        assert!(scan.parse_entry(&raw));
        let kept = scan.entry.clone();
        assert_eq!(kept.name, "A\u{fffd}");
        assert_eq!((kept.size, kept.first_cluster), (30, 9));

        scan.overflow = true;
        raw[26] = 42;
        raw[28] = 1;
        assert!(scan.parse_entry(&raw));
        assert_eq!(scan.entry.name, "viewer.exe");
        assert_eq!((scan.entry.size, scan.entry.first_cluster), (1, 42));

        scan.overflow = false;
        scan.lfn[0][1..3].fill(0);
        raw[..11].copy_from_slice(b"DOCS       ");
        raw[11] = ATTR_DIRECTORY;
        assert!(scan.parse_entry(&raw));
        assert!(scan.entry.is_dir);
        assert_eq!(scan.entry.name, "docs");
        assert_eq!(kept.name, "A\u{fffd}");
    }

    #[test]
    fn matching_reopens_still_reject_an_ambiguous_parent_before_reading_its_data() {
        struct DuplicateParent;
        impl SectorDevice for DuplicateParent {
            fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
                match lba {
                    513 => {
                        out.fill(0);
                        out[..11].copy_from_slice(b"PKG        ");
                        out[11] = ATTR_DIRECTORY;
                        out[26] = 3;
                        out.copy_within(..32, 32);
                        out[32 + 12] = 8;
                        out[32 + 26] = 4;
                    }
                    0 | 1 => return disk().read_sector(lba, out),
                    _ => panic!("descended into an ambiguous directory"),
                }
                true
            }
            fn write_sector(&mut self, _: u32, _: &[u8; SECTOR]) -> bool {
                panic!("read-only volume")
            }
        }
        let mut device = DuplicateParent;
        let mut fat = FatVolume::mount(&mut device).unwrap();
        let entries = fat.list_dir("/").unwrap();
        assert_eq!((&*entries[0].name, &*entries[1].name), ("PKG", "pkg"));
        let expected = FatDirEntry { name: "app.exe".into(), size: 8, first_cluster: 7, is_dir: false };
        assert_eq!(fat.read_file_matching("/pkg/app.exe", &expected), Err(FatError::NotFound));
    }

    #[test]
    fn fat32_eoc_and_out_of_range_links() {
        for end in [0x0fff_fff8, 0x0fff_ffff, 0xffff_ffff] {
            let mut d = disk();
            d.next = end;
            let mut fat = FatVolume::mount(&mut d).unwrap();
            assert_eq!(fat.kind(), FatKind::Fat32);
            assert!(fat.list_dir("/").unwrap().is_empty());
        }
        for bad in [0, 1, 0x0fff_fff7, 65532] {
            let mut d = disk();
            d.next = bad;
            let mut fat = FatVolume::mount(&mut d).unwrap();
            assert_eq!(fat.list_dir("/"), Err(FatError::BadClusterChain));
        }
    }

    #[test]
    fn invalid_geometry_fails_before_following_the_first_link() {
        for (offset, value) in [(32, 1u32), (36, 2), (44, 1), (44, 999999)] {
            let mut d = disk();
            d.header[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            assert!(matches!(FatVolume::mount(&mut d), Err(FatError::UnsupportedGeometry)));
        }
    }
}
