//! A FAT16 disk. Directory metadata occupies a single FAT sector.
//! File clusters 2, 3, 8, 9, 10 span two physical runs.
use super::*;
use core::cell::{Cell, RefCell};

const PATH: &str = "/pkg/program.orb";
const ROOT: u32 = 33;
const DATA: u32 = ROOT + 1;

#[derive(Default)]
struct Stats {
    metadata: RefCell<Vec<u32>>,
    reads: RefCell<Vec<(u32, usize)>>,
    dropped: Cell<bool>,
}

struct Disk<'a> {
    stats: &'a Stats,
    sectors: u8,
    entry: FatDirEntry,
    links: [u16; 11],
    duplicate: u32,
    invoke: usize,
    fail: usize,
}

impl<'a> Disk<'a> {
    fn new(stats: &'a Stats, sectors: u8) -> Self {
        Self {
            stats,
            sectors,
            entry: FatDirEntry {
                name: "PROGRAM.ORB".into(),
                is_dir: false,
                size: 4 * u32::from(sectors) * SECTOR as u32 + 7,
                first_cluster: 2,
            },
            links: [0, 0, 3, 8, 0xffff, 0, 0, 0, 9, 10, 0xffff],
            duplicate: 0,
            invoke: 1,
            fail: 0,
        }
    }

    fn open(self) -> Result<FatReader<Self>, FatError> {
        let expected = self.entry.clone();
        FatReader::open(self, PATH, &expected)
    }
}

impl Drop for Disk<'_> {
    fn drop(&mut self) {
        assert!(!self.stats.dropped.replace(true));
    }
}

impl SectorDevice for Disk<'_> {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
        self.stats.metadata.borrow_mut().push(lba);
        out.fill(0);
        match lba {
            0 => {
                out[11..13].copy_from_slice(&512u16.to_le_bytes());
                out[13] = self.sectors;
                out[14] = 1;
                out[16] = 1;
                out[17] = 16;
                out[22] = 32;
                let total = DATA + 6000 * u32::from(self.sectors);
                out[32..36].copy_from_slice(&total.to_le_bytes());
                out[510..].copy_from_slice(&[0x55, 0xaa]);
            }
            1 => {
                for (slot, link) in out.as_chunks_mut::<2>().0.iter_mut().zip(self.links) {
                    slot.copy_from_slice(&link.to_le_bytes());
                }
            }
            ROOT => {
                out[..11].copy_from_slice(b"PKG        ");
                out[11] = 0x10;
                out[26] = 4;
            }
            n if n == DATA + 2 * u32::from(self.sectors) => {
                out[..11].copy_from_slice(b"PROGRAM ORB");
                out[11] = 0x20;
                out[26..28].copy_from_slice(&(self.entry.first_cluster as u16).to_le_bytes());
                out[28..32].copy_from_slice(&self.entry.size.to_le_bytes());
            }
            _ => panic!("unexpected metadata sector {lba}"),
        }
        if lba == self.duplicate && lba != 0 {
            out.copy_within(..32, 32);
            out[32 + 12] = 24; // same folded name
        }
        true
    }

    fn read_sectors_with_work(&mut self, lba: u32, out: &mut [u8], work: &mut dyn FnMut()) -> bool {
        self.stats.reads.borrow_mut().push((lba, out.len()));
        for _ in 0..self.invoke {
            work();
        }
        if self.stats.reads.borrow().len() == self.fail {
            out.fill(0xff);
            return false;
        }
        assert!(out.len().is_multiple_of(SECTOR));
        for (index, sector) in out.as_chunks_mut::<SECTOR>().0.iter_mut().enumerate() {
            sector.fill((lba + index as u32) as u8);
        }
        true
    }

    fn write_sector(&mut self, _: u32, _: &[u8; SECTOR]) -> bool {
        panic!("unexpected write")
    }
}

