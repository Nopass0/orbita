use super::*;
use alloc::vec;

#[cfg(feature = "resource-table")]
mod resources;

const SECTORS: u32 = 10_000;
const ROOT: u32 = 41;
const DATA: u32 = ROOT + 1;
const COUNT: u32 = 515;
const LEN: usize = COUNT as usize * SECTOR - 17;
const PATH: &str = "/MYFILE.BIN";

#[derive(Default)]
struct Signals {
    body: AtomicUsize,
    #[cfg(any(feature = "protected-file-pair", feature = "protected-read-quad"))]
    swap: bool,
    // Zero selects the small default fixture. Large program transfers
    // exercise an independently sized root entry and matching FAT chain.
    test_len: Option<usize>,
    headers: AtomicUsize,
    change: AtomicUsize,
    offline: AtomicBool,
    replaced: AtomicBool,
    fail: AtomicUsize,
}

struct Partition {
    generation: Arc<MediaEpoch>,
    next: Arc<MediaEpoch>,
    events: Arc<Signals>,
    observe: Option<alloc::boxed::Box<dyn FnMut() + Send>>,
}

impl Partition {
    fn new(generation: &Arc<MediaEpoch>) -> Self {
        Self {
            generation: generation.clone(), next: MediaEpoch::new(SECTORS),
            events: Arc::default(), observe: None,
        }
    }

    fn entry() -> FatDirEntry {
        FatDirEntry { name: "MYFILE.BIN".into(), is_dir: false, first_cluster: 2, size: LEN as u32 }
    }
}

impl ReadPartition for Partition {
    fn current(&self) -> Option<&Arc<MediaEpoch>> {
        if self.events.offline.load(Ordering::SeqCst) {
            None
        } else if self.events.replaced.load(Ordering::SeqCst) {
            Some(&self.next)
        } else {
            Some(&self.generation)
        }
    }

    fn read(&mut self, lba: u32, dst: &mut [u8]) -> bool {
        assert!((1..=128).contains(&(dst.len() / SECTOR)));
        assert!(lba + (dst.len() / SECTOR) as u32 <= SECTORS);
        if let Some(callback) = &mut self.observe { callback(); }
        if lba >= DATA {
            let n = self.events.body.fetch_add(1, Ordering::SeqCst) + 1;
            let offset = (lba - DATA) as usize * SECTOR;
            for (i, byte) in dst.iter_mut().enumerate() {
                *byte = ((i + offset) % 251) as u8;
            }
            if self.events.change.load(Ordering::SeqCst) == n {
                self.events.replaced.store(true, Ordering::SeqCst);
            }
            return self.events.fail.load(Ordering::SeqCst) != n;
        }
        self.events.headers.fetch_add(1, Ordering::SeqCst);
        let length = self.events.test_len.unwrap_or(LEN);
        dst.fill(0);
        match lba {
            0 => {
                dst[11..13].copy_from_slice(&512u16.to_le_bytes());
                dst[13] = 1;
                dst[14] = 1;
                dst[16] = 1;
                dst[17] = 16;
                dst[22] = 40;
                dst[32..36].copy_from_slice(&SECTORS.to_le_bytes());
                dst[510..512].copy_from_slice(&[0x55, 0xaa]);
            }
            ROOT => {
                dst[..11].copy_from_slice(b"MYFILE  BIN");
                dst[11] = 32;
                dst[26] = 2;
                dst[28..32].copy_from_slice(&(length as u32).to_le_bytes());
            }
            1..ROOT => {
                // Whole-file streaming reads FAT sectors individually.
                // Extent lookup can request the complete table at once.
                assert!(lba + (dst.len() / SECTOR) as u32 <= ROOT);
                let first = (lba - 1) as usize * (SECTOR / 2);
                for (i, field) in dst.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                    let cluster = first + i;
                    let last = length.div_ceil(SECTOR) + 1;
                    if (2..=last).contains(&cluster) {
                        let next = if cluster == last { 0xffff } else { cluster as u16 + 1 };
                        #[cfg(any(feature = "protected-file-pair", feature = "protected-read-quad"))]
                        let next = if self.events.swap {
                            // Swap two physical clusters in a valid chain.
                            match cluster { 129 => 131, 131 => 130, 130 => 132, _ => next }
                        } else { next };
                        field.copy_from_slice(&next.to_le_bytes());
                    }
                }
            }
            _ => panic!("unanticipated metadata location"),
        }
        true
    }
}

