use super::*;
use crate::{BlockSize, FsCapabilities, VolumeId, fat::frozen::MediaEpoch};
use alloc::vec;
use spin::Mutex;

const SECTORS: u32 = 1024;
const FILE: &str = "/home/user/demo.apk";
const LEN: usize = 290 * BLOCK_PAYLOAD - 7;

struct Drive {
    bytes: Vec<[u8; SECTOR]>,
    epoch: Arc<MediaEpoch>,
    signals: Arc<Mutex<Signals>>,
}

#[derive(Default)]
struct Signals {
    requests: Vec<(u32, usize)>,
    fail: bool,
    retire: bool,
}

impl SectorDevice for Drive {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
        *out = self.bytes[lba as usize];
        true
    }

    fn write_sector(&mut self, lba: u32, data: &[u8; SECTOR]) -> bool {
        self.bytes[lba as usize] = *data;
        true
    }
}

impl ReadPartition for Drive {
    fn current(&self) -> Option<&Arc<MediaEpoch>> {
        Some(&self.epoch)
    }

    fn read(&mut self, lba: u32, out: &mut [u8]) -> bool {
        let mut s = self.signals.lock();
        assert!((1..=128).contains(&(out.len() / SECTOR)));
        s.requests.push((lba, out.len() / SECTOR));
        if s.retire {
            self.epoch.retire();
        }
        let failed = s.fail;
        drop(s);
        !failed && self.read_sectors(lba, out)
    }
}

fn ram() -> MemoryVolume {
    MemoryVolume::new(
        VolumeId(7),
        BlockSize(512),
        4096,
        FsCapabilities {
            block_size: BlockSize(512),
            features: &[],
        },
    )
}

fn setup() -> (Drive, Vec<u8>, u32) {
    let mut d = Drive {
        bytes: vec![[0; SECTOR]; SECTORS as usize],
        epoch: MediaEpoch::new(SECTORS),
        signals: Arc::new(Mutex::new(Signals::default())),
    };
    let data: Vec<u8> = (0..LEN).map(|i| (i % 241) as u8).collect();
    OrbitaDiskFs::format(&mut d, SECTORS).unwrap();
    let mut fs = OrbitaDiskFs::mount(&mut d).unwrap();
    assert!(fs.write_file(&mut d, FILE, &data));
    assert!(fs.write_file(&mut d, "/home/user/note", b"small"));
    assert!(fs.write_file(&mut d, "/private", b"secret"));
    let first = fs.find_inode(FILE).unwrap().first_block;
    (d, data, first)
}

fn attach(d: Drive) -> (FrozenOrbitaFs<Drive>, MemoryVolume) {
    let disk = FrozenOrbitaFs::mount(d).unwrap();
    let mut mem = ram();
    let report = disk.restore(&mut mem, &["/home"], |path| path != "/private", 1);
    assert_eq!((report.saved, report.failed, report.pending), (4, 0, false));
    (disk, mem)
}

#[test]
fn discovery_does_no_body_io_and_one_cold_scan_copies_the_requested_bytes() {
    let (mut d, expected, first) = setup();
    let expected_capacity = OrbitaDiskFs::mount(&mut d).unwrap().capacity_bytes();
    let signals = d.signals.clone();
    let (disk, ram) = attach(d);
    assert_eq!(disk.capacity_bytes(), expected_capacity);
    assert!(ram.stat_path_nofollow("/private").is_err());
    let source = ram.file_source(FILE).unwrap();
    assert_eq!(source.range_len(), Some(LEN));
    assert_eq!(source.read_at(LEN, &mut []), Ok(0));
    assert!(source.read_at(usize::MAX, &mut [0]).is_err());
    assert!(source.read_at(LEN, &mut [0]).is_err());
    assert!(
        signals
            .lock()
            .requests
            .iter()
            .all(|&(lba, n)| lba + n as u32 <= first)
    );
    signals.lock().requests.clear();
    let mut last = [0; 4000];
    assert_eq!(source.read_at(LEN - 4000, &mut last), Ok(4000));
    assert_eq!(&last[..], &expected[LEN - 4000..]);
    assert_eq!(
        signals.lock().requests.iter().map(|x| x.1).sum::<usize>(),
        290
    );
    signals.lock().requests.clear();
    let mut tiny = [0; 4];
    source.read_at(502, &mut tiny).unwrap();
    assert_eq!(tiny, expected[502..506]);
    assert_eq!(signals.lock().requests, [(first, 2)]);
    signals.lock().requests.clear();
    let mut all = vec![0; LEN - 5];
    source.read_at(5, &mut all).unwrap();
    assert_eq!(all, expected[5..]);
    assert_eq!(
        signals.lock().requests,
        [(first, 128), (first + 128, 128), (first + 256, 34)]
    );
    assert_eq!(disk.read_file_checked("/private", 6).unwrap(), b"secret");
    assert_eq!(
        disk.read_file_checked("/private", 5),
        Err(ReadFileError::TooLarge)
    );
}