#[test]
fn bounded_steps_reuse_mount_cache_and_destination_across_cluster_splits() {
    for sectors in [1, 8, 128] {
        let width = sectors as usize;
        let mut expected = Vec::new();
        for cluster in [2, 3, 8, 9, 10] {
            for i in 0..width {
                let lba = DATA as usize + (cluster - 2) * width + i;
                expected.resize(expected.len() + SECTOR, lba as u8);
            }
        }
        expected.truncate(4 * width * SECTOR + 7);
        for budget in [SECTOR, 3 * SECTOR + 97, 65536, usize::MAX] {
            for invoke in [0, 1, 2] {
                let stats = Stats::default();
                let mut disk = Disk::new(&stats, sectors);
                disk.invoke = invoke;
                let mut reader = disk.open().unwrap();
                assert!(stats.reads.borrow().is_empty());
                let base = reader.active.as_ref().unwrap().file.out.as_ptr();
                let mut seen = 0;
                let mut active = 0;
                let mut steps = 0;
                loop {
                    let start = stats.reads.borrow().len();
                    steps += 1;
                    let result = reader
                        .step(budget, &mut |chunk, dma| {
                            assert!(!chunk.is_empty());
                            assert_eq!(base.wrapping_add(seen), chunk.as_ptr());
                            assert_eq!(&expected[seen..seen + chunk.len()], chunk);
                            seen += chunk.len();
                            active += usize::from(dma);
                        })
                        .unwrap();
                    let transferred = stats.reads.borrow()[start..]
                        .iter()
                        .map(|r| r.1)
                        .sum::<usize>();
                    assert!((SECTOR..=budget).contains(&transferred));
                    if let Some(bytes) = result {
                        assert_eq!(bytes, expected);
                        assert_eq!(bytes.as_ptr(), base);
                        break;
                    }
                }
                assert_eq!(seen, expected.len());
                assert_eq!(steps, expected.len().div_ceil(budget / SECTOR * SECTOR));
                assert_eq!(
                    stats.metadata.borrow().as_slice(),
                    [0, ROOT, DATA + 2 * width as u32, 1]
                );
                assert_eq!(
                    active,
                    if invoke == 0 {
                        0
                    } else {
                        stats.reads.borrow().len() - 1
                    }
                );
                assert!(stats.dropped.get());
                assert_eq!(
                    reader.step(SECTOR, &mut |_, _| panic!()),
                    Err(FatError::ReaderClosed)
                );
            }
        }
    }
}

#[test]
fn open_checks_directory_binding_and_size_before_payload_io() {
    for field in 0..6 {
        let stats = Stats::default();
        let mut disk = Disk::new(&stats, 1);
        let mut expected = disk.entry.clone();
        match field {
            0 => expected.name.make_ascii_lowercase(),
            1 => expected.is_dir = true,
            2 => expected.size -= 1,
            3 => expected.first_cluster += 1,
            4 => disk.duplicate = ROOT,
            _ => disk.duplicate = DATA + 2,
        }
        assert!(matches!(
            FatReader::open(disk, PATH, &expected),
            Err(FatError::NotFound)
        ));
        assert!(stats.reads.borrow().is_empty());
    }
    for (size, first) in [(0, 2), (1, 0), (1, 6002), (u32::MAX, 2)] {
        let stats = Stats::default();
        let mut disk = Disk::new(&stats, 1);
        disk.entry.size = size;
        disk.entry.first_cluster = first;
        assert!(matches!(disk.open(), Err(FatError::BadClusterChain)));
        assert!(stats.reads.borrow().is_empty());
    }
}

#[test]
fn checked_chain_rejects_short_long_cyclic_and_invalid_links() {
    for (cluster, link) in [
        (2, 0),
        (2, 0xffff),
        (3, 0xfff7),
        (3, 0xfff0),
        (3, 6002),
        (8, 8),
        (9, 3),
        (10, 11),
        (10, 2),
        (10, 0),
    ] {
        let stats = Stats::default();
        let mut disk = Disk::new(&stats, 1);
        disk.links[cluster] = link;
        let mut reader = disk.open().unwrap();
        let mut result = Ok(None);
        for _ in 0..5 {
            result = reader.step(SECTOR, &mut |_, _| {});
            if result != Ok(None) {
                break;
            }
        }
        assert_eq!(result, Err(FatError::BadClusterChain));
        assert!(stats.dropped.get());
        assert_eq!(
            reader.step(SECTOR, &mut |_, _| panic!()),
            Err(FatError::ReaderClosed)
        );
    }
}