#[test]
fn writers_preclude_freezing_and_the_last_duplicate_controls_release() {
    let epoch = MediaEpoch::new(SECTORS);
    let writer = epoch.reserve_writer().unwrap();
    let other = epoch.reserve_writer().unwrap();
    let disk = Partition::new(&epoch);
    let events = disk.events.clone();
    assert!(matches!(FatReadMount::new(disk), Err(FsError::Busy)));
    assert_eq!(events.headers.load(Ordering::SeqCst), 0);
    drop(writer);
    assert!(matches!(FatReadMount::new(Partition::new(&epoch)), Err(FsError::Busy)));
    drop(other);
    let mount = FatReadMount::new(Partition::new(&epoch)).unwrap();
    assert!(matches!(epoch.reserve_writer(), Err(FsError::Busy)));
    let source: Arc<dyn FileSource> = Arc::new(mount.open(PATH, &Partition::entry()).unwrap());
    let duplicate = source.clone();
    drop(mount);
    drop(source);
    assert!(matches!(epoch.reserve_writer(), Err(FsError::Busy)));
    assert_eq!(duplicate.range_len(), Some(LEN));
    assert_eq!(duplicate.read_at(0, &mut [0; 16]), Ok(16));
    drop(duplicate);
    assert!(epoch.reserve_writer().is_ok());
    epoch.retire();
    assert!(epoch.reserve_writer().is_err());
    assert!(FatReadMount::new(Partition::new(&epoch)).is_err());
}

#[test]
fn no_payload_on_open_and_no_lock_or_name_lookup_during_io() {
    let epoch = MediaEpoch::new(SECTORS);
    let disk = Partition::new(&epoch);
    let events = disk.events.clone();
    let mount = FatReadMount::new(disk).unwrap();
    let weak = Arc::downgrade(&mount.inner);
    mount.inner.slot.lock().as_mut().unwrap().observe = Some(alloc::boxed::Box::new(move || {
        let owner = weak.upgrade().unwrap();
        assert!(owner.slot.try_lock().expect("DMA under lock").is_none());
        assert!(matches!(owner.access(None, |_| Ok(())), Err(FsError::Busy)));
        assert!(matches!(owner.epoch.reserve_writer(), Err(FsError::Busy)));
    }));
    let file = mount.open(PATH, &Partition::entry()).unwrap();
    let meta = events.headers.load(Ordering::SeqCst);
    assert!(meta > 0);
    assert!(matches!(file.load(), Err(FsError::Unsupported)));
    assert_eq!(file.read_at(LEN, &mut []), Ok(0));
    assert!(file.read_at(LEN - 1, &mut [0; 2]).is_err());
    assert!(file.read_at(usize::MAX, &mut [0; 2]).is_err());
    assert_eq!(events.body.load(Ordering::SeqCst), 0);
    for (offset, size) in [(LEN - 11, 11), (511, 65_537), (0, 20), (65_536, 128 * 1024)] {
        let mut out = vec![0; size];
        assert_eq!(file.read_at(offset, &mut out), Ok(size));
        assert!(out.iter().enumerate().all(|(i, &b)| b == ((i + offset) % 251) as u8));
    }
    assert_eq!(events.headers.load(Ordering::SeqCst), meta);
    mount.retire();
    assert!(file.range_failed());
    assert!(file.read_at(0, &mut [7; 7]).is_err());
}

#[test]
fn replaced_or_failed_device_never_returns_a_mixed_prefix() {
    for case in 0..4 {
        let epoch = MediaEpoch::new(SECTORS);
        let disk = Partition::new(&epoch);
        let events = disk.events.clone();
        let mount = FatReadMount::new(disk).unwrap();
        let file = mount.open(PATH, &Partition::entry()).unwrap();
        let peer = mount.open(PATH, &Partition::entry()).unwrap();
        match case {
            0 => events.offline.store(true, Ordering::SeqCst),
            1 => events.replaced.store(true, Ordering::SeqCst),
            2 => events.change.store(2, Ordering::SeqCst),
            _ => events.fail.store(2, Ordering::SeqCst),
        }
        if case == 1 {
            assert!(file.range_failed() && peer.range_failed());
        }
        let mut out = vec![0x67; 3 * 65_536];
        assert!(file.read_at(0, &mut out).is_err());
        assert!(out.iter().all(|&b| b == 0));
        assert!(file.range_failed() && peer.range_failed());
        events.offline.store(false, Ordering::SeqCst);
        events.replaced.store(false, Ordering::SeqCst);
        assert!(peer.read_at(0, &mut [0; 1]).is_err());
        assert!(mount.open(PATH, &Partition::entry()).is_err());
        assert_eq!(events.body.load(Ordering::SeqCst), if case < 2 { 0 } else { 2 });
    }
}

