//! Disk contract shared by the UEFI installer and the installed kernel.
//!
//! Only the exact two-partition layout produced by this installer can
//! authorize an installed boot. No partition is guessed or repaired.
//! Sizes are in 512-byte logical sectors unless explicitly labelled MiB.
mod path;
pub use path::{Origin, Sata};

use crate::{diskfs::SectorDevice, portable::crc32};
use alloc::{vec, vec::Vec};

/// Sectors per MiB. The supported media have 512-byte logical sectors.
pub const MIB: u32 = 2048;
/// Space for the firmware and its replacement on the system partition.
pub const ESP_MIB: u32 = 96;
/// First sector of the writable data volume.
pub const DATA_START: u32 = (1 + ESP_MIB) * MIB;
/// Smallest selectable OrbitaFS volume.
pub const MIN_DATA_MIB: u32 = 32;
/// Keep the allocation bitmap within a bounded size on this release.
pub const MAX_DATA_MIB: u32 = 32 * 1024;
/// Reserved trailing sectors for the mirror table and its header.
const TAIL: u32 = 33;
const ENTRIES: usize = 128 * 128;
const ESP_TYPE: [u8; 16] = [
    0x28, 0x73, 0x2a, 0xc1, 0x1f, 0xf8, 0xd2, 0x11, 0xba, 0x4b, 0x00, 0xa0, 0xc9, 0x3e, 0xc9, 0x3b,
];
// OrbitaFS data (disk byte order), distinct from Windows Basic Data.
const ORBITA_TYPE: [u8; 16] = [
    0x52, 0x4f, 0x53, 0x46, 0x41, 0x54, 0x02, 0x49, 0x89, 0x5c, 0xe2, 0xb5, 0x60, 0x89, 0x0e, 0x19,
];

/// A bounded contiguous region of a physical disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Extent {
    first: u32,
    count: u32,
}

impl Extent {
    /// First physical LBA.
    pub fn first(self) -> u32 {
        self.first
    }
    /// Number of 512-byte sectors in the region.
    pub fn sectors(self) -> u32 {
        self.count
    }
    /// Translate an entire transfer before doing I/O. Partial and
    /// out-of-bounds requests are rejected even if their prefix fits.
    pub fn translate(self, relative: u32, bytes: usize) -> Option<u32> {
        if !bytes.is_multiple_of(512) || bytes == 0 {
            return None;
        }
        let size = u32::try_from(bytes / 512).ok()?;
        if relative.checked_add(size)? > self.count {
            return None;
        }
        self.first.checked_add(relative)
    }
    /// Expose only this partition to filesystem code.
    pub fn view<D: SectorDevice>(self, disk: &mut D) -> Slice<'_, D> {
        Slice { area: self, disk }
    }
}

/// Sector interface bounded to the selected partition.
pub struct Slice<'a, D> {
    area: Extent,
    disk: &'a mut D,
}

impl<D: SectorDevice> SectorDevice for Slice<'_, D> {
    fn read_sector(&mut self, lba: u32, dst: &mut [u8; 512]) -> bool {
        self.area
            .translate(lba, 512)
            .is_some_and(|at| self.disk.read_sector(at, dst))
    }
    fn write_sector(&mut self, lba: u32, data: &[u8; 512]) -> bool {
        self.area
            .translate(lba, 512)
            .is_some_and(|at| self.disk.write_sector(at, data))
    }
    fn read_sectors(&mut self, lba: u32, dst: &mut [u8]) -> bool {
        self.area
            .translate(lba, dst.len())
            .is_some_and(|at| self.disk.read_sectors(at, dst))
    }
    fn write_sectors(&mut self, lba: u32, data: &[u8]) -> bool {
        self.area
            .translate(lba, data.len())
            .is_some_and(|at| self.disk.write_sectors(at, data))
    }
}

/// A disk layout with one FAT32 ESP and, for installed systems, a separate
/// bounded OrbitaFS volume. Unassigned space is deliberately left unclaimed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    sectors: u32,
    disk_guid: [u8; 16],
    esp: Extent,
    data: Option<Extent>,
}

impl Layout {
    /// Largest whole-MiB data volume that fits alongside the ESP and GPT.
    pub fn max_data_mib(sectors: u32) -> u32 {
        (sectors.saturating_sub(DATA_START + TAIL) / MIB).min(MAX_DATA_MIB)
    }

    /// Build an installation plan. Supply a fresh nonzero GUID in disk byte order.
    pub fn system(sectors: u32, disk_guid: [u8; 16], data_mib: u32) -> Option<Self> {
        if !valid_id(disk_guid) || !(MIN_DATA_MIB..=Self::max_data_mib(sectors)).contains(&data_mib)
        {
            return None;
        }
        Some(Self {
            sectors,
            disk_guid,
            esp: Extent {
                first: MIB,
                count: ESP_MIB * MIB,
            },
            data: Some(Extent {
                first: DATA_START,
                count: data_mib * MIB,
            }),
        })
    }

    /// Setup media have only a FAT32 ESP with space for two independent
    /// EFI payloads. This profile cannot be mounted as an installed system.
    pub fn setup(disk_guid: [u8; 16]) -> Option<Self> {
        valid_id(disk_guid).then_some(Self {
            sectors: 162 * MIB,
            disk_guid,
            esp: Extent {
                first: MIB,
                count: 160 * MIB,
            },
            data: None,
        })
    }

