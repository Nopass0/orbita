// Disk traffic and cache invalidation for the package launch path.
use alloc::sync::Arc;

struct Counted<'a> {
    inner: &'a mut Scratch,
    calls: usize,
    sectors: usize,
    only_one: bool,
}

impl<'a> Counted<'a> {
    fn new(inner: &'a mut Scratch) -> Self {
        Self {
            inner,
            calls: 0,
            sectors: 0,
            only_one: false,
        }
    }
}

impl SectorDevice for Counted<'_> {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
        self.calls += 1;
        self.sectors += 1;
        self.inner.read_sector(lba, out)
    }

    fn read_sectors(&mut self, lba: u32, out: &mut [u8]) -> bool {
        self.calls += 1;
        if self.only_one && out.len() > SECTOR {
            return false;
        }
        self.sectors += out.len() / SECTOR;
        self.inner.read_sectors(lba, out)
    }

    fn write_sector(&mut self, lba: u32, data: &[u8; SECTOR]) -> bool {
        self.inner.write_sector(lba, data)
    }
}

#[test]
fn cold_launch_batches_once_then_pins_the_committed_version() {
    let (mut disk, mut fs) = volume();
    let key = PackageName::parse("editor").unwrap();
    let bytes: Vec<_> = (0..BLOCK_PAYLOAD * 130 - 5).map(|i| i as u8).collect();
    ManualPackageStore::new(&mut fs, &mut disk)
        .save(key, &bytes)
        .unwrap();
    let mut fs = OrbitaDiskFs::mount(&mut disk).unwrap();
    let mut disk = Counted::new(&mut disk);
    let mut store = ManualPackageStore::new(&mut fs, &mut disk);
    let first = store.load_for_launch(key).unwrap().unwrap();
    assert_eq!(&*first, &bytes);
    assert_eq!((store.device.calls, store.device.sectors), (3, 130));
    let second = store.load_for_launch(key).unwrap().unwrap();
    assert!(Arc::ptr_eq(&first, &second));
    assert_eq!((store.device.calls, store.device.sectors), (3, 130));
    store.device.only_one = true;
    assert_eq!(store.load(key), Ok(Some(bytes)));
    assert_eq!(store.device.sectors, 260);
}

#[test]
fn version_changes_only_on_commit_and_never_survives_a_reused_slot() {
    let (mut disk, mut fs) = volume();
    let key = PackageName::parse("paint").unwrap();
    let old = Arc::new(vec![33; 1457]);
    let new = Arc::new(vec![77; 1457]);
    let mut store = ManualPackageStore::new(&mut fs, &mut disk);
    store.save_version(key, old.clone()).unwrap();
    store.begin_install_version(key, new.clone()).unwrap();
    assert!(matches!(store.poll_install(1), Ok(Progress::Writing(_))));
    assert!(Arc::ptr_eq(
        &old,
        &store.load_for_launch(key).unwrap().unwrap()
    ));
    assert!(store.cancel_install());
    assert!(Arc::ptr_eq(
        &old,
        &store.load_for_launch(key).unwrap().unwrap()
    ));
    store.begin_install_version(key, new.clone()).unwrap();
    while let Progress::Writing(_) = store.poll_install(1).unwrap() {}
    assert!(Arc::ptr_eq(
        &new,
        &store.load_for_launch(key).unwrap().unwrap()
    ));
    assert!(store.fs.write_file(store.device, &key.path(), &old));
    assert_eq!(store.load_for_launch(key), Ok(Some(old)));
    store.remove(key).unwrap();
    assert_eq!(store.load_for_launch(key), Ok(None));
    store.save(key, &new).unwrap();
    assert_eq!(store.load_for_launch(key), Ok(Some(new)));
}

#[test]
fn fragmented_successors_only_copy_linked_data_and_invalid_chains_invalidate_cache() {
    let (mut disk, mut fs) = volume();
    let key = PackageName::parse("player").unwrap();
    let mut store = ManualPackageStore::new(&mut fs, &mut disk);
    let mut bytes = vec![0; BLOCK_PAYLOAD * 4];
    for (n, chunk) in bytes.chunks_mut(BLOCK_PAYLOAD).enumerate() {
        chunk.fill(n as u8);
    }
    store.save(key, &bytes).unwrap();
    let first = store.fs.find_inode(&key.path()).unwrap().first_block as usize;
    let sector = |n: usize| (first as u64 + n as u64).to_le_bytes();
    store.device.data[first][..8].copy_from_slice(&sector(2));
    store.device.data[first + 2][..8].copy_from_slice(&sector(1));
    store.device.data[first + 1][..8].copy_from_slice(&sector(3));
    let value = store.load_for_launch(key).unwrap().unwrap();
    let seen: Vec<_> = value.chunks(BLOCK_PAYLOAD).map(|b| b[0]).collect();
    assert_eq!(seen, [0, 2, 1, 3]);
    for end in [sector(0), sector(1), u64::MAX.to_le_bytes(), sector(4)] {
        store.device.data[first + 3][..8].copy_from_slice(&end);
        assert_eq!(store.load(key), Err(Error::InvalidRecord));
        assert_eq!(store.load_for_launch(key), Err(Error::InvalidRecord));
    }
    for broken in [0, u64::MAX, first as u64, first as u64 + 4] {
        store.device.data[first][..8].copy_from_slice(&broken.to_le_bytes());
        assert_eq!(store.load(key), Err(Error::InvalidRecord));
    }
}
