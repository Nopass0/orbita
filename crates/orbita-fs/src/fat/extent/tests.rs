//! An extent may only touch metadata. The test device has no payload
//! sectors, so even a speculative read of a single application byte fails.
use super::{FAT_BATCH_SECTORS, FatError, FatVolume, SECTOR};
use crate::diskfs::SectorDevice;
use alloc::vec::Vec;

const LEN: u32 = 2 * SECTOR as u32 + 17;
const NAME: &str = "/pkg/boot.orb";

struct Medium {
    wide: bool,
    start: u32,
    length: u32,
    links: [u32; 3],
    table_reads: usize,
    fail_table: bool,
}

impl Medium {
    fn new(wide: bool) -> Self {
        // Put two entries in the second FAT sector to exercise the cached walk.
        let start = if wide { 127 } else { 255 };
        Self {
            wide,
            start,
            length: LEN,
            links: [start + 1, start + 2, u32::MAX],
            table_reads: 0,
            fail_table: false,
        }
    }

    fn width(&self) -> usize {
        if self.wide { 4 } else { 2 }
    }

    fn root(&self) -> u32 {
        if self.wide { 513 } else { 257 }
    }

    fn data(&self) -> u32 {
        self.root() + u32::from(!self.wide)
    }

    fn boot(&self, out: &mut [u8]) {
        out[11..13].copy_from_slice(&512u16.to_le_bytes());
        out[13] = 1;
        out[14] = 1;
        out[16] = 1;
        if self.wide {
            out[32..36].copy_from_slice(&(513u32 + 65530).to_le_bytes());
            out[36..40].copy_from_slice(&512u32.to_le_bytes());
            out[44] = 2;
        } else {
            out[17] = 16;
            out[19..21].copy_from_slice(&(self.data() as u16 + 48000).to_le_bytes());
            out[22..24].copy_from_slice(&256u16.to_le_bytes());
        }
        out[510..].copy_from_slice(&[0x55, 0xaa]);
    }

    fn entry(&self, out: &mut [u8], lba: u32, cluster: u32, value: u32) {
        let offset = cluster as usize * self.width();
        if offset / SECTOR + 1 == lba as usize {
            let at = offset % SECTOR;
            out[at..at + self.width()].copy_from_slice(&value.to_le_bytes()[..self.width()]);
        }
    }

    fn lookup(&mut self, path: &str, len: u64) -> Result<(u64, u64), FatError> {
        FatVolume::mount(self)?.contiguous_extent(path, len)
    }
}

impl SectorDevice for Medium {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
        out.fill(0);
        if lba == 0 {
            self.boot(out);
        } else if lba == self.root() {
            out[..11].copy_from_slice(b"PKG        ");
            out[11] = 0x10;
            out[26] = 3;
        } else if lba == self.data() + 1 {
            out[..11].copy_from_slice(b"BOOT    ORB");
            out[11] = 0x20;
            out[20..22].copy_from_slice(&((self.start >> 16) as u16).to_le_bytes());
            out[26..28].copy_from_slice(&(self.start as u16).to_le_bytes());
            out[28..32].copy_from_slice(&self.length.to_le_bytes());
        } else if (1..=2).contains(&lba) {
            self.table_reads += 1;
            if lba == 2 && self.fail_table {
                return false;
            }
            self.entry(out, lba, 2, u32::MAX);
            self.entry(out, lba, 3, u32::MAX);
            for (i, &next) in self.links.iter().enumerate() {
                self.entry(out, lba, self.start + i as u32, next);
            }
        } else {
            panic!("lookup read a data sector at LBA {lba}");
        }
        true
    }

    fn write_sector(&mut self, _: u32, _: &[u8; SECTOR]) -> bool {
        panic!("extent lookup modified the volume")
    }
}

#[test]
fn metadata_lookup_crosses_fat_sectors_and_excludes_padding() {
    for wide in [false, true] {
        let mut disk = Medium::new(wide);
        let sector = disk.data() + disk.start - 2;
        assert_eq!(
            disk.lookup("/PkG/BoOt.OrB", LEN.into()),
            Ok((sector.into(), LEN.into()))
        );
        assert_eq!(disk.table_reads, 2);
    }
}

#[test]
fn require_exact_path_kind_and_length_before_delivery() {
    for wide in [false, true] {
        let mut disk = Medium::new(wide);
        for bad in ["/", "", "/pkg", "/pkg/missing.orb", "/pkg/boot.orb/", "/boot.orb"] {
            assert_eq!(disk.lookup(bad, LEN.into()), Err(FatError::NotFound));
        }
        for bad in [0, u64::from(LEN - 1), u64::from(LEN + 1), u64::MAX] {
            assert_eq!(disk.lookup(NAME, bad), Err(FatError::BadClusterChain));
        }
    }
}

#[test]
fn reject_early_end_fragments_loops_and_trailing_links() {
    for wide in [false, true] {
        for (index, link) in [(0, 0), (0, 1), (0, u32::MAX), (1, 37), (1, 3), (2, 4)] {
            let mut disk = Medium::new(wide);
            disk.links[index] = link;
            assert_eq!(disk.lookup(NAME, LEN.into()), Err(FatError::BadClusterChain));
        }
    }
}

#[test]
fn exact_cluster_boundary_is_not_rounded_up_twice() {
    for wide in [false, true] {
        let mut disk = Medium::new(wide);
        disk.length = SECTOR as u32;
        disk.links[0] = u32::MAX;
        let lba = u64::from(disk.data() + disk.start - 2);
        assert_eq!(disk.lookup(NAME, SECTOR as u64), Ok((lba, SECTOR as u64)));
        assert_eq!(disk.table_reads, 1);
    }
}

