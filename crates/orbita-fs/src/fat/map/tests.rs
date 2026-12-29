//! Synthetic FAT16 metadata only. The device refuses any file-body read
//! during admission and all metadata I/O once the run map is in use.
use super::*;
use alloc::vec;

const FAT: usize = 168;
const ROOT: usize = 1 + FAT * 2;
const DATA: usize = ROOT + 1;
const SPC: usize = 16;
const CLUSTER: usize = SPC * SECTOR;
const NAME: &str = "/programs/Desktop";
const CHAIN: [u16; 5] = [255, 256, 121, 91, 92];
const LEN: usize = 4 * CLUSTER + 733;

struct Disk {
    metadata: Vec<[u8; SECTOR]>,
    reading: bool,
    reads: Vec<(u32, usize)>,
    fail: Option<u32>,
    preferred: usize,
}

fn entry(dir: &mut [u8], name: &[u8; 11], cluster: u16, len: usize, directory: bool) {
    dir[..11].copy_from_slice(name);
    dir[11] = if directory { 16 } else { 32 };
    dir[26..28].copy_from_slice(&cluster.to_le_bytes());
    dir[28..32].copy_from_slice(&(len as u32).to_le_bytes());
}

fn lba(cluster: u16) -> u32 {
    (DATA + (cluster as usize - 2) * SPC) as u32
}

fn value(sector: u32, at: usize) -> u8 {
    ((sector as usize * 17 + at) % 251) as u8
}

fn expected(chain: &[u16], len: usize) -> FatDirEntry {
    FatDirEntry { name: "DESKTOP".into(), is_dir: false, size: len as u32, first_cluster: u32::from(chain[0]) }
}

impl Disk {
    fn new(chain: &[u16], len: usize) -> Self {
        let mut disk = Self {
            metadata: vec![[0; SECTOR]; DATA + 2 * SPC],
            reading: false,
            reads: Vec::new(),
            fail: None,
            preferred: 128,
        };
        let boot = &mut disk.metadata[0];
        boot[11..13].copy_from_slice(&512u16.to_le_bytes());
        boot[13] = SPC as u8;
        boot[14] = 1;
        boot[16] = 2;
        boot[17] = 16;
        boot[22..24].copy_from_slice(&(FAT as u16).to_le_bytes());
        boot[32..36].copy_from_slice(&688128u32.to_le_bytes());
        boot[510..].copy_from_slice(&[0x55, 0xaa]);
        entry(&mut disk.metadata[ROOT], b"PROGRAMS   ", 2, 0, true);
        entry(&mut disk.metadata[ROOT][32..], b"SYSTEM     ", 3, 0, true);
        entry(&mut disk.metadata[DATA], b"DESKTOP    ", chain[0], len, false);
        entry(&mut disk.metadata[DATA + SPC], b"DESKTOP TAR", 40000, 318, false);
        for c in [2, 3, 40000] {
            disk.link(c, 0xffff);
        }
        for (index, &cluster) in chain.iter().enumerate() {
            disk.link(cluster, chain.get(index + 1).copied().unwrap_or(0xfff8));
        }
        disk
    }

    fn link(&mut self, from: u16, to: u16) {
        let at = from as usize * 2;
        for table in [1, 1 + FAT] {
            self.metadata[table + at / SECTOR][at % SECTOR..at % SECTOR + 2]
                .copy_from_slice(&to.to_le_bytes());
        }
    }

    fn open(&mut self) -> Result<FatFileMap, FatError> {
        FatVolume::mount(self)?.map_file(NAME, &expected(&CHAIN, LEN))
    }
}

impl SectorDevice for Disk {
    fn read_sector(&mut self, sector: u32, buf: &mut [u8; SECTOR]) -> bool {
        self.read_sectors(sector, buf)
    }

    fn read_sectors(&mut self, first: u32, buf: &mut [u8]) -> bool {
        assert!(buf.len().is_multiple_of(SECTOR) && buf.len() <= BATCH * SECTOR);
        self.reads.push((first, buf.len()));
        for (i, dst) in buf.as_chunks_mut::<SECTOR>().0.iter_mut().enumerate() {
            let sector = first + i as u32;
            if self.fail == Some(sector) {
                return false;
            }
            if self.reading {
                assert!(sector as usize >= self.metadata.len());
                for (index, b) in dst.iter_mut().enumerate() {
                    *b = value(sector, index);
                }
            } else {
                dst.copy_from_slice(&self.metadata[sector as usize]);
            }
        }
        true
    }

    fn preferred_read_sectors(&self) -> usize {
        self.preferred
    }

    fn write_sector(&mut self, _: u32, _: &[u8; SECTOR]) -> bool {
        panic!("map changed the medium")
    }
}

