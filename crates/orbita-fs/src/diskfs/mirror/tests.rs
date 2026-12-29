use super::*;
use crate::{BlockSize, FsCapabilities, VolumeId};
mod replace;
mod literal;
mod permissions;

const ROOTS: &[&str] = &["/home", "/etc", "/var"];
fn include(path: &str) -> bool {
    !matches!(path, "/etc/private" | "/apps" | manual_packages::DIRECTORY)
}
struct Disk {
    blocks: Vec<[u8; SECTOR]>,
    reads: usize,
    writes: usize,
    fail_read: Option<u32>,
    fail_write: Option<u32>,
}
impl SectorDevice for Disk {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
        self.reads += 1;
        if self.fail_read == Some(lba) {
            return false;
        }
        *out = self.blocks[lba as usize];
        true
    }
    fn write_sector(&mut self, lba: u32, data: &[u8; SECTOR]) -> bool {
        self.writes += 1;
        if self.fail_write == Some(lba) {
            return false;
        }
        self.blocks[lba as usize] = *data;
        true
    }
}
fn ram() -> MemoryVolume {
    MemoryVolume::new(
        VolumeId(0),
        BlockSize(512),
        4096,
        FsCapabilities {
            block_size: BlockSize(512),
            features: &[],
        },
    )
}
fn setup() -> (Disk, OrbitaDiskFs, MemoryVolume) {
    let mut dev = Disk {
        blocks: vec![[0; SECTOR]; 1024],
        reads: 0,
        writes: 0,
        fail_read: None,
        fail_write: None,
    };
    OrbitaDiskFs::format(&mut dev, 1024).unwrap();
    let mut fs = OrbitaDiskFs::mount(&mut dev).unwrap();
    assert!(fs.write_file(&mut dev, "/home/old", b"old"));
    let mut memory = ram();
    assert_eq!(
        fs.restore_mirror(&mut dev, &mut memory, ROOTS, include)
            .failed,
        0
    );
    (dev, fs, memory)
}

#[test]
fn idle_and_unrelated_mutations_do_no_io_even_with_large_files() {
    let (mut dev, mut fs, mut memory) = setup();
    memory
        .replace_file_path("/home/large", &vec![9; 240 * 1024])
        .unwrap();
    assert_eq!(fs.flush_mirror(&mut dev, &memory).saved, 1);
    let before = (dev.reads, dev.writes);
    for _ in 0..128 {
        assert_eq!(
            fs.poll_mirror(&mut dev, &memory, 8),
            MirrorReport::default()
        );
    }
    memory.create_dir_all("/apps").unwrap();
    memory.replace_file_path("/apps/one", b"session").unwrap();
    memory.read_file_path("/home/large").unwrap();
    assert_eq!(fs.flush_mirror(&mut dev, &memory), MirrorReport::default());
    assert_eq!((dev.reads, dev.writes), before);
    memory.replace_file_path("/home/old", b"new").unwrap();
    assert_eq!(fs.flush_mirror(&mut dev, &memory).saved, 1);
    assert_eq!(dev.reads - before.0, 2); // old chain and inode sector only
    assert_eq!(fs.read_file(&mut dev, "/home/old").unwrap(), b"new");
}