#[test]
fn fragmented_immutable_chains_keep_logical_order_on_random_access() {
    let (mut d, expected, first) = setup();
    let p = first as usize;
    d.bytes.swap(p + 1, p + 2);
    for (idx, target) in [(0, 2), (2, 1), (1, 3)] {
        d.bytes[p + idx][..8].copy_from_slice(&(u64::from(first) + target).to_le_bytes());
    }
    let (_disk, ram) = attach(d);
    let source = ram.file_source(FILE).unwrap();
    for (offset, len) in [(0, 1), (11, 3048), (505, 1), (503, 2016), (0, LEN)] {
        let mut out = vec![0; len];
        assert_eq!(source.read_at(offset, &mut out), Ok(len));
        assert_eq!(out, expected[offset..offset + len]);
    }
}

#[test]
fn no_prefix_or_map_is_published_for_a_corrupt_tail() {
    for target in [1, u64::from(SECTORS), u64::MAX] {
        let (mut d, _, first) = setup();
        d.bytes[first as usize + 289][..8].copy_from_slice(&target.to_le_bytes());
        let (_disk, ram) = attach(d);
        let source = ram.file_source(FILE).unwrap();
        let mut out = [0xab; 17];
        assert_eq!(source.read_at(5, &mut out), Err(FsError::Corrupted));
        assert_eq!(out, [0; 17]);
        assert!(source.range_failed());
        assert!(source.load().is_err());
        assert_eq!(
            &*ram.file_source("/home/user/note").unwrap().load().unwrap(),
            b"small"
        );
    }
}

#[test]
fn ram_replacement_retains_the_old_handle_and_retirement_invalidates_even_cache_hits() {
    let (d, expected, _) = setup();
    let epoch = d.epoch.clone();
    let (disk, mut ram) = attach(d);
    assert!(epoch.reserve_writer().is_err());
    let old = ram.file_source(FILE).unwrap();
    let data = old.load().unwrap();
    ram.replace_file_path(FILE, b"local").unwrap();
    assert_eq!(ram.read_file_path(FILE).unwrap(), b"local");
    assert_eq!(old.load().unwrap(), data);
    disk.retire();
    assert!(old.range_failed());
    assert_eq!(old.load(), Err(FsError::InvalidHandle));
    assert_eq!(*data, expected);
    assert_eq!(ram.read_file_path(FILE).unwrap(), b"local");
}

#[test]
fn io_failure_or_epoch_loss_blocks_all_further_reads() {
    for retire in [true, false] {
        let (d, _, _) = setup();
        let signals = d.signals.clone();
        let (_disk, ram) = attach(d);
        let old = ram.file_source(FILE).unwrap();
        old.read_at(0, &mut [0]).unwrap();
        let small = ram.file_source("/home/user/note").unwrap();
        signals.lock().retire = retire;
        signals.lock().fail = !retire;
        let mut out = [44; 16];
        assert!(old.read_at(512, &mut out).is_err());
        assert_eq!(out, [0; 16]);
        let n = signals.lock().requests.len();
        assert!(small.range_failed());
        assert!(small.load().is_err());
        assert_eq!(signals.lock().requests.len(), n);
    }
}

#[test]
fn exclusive_reservation_and_threshold_are_enforced_before_exposure() {
    let (d, _, _) = setup();
    let lease = d.epoch.reserve_writer().unwrap();
    let signals = d.signals.clone();
    assert!(matches!(FrozenOrbitaFs::mount(d), Err(FsError::Busy)));
    assert!(signals.lock().requests.is_empty());
    drop(lease);
    let (d, _, _) = setup();
    let disk = FrozenOrbitaFs::mount(d).unwrap();
    let mut ram = ram();
    assert_eq!(disk.restore(&mut ram, &["/home"], |_| true, LEN).failed, 0);
    assert!(ram.file_source(FILE).is_ok());
    assert!(matches!(
        ram.file_source("/home/user/note"),
        Err(FsError::Unsupported)
    ));
    let mut probe = vec![0; 5];
    ram.file_source(FILE)
        .unwrap()
        .read_at(257, &mut probe)
        .unwrap();
    assert_eq!(ram.read_file_path("/home/user/note").unwrap(), b"small");
}