#[test]
fn fragmented_ranges_are_exact_even_at_unaligned_edges_and_reverse_links() {
    fn transferable<T: Send + Sync>() {}
    transferable::<FatFileMap>();
    let mut disk = Disk::new(&CHAIN, LEN);
    let map = disk.open().unwrap();
    assert_eq!((map.len(), map.is_empty(), map.extents()), (LEN, false, 3));
    disk.reading = true;
    disk.reads.clear();
    for (offset, n) in [
        (0, 0), (0, 1), (17, 1), (511, 2), (512, 512), (LEN, 0), (LEN - 1, 1),
        (2 * CLUSTER - 15, CLUSTER + 33), (3 * CLUSTER, CLUSTER + 733), (0, LEN),
    ] {
        disk.reads.clear();
        let mut out = vec![0; n];
        assert_eq!(map.read_at(&mut disk, offset, &mut out), Ok(n));
        for (i, &byte) in out.iter().enumerate() {
            let at = offset + i;
            let sector = lba(CHAIN[at / CLUSTER]) + ((at % CLUSTER) / SECTOR) as u32;
            assert_eq!(byte, value(sector, at % SECTOR));
        }
        if n == 0 {
            assert!(disk.reads.is_empty());
        } else {
            let sectors = ((offset % SECTOR) + n).div_ceil(SECTOR);
            assert_eq!(disk.reads.iter().map(|p| p.1).sum::<usize>(), sectors * SECTOR);
        }
    }
}

#[test]
fn no_access_beyond_eof_or_after_a_failed_transport_batch() {
    let mut disk = Disk::new(&CHAIN, LEN);
    let map = disk.open().unwrap();
    disk.reading = true;
    disk.reads.clear();
    let mut buf = [7; 9];
    for at in [LEN - 8, LEN, LEN + 1, usize::MAX] {
        assert_eq!(map.read_at(&mut disk, at, &mut buf), Err(Bad));
    }
    assert_eq!(map.read_at(&mut disk, LEN + 1, &mut []), Err(Bad));
    assert!(disk.reads.is_empty());
    assert_eq!(buf, [7; 9]);
    disk.fail = Some(lba(121));
    assert_eq!(map.read_at(&mut disk, 0, &mut vec![0; LEN]), Err(Io));
    assert_eq!(disk.reads, [(lba(255), CLUSTER * 2), (lba(121), CLUSTER)]);
    assert_eq!(map.read_at(&mut disk, CLUSTER * 2 + 1, &mut buf), Err(Io));
}

#[test]
fn exact_chain_and_unique_ownership_are_required_even_off_the_selected_path() {
    for (from, to) in [
        (255, 255), (256, 0xffff), (121, 256), (92, 121), (92, 0), (256, 1),
        (255, 0xfff0), (256, 0xfff7), (255, 43000), (2, 3), (3, 2), (3, 3),
        (40000, 91), (5000, 121),
    ] {
        let mut disk = Disk::new(&CHAIN, LEN);
        disk.link(from, to);
        assert!(disk.open().is_err(), "accepted {from}->{to}");
    }
    for (cluster, dir) in [(92, false), (121, true), (2, true), (3, false)] {
        let mut disk = Disk::new(&CHAIN, LEN);
        entry(&mut disk.metadata[DATA + SPC][32..], b"ALIAS      ", cluster, usize::from(!dir), dir);
        assert!(disk.open().is_err());
    }
}

#[test]
fn replacement_ambiguity_wrong_geometry_and_mirror_disagreement_fail_closed() {
    for mutation in 0..8 {
        let mut disk = Disk::new(&CHAIN, LEN);
        let mut file = expected(&CHAIN, LEN);
        match mutation {
            0 => file.name = "desktop".into(),
            1 => file.size -= 1,
            2 => file.first_cluster = 256,
            3 => file.is_dir = true,
            4 => entry(&mut disk.metadata[DATA][32..], b"DESKTOP    ", 0, 0, false),
            5 => disk.metadata[0][32..36].copy_from_slice(&50000u32.to_le_bytes()),
            6 => disk.metadata[1 + FAT][510] ^= 1,
            _ => disk.fail = Some((1 + FAT) as u32),
        }
        assert!(FatVolume::mount(&mut disk).unwrap().map_file(NAME, &file).is_err());
    }
}

#[test]
fn a_large_sequential_file_needs_one_run_and_only_requested_sectors() {
    const LARGE: usize = 279_234_536;
    let chain: Vec<u16> = (10..10 + LARGE.div_ceil(CLUSTER) as u16).collect();
    let mut disk = Disk::new(&chain, LARGE);
    let map = FatVolume::mount(&mut disk).unwrap().map_file(NAME, &expected(&chain, LARGE)).unwrap();
    assert_eq!((map.extents(), map.len()), (1, LARGE));
    disk.reading = true;
    for preferred in [0, 8, usize::MAX] {
        disk.preferred = preferred;
        disk.reads.clear();
        let mut dst = vec![0; 129 * SECTOR];
        assert_eq!(map.read_at(&mut disk, 65536, &mut dst), Ok(dst.len()));
        assert_eq!(disk.reads.len(), 129usize.div_ceil(preferred.clamp(1, BATCH)));
        assert_eq!(disk.reads[0].0, lba(10) + 128);
    }
}

