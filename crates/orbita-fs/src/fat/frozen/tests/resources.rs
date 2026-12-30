//! Transport-level checks for lazy reuse of verified, mirrored links.
//! Each data file retains its own directory path, map and read counters.
use super::*;

const FIRST_FAT: u32 = 1;
const MIRROR: u32 = 41;
const DIRECTORY: u32 = 81;
const CONTENT: u32 = 82;

#[derive(Default)]
struct Changes {
    commands: AtomicUsize,
    tables: AtomicUsize,
    directories: AtomicUsize,
    bytes: AtomicUsize,
    boot_changed: AtomicBool,
    bad_boot: AtomicBool,
    bad_mirror: AtomicBool,
    overlap: AtomicBool,
    shared_tail: AtomicBool,
    rename: AtomicBool,
    replace_at: AtomicUsize,
    replaced: AtomicBool,
    short_at: AtomicUsize,
}

struct Device {
    live: Arc<MediaEpoch>,
    next: Arc<MediaEpoch>,
    events: Arc<Changes>,
}

fn slot(record: &mut [u8], name: &[u8; 11], cluster: u8) {
    record[..11].copy_from_slice(name);
    record[11] = 32;
    record[26] = cluster;
    record[28..32].copy_from_slice(&512u32.to_le_bytes());
}

impl ReadPartition for Device {
    fn current(&self) -> Option<&Arc<MediaEpoch>> {
        if self.events.replaced.load(Ordering::SeqCst) { Some(&self.next) } else { Some(&self.live) }
    }

    fn read(&mut self, lba: u32, dst: &mut [u8]) -> bool {
        let events = &self.events;
        events.commands.fetch_add(1, Ordering::SeqCst);
        assert!(dst.len().is_multiple_of(SECTOR) && (SECTOR..=65536).contains(&dst.len()));
        dst.fill(0);
        match lba {
            0 => {
                dst[3] = u8::from(events.boot_changed.load(Ordering::SeqCst));
                dst[11..13].copy_from_slice(&512u16.to_le_bytes());
                dst[13] = if events.bad_boot.load(Ordering::SeqCst) { 0 } else { 1 };
                dst[14] = 1;
                dst[16] = 2;
                dst[17] = 16;
                dst[22] = 40;
                dst[32..36].copy_from_slice(&SECTORS.to_le_bytes());
                dst[510..512].copy_from_slice(&[0x55, 0xaa]);
            }
            FIRST_FAT | MIRROR => {
                events.tables.fetch_add(1, Ordering::SeqCst);
                dst[..12].fill(0xff);
                dst[8..10].copy_from_slice(&5u16.to_le_bytes());
                if lba == MIRROR && events.bad_mirror.load(Ordering::SeqCst) {
                    dst[55] = 1;
                }
            }
            DIRECTORY => {
                events.directories.fetch_add(1, Ordering::SeqCst);
                slot(dst, b"FIRST   DAT", 2);
                slot(&mut dst[32..], b"SECOND  DAT", 3);
                if events.rename.load(Ordering::SeqCst) { dst[32] = b'Y'; }
                // Always account for the entire clean chain 4 -> 5.
                // An added entry can collide with SECOND or only with
                // THIRD's tail without changing the verified FAT.
                slot(&mut dst[64..], b"THIRD   DAT", 4);
                dst[92..96].copy_from_slice(&1024u32.to_le_bytes());
                if events.overlap.load(Ordering::SeqCst) { slot(&mut dst[96..], b"FOURTH  DAT", 3); }
                if events.shared_tail.load(Ordering::SeqCst) {
                    slot(&mut dst[96..], b"FOURTH  DAT", 5);
                }
            }
            CONTENT | 83 => {
                events.bytes.fetch_add(dst.len(), Ordering::SeqCst);
                dst.fill(if lba == CONTENT { 0xa1 } else { 0xb2 });
            }
            _ => panic!("unexpected sector {lba}"),
        }
        if events.replace_at.load(Ordering::SeqCst) == lba as usize + 1 {
            events.replaced.store(true, Ordering::SeqCst);
        }
        // ReadPartition can report a short or failed transfer only as false.
        if events.short_at.load(Ordering::SeqCst) == lba as usize + 1 {
            dst[SECTOR / 2..].fill(0);
            return false;
        }
        true
    }
}

fn item(name: &str, first_cluster: u32) -> FatDirEntry {
    FatDirEntry { name: name.into(), first_cluster, size: 512, is_dir: false }
}

