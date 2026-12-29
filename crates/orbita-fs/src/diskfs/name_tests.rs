use super::*;
use alloc::format;

fn volume() -> (RamDisk, OrbitaDiskFs) {
    let mut disk = RamDisk::new(1024);
    OrbitaDiskFs::format(&mut disk, 1024).unwrap();
    let fs = OrbitaDiskFs::mount(&mut disk).unwrap();
    (disk, fs)
}

#[test]
fn long_utf8_components_have_exact_bounds_and_never_alias_legacy_prefixes() {
    let (mut disk, mut fs) = volume();
    let initial = fs.free_blocks_count();
    let prefix = "p".repeat(56);
    let mut files = vec![prefix.clone()];
    for n in [57, 60, 91, 92, 93, 254, 255] {
        files.push(format!("{prefix}{}", "s".repeat(n - 56)));
    }
    // Both boundaries can bisect a UTF-8 sequence.
    files.push(format!("{}ёж{}🌕", "э".repeat(19), "🙂".repeat(13)));
    for file in &files {
        assert!(fs.write_file(&mut disk, file, file.as_bytes()));
    }
    let overflow = files.iter().filter(|f| f.len() > 92).count() as u32;
    assert_eq!(
        fs.free_blocks_count(),
        initial - files.len() as u32 - overflow
    );
    let slot = fs.resolve_index(&prefix).unwrap();
    let short = encode_inode(&fs.inodes[slot]);
    assert_eq!(&short[12..68], prefix.as_bytes());
    assert!(short[76..].iter().all(|b| *b == 0));
    assert!(!fs.write_file(&mut disk, &"n".repeat(256), b"bad"));
    assert!(!fs.create_dir(&mut disk, &"я".repeat(128)));
    assert!(!fs.write_file(&mut disk, &format!("{}\0z", "x".repeat(65)), b"bad"));
    let mut cold = OrbitaDiskFs::mount(&mut disk).unwrap();
    assert_eq!(cold.list_dir("/").unwrap(), files);
    for file in &files {
        assert_eq!(
            cold.read_file(&mut disk, file).as_deref(),
            Some(file.as_bytes())
        );
        if file.len() > 56 {
            assert!(!cold.find_inode(file).unwrap().matches_name(&prefix));
        }
        assert!(cold.write_file(&mut disk, file, b"second"));
    }
    assert_eq!(cold.free_blocks_count(), fs.free_blocks_count());
    for file in files.iter().rev() {
        assert_eq!(cold.read_file(&mut disk, file).unwrap(), b"second");
        assert!(cold.delete_file(&mut disk, file));
    }
    assert_eq!(
        OrbitaDiskFs::mount(&mut disk).unwrap().free_blocks_count(),
        initial
    );
}

#[test]
fn names_and_payloads_cannot_borrow_each_others_blocks() {
    let (mut disk, mut fs) = volume();
    let folder = "я".repeat(76);
    let path = format!("{folder}/file");
    assert!(fs.write_file(&mut disk, &path, b"ok"));
    let dir = fs.resolve_index(&folder).unwrap();
    let block = u32::from_le_bytes(fs.inodes[dir].name[12..16].try_into().unwrap());
    let mut cold = OrbitaDiskFs::mount(&mut disk).unwrap();
    let entry = cold.resolve_index(&path).unwrap();
    assert_eq!(cold.read_file(&mut disk, &path).unwrap(), b"ok");
    cold.inodes[entry].first_block = block;
    let reads = disk.read_attempts;
    assert!(cold.read_file(&mut disk, &path).is_none());
    assert!(!cold.delete_file(&mut disk, &path));
    assert!(!cold.write_file(&mut disk, &path, b"changed"));
    assert_eq!(reads, disk.read_attempts);
}

#[test]
fn corrupt_names_fail_on_cold_mount_without_writes() {
    for len in [57, 92, 93, 255] {
        let (mut disk, mut fs) = volume();
        let name = "n".repeat(len);
        assert!(fs.create_dir(&mut disk, &name));
        let slot = fs.resolve_index(&name).unwrap();
        let block = u32::from_le_bytes(fs.inodes[slot].name[12..16].try_into().unwrap());
        let sector = fs.inode_table_sector as usize + slot / INODES_PER_SECTOR;
        let offset = (slot % INODES_PER_SECTOR) * INODE_SIZE;
        let good = disk.sectors.clone();
        let mut cases = vec![
            (sector, offset + 19),
            (sector, offset + 20),
            (sector, offset + 24),
            (sector, offset + 28),
            (sector, offset + 76),
            (sector, offset + 127),
        ];
        if len > 92 {
            cases.extend([
                (block as usize, 0),
                (block as usize, 8),
                (block as usize, 16),
                (block as usize, 511),
            ]);
        }
        for (at, pos) in cases {
            disk.sectors[at][pos] ^= 1;
            let bad = disk.sectors.clone();
            assert!(matches!(
                OrbitaDiskFs::mount(&mut disk),
                Err(MountError::GeometryInvalid)
            ));
            assert_eq!(disk.sectors, bad);
            disk.sectors.clone_from(&good);
        }
    }
}

#[test]
fn a_failed_name_write_does_not_publish_or_consume_a_file() {
    let (mut disk, mut fs) = volume();
    let initial = fs.free_blocks_count();
    let name = "q".repeat(135);
    disk.fail_on_write = Some(fs.data_start_block + 1);
    assert!(!fs.write_file(&mut disk, &name, b"body"));
    assert!(fs.find_inode(&name).is_none());
    assert_eq!(fs.free_blocks_count(), initial);
    disk.fail_on_write = Some(fs.bitmap_sector);
    assert!(!fs.create_dir(&mut disk, &name));
    assert!(fs.find_inode(&name).is_none());
    assert_eq!(fs.free_blocks_count(), initial);
    disk.fail_on_write = Some(fs.inode_table_sector);
    assert!(!fs.create_dir(&mut disk, &name));
    assert!(fs.find_inode(&name).is_none());
    // A failed inode publication is ambiguous and must quarantine the block.
    assert_eq!(fs.free_blocks_count(), initial - 1);
    disk.fail_on_write = None;
    assert!(fs.write_file(&mut disk, "ok", b"short"));
    let cold = OrbitaDiskFs::mount(&mut disk).unwrap();
    assert_eq!(cold.read_file(&mut disk, "ok").unwrap(), b"short");
    assert!(cold.find_inode(&name).is_none());
}
