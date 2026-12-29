//! Both FAT copies, the root, its child and the file use clusters above
//! 65535. Metadata admission is not allowed to touch any payload sector.
use super::*;
use alloc::vec;

const FAT: u32 = 1024;
const DATA: u32 = 32 + 2 * FAT;
const ROOT: u32 = 65_540;
const DIR: u32 = 65_539;
const FILE: u32 = 70_000;
const TAIL: u32 = 120_000;
const LEN: usize = 2 * SECTOR + 13;
const EOC: u32 = 0xffff_ffff;
const PATH: &str = "/apps/test.bin";

struct Disk {
    boot: [u8; SECTOR],
    links: Vec<u32>,
    split: bool,
    data: bool,
    requests: usize,
}

fn listing(out: &mut [u8; SECTOR], name: &[u8; 11], cluster: u32, size: usize) {
    out[..11].copy_from_slice(name);
    out[11] = if size == 0 { 16 } else { 32 };
    out[20..22].copy_from_slice(&((cluster >> 16) as u16).to_le_bytes());
    out[26..28].copy_from_slice(&(cluster as u16).to_le_bytes());
    out[28..32].copy_from_slice(&(size as u32).to_le_bytes());
}

impl Disk {
    fn new() -> Self {
        let mut boot = [0; SECTOR];
        boot[11..13].copy_from_slice(&512u16.to_le_bytes());
        boot[13] = 1;
        boot[14] = 32;
        boot[16] = 2;
        boot[32..36].copy_from_slice(&(DATA + 128 * FAT - 2).to_le_bytes());
        boot[36..40].copy_from_slice(&FAT.to_le_bytes());
        boot[44..48].copy_from_slice(&ROOT.to_le_bytes());
        boot[510..].copy_from_slice(&[0x55, 0xaa]);
        let mut links = vec![0; (128 * FAT) as usize];
        for (cluster, next) in [(ROOT, EOC), (DIR, EOC), (FILE, 0xf000_0000 | (FILE + 1)),
            (FILE + 1, TAIL), (TAIL, 0x0fff_fff8), (50, 0x0fff_fff7)] {
            links[cluster as usize] = next;
        }
        Self { boot, links, split: false, data: false, requests: 0 }
    }

    fn open(&mut self) -> Result<FatFileMap, FatError> {
        FatVolume::mount(self)?.map_file(PATH, &FatDirEntry {
            name: "TEST.BIN".into(), is_dir: false, first_cluster: FILE, size: LEN as u32,
        })
    }
}

impl SectorDevice for Disk {
    fn read_sector(&mut self, at: u32, out: &mut [u8; SECTOR]) -> bool {
        self.requests += 1;
        out.fill(0);
        if self.data {
            let value = match at + 2 - DATA {
                FILE => 1,
                n if n == FILE + 1 => 2,
                TAIL => 3,
                _ => panic!("unexpected payload sector"),
            };
            out.fill(value);
        } else if at == 0 {
            *out = self.boot;
        } else if (32..DATA).contains(&at) {
            let start = ((at - 32) % FAT * 128) as usize;
            for (i, word) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                *word = self.links[start + i].to_le_bytes();
            }
            if self.split && at == DATA - 1 { out[7] ^= 1; }
        } else {
            match at + 2 - DATA {
                ROOT => listing(out, b"APPS       ", DIR, 0),
                DIR => listing(out, b"TEST    BIN", FILE, LEN),
                _ => panic!("payload read during admission"),
            }
        }
        true
    }

    fn write_sector(&mut self, _: u32, _: &[u8; SECTOR]) -> bool { panic!("write") }
}

#[test]
fn high_clusters_and_fragmented_tail_are_read_in_order() {
    let mut disk = Disk::new();
    let map = disk.open().unwrap();
    assert_eq!((map.extents(), map.len()), (2, LEN));
    disk.data = true;
    let mut out = [0; 16];
    assert_eq!(map.read_at(&mut disk, LEN - out.len(), &mut out), Ok(16));
    assert_eq!(&out[..3], &[2; 3]);
    assert_eq!(&out[3..], &[3; 13]);
    let mut out = [0; 2];
    assert_eq!(map.read_at(&mut disk, 511, &mut out), Ok(2));
    assert_eq!(out, [1, 2]);
}

#[test]
fn reject_root_overlap_cycles_orphans_reserved_links_and_stale_copies() {
    for (from, next) in [
        (ROOT, DIR), (ROOT, FILE), (ROOT, ROOT), (DIR, FILE + 1), (DIR, ROOT),
        (TAIL, FILE), (FILE, 0x0fff_fff7), (FILE + 1, 0x0fff_fff0), (FILE, 251_111),
        (TAIL, 0), (FILE, EOC), (10, FILE), (10, EOC),
    ] {
        let mut disk = Disk::new();
        disk.links[from as usize] = next;
        assert!(matches!(disk.open(), Err(Bad)));
    }
    let mut disk = Disk::new();
    disk.split = true;
    assert!(matches!(disk.open(), Err(Bad)));
}

#[test]
fn unsupported_layouts_fail_before_allocating_or_reading_the_tables() {
    for case in 0..4 {
        let mut disk = Disk::new();
        match case {
            0 => disk.boot[40] = 0x81,
            1 => disk.boot[42] = 1,
            2 => disk.boot[17] = 16,
            _ => {
                disk.boot[32..36].copy_from_slice(&5_000_000u32.to_le_bytes());
                disk.boot[36..40].copy_from_slice(&40_000u32.to_le_bytes());
            }
        }
        assert!(matches!(disk.open(), Err(UnsupportedGeometry)));
        assert_eq!(disk.requests, 1);
    }
}

#[test]
fn high_root_link_uses_the_verified_table_sector_even_after_its_chain_is_claimed() {
    let mut disk = Disk::new();
    disk.open().unwrap();
    // Mount, both complete FAT copies, one sector in each directory.
    assert_eq!(disk.requests, 1 + 2 * FAT as usize + 2);
}