#[test]
fn rename_delete_and_empty_folders_survive_cold_mount() {
    let (mut dev, mut fs, mut memory) = setup();
    memory.create_dir_all("/home/folder/empty").unwrap();
    memory.create_dir_all("/home/удалить").unwrap();
    assert_eq!(fs.flush_mirror(&mut dev, &memory).saved, 3);
    memory.rename_path("/home/old", "/home/folder/new").unwrap();
    memory.remove_path("/home/удалить").unwrap();
    let report = fs.flush_mirror(&mut dev, &memory);
    assert_eq!((report.saved, report.removed, report.failed), (1, 2, 0));
    let mut cold = OrbitaDiskFs::mount(&mut dev).unwrap();
    let mut next = ram();
    assert_eq!(
        cold.restore_mirror(&mut dev, &mut next, ROOTS, include)
            .failed,
        0
    );
    assert!(
        next.list_path("/home/folder/empty")
            .unwrap()
            .entries
            .is_empty()
    );
    assert!(next.stat_path("/home/old").is_err());
    assert!(next.stat_path("/home/удалить").is_err());
    assert_eq!(next.read_file_path("/home/folder/new").unwrap(), b"old");
    for path in ["/home/folder/new", "/home/folder/empty", "/home/folder"] {
        next.remove_path(path).unwrap();
    }
    assert_eq!(cold.flush_mirror(&mut dev, &next).removed, 3);
    assert!(
        OrbitaDiskFs::mount(&mut dev)
            .unwrap()
            .list_dir("/home")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn failed_moves_keep_source_until_a_later_successful_batch() {
    let (mut dev, mut fs, mut memory) = setup();
    memory.rename_path("/home/old", "/home/new").unwrap();
    let fill = vec![4; fs.free_blocks_count() as usize * BLOCK_PAYLOAD];
    assert!(fs.write_file(&mut dev, "/fill", &fill));
    let report = fs.flush_mirror(&mut dev, &memory);
    assert_eq!((report.failed, report.removed), (1, 0));
    let cold = OrbitaDiskFs::mount(&mut dev).unwrap();
    assert_eq!(cold.read_file(&mut dev, "/home/old").unwrap(), b"old");
    assert!(cold.read_file(&mut dev, "/home/new").is_none());
    assert!(fs.delete_file(&mut dev, "/fill"));
    assert_eq!(fs.flush_mirror(&mut dev, &memory).removed, 1);
    assert_eq!(fs.read_file(&mut dev, "/home/new").unwrap(), b"old");
}

#[test]
fn same_length_mid_transfer_edit_does_not_mix_two_generations() {
    let (mut dev, mut fs, mut memory) = setup();
    let count = 20 * BLOCK_PAYLOAD;
    let before = fs.free_blocks_count();
    memory
        .replace_file_path("/home/old", &vec![5; count])
        .unwrap();
    assert!(fs.poll_mirror(&mut dev, &memory, 2).pending);
    assert_eq!(fs.read_file(&mut dev, "/home/old").unwrap(), b"old");
    memory
        .replace_file_path("/home/old", &vec![8; count])
        .unwrap();
    for _ in 0..10 {
        let writes = dev.writes;
        assert!(fs.poll_mirror(&mut dev, &memory, 2).pending);
        assert!(dev.writes - writes <= 2);
        assert_eq!(fs.read_file(&mut dev, "/home/old").unwrap(), b"old");
    }
    assert_eq!(fs.poll_mirror(&mut dev, &memory, 2).saved, 1);
    let cold = OrbitaDiskFs::mount(&mut dev).unwrap();
    assert_eq!(cold.free_blocks_count(), before - 19);
    assert_eq!(
        cold.read_file(&mut dev, "/home/old").unwrap(),
        vec![8; count]
    );
}

#[test]
fn cannot_delete_data_that_was_not_restored_or_a_reused_disk_slot() {
    let (mut dev, fs, _) = setup();
    let block = fs.find_inode("/home/old").unwrap().first_block;
    let mut fs = OrbitaDiskFs::mount(&mut dev).unwrap();
    let mut memory = ram();
    dev.fail_read = Some(block);
    assert_eq!(
        fs.restore_mirror(&mut dev, &mut memory, ROOTS, include)
            .failed,
        1
    );
    dev.fail_read = None;
    memory.replace_file_path("/home/old", b"fallback").unwrap();
    assert_eq!(fs.flush_mirror(&mut dev, &memory).failed, 1);
    assert_eq!(fs.read_file(&mut dev, "/home/old").unwrap(), b"old");
    let mut fs = OrbitaDiskFs::mount(&mut dev).unwrap();
    let mut memory = ram();
    fs.restore_mirror(&mut dev, &mut memory, ROOTS, include);
    assert!(fs.delete_file(&mut dev, "/home/old"));
    assert!(fs.write_file(&mut dev, "/home/old", b"external"));
    memory.remove_path("/home/old").unwrap();
    assert_eq!(fs.flush_mirror(&mut dev, &memory).failed, 1);
    assert_eq!(fs.flush_mirror(&mut dev, &ram()).failed, 1);
    assert_eq!(fs.read_file(&mut dev, "/home/old").unwrap(), b"external");
}

#[test]
fn private_subtrees_and_symlink_cycles_are_never_traversed() {
    let (mut dev, mut fs, _) = setup();
    assert!(fs.write_file(&mut dev, "/etc/private/key", b"secret"));
    assert!(fs.write_file(&mut dev, "/bin/test", b"system"));
    let mut fs = OrbitaDiskFs::mount(&mut dev).unwrap();
    let mut memory = ram();
    fs.restore_mirror(&mut dev, &mut memory, ROOTS, include);
    assert!(memory.stat_path("/etc/private").is_err());
    assert_eq!(memory.read_file_path("/bin/test").unwrap(), b"system");
    memory.create_dir_all("/etc/private").unwrap();
    memory
        .replace_file_path("/etc/private/key", b"ignored")
        .unwrap();
    memory
        .create_symlink_path("/home/link", "/etc/private/key")
        .unwrap();
    memory.create_symlink_path("/home/loop", "/home").unwrap();
    memory
        .create_hard_link_path("/home/old", "/home/other")
        .unwrap();
    memory.replace_file_path("/home/other", b"linked").unwrap();
    assert_eq!(fs.flush_mirror(&mut dev, &memory).saved, 2);
    assert_eq!(
        fs.read_file(&mut dev, "/etc/private/key").unwrap(),
        b"secret"
    );
    assert_eq!(fs.read_file(&mut dev, "/home/old").unwrap(), b"linked");
    assert_eq!(fs.read_file(&mut dev, "/home/other").unwrap(), b"linked");
    assert!(fs.find_inode("/home/loop").is_none());
    assert!(fs.find_inode("/home/link").is_none());
}

#[test]
fn rejected_directory_move_leaves_descendants_visible() {
    let (mut dev, mut fs, mut memory) = setup();
    memory.create_dir_all("/home/a/b").unwrap();
    memory
        .create_symlink_path("/home/link", "/home/a/b")
        .unwrap();
    memory
        .replace_file_path("/home/a/item", b"contents")
        .unwrap();
    assert_eq!(fs.flush_mirror(&mut dev, &memory).failed, 0);
    for destination in ["/home/a/b/reparent", "/home/link/alias"] {
        assert!(memory.rename_path("/home/a", destination).is_err());
        assert_eq!(memory.read_file_path("/home/a/item").unwrap(), b"contents");
    }
    assert_eq!(fs.flush_mirror(&mut dev, &memory), MirrorReport::default());
}

#[test]
fn interrupted_unlinks_neither_discard_the_inode_nor_release_a_partial_chain() {
    for fail in 0..3 {
        let (mut dev, mut fs, _) = setup();
        let bytes = vec![9; BLOCK_PAYLOAD * 4];
        assert!(fs.write_file(&mut dev, "/home/old", &bytes));
        let slot = fs.resolve_index("/home/old").unwrap();
        let chain = fs.read_exact_chain(&mut dev, fs.inodes[slot]).unwrap();
        let before = fs.free_blocks_count();
        let inode_sector = fs.inode_table_sector + (slot / INODES_PER_SECTOR) as u32;
        match fail {
            0 => dev.fail_read = Some(chain[2]),
            1 => dev.fail_write = Some(inode_sector),
            _ => dev.fail_read = Some(inode_sector),
        }
        assert!(!fs.delete_file(&mut dev, "/home/old"));
        dev.fail_write = None;
        dev.fail_read = None;
        assert_eq!(fs.free_blocks_count(), before);
        assert_eq!(fs.read_file(&mut dev, "/home/old").unwrap(), bytes);
        let cold = OrbitaDiskFs::mount(&mut dev).unwrap();
        assert_eq!(cold.free_blocks_count(), before);
        assert_eq!(cold.read_file(&mut dev, "/home/old").unwrap(), bytes);
    }
}

#[test]
fn cancelled_copy_releases_staging_sectors_even_after_an_unrelated_commit() {
    let (mut dev, mut fs, mut memory) = setup();
    let before = fs.free_blocks_count();
    memory
        .replace_file_path("/home/new", &vec![1; 9000])
        .unwrap();
    assert!(fs.poll_mirror(&mut dev, &memory, 1).pending);
    assert!(fs.write_file(&mut dev, "/foreign", b"other"));
    memory.remove_path("/home/new").unwrap();
    assert_eq!(fs.flush_mirror(&mut dev, &memory), MirrorReport::default());
    let cold = OrbitaDiskFs::mount(&mut dev).unwrap();
    assert_eq!(cold.free_blocks_count(), before - 1);
    assert!(cold.find_inode("/home/new").is_none());
    assert_eq!(cold.read_file(&mut dev, "/foreign").unwrap(), b"other");
}

#[test]
fn consecutive_data_blocks_use_one_request_up_to_the_budget_and_stop_at_gaps() {
    #[derive(Default)]
    struct Runs(Vec<(u32, usize)>);
    impl SectorDevice for Runs {
        fn read_sector(&mut self, _lba: u32, _out: &mut [u8; SECTOR]) -> bool {
            unreachable!()
        }
        fn write_sector(&mut self, _lba: u32, _data: &[u8; SECTOR]) -> bool {
            unreachable!()
        }
        fn write_sectors(&mut self, lba: u32, data: &[u8]) -> bool {
            self.0.push((lba, data.len() / SECTOR));
            true
        }
    }
    let mut runs = Runs::default();
    let chain = [5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 50, 51, 52, 53];
    let data = vec![3; BLOCK_PAYLOAD * chain.len() - 1];
    for (start, budget, count) in [(0, 128, 8), (8, 8, 2), (10, 3, 3), (13, 8, 1)] {
        assert_eq!(
            OrbitaDiskFs::write_run(&mut runs, &chain, start, &data, budget),
            Some(count)
        );
    }
    assert_eq!(runs.0, [(5, 8), (13, 2), (50, 3), (53, 1)]);
}

#[test]
fn accounts_background_sync_uses_physical_homes_and_survives_a_remount() {
    let (mut dev, mut fs, mut memory) = setup();
    for (uid, home, payload) in [
        (1000, [0; 16], b"first" as &[u8]),
        (1001, [7; 16], b"second"),
    ] {
        memory.select_desktop_home(uid, home, false).unwrap();
        memory.replace_file_path("/home/user/note", payload).unwrap();
        // A legacy caller must see a failure, never a deletion plan.
        assert_eq!(fs.poll_mirror(&mut dev, &memory, 8).failed, 1);
        for i in 0..32 {
            let report = fs.poll_desktop_mirror(&mut dev, &mut memory, 1);
            assert_eq!((report.removed, report.failed), (0, 0));
            assert_eq!(memory.read_file_path("/home/user/note").unwrap(), payload);
            if !report.pending {
                break;
            }
            assert!(i < 31);
        }
    }
    let mut next = OrbitaDiskFs::mount(&mut dev).unwrap();
    let mut restored = ram();
    let report = next.restore_mirror(&mut dev, &mut restored, ROOTS, include);
    assert_eq!(report.failed, 0);
    assert_eq!(restored.read_file_path("/home/old").unwrap(), b"old");
    for (uid, home, payload) in [
        (1001, [7; 16], b"second" as &[u8]),
        (1000, [0; 16], b"first"),
    ] {
        restored.select_desktop_home(uid, home, false).unwrap();
        assert_eq!(restored.read_file_path("/home/user/note").unwrap(), payload);
        assert_eq!(restored.stat_path("/home/user/note").unwrap().uid, uid);
    }
}

struct Requests<'a> {
    disk: &'a mut Disk,
    reads: Vec<(u32, usize)>,
}

impl SectorDevice for Requests<'_> {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
        self.reads.push((lba, 1));
        self.disk.read_sector(lba, out)
    }

    fn read_sectors(&mut self, lba: u32, out: &mut [u8]) -> bool {
        self.reads.push((lba, out.len() / SECTOR));
        self.disk.read_sectors(lba, out)
    }

    fn write_sector(&mut self, _: u32, _: &[u8; SECTOR]) -> bool {
        panic!("workspace restore must not write")
    }
}