#[cfg(feature = "archive-batch")]
#[test]
fn one_transfer_cannot_cover_a_gap_a_partial_sector_or_a_wrapped_run() {
    let mut file = FatFileMap {
        len: 1024 * SECTOR + 17,
        runs: vec![Run { sector: 0, lba: 7 }, Run { sector: 512, lba: 900 }],
    };
    let batch = 512 * SECTOR;
    assert_eq!(file.contiguous_lba(0, batch), Ok(Some(7)));
    assert_eq!(file.contiguous_lba(128 * SECTOR, batch - 128 * SECTOR), Ok(Some(135)));
    assert_eq!(file.contiguous_lba(SECTOR, batch), Ok(None));
    assert_eq!(file.contiguous_lba(batch, batch), Ok(Some(900)));
    assert_eq!(file.contiguous_lba(0, 0), Ok(None));
    assert_eq!(file.contiguous_lba(1, batch), Ok(None));
    assert_eq!(file.contiguous_lba(2 * batch, 17), Ok(None));
    assert!(file.contiguous_lba(2 * batch, SECTOR).is_err());
    assert!(file.contiguous_lba(usize::MAX, 2).is_err());
    file.runs[1].lba = u32::MAX;
    assert!(file.contiguous_lba(batch, 2 * SECTOR).is_err());
    assert!(file.contiguous_lba(batch + SECTOR, SECTOR).is_err());
}

#[test]
fn ownership_walk_binds_the_literal_path_without_reopening_any_directory() {
    let mut disk = Disk::new(&CHAIN, LEN);
    // SYSTEM is visited before PROGRAMS. Its same-named, unrelated leaf
    // must remain a valid file without satisfying the selected path.
    entry(&mut disk.metadata[DATA + SPC], b"DESKTOP    ", 40000, 318, false);
    disk.open().unwrap();
    let mut sectors = vec![0; disk.metadata.len()];
    for &(first, len) in &disk.reads {
        for n in &mut sectors[first as usize..first as usize + len / SECTOR] {
            *n += 1;
        }
    }
    // BPB, both complete tables, root, and both children, exactly once.
    assert!(sectors[..=DATA].iter().all(|&n| n == 1));
    assert_eq!(sectors[DATA + SPC], 1);
    assert_eq!(sectors.iter().sum::<usize>(), DATA + 2);
    for path in ["/system/Desktop", "/missing/Desktop", "/Desktop", "/programs/Desktop/", ""] {
        let mut volume = FatVolume::mount(&mut disk).unwrap();
        assert!(volume.map_file(path, &expected(&CHAIN, LEN)).is_err());
    }
}

#[test]
fn checked_reopen_and_run_map_reject_the_same_ambiguous_and_stale_paths() {
    for case in 0..8 {
        let mut disk = Disk::new(&CHAIN, LEN);
        let target = expected(&CHAIN, LEN);
        match case {
            0 => entry(&mut disk.metadata[ROOT][64..], b"programs   ", 0, 0, false),
            1 => entry(&mut disk.metadata[DATA][32..], b"desktop    ", 0, 0, false),
            2 => disk.metadata[ROOT][..32].copy_from_slice(&[0; 32]),
            3 => disk.metadata[DATA][12] = 0x08,
            4 => disk.metadata[ROOT][..64].rotate_left(32),
            5 => disk.metadata[ROOT][32..40].copy_from_slice(b"programs"),
            6 => entry(&mut disk.metadata[DATA][32..], b"desktop    ", 3, 0, true),
            _ => (),
        }
        let mut volume = FatVolume::mount(&mut disk).unwrap();
        let lookup = volume.find_file(NAME, Some(&target)).is_ok();
        assert_eq!(lookup, matches!(case, 4 | 7));
        assert_eq!(volume.map_file(NAME, &target).is_ok(), lookup, "case {case}");
    }
}

#[test]
fn a_stale_path_does_not_mask_unreachable_allocated_links() {
    for path in ["/programs/desktop/", "/missing/program", "/programs/WRONG"] {
        let mut disk = Disk::new(&CHAIN, LEN);
        disk.link(5000, 121);
        let mut volume = FatVolume::mount(&mut disk).unwrap();
        assert!(matches!(volume.map_file(path, &expected(&CHAIN, LEN)), Err(Bad)));
    }
}
