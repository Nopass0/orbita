//! Read-only FAT12/16/32 driver over any BlockDevice.
//!
//! Purpose: mount the firmware ESP (the QEMU `fat:rw` drive staged by the
//! host build) as the `/pkg` delivery channel — `.orbpkg` bundles land in
//! `target/orbita-esp/pkg/` on the host and appear inside the OS without
//! rebuilding the kernel.
//!
//! Supports: FAT12/FAT16/FAT32, 8.3 names and LFN (long file names),
//! subdirectories, files up to 4 GiB−1. Read-only by design.

use alloc::format;
use alloc::string::ToString;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::diskfs::SectorDevice;

mod extent;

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

#[derive(Default)]
struct DirectoryScan {
    lfn: Vec<[u8; 32]>,
    overflow: bool,
    finished: bool,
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
    kind: FatKind,
    fat_start_lba: u64,
    root_dir_lba: u64,
    /// FAT12/16: entry count; FAT32: unused (root is a cluster chain).
    root_entries: usize,
    root_cluster: u32,
    data_start_lba: u64,
    sectors_per_cluster: u64,
    total_clusters: u32,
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
        let mut boot = vec![0u8; SECTOR];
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
            kind,
            fat_start_lba,
            root_dir_lba,
            root_entries,
            root_cluster,
            data_start_lba,
            sectors_per_cluster,
            total_clusters,
            cache_lba: u64::MAX,
            cache: vec![0u8; SECTOR],
        })
    }

    /// Detected FAT flavor (diagnostics).
    pub const fn kind(&self) -> FatKind {
        self.kind
    }

    fn read_sector(&mut self, lba: u64, out: &mut [u8]) -> Result<(), FatError> {
        read_sector_of(self.device, lba, out)
    }

    fn cluster_lba(&self, cluster: u32) -> u64 {
        self.data_start_lba + (cluster as u64 - 2) * self.sectors_per_cluster
    }

    fn is_data_cluster(&self, cluster: u32) -> bool {
        let reserved = match self.kind {
            FatKind::Fat12 => 0xff0,
            FatKind::Fat16 => 0xfff0,
            FatKind::Fat32 => 0x0fff_fff0,
        };
        cluster >= 2 && cluster < reserved && cluster - 2 < self.total_clusters
    }

    fn next_cluster(&mut self, cluster: u32) -> Result<Option<u32>, FatError> {
        let (fat_offset, entry_bytes): (u64, usize) = match self.kind {
            FatKind::Fat12 => ((cluster as u64 * 3) / 2, 2),
            FatKind::Fat16 => (cluster as u64 * 2, 2),
            FatKind::Fat32 => (cluster as u64 * 4, 4),
        };
        if !self.is_data_cluster(cluster) {
            return Err(FatError::BadClusterChain);
        }
        let sector = self.fat_start_lba + fat_offset / SECTOR as u64;
        let offset = (fat_offset % SECTOR as u64) as usize;
        // FAT12 entries straddling a sector boundary read both bytes from
        // two adjacent sectors; read the second lazily.
        if self.cache_lba != sector {
            read_sector_of(self.device, sector, &mut self.cache)?;
            self.cache_lba = sector;
        }
        let value: u64 = if offset + entry_bytes <= SECTOR {
            match entry_bytes {
                2 => u16::from_le_bytes([self.cache[offset], self.cache[offset + 1]]) as u64,
                _ => u32::from_le_bytes(self.cache[offset..offset + 4].try_into().unwrap()) as u64,
            }
        } else {
            let mut next = [0u8; SECTOR];
            self.read_sector(sector + 1, &mut next)?;
            match entry_bytes {
                2 => u16::from_le_bytes([self.cache[offset], next[0]]) as u64,
                _ => {
                    let mut bytes = [self.cache[offset], 0, 0, 0];
                    bytes[1..].copy_from_slice(&next[..3]);
                    u32::from_le_bytes(bytes) as u64
                }
            }
        };
        let next = match self.kind {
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
            if !self.is_data_cluster(cluster) || hops >= self.total_clusters {
                return Err(FatError::BadClusterChain);
            }
            f(self, self.cluster_lba(cluster), self.sectors_per_cluster)?;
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

    /// Parse a raw 32-byte directory entry slot.
    fn parse_entry(raw: &[u8]) -> Option<(bool, String, u32, u32)> {
        let first = raw[0];
        if first == DIR_END {
            return None;
        }
        if first == 0xE5 {
            return Some((true, String::new(), 0, 0)); // deleted: skip, continue
        }
        let attr = raw[11];
        if attr & ATTR_LFN == ATTR_LFN {
            return Some((true, String::new(), 0, 0)); // LFN slots consumed by caller
        }
        if attr & ATTR_VOLUME_ID == ATTR_VOLUME_ID {
            return Some((true, String::new(), 0, 0));
        }
        let is_dir = attr & ATTR_DIRECTORY != 0;
        // The FAT links to this directory and its parent are structural.
        // Never export them as packages or recurse into them.
        if is_dir && (&raw[..11] == b".          " || &raw[..11] == b"..         ") {
            return Some((true, String::new(), 0, 0));
        }
        let cluster_hi = u16::from_le_bytes([raw[20], raw[21]]) as u32;
        let cluster_lo = u16::from_le_bytes([raw[26], raw[27]]) as u32;
        let cluster = (cluster_hi << 16) | cluster_lo;
        let size = u32::from_le_bytes(raw[28..32].try_into().unwrap());
        // A short entry may be the only spelling of the name on disk.
        // DIR_NTRes records lowercase flags independently for the base
        // and extension. Preserve them on a case-sensitive destination.
        let mut stem = String::from_utf8_lossy(&raw[0..8]).trim_end().to_string();
        let mut ext = String::from_utf8_lossy(&raw[8..11]).trim_end().to_string();
        if raw[12] & 0x08 != 0 {
            stem.make_ascii_lowercase();
        }
        if raw[12] & 0x10 != 0 {
            ext.make_ascii_lowercase();
        }
        let name = if ext.is_empty() { stem } else { format!("{stem}.{ext}") };
        Some((false, name, size, cluster))
    }

    /// Decode a long-file-name from LFN slots (UTF-16 pieces).
    fn decode_lfn(slots: &[[u8; 32]]) -> String {
        // Slots arrive in reverse order; each carries 13 UTF-16 units.
        let mut units: Vec<u16> = Vec::new();
        for slot in slots.iter().rev() {
            let mut push = |bytes: &[u8]| {
                if bytes.len() == 2 {
                    units.push(u16::from_le_bytes([bytes[0], bytes[1]]));
                }
            };
            push(&slot[1..3]);
            push(&slot[3..5]);
            push(&slot[5..7]);
            push(&slot[7..9]);
            push(&slot[9..11]);
            push(&slot[14..16]);
            push(&slot[16..18]);
            push(&slot[18..20]);
            push(&slot[20..22]);
            push(&slot[22..24]);
            push(&slot[24..26]);
            push(&slot[28..30]);
            push(&slot[30..32]);
        }
        // Decode after collecting all slots. A surrogate pair can straddle
        // the thirteenth code unit and the following directory entry.
        let end = units.iter().position(|u| matches!(*u, 0 | 0xffff)).unwrap_or(units.len());
        String::from_utf16_lossy(&units[..end])
    }

    fn read_dir_sectors(
        &mut self, lba: u64, sectors: u64, visit: &mut impl FnMut(FatDirEntry), scan: &mut DirectoryScan,
    ) -> Result<(), FatError> {
        if scan.finished {
            return Ok(());
        }
        for index in 0..sectors {
            let mut sector = [0u8; SECTOR];
            self.read_sector(lba + index, &mut sector)?;
            let mut offset = 0;
            while offset + 32 <= SECTOR {
                let raw: [u8; 32] = sector[offset..offset + 32].try_into().unwrap();
                let Some((skip, name, size, cluster)) = Self::parse_entry(&raw) else {
                    scan.finished = true;
                    return Ok(()); // end-of-directory marker
                };
                if raw[11] & ATTR_LFN == ATTR_LFN {
                    if scan.lfn.len() == MAX_LFN_SLOTS {
                        scan.overflow = true;
                    } else if !scan.overflow {
                        scan.lfn.push(raw);
                    }
                } else if !skip {
                    let name = if scan.lfn.is_empty() || scan.overflow {
                        name
                    } else {
                        let decoded = Self::decode_lfn(&scan.lfn);
                        if decoded.is_empty() { name } else { decoded }
                    };
                    scan.lfn.clear();
                    scan.overflow = false;
                    visit(FatDirEntry {
                        name,
                        is_dir: raw[11] & ATTR_DIRECTORY != 0,
                        size,
                        first_cluster: cluster,
                    });
                } else {
                    scan.lfn.clear();
                    scan.overflow = false;
                }
                offset += 32;
            }
        }
        Ok(())
    }

    // Stream one directory so a lookup need only retain the matching entry.
    // None selects the root, whose location depends on the FAT flavor.
    fn visit_directory(
        &mut self, cluster: Option<u32>, mut visit: impl FnMut(FatDirEntry),
    ) -> Result<(), FatError> {
        let mut scan = DirectoryScan::default();
        if cluster.is_some() || self.kind == FatKind::Fat32 {
            self.for_each_cluster(cluster.unwrap_or(self.root_cluster), |volume, lba, sectors| {
                volume.read_dir_sectors(lba, sectors, &mut visit, &mut scan)
            })
        } else {
            let sectors = (self.root_entries * 32).div_ceil(SECTOR);
            self.read_dir_sectors(self.root_dir_lba, sectors as u64, &mut visit, &mut scan)
        }
    }

    /// List a directory by absolute path (`/`-separated; `/` is the root).
    pub fn list_dir(&mut self, path: &str) -> Result<Vec<FatDirEntry>, FatError> {
        let mut entries = Vec::new();
        self.visit_directory(None, |entry| entries.push(entry))?;
        for component in path.split('/').filter(|c| !c.is_empty()) {
            let target = component.to_ascii_lowercase();
            let Some(found) = entries
                .iter()
                .find(|entry| entry.name.to_ascii_lowercase() == target && entry.is_dir)
            else {
                return Err(FatError::NotFound);
            };
            let cluster = found.first_cluster;
            entries.clear();
            if cluster == 0 {
                return Ok(entries);
            }
            self.visit_directory(Some(cluster), |entry| entries.push(entry))?;
        }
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

    fn read_matching(
        &mut self,
        path: &str,
        expected: Option<&FatDirEntry>,
        mut observer: Option<&mut Observer<'_>>,
    ) -> Result<Vec<u8>, FatError> {
        let (parent, file_name) = match path.rsplit_once('/') {
            Some((parent, name)) if !name.is_empty() => (parent, name),
            _ => ("", path.trim_start_matches('/')),
        };
        let entries = self.list_dir(parent)?;
        let mut matches = entries
            .iter()
            .filter(|entry| entry.name.eq_ignore_ascii_case(file_name));
        let found = if let Some(expected) = expected {
            let found = matches.next().ok_or(FatError::NotFound)?;
            if found.is_dir || found != expected || matches.next().is_some() {
                return Err(FatError::NotFound);
            }
            found
        } else {
            matches.find(|entry| !entry.is_dir).ok_or(FatError::NotFound)?
        };

        let cluster_bytes = self.sectors_per_cluster as usize * SECTOR;
        let size = found.size as usize;
        if size == 0 { return Ok(Vec::new()); }
        let mut remaining = size.div_ceil(cluster_bytes);
        if remaining > self.total_clusters as usize {
            return Err(FatError::BadClusterChain);
        }

        // Read a maximal run of consecutive clusters directly into the
        // destination. Even the final partial sector uses initialized bytes.
        let batch = if observer.is_some() {
            self.device.preferred_read_sectors().clamp(1, 512) * SECTOR
        } else {
            64 * 1024
        };
        let max_run = (batch / cluster_bytes).max(1);
        let padded = size.checked_next_multiple_of(SECTOR).ok_or(FatError::Io)?;
        let mut out = Vec::new();
        out.try_reserve_exact(padded).map_err(|_| FatError::Io)?;
        let mut observed = 0;
        let mut cursor = 0;
        let mut cluster = found.first_cluster;
        while remaining > 0 {
            if cluster < 2 || cluster - 2 >= self.total_clusters {
                return Err(FatError::BadClusterChain);
            }
            let first = cluster;
            let mut count = 1;
            while count < remaining {
                let next = self.next_cluster(cluster)?.ok_or(FatError::BadClusterChain)?;
                if next < 2 || next - 2 >= self.total_clusters {
                    return Err(FatError::BadClusterChain);
                }
                cluster = next;
                if count == max_run || next != first + count as u32 { break; }
                count += 1;
            }
            let end = cursor + (count * cluster_bytes).min(padded - cursor);
            let lba = u32::try_from(self.cluster_lba(first)).map_err(|_| FatError::BadClusterChain)?;
            // Initialize only the next destination. A driver can finish
            // hashing the *previous* prefix while this one is in flight.
            out.resize(end, 0);
            if let Some(visit) = &mut observer {
                let (prefix, target) = out.split_at_mut(cursor);
                let mut pending = (observed < cursor).then_some(&prefix[observed..]);
                let ok = self.device.read_sectors_with_work(lba, target, &mut || {
                    if let Some(bytes) = pending.take() {
                        visit(bytes, true);
                    }
                });
                if !ok {
                    return Err(FatError::Io);
                }
                if let Some(bytes) = pending {
                    visit(bytes, false);
                }
                observed = cursor;
            } else if !self.device.read_sectors(lba, &mut out[cursor..]) {
                return Err(FatError::Io);
            }
            cursor = end;
            remaining -= count;
        }
        out.truncate(size);
        if let Some(visit) = observer {
            visit(&out[observed..], false);
        }
        Ok(out)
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
        assert_eq!(FatVolume::parse_entry(&raw).unwrap().1, "codex");
        raw[..11].copy_from_slice(b"TOOL    EXE");
        for (case, expected) in [(0, "TOOL.EXE"), (8, "tool.EXE"), (16, "TOOL.exe"),
                                 (24, "tool.exe"), (0xe7, "TOOL.EXE")] {
            raw[12] = case;
            assert_eq!(FatVolume::parse_entry(&raw).unwrap().1, expected);
        }
        raw[..11].copy_from_slice(b"PKG        ");
        raw[11] = ATTR_DIRECTORY;
        raw[12] = 8;
        assert_eq!(FatVolume::parse_entry(&raw).unwrap().1, "pkg");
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
        assert_eq!(FatVolume::decode_lfn(&slots), name);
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