#[test]
fn reject_io_failure_and_extent_outside_partition() {
    for wide in [false, true] {
        let mut disk = Medium::new(wide);
        disk.fail_table = true;
        assert!(disk.lookup(NAME, LEN.into()).is_err());
        assert_eq!(disk.table_reads, 2);
        for start in [0, 1, if wide { 65531 } else { 48001 }] {
            let mut disk = Medium::new(wide);
            disk.start = start;
            assert_eq!(disk.lookup(NAME, LEN.into()), Err(FatError::BadClusterChain));
        }
    }
}

// Keep the directory fixture, but supply a long chain crossing a full
// batch and a short tail. No data sector can be read by either method.
struct Runs {
    disk: Medium,
    last: u32,
    reads: Vec<(u32, u32)>,
    fail_at: Option<u32>,
    broken_link: Option<(u32, u32)>,
}

impl Runs {
    fn new(wide: bool) -> Self {
        let mut disk = Medium::new(wide);
        let per_sector = (SECTOR / disk.width()) as u32;
        disk.start = 2 * per_sector - 3;
        let last = (FAT_BATCH_SECTORS + 4) * per_sector + 1;
        disk.length = (last - disk.start) * SECTOR as u32 + 17;
        Self { disk, last, reads: Vec::new(), fail_at: None, broken_link: None }
    }

    fn lookup(&mut self) -> Result<(u64, u64), FatError> {
        let len = u64::from(self.disk.length);
        FatVolume::mount(self)?.contiguous_extent(NAME, len)
    }
}

impl SectorDevice for Runs {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
        assert!(lba <= 1 || lba == self.disk.root() || lba == self.disk.data() + 1);
        self.disk.read_sector(lba, out)
    }

    fn read_sectors(&mut self, lba: u32, out: &mut [u8]) -> bool {
        let width = self.disk.width();
        let per_sector = (SECTOR / width) as u32;
        let count = (out.len() / SECTOR) as u32;
        assert!(out.len().is_multiple_of(SECTOR));
        assert!((1..=FAT_BATCH_SECTORS).contains(&count));
        assert!(lba >= 2 && lba + count - 1 <= 1 + self.last / per_sector);
        self.reads.push((lba, count));
        for (index, sector) in out.as_chunks_mut::<SECTOR>().0.iter_mut().enumerate() {
            let at = lba + index as u32;
            if self.fail_at == Some(at) {
                return false;
            }
            for (slot, word) in sector.chunks_exact_mut(width).enumerate() {
                let cluster = (at - 1) * per_sector + slot as u32;
                let mut next = if cluster < self.disk.start || cluster > self.last {
                    0
                } else if cluster == self.last {
                    0x0fff_fff8
                } else {
                    cluster + 1
                };
                if let Some((bad, value)) = self.broken_link && bad == cluster {
                    next = value;
                }
                // The high nibble of FAT32 entries is reserved.
                word.copy_from_slice(&(next | 0xa000_0000).to_le_bytes()[..width]);
            }
        }
        true
    }

    fn write_sector(&mut self, _: u32, _: &[u8; SECTOR]) -> bool {
        panic!("extent lookup modified the volume")
    }
}

#[test]
fn batched_chain_only_reads_covering_sectors_and_checks_partial_edges() {
    for wide in [false, true] {
        let mut media = Runs::new(wide);
        let first = media.disk.data() + media.disk.start - 2;
        let len = u64::from(media.disk.length);
        assert_eq!(media.lookup(), Ok((first.into(), len)));
        assert_eq!(media.reads, [(2, FAT_BATCH_SECTORS), (2 + FAT_BATCH_SECTORS, 4)]);
    }
}

#[test]
fn long_extents_stay_inside_the_normal_dma_window_without_overreading() {
    for wide in [false, true] {
        let mut media = Runs::new(wide);
        let per_sector = (SECTOR / media.disk.width()) as u32;
        media.last = 170 * per_sector + 1;
        media.disk.length = (media.last - media.disk.start) * SECTOR as u32 + 17;
        let first = media.disk.data() + media.disk.start - 2;
        assert_eq!(media.lookup(), Ok((first.into(), media.disk.length.into())));
        assert_eq!(media.reads, [(2, 128), (130, 42)]);
    }
}

#[test]
fn failed_batch_never_publishes_a_partial_chain_or_retries_the_transfer() {
    for wide in [false, true] {
        let mut media = Runs::new(wide);
        media.fail_at = Some(FAT_BATCH_SECTORS + 3);
        assert_eq!(media.lookup(), Err(FatError::Io));
        assert_eq!(media.reads, [(2, FAT_BATCH_SECTORS), (2 + FAT_BATCH_SECTORS, 4)]);
    }
}

#[test]
fn batched_chain_rejects_bad_links_on_both_sides_of_the_seam_and_at_eof() {
    for wide in [false, true] {
        let mut media = Runs::new(wide);
        let seam = (1 + FAT_BATCH_SECTORS) * (SECTOR / media.disk.width()) as u32;
        for link in [
            (media.disk.start, 0),
            (seam - 1, u32::MAX),
            (seam, media.disk.start),
            (seam + 1, seam + 3),
            (media.last, media.last + 1),
        ] {
            media.broken_link = Some(link);
            assert_eq!(media.lookup(), Err(FatError::BadClusterChain));
        }
    }
}