    /// Physical capacity used when locating the backup table.
    pub fn sectors(self) -> u32 {
        self.sectors
    }
    /// Firmware partition.
    pub fn esp(self) -> Extent {
        self.esp
    }
    /// Writable partition. Never present on a setup image.
    pub fn data(self) -> Option<Extent> {
        self.data
    }
    /// Unique partition signature used by UEFI's HD device path node.
    pub fn esp_guid(self) -> [u8; 16] {
        self.partition_id(1)
    }
    fn partition_id(self, number: u8) -> [u8; 16] {
        let mut id = self.disk_guid;
        id[15] ^= number;
        id
    }

    fn entries(self) -> Vec<u8> {
        let mut slots = vec![0; ENTRIES];
        let mut create = |i: usize, ty: [u8; 16], area: Extent, name: &str| {
            let e = &mut slots[i * 128..(i + 1) * 128];
            e[..16].copy_from_slice(&ty);
            e[16..32].copy_from_slice(&self.partition_id((i + 1) as u8));
            put64(e, 32, area.first);
            put64(e, 40, area.first + area.count - 1);
            for (out, c) in e[56..].as_chunks_mut::<2>().0.iter_mut().zip(name.encode_utf16()) {
                out.copy_from_slice(&c.to_le_bytes());
            }
        };
        create(0, ESP_TYPE, self.esp, "Orbita EFI");
        if let Some(data) = self.data {
            create(1, ORBITA_TYPE, data, "Orbita Data");
        }
        slots
    }

    fn header(self, backup: bool, entries_crc: u32) -> [u8; 512] {
        let mut h = [0; 512];
        let last = self.sectors - 1;
        h[..8].copy_from_slice(b"EFI PART");
        put32(&mut h, 8, 0x0001_0000);
        put32(&mut h, 12, 92);
        put64(&mut h, 24, if backup { last } else { 1 });
        put64(&mut h, 32, if backup { 1 } else { last });
        put64(&mut h, 40, 34);
        put64(&mut h, 48, self.sectors - 34);
        h[56..72].copy_from_slice(&self.disk_guid);
        put64(&mut h, 72, if backup { self.sectors - TAIL } else { 2 });
        put32(&mut h, 80, 128);
        put32(&mut h, 84, 128);
        put32(&mut h, 88, entries_crc);
        let crc = crc32(&h[..92]);
        put32(&mut h, 16, crc);
        h
    }

    fn protective(self) -> [u8; 512] {
        let mut mbr = [0; 512];
        mbr[446..454].copy_from_slice(&[0, 0, 2, 0, 0xee, 0xff, 0xff, 0xff]);
        put32(&mut mbr, 454, 1);
        put32(&mut mbr, 458, self.sectors - 1);
        mbr[510..].copy_from_slice(&[0x55, 0xaa]);
        mbr
    }

    /// Visit the exact metadata extents in publication order, backup
    /// first, primary header and protective MBR last. Stop on the first error.
    pub fn metadata<E>(self, mut visit: impl FnMut(u32, &[u8]) -> Result<(), E>) -> Result<(), E> {
        let slots = self.entries();
        let crc = crc32(&slots);
        visit(self.sectors - TAIL, &slots)?;
        visit(self.sectors - 1, &self.header(true, crc))?;
        visit(2, &slots)?;
        visit(1, &self.header(false, crc))?;
        visit(0, &self.protective())
    }

    /// Check both tables, both CRCs, protective MBR, partition IDs, alignment,
    /// names and all reserved bytes by exact canonical re-encoding.
    pub fn matches<D: SectorDevice>(self, disk: &mut D) -> bool {
        let mut scratch = vec![0; ENTRIES];
        self.metadata(|at, expected| {
            let got = &mut scratch[..expected.len()];
            (disk.read_sectors(at, got) && got == expected)
                .then_some(())
                .ok_or(())
        })
        .is_ok()
    }

    /// Discover only the data partition belonging to the actual UEFI boot
    /// partition. A missing or damaged mirror never causes a repair or write.
    pub fn installed<D: SectorDevice>(
        disk: &mut D,
        sectors: u64,
        esp_guid: [u8; 16],
    ) -> Option<Self> {
        let sectors = u32::try_from(sectors).ok()?;
        if Self::max_data_mib(sectors) < MIN_DATA_MIB {
            return None;
        }
        let mut h = [0; 512];
        let mut entries = [0; 512];
        if !disk.read_sector(1, &mut h)
            || &h[..8] != b"EFI PART"
            || !disk.read_sector(2, &mut entries)
        {
            return None;
        }
        let id = h[56..72].try_into().ok()?;
        let end = u32::try_from(u64::from_le_bytes(entries[168..176].try_into().ok()?)).ok()?;
        let blocks = end.checked_add(1)?.checked_sub(DATA_START)?;
        let plan = Self::system(sectors, id, blocks / MIB)?;
        (plan.esp_guid() == esp_guid && plan.matches(disk)).then_some(plan)
    }
}

fn valid_id(id: [u8; 16]) -> bool {
    // Require the UUIDv4 version and variant in mixed-endian GPT form.
    id[7] >> 4 == 4 && id[8] >> 6 == 2
}
fn put32(b: &mut [u8], at: usize, n: u32) {
    b[at..at + 4].copy_from_slice(&n.to_le_bytes());
}
fn put64(b: &mut [u8], at: usize, n: u32) {
    b[at..at + 8].copy_from_slice(&u64::from(n).to_le_bytes());
}

#[cfg(test)]
mod tests;
