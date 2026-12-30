use super::*;
use crate::FileTimes;

fn touch(mem: &mut MemoryVolume, path: &str, now: i64, dates: [Option<i64>; 2]) -> FileTimes {
    let mut home = DesktopFiles::bind(mem, 1000).unwrap();
    let f = home
        .open(path, AccessRequest::READ, None, false, false, false)
        .unwrap();
    home.set_times(f, now, Some(dates)).unwrap();
    home.stat(f).unwrap().times
}

#[test]
fn changing_dates_alone_writes_one_sector_and_never_reads_the_payload() {
    let (mut dev, mut disk, mut mem) = seeded();
    sync(&mut disk, &mut dev, &mut mem);
    let slot = disk.resolve_index(FILE).unwrap();
    let before = disk.inodes[slot];
    let data_sector = dev.blocks[before.first_block as usize];
    let counters = (dev.reads, dev.writes);
    let expected = touch(&mut mem, FILE, 10, [Some(-1), Some(0)]);
    dev.fail_read = Some(before.first_block);
    sync(&mut disk, &mut dev, &mut mem);
    dev.fail_read = None;
    assert_eq!((dev.reads, dev.writes), (counters.0 + 1, counters.1 + 1));
    assert_eq!(disk.inodes[slot].first_block, before.first_block);
    assert_eq!(dev.blocks[before.first_block as usize], data_sector);
    assert_eq!(disk.inodes[slot].home_times, expected);
    let (mut disk, mut mem) = restore(&mut dev);
    assert_eq!(mem.stat_path(FILE).unwrap().times, expected);
    assert_eq!(mem.read_file_path(FILE).unwrap(), b"example source");
    let counters = (dev.reads, dev.writes);
    touch(&mut mem, FILE, 11, [None; 2]);
    sync(&mut disk, &mut dev, &mut mem);
    assert_eq!((dev.reads, dev.writes), counters);
}

#[test]
fn sector_failure_keeps_the_confirmed_version_and_allows_retry() {
    for fail_read in [true, false] {
        let (mut dev, mut disk, mut mem) = seeded();
        sync(&mut disk, &mut dev, &mut mem);
        let slot = disk.resolve_index(FILE).unwrap();
        let sector = disk.inode_table_sector + (slot / INODES_PER_SECTOR) as u32;
        let prior = dev.blocks[sector as usize];
        let version = disk.versions[slot];
        let dates = touch(&mut mem, FILE, -9, [None, Some(i64::MAX)]);
        dev.fail_read = fail_read.then_some(sector);
        dev.fail_write = (!fail_read).then_some(sector);
        assert_eq!(disk.poll_desktop_mirror(&mut dev, &mut mem, 1).failed, 1);
        assert_eq!(dev.blocks[sector as usize], prior);
        assert_eq!(disk.inodes[slot].home_times, FileTimes::default());
        assert_eq!(disk.versions[slot], version);
        dev.fail_write = None;
        dev.fail_read = None;
        sync(&mut disk, &mut dev, &mut mem);
        let (_, cold) = restore(&mut dev);
        assert_eq!(cold.stat_path(FILE).unwrap().times, dates);
    }
}

#[test]
fn explicit_time_after_equal_size_data_change_must_publish_both() {
    let (mut dev, mut disk, mut mem) = seeded();
    mem.set_file_clock(|| Some(640));
    let id = mem.stat_path(FILE).unwrap().inode;
    mem.write_file_at(id, 0, b"updated").unwrap();
    let dates = touch(&mut mem, FILE, 900, [Some(i64::MIN), None]);
    assert_eq!(dates.modified_ns, Some(640));
    sync(&mut disk, &mut dev, &mut mem);
    let (_, mut cold) = restore(&mut dev);
    assert_eq!(cold.read_file_path(FILE).unwrap(), b"updated source");
    assert_eq!(cold.stat_path(FILE).unwrap().times, dates);
    assert!(disk.write_file(&mut dev, FILE, b"plain data"));
    let (_, cold) = restore(&mut dev);
    assert_eq!(cold.stat_path(FILE).unwrap().times, FileTimes::default());
}