#[test]
fn reject_wrong_capacity_ambiguous_paths_and_unavailable_generation() {
    let disk = Partition::new(&MediaEpoch::new(SECTORS));
    disk.events.offline.store(true, Ordering::SeqCst);
    assert!(matches!(FatReadMount::new(disk), Err(FsError::Unsupported)));
    let mount = FatReadMount::new(Partition::new(&MediaEpoch::new(SECTORS - 1))).unwrap();
    assert!(matches!(mount.open(PATH, &Partition::entry()), Err(FsError::Unsupported)));
    let disk = Partition::new(&MediaEpoch::new(SECTORS));
    let events = disk.events.clone();
    let mount = FatReadMount::new(disk).unwrap();
    for path in ["//MYFILE.BIN", "/./MYFILE.BIN", "/../MYFILE.BIN", "/myfile.bin", "MYFILE.BIN"] {
        assert!(matches!(mount.open(path, &Partition::entry()), Err(FsError::InvalidPath)));
    }
    assert_eq!(events.headers.load(Ordering::SeqCst), 0);
    let mut entry = Partition::entry();
    entry.first_cluster += 1;
    assert!(mount.open(PATH, &entry).is_err());
    assert_eq!(events.body.load(Ordering::SeqCst), 0);
}

#[test]
fn replacement_during_metadata_and_device_unavailability_revoke_all_files() {
    let epoch = MediaEpoch::new(SECTORS);
    let mut disk = Partition::new(&epoch);
    let events = disk.events.clone();
    let inside = events.clone();
    disk.observe = Some(alloc::boxed::Box::new(move || {
        inside.replaced.store(true, Ordering::SeqCst);
    }));
    let mount = FatReadMount::new(disk).unwrap();
    assert!(mount.open(PATH, &Partition::entry()).is_err());
    assert_eq!(events.headers.load(Ordering::SeqCst), 1);
    assert_eq!(events.body.load(Ordering::SeqCst), 0);
    events.replaced.store(false, Ordering::SeqCst);
    assert!(mount.open(PATH, &Partition::entry()).is_err());
    assert_eq!(events.headers.load(Ordering::SeqCst), 1);
    drop(mount);
    assert!(epoch.reserve_writer().is_err());
}

#[test]
fn the_writer_and_the_mount_cannot_win_the_same_race() {
    extern crate std;
    use std::sync::Barrier;
    let epoch = MediaEpoch::new(SECTORS);
    let latch = Barrier::new(2);
    for _ in 0..32 {
        std::thread::scope(|threads| {
            let writer = threads.spawn(|| {
                latch.wait();
                let guard = epoch.reserve_writer();
                latch.wait();
                guard.is_ok()
            });
            latch.wait();
            let reader = FatReadMount::new(Partition::new(&epoch));
            latch.wait();
            assert_ne!(reader.is_ok(), writer.join().unwrap());
        });
    }
}

struct Timed(Partition, AtomicUsize);
impl ReadPartition for Timed {
    fn current(&self) -> Option<&Arc<MediaEpoch>> { self.0.current() }
    fn read(&mut self, lba: u32, out: &mut [u8]) -> bool { self.0.read(lba, out) }
    fn now_ns(&self) -> Option<u64> { Some(self.1.fetch_add(7, Ordering::Relaxed) as u64) }
}