fn fixture() -> (FatReadMount<Device>, Arc<Changes>, FatReadFile<Device>, FatReadFile<Device>) {
    let events = Arc::new(Changes::default());
    let mount = FatReadMount::new(Device {
        live: MediaEpoch::new(SECTORS), next: MediaEpoch::new(SECTORS), events: events.clone(),
    }).unwrap();
    let first = mount.deferred_data("/FIRST.DAT", &item("FIRST.DAT", 2)).unwrap();
    let second = mount.deferred_data("/SECOND.DAT", &item("SECOND.DAT", 3)).unwrap();
    (mount, events, first, second)
}

fn valid(file: &FatReadFile<Device>, value: u8) {
    let mut read = [0; 9];
    assert_eq!(file.read_at(13, &mut read), Ok(9));
    assert_eq!(read, [value; 9]);
}

fn denied(file: &FatReadFile<Device>) {
    let mut out = [0x71; 9];
    assert!(file.read_at(0, &mut out).is_err());
    assert_eq!(out, [0; 9]);
    assert!(file.range_failed());
}

#[test]
fn related_index_and_payload_share_only_checked_links_in_either_order() {
    for reversed in [false, true] {
        let (mount, events, _, _) = fixture();
        let (index, payload) = mount.deferred_data_pair(
            ("/FIRST.DAT", &item("FIRST.DAT", 2)),
            ("/SECOND.DAT", &item("SECOND.DAT", 3)),
        ).unwrap();
        assert_eq!(events.commands.load(Ordering::SeqCst), 0);
        assert!(mount.inner.data_links.lock().is_none());
        let mut requests = [(index, 0xa1), (payload, 0xb2)];
        if reversed { requests.reverse(); }
        for (position, (file, byte)) in requests.into_iter().enumerate() {
            valid(&file, byte);
            assert_eq!(file.counts().unwrap().metadata_commands, if position == 0 { 4 } else { 2 });
            assert_eq!(events.tables.load(Ordering::SeqCst), 2);
            assert_eq!(events.directories.load(Ordering::SeqCst), position + 1);
            assert_eq!(events.bytes.load(Ordering::SeqCst), (position + 1) * SECTOR);
        }
    }
}

#[test]
fn data_pair_rejects_duplicate_sources_and_rechecks_payload_after_index() {
    let (mount, events, _, _) = fixture();
    let first = item("FIRST.DAT", 2);
    let index = ("/FIRST.DAT", &first);
    for (path, cluster) in [("/SECOND.DAT", 0), ("/SECOND.DAT", 1), ("/SECOND.DAT", 2), ("/first.dat", 3)] {
        let next = item(&path[1..], cluster);
        assert!(matches!(mount.deferred_data_pair(index, (path, &next)), Err(FsError::Corrupted)));
        assert!(matches!(mount.deferred_data_pair((path, &next), index), Err(FsError::Corrupted)));
    }
    assert_eq!(events.commands.load(Ordering::SeqCst), 0);
    let (header, payload) = mount.deferred_data_pair(
        index, ("/SECOND.DAT", &item("SECOND.DAT", 3)),
    ).unwrap();
    valid(&header, 0xa1);
    events.overlap.store(true, Ordering::SeqCst);
    denied(&payload);
    assert_eq!(events.tables.load(Ordering::SeqCst), 2);
    assert_eq!(events.bytes.load(Ordering::SeqCst), SECTOR);
    assert!(mount.inner.data_links.lock().is_none());
}

#[test]
fn only_first_data_map_pays_for_both_tables_and_every_file_checks_its_directory() {
    let (mount, events, first, second) = fixture();
    assert!(mount.inner.data_links.lock().is_none());
    assert_eq!(first.read_at(0, &mut []), Ok(0));
    assert_eq!(events.commands.load(Ordering::SeqCst), 0);
    valid(&first, 0xa1);
    assert!(mount.inner.data_links.lock().is_some());
    assert_eq!(first.counts().unwrap().metadata_commands, 4);
    assert_eq!(events.bytes.load(Ordering::SeqCst), 512);
    valid(&second, 0xb2);
    assert_eq!(second.counts().unwrap().metadata_commands, 2);
    assert_eq!(second.counts().unwrap().metadata_sectors, 2);
    assert_eq!(events.tables.load(Ordering::SeqCst), 2);
    assert_eq!(events.directories.load(Ordering::SeqCst), 2);
    assert_eq!(events.bytes.load(Ordering::SeqCst), 1024);
    valid(&first, 0xa1);
    assert_eq!(events.directories.load(Ordering::SeqCst), 2);
    let ordinary = mount.deferred("/SECOND.DAT", &item("SECOND.DAT", 3)).unwrap();
    valid(&ordinary, 0xb2);
    assert_eq!(ordinary.counts().unwrap().metadata_commands, 4);
    assert_eq!(events.tables.load(Ordering::SeqCst), 4);
}