#[test]
fn failed_request_and_cancel_never_deliver_incomplete_or_failed_data() {
    for invoke in [0, 2] {
        let stats = Stats::default();
        let mut disk = Disk::new(&stats, 1);
        disk.invoke = invoke;
        disk.fail = 2;
        let mut reader = disk.open().unwrap();
        assert_eq!(reader.step(2 * SECTOR, &mut |_, _| panic!()), Ok(None));
        let mut seen = 0;
        let result = reader.step(3 * SECTOR, &mut |prefix, active| {
            assert!(active);
            assert_eq!(prefix.len(), 2 * SECTOR);
            assert_eq!(prefix[0], DATA as u8);
            assert_eq!(prefix[SECTOR], (DATA + 1) as u8);
            seen += 1;
        });
        assert_eq!(result, Err(FatError::Io));
        assert_eq!(seen, usize::from(invoke != 0));
        assert!(stats.dropped.get());
        assert_eq!(
            reader.step(SECTOR, &mut |_, _| panic!()),
            Err(FatError::ReaderClosed)
        );
    }
    let stats = Stats::default();
    let mut reader = Disk::new(&stats, 1).open().unwrap();
    assert_eq!(reader.step(SECTOR, &mut |_, _| panic!()), Ok(None));
    drop(reader);
    assert!(stats.dropped.get());
    assert_eq!(stats.reads.borrow().as_slice(), [(DATA, SECTOR)]);
}

#[test]
fn empty_file_needs_no_budget_and_subsector_budget_on_data_is_terminal() {
    let stats = Stats::default();
    let mut disk = Disk::new(&stats, 1);
    disk.entry.size = 0;
    disk.entry.first_cluster = 0;
    let mut reader = disk.open().unwrap();
    assert_eq!(reader.step(0, &mut |_, _| panic!()), Ok(Some(Vec::new())));
    assert!(stats.reads.borrow().is_empty());
    for budget in [0, SECTOR - 1] {
        let stats = Stats::default();
        let mut reader = Disk::new(&stats, 1).open().unwrap();
        assert_eq!(
            reader.step(budget, &mut |_, _| panic!()),
            Err(FatError::InvalidBudget)
        );
        assert_eq!(
            reader.step(SECTOR, &mut |_, _| panic!()),
            Err(FatError::ReaderClosed)
        );
        assert!(stats.dropped.get());
        assert!(stats.reads.borrow().is_empty());
    }
}

#[test]
fn packed_fat12_links_keep_the_next_sector_cached_across_both_alignments() {
    struct Packed(Vec<u32>, bool);
    impl SectorDevice for Packed {
        fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
            self.0.push(lba);
            out.fill(0);
            if lba == 2 && core::mem::take(&mut self.1) {
                out.fill(0xff);
                return false;
            }
            match lba {
                0 => {
                    out[11..13].copy_from_slice(&512u16.to_le_bytes());
                    out[13] = 1;
                    out[14] = 1;
                    out[16] = 1;
                    out[17] = 16;
                    out[19..21].copy_from_slice(&2880u16.to_le_bytes());
                    out[22] = 9;
                    out[510..].copy_from_slice(&[0x55, 0xaa]);
                }
                // 341 -> 342 -> 343 starts in the high nibble, then
                // 682 -> 683 -> 684 starts in the low nibble.
                1 => out[511] = 0x60,
                2 => {
                    out[..3].copy_from_slice(&[0x15, 0x57, 0x01]);
                    out[511] = 0xab;
                }
                3 => out[..2].copy_from_slice(&[0xc2, 0x2a]),
                _ => panic!("unexpected metadata sector {lba}"),
            }
            true
        }

        fn write_sector(&mut self, _: u32, _: &[u8; SECTOR]) -> bool {
            panic!("unexpected write")
        }
    }

    let mut disk = Packed(Vec::new(), false);
    let mut volume = FatVolume::mount(&mut disk).unwrap();
    for cluster in [341, 342, 682, 683] {
        assert_eq!(volume.next_cluster(cluster), Ok(Some(cluster + 1)));
    }
    assert_eq!(disk.0, [0, 1, 2, 3]);

    // A failed attempt can overwrite the device's scratch buffer. It
    // must not change the cached low byte or publish the failed sector.
    let mut retry = Packed(Vec::new(), true);
    let mut volume = FatVolume::mount(&mut retry).unwrap();
    assert_eq!(volume.next_cluster(341), Err(FatError::Io));
    assert_eq!(volume.next_cluster(341), Ok(Some(342)));
    assert_eq!(volume.next_cluster(342), Ok(Some(343)));
    assert_eq!(retry.0, [0, 1, 2, 2]);
}