#[test]
fn inventory_does_not_charge_a_deferred_file_or_touch_its_payload() {
    let disk = Partition::new(&MediaEpoch::new(SECTORS));
    let events = disk.events.clone();
    let mount = FatReadMount::new(Timed(disk, AtomicUsize::new(1))).unwrap();
    let inventory = mount.clone();
    let file = mount.deferred(PATH, &Partition::entry()).unwrap();
    assert_eq!(file.counts(), Some(ReadCounts::default()));
    assert_eq!(file.range_usage(), Some((0, 0)));
    assert_eq!(events.headers.load(Ordering::SeqCst), 0);
    assert!(inventory.is_live());
    let entry = inventory.with_volume(|fat| {
        Ok(fat.list_dir("/").map_err(error)?.pop().unwrap())
    }).unwrap();
    assert_eq!(entry, Partition::entry());
    assert_eq!(file.read_at(LEN, &mut []), Ok(0));
    assert!(file.read_at(LEN, &mut [1]).is_err());
    assert_eq!(file.counts(), Some(ReadCounts::default()));
    assert_eq!(events.body.load(Ordering::SeqCst), 0);

    assert_eq!(file.read_at(0, &mut [0; 8]), Ok(8));
    let first = file.counts().unwrap();
    assert_eq!((first.extents, first.commands, first.sectors, first.reads, first.bytes), (1, 1, 1, 1, 8));
    assert!(first.metadata_commands > 1 && first.metadata_sectors > 1);
    assert_eq!(first.wait_ns, 7 * (first.commands + first.metadata_commands));
    assert_eq!(file.range_usage(), Some((first.wait_ns, first.metadata_sectors + 1)));

    events.fail.store(3, Ordering::SeqCst);
    let mut out = vec![7; 2 * 65_536];
    assert!(file.read_at(0, &mut out).is_err());
    assert!(out.iter().all(|&b| b == 0));
    let failed = file.counts().unwrap();
    assert_eq!(failed.metadata_commands, first.metadata_commands);
    assert_eq!(failed.metadata_sectors, first.metadata_sectors);
    assert_eq!((failed.commands, failed.sectors, failed.reads, failed.bytes, failed.errors), (3, 129, 1, 8, 1));
    assert_eq!(file.range_usage(), Some((first.wait_ns + 14, first.metadata_sectors + 129)));
    assert!(file.range_failed() && !inventory.is_live());
    assert!(file.read_at(0, &mut [0]).is_err());
    assert_eq!(file.counts(), Some(failed));
}

#[test]
fn recheck_after_volume_callback_and_report_a_missing_clock() {
    let epoch = MediaEpoch::new(SECTORS);
    let mount = FatReadMount::new(Partition::new(&epoch)).unwrap();
    let file = mount.open(PATH, &Partition::entry()).unwrap();
    assert_eq!(file.range_usage(), None);
    assert!(!file.counts().unwrap().clock_ok);
    assert!(mount.with_volume(|_| { epoch.retire(); Ok(1) }).is_err());
    assert!(!mount.is_live() && file.range_failed());
    assert!(mount.with_volume::<()>(|_| panic!("reused a retired partition")).is_err());
}

struct Overlap(Partition);

impl ReadPartition for Overlap {
    fn current(&self) -> Option<&Arc<MediaEpoch>> {
        self.0.current()
    }

    fn read(&mut self, lba: u32, dst: &mut [u8]) -> bool {
        self.0.read(lba, dst)
    }

    fn read_with_work(&mut self, lba: u32, dst: &mut [u8], work: &mut dyn FnMut()) -> bool {
        assert!(lba >= DATA);
        work();
        self.read(lba, dst)
    }
}

#[test]
fn frozen_transfer_observes_each_completed_prefix_once_before_the_next_completion() {
    fn check<D: ReadPartition>(disk: D, overlap: bool) {
        let mount = FatReadMount::new(disk).unwrap();
        let mut observed = Vec::new();
        let mut active = 0;
        let mut last = 0;
        let body = mount.with_volume(|fat| {
            fat.read_file_matching_observed(PATH, &Partition::entry(), &mut |part, running| {
                assert!(!part.is_empty());
                if running {
                    active += part.len();
                } else {
                    last += part.len();
                }
                observed.extend_from_slice(part);
            }).map_err(error)
        }).unwrap();
        assert_eq!(body.len(), LEN);
        assert!(body.iter().enumerate().all(|(i, &b)| b == (i % 251) as u8));
        assert_eq!(observed, body);
        assert_eq!(active + last, LEN);
        assert_eq!(active > 0, overlap);
        assert!(last > 0);
        assert!(mount.is_live());
    }
    check(Partition::new(&MediaEpoch::new(SECTORS)), false);
    check(Overlap(Partition::new(&MediaEpoch::new(SECTORS))), true);
}

#[test]
fn stale_or_out_of_range_requests_never_call_work_and_a_failed_read_cannot_publish() {
    let epoch = MediaEpoch::new(SECTORS);
    let disk = Partition::new(&epoch);
    let events = disk.events.clone();
    let mount = FatReadMount::new(Overlap(disk)).unwrap();
    let mut callbacks = 0;
    let mut page = [0; SECTOR];
    let mut callback = || callbacks += 1;
    let result = mount.inner.access(None, |view| {
        assert!(!view.read_sectors_with_work(SECTORS, &mut page, &mut callback));
        assert!(!view.read_sectors_with_work(DATA, &mut page[..511], &mut callback));
        events.change.store(1, Ordering::SeqCst);
        assert!(!view.read_sectors_with_work(DATA, &mut page, &mut callback));
        assert!(!view.read_sectors_with_work(DATA, &mut page, &mut callback));
        Ok(42)
    });
    assert_eq!(callbacks, 1);
    assert_eq!(events.body.load(Ordering::SeqCst), 1);
    assert_eq!(result, Err(FsError::Device(BlockDeviceError::IoError)));
    assert!(!mount.is_live());
    assert_eq!(mount.with_volume(|_| Ok(42)), Err(FsError::InvalidHandle));
}