#[test]
fn exact_spelling_cluster_and_all_other_chains_are_required_even_after_first_success() {
    for kind in 0..7 {
        let (mount, events, first, second) = fixture();
        valid(&first, 0xa1);
        let mut expected = item("SECOND.DAT", 3);
        match kind {
            0 => events.overlap.store(true, Ordering::SeqCst),
            1 => events.rename.store(true, Ordering::SeqCst),
            2 => events.boot_changed.store(true, Ordering::SeqCst),
            3 => expected.first_cluster = 2,
            4 => expected.name = "second.dat".into(),
            5 => events.shared_tail.store(true, Ordering::SeqCst),
            6 => events.bad_boot.store(true, Ordering::SeqCst),
            _ => unreachable!(),
        }
        let changed = mount.deferred_data(&alloc::format!("/{}", expected.name), &expected).unwrap();
        denied(&changed);
        assert_eq!(events.tables.load(Ordering::SeqCst), 2);
        assert_eq!(events.bytes.load(Ordering::SeqCst), 512);
        assert!(mount.inner.data_links.lock().is_none());
        if matches!(kind, 2 | 6) {
            assert!(!mount.is_live());
            denied(&first);
            denied(&second);
            continue;
        }
        // A map failure cannot publish a snapshot for any later selection.
        events.overlap.store(false, Ordering::SeqCst);
        events.shared_tail.store(false, Ordering::SeqCst);
        events.rename.store(false, Ordering::SeqCst);
        events.boot_changed.store(false, Ordering::SeqCst);
        valid(&second, 0xb2);
        assert_eq!(events.tables.load(Ordering::SeqCst), 4);
        denied(&changed);
    }
}

#[test]
fn replacement_and_short_reads_retire_the_mount_before_returning_any_partial_data() {
    for replace in [false, true] {
        for lba in [0, DIRECTORY, CONTENT + 1] {
            let (mount, events, first, second) = fixture();
            valid(&first, 0xa1);
            let fault = if replace { &events.replace_at } else { &events.short_at };
            fault.store(lba as usize + 1, Ordering::SeqCst);
            denied(&second);
            assert!(!mount.is_live());
            assert!(mount.inner.data_links.lock().is_none());
            let calls = events.commands.load(Ordering::SeqCst);
            denied(&first);
            assert_eq!(events.commands.load(Ordering::SeqCst), calls);
            assert_eq!(second.counts().unwrap().bytes, 0);
        }
    }
}

#[test]
fn a_bad_mirror_a_short_mirror_or_conflicting_first_tree_cannot_seed_the_mount() {
    for kind in 0..3 {
        let (mount, events, first, _) = fixture();
        match kind {
            0 => events.bad_mirror.store(true, Ordering::SeqCst),
            1 => events.short_at.store(MIRROR as usize + 1, Ordering::SeqCst),
            _ => events.overlap.store(true, Ordering::SeqCst),
        }
        denied(&first);
        assert!(mount.inner.data_links.lock().is_none());
        assert_eq!(events.bytes.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn an_explicit_retirement_between_requests_never_reuses_a_previous_medium() {
    let (mount, events, first, second) = fixture();
    valid(&first, 0xa1);
    let calls = events.commands.load(Ordering::SeqCst);
    mount.retire();
    assert!(mount.inner.data_links.lock().is_none());
    denied(&second);
    assert_eq!(events.commands.load(Ordering::SeqCst), calls);
    let (_, fresh, _, next) = fixture();
    valid(&next, 0xb2);
    assert_eq!(fresh.tables.load(Ordering::SeqCst), 2);
}

#[test]
fn single_copy_fat_has_no_snapshot_and_holds_no_cache_lock_during_transfer() {
    let epoch = MediaEpoch::new(SECTORS);
    let mount = FatReadMount::new(Partition::new(&epoch)).unwrap();
    let weak = Arc::downgrade(&mount.inner);
    mount.inner.slot.lock().as_mut().unwrap().observe = Some(alloc::boxed::Box::new(move || {
        let owner = weak.upgrade().unwrap();
        assert!(owner.data_links.try_lock().is_some());
        assert!(owner.slot.try_lock().is_some());
    }));
    for _ in 0..2 {
        let input = mount.deferred_data(PATH, &Partition::entry()).unwrap();
        assert_eq!(input.read_at(0, &mut [0; 1]), Ok(1));
        assert!(input.counts().unwrap().metadata_commands >= 3);
        assert!(mount.inner.data_links.lock().is_none());
    }
}