#[test]
fn cold_workspace_batches_then_checks_each_successor_and_short_tail() {
    let (mut disk, mut fs, _) = setup();
    let data: Vec<_> = (0..130 * BLOCK_PAYLOAD - 3).map(|i| i as u8).collect();
    assert!(fs.write_file(&mut disk, "/home/large", &data));
    let mut cold = OrbitaDiskFs::mount(&mut disk).unwrap();
    let first = cold.find_inode("/home/large").unwrap().first_block;
    let mut io = Requests {
        disk: &mut disk,
        reads: vec![],
    };
    let mut memory = ram();
    assert_eq!(
        cold.restore_mirror(&mut io, &mut memory, ROOTS, include)
            .failed,
        0
    );
    assert_eq!(memory.read_file_path("/home/large").unwrap(), data);
    // One other file, /home/old, uses a single sector.
    io.reads.retain(|&(_, count)| count > 1);
    assert_eq!(io.reads, [(first, 64), (first + 64, 64), (first + 128, 2)]);
}

#[test]
fn failed_middle_sector_never_publishes_or_truncates_a_file() {
    let (mut disk, mut fs, _) = setup();
    let bytes = vec![37; 130 * BLOCK_PAYLOAD - 1];
    let file = "/home/data";
    assert!(fs.write_file(&mut disk, file, &bytes));
    let mut cold = OrbitaDiskFs::mount(&mut disk).unwrap();
    let first = cold.find_inode(file).unwrap().first_block;
    disk.fail_read = Some(first + 78);
    let mut io = Requests {
        disk: &mut disk,
        reads: vec![],
    };
    let mut memory = ram();
    assert_eq!(
        cold.restore_mirror(&mut io, &mut memory, ROOTS, include)
            .failed,
        1
    );
    assert_eq!(memory.read_file_path(file), Err(FsError::NotFound));
    assert!(io.reads.contains(&(first + 64, 64)));
    assert!(io.reads.contains(&(first + 78, 1)));
    io.disk.fail_read = None;
    assert_eq!(cold.flush_mirror(io.disk, &memory).failed, 0);
    assert_eq!(cold.read_file(io.disk, file).unwrap(), bytes);
}