#[test]
fn dates_with_an_explicit_mode_remain_readable_by_legacy_name_and_mode_checks() {
    let (mut dev, mut disk, mut mem) = seeded();
    for permissions in [0o600, 0o700, 0o400, 0o644, 0o755] {
        set_mode(&mut mem, FILE, permissions);
        let dates = touch(&mut mem, FILE, 25, [Some(-1), Some(i64::MAX)]);
        sync(&mut disk, &mut dev, &mut mem);
        let entry = *disk.find_inode(FILE).unwrap();
        assert_eq!(entry.home_times, dates);
        let raw = encode_inode(&entry);
        if permissions != 0o644 {
            assert_eq!(&raw[76..84], b"ORBMODE1");
            assert_eq!(raw[84..86], permissions.to_le_bytes());
            assert_eq!(raw[86..88], (!permissions).to_le_bytes());
            assert_eq!(
                raw[88..92],
                crate::portable::crc32(&raw[..88]).to_le_bytes()
            );
            assert!(raw[92..].iter().all(|&b| b == 0));
            let mut legacy = entry;
            legacy.name.copy_from_slice(&raw[12..68]);
            assert!(legacy.matches_name("example"));
            assert_eq!(legacy.name_text(), "example");
            for at in 40..68 {
                let mut broken = raw;
                broken[at] ^= 1;
                let rejected = decode_inode(&broken);
                assert_eq!(rejected.home_times, FileTimes::default());
                assert_eq!(rejected.home_mode, Some(0));
            }
        }
        assert_eq!(decode_inode(&raw), entry);
        (disk, mem) = restore(&mut dev);
        let meta = mem.stat_path(FILE).unwrap();
        assert_eq!(meta.permissions.0, permissions);
        assert_eq!(meta.times, dates);
        assert_eq!(mem.read_file_path(FILE).unwrap(), b"example source");
    }
    let counters = (dev.reads, dev.writes);
    let dates = touch(&mut mem, FILE, 900, [None, Some(-8)]);
    sync(&mut disk, &mut dev, &mut mem);
    assert_eq!((dev.reads, dev.writes), (counters.0 + 1, counters.1 + 1));
    let (_, cold) = restore(&mut dev);
    assert_eq!(cold.stat_path(FILE).unwrap().times, dates);
    assert_eq!(cold.stat_path(FILE).unwrap().permissions.0, 0o755);
}

#[test]
fn private_dates_never_overlap_a_filename_or_an_extended_record() {
    let (mut dev, mut disk, mut mem) = seeded();
    for len in [27, 28, 55, 56, 57, 122] {
        let name = alloc::format!("{}OT1", "z".repeat(len - 3));
        let path = alloc::format!("/home/user/{name}");
        DesktopFiles::bind(&mut mem, 1000)
            .unwrap()
            .open(&path, AccessRequest::WRITE, Some(0o600), true, false, false)
            .unwrap();
        let dates = touch(&mut mem, &path, 25, [Some(9), None]);
        sync(&mut disk, &mut dev, &mut mem);
        let expected = if len <= 27 {
            dates
        } else {
            FileTimes::default()
        };
        let mut entry = *disk.find_inode(&path).unwrap();
        assert_eq!(entry.home_times, expected);
        entry.home_times = dates;
        let raw = encode_inode(&entry);
        if len == 27 {
            for at in (12..68).chain(72..INODE_SIZE) {
                let mut broken = raw;
                broken[at] ^= 1;
                assert_eq!(decode_inode(&broken).home_mode, Some(0), "byte {at}");
            }
        }
        let decoded = decode_inode(&raw);
        assert_eq!(decoded.home_times, expected);
        assert_eq!(decoded.home_mode, entry.home_mode);
        assert_eq!(decoded.name, entry.name);
        (disk, mem) = restore(&mut dev);
        let meta = mem.stat_path(&path).unwrap();
        assert_eq!(meta.times, expected);
        if len <= 56 {
            assert_eq!(meta.permissions.0, 0o600);
        }
    }
}

#[test]
fn dates_reject_noncanonical_records_even_when_the_checksum_matches() {
    let (_, disk, _) = seeded();
    let mut entry = *disk.find_inode(FILE).unwrap();
    entry.home_times = FileTimes {
        accessed_ns: Some(-1),
        modified_ns: None,
        changed_ns: i64::MAX,
    };
    let bytes = encode_inode(&entry);
    assert_eq!(decode_inode(&bytes), entry);
    for i in 0..INODE_SIZE {
        let mut changed = bytes;
        changed[i] ^= 1;
        assert_eq!(
            decode_inode(&changed).home_times,
            FileTimes::default(),
            "byte {i}"
        );
    }
    for (at, value) in [
        (0, 0),
        (12, 0xff),
        (68, 1),
        (84, 8),
        (84, 0),
        (86, 1),
        (96, 2),
        (112, 1),
        (123, 1),
    ] {
        let mut bad = bytes;
        bad[at] = value;
        let check = crate::portable::crc32(&bad[..124]);
        bad[124..].copy_from_slice(&check.to_le_bytes());
        let entry = decode_inode(&bad);
        assert_eq!(entry.home_times, FileTimes::default(), "byte {at}");
        assert_eq!(entry.home_mode, None);
    }
}