#[cfg(feature = "protected-read-pair")]
impl PairedReadPartition for Overlap {
    fn read_pair_with_work(
        &mut self, lba: u32, dst: &mut [u8], work: &mut dyn FnMut(),
        live: &dyn Fn(&Arc<MediaEpoch>) -> bool,
    ) -> bool {
        assert!(lba >= DATA);
        assert!((129..=256).contains(&(dst.len() / SECTOR)));
        let (first, second) = dst.split_at_mut(128 * SECTOR);
        if !self.current().is_some_and(live) || !self.read(lba, first) {
            return false;
        }
        work();
        self.current().is_some_and(live) && self.read(lba + 128, second)
            && self.current().is_some_and(live)
    }
}

#[cfg(feature = "protected-read-pair")]
#[test]
fn frozen_pairs_preserve_payload_padding_and_only_batch_explicit_archive_reads() {
    let disk = Overlap(Partition::new(&MediaEpoch::new(SECTORS)));
    let mount = FatReadMount::new(disk).unwrap();
    let mut spans = Vec::new();
    let mut observed = Vec::new();
    let (body, reads) = mount.with_paired_volume(|fat| {
        fat.read_file_matching_observed(PATH, &Partition::entry(), &mut |bytes, active| {
            spans.push((bytes.len(), active));
            observed.extend_from_slice(bytes);
        }).map_err(error)
    }).unwrap();
    assert_eq!(reads, PairedReads {
        commands: 3, pairs: 2, sectors: 515,
        #[cfg(feature = "protected-read-quad")]
        quads: 0,
    });
    assert_eq!(spans, [(131072, true), (131072, true), (3 * SECTOR - 17, false)]);
    assert_eq!(observed, body);
    assert_eq!(body.len(), LEN);
    assert!(body.iter().enumerate().all(|(i, &b)| b == (i % 251) as u8));
    let (plain, counts) = mount.with_paired_volume(|fat| fat.read_file(PATH).map_err(error)).unwrap();
    assert_eq!(plain, body);
    assert_eq!(counts, PairedReads::default());
    spans.clear();
    let ordinary = mount.with_volume(|fat| {
        fat.read_file_matching_observed(PATH, &Partition::entry(), &mut |bytes, active| {
            spans.push((bytes.len(), active));
        }).map_err(error)
    }).unwrap();
    assert_eq!(ordinary, body);
    assert_eq!(spans.len(), 5);
    assert!(spans.iter().all(|(n, _)| *n <= 65536));
    let file = mount.open(PATH, &Partition::entry()).unwrap();
    let mut bytes = vec![0; LEN];
    assert_eq!(file.read_at(0, &mut bytes), Ok(LEN));
    assert_eq!(bytes, body);
}

#[cfg(feature = "protected-read-pair")]
#[test]
fn aborted_observed_pair_retires_the_mount_including_previous_files() {
    for fault in 1..=8 {
        let epoch = MediaEpoch::new(SECTORS);
        let disk = Overlap(Partition::new(&epoch));
        let events = disk.0.events.clone();
        let mount = FatReadMount::new(disk).unwrap();
        let file = mount.open(PATH, &Partition::entry()).unwrap();
        if fault == 6 || fault == 8 {
            events.change.store(if fault == 6 { 4 } else { 1 }, Ordering::SeqCst);
        } else if fault <= 5 {
            events.fail.store(fault, Ordering::SeqCst);
        }
        let result = mount.with_paired_volume(|fat| {
            fat.read_file_matching_observed(PATH, &Partition::entry(), &mut |_, _| {
                if fault == 7 { epoch.retire(); }
            }).map_err(error)
        });
        assert_eq!(result, Err(FsError::Device(BlockDeviceError::IoError)));
        assert!(!mount.is_live());
        assert!(file.read_at(0, &mut [0]).is_err());
        assert!(mount.with_paired_volume(|_| Ok(())).is_err());
        let done = match fault { 6 => 4, 7 => 3, 8 => 1, n => n };
        assert_eq!(events.body.load(Ordering::SeqCst), done);
    }
}

#[cfg(feature = "protected-file-pair")]
mod program;

#[cfg(feature = "protected-read-quad")]
mod quad;