#[test]
fn read_ahead_obeys_fragmentation_and_ignores_unrelated_errors() {
    let (mut disk, mut fs, _) = setup();
    let file = "/home/split";
    let bytes: Vec<_> = (0..3 * BLOCK_PAYLOAD).map(|i| i as u8).collect();
    assert!(fs.write_file(&mut disk, file, &bytes));
    assert!(fs.write_file(&mut disk, "/home/other", b"private"));
    let first = fs.find_inode(file).unwrap().first_block;
    // Swap physical locations of another file and the middle sector.
    let other = fs.resolve_index("/home/other").unwrap();
    let middle = fs.inodes[other].first_block;
    assert_eq!(middle, first + 3);
    fs.inodes[other].first_block = first + 1;
    disk.blocks.swap((first + 1) as usize, middle as usize);
    disk.blocks[first as usize][..8].copy_from_slice(&u64::from(middle).to_le_bytes());
    assert_eq!(fs.read_file(&mut disk, "/home/other").unwrap(), b"private");
    for failure in [None, Some(first + 1)] {
        disk.fail_read = failure;
        let mut io = Requests {
            disk: &mut disk,
            reads: vec![],
        };
        assert_eq!(
            fs.read_file_checked(&mut io, file, bytes.len()),
            Ok(bytes.clone())
        );
        assert_eq!(io.reads[0], (first, 3));
        assert!(io.reads.contains(&(middle, 1)));
    }
}

#[test]
fn restored_file_is_an_independent_version_across_a_second_save() {
    let (mut disk, mut fs, _) = setup();
    let path = "/home/version";
    let bytes = vec![0x31; 133 * BLOCK_PAYLOAD + 7];
    assert!(fs.write_file(&mut disk, path, &bytes));
    let mut cold = OrbitaDiskFs::mount(&mut disk).unwrap();
    let mut memory = ram();
    assert_eq!(
        cold.restore_mirror(&mut disk, &mut memory, ROOTS, include).failed,
        0
    );
    let snapshot = memory.file_version(path).unwrap();
    assert_eq!(snapshot.as_slice(), bytes.as_slice());
    assert!(alloc::sync::Arc::ptr_eq(
        &snapshot,
        &memory.file_version(path).unwrap()
    ));
    memory.replace_file_path(path, b"saved").unwrap();
    assert_eq!(cold.flush_mirror(&mut disk, &memory).failed, 0);
    assert_eq!(cold.read_file(&mut disk, path).unwrap(), b"saved");
    assert_eq!(snapshot.as_slice(), bytes.as_slice());
}

#[test]
fn telegram_entries_and_long_utf8_directories_survive_a_fresh_mount() {
    let (mut dev, mut fs, mut memory) = setup();
    let app = format!("org.telegram.desktop._{}", "a".repeat(32));
    let dir = format!("/home/{}", "界".repeat(85));
    let mut paths = vec![
        format!("/home/.local/share/applications/{app}.desktop"),
        format!("/home/.local/share/dbus-1/services/{app}.service"),
        format!("{dir}/{}", "λ".repeat(127)),
    ];
    for path in &paths {
        memory.create_dir_all(path.rsplit_once('/').unwrap().0).unwrap();
        memory.replace_file_path(path, path.as_bytes()).unwrap();
    }
    assert_eq!(fs.flush_mirror(&mut dev, &memory).failed, 0);
    let old = paths.pop().unwrap();
    let new = format!("{dir}/{}", "a".repeat(255));
    memory.rename_path(&old, &new).unwrap();
    let report = fs.flush_mirror(&mut dev, &memory);
    assert_eq!((report.saved, report.removed, report.failed), (1, 1, 0));
    let mut cold = OrbitaDiskFs::mount(&mut dev).unwrap();
    let mut next = ram();
    assert_eq!(cold.restore_mirror(&mut dev, &mut next, ROOTS, include).failed, 0);
    for path in &paths {
        assert_eq!(next.read_file_path(path).unwrap(), path.as_bytes());
    }
    assert_eq!(next.read_file_path(&new).unwrap(), old.as_bytes());
    assert!(next.stat_path(&old).is_err());
    assert_eq!(cold.flush_mirror(&mut dev, &next), MirrorReport::default());
}
