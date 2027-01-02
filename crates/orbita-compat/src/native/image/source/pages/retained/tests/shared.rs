//! A mapping pins an existing verified allocation, including on the first miss.
use super::*;

#[test]
fn first_read_and_second_pin_share_storage_until_expiry() {
    let block = BlockSize(PAGE as u32);
    let mut fs = MemoryVolume::new(
        VolumeId(1),
        block,
        4096,
        FsCapabilities {
            block_size: block,
            features: &[],
        },
    );
    fs.create_dir_all("/programs").unwrap();
    let path = "/programs/app";
    let (disk, file) = fixture();
    let receipt = file
        .source
        .install_retained(&mut fs, path, || usize::MAX)
        .unwrap();
    let owner = fs.file_source(path).unwrap();
    assert_eq!(disk.calls.load(SeqCst), 0);
    let first = owner.try_shared_block(GROUP).unwrap().unwrap();
    assert_eq!(first.len(), GROUP);
    assert!(
        first
            .iter()
            .enumerate()
            .all(|(i, b)| *b == value(i + GROUP))
    );
    let second = owner.try_shared_block(GROUP).unwrap().unwrap();
    assert!(Arc::ptr_eq(&first, &second));
    let mut part = [0; 29];
    owner.read_at(GROUP + 7, &mut part).unwrap();
    assert_eq!(part, second[7..36]);
    assert_eq!(disk.calls.load(SeqCst), 1);
    receipt.collect_retained(11);
    receipt.collect_retained(11 + GRACE_MS);
    let after = owner.try_shared_block(GROUP).unwrap().unwrap();
    assert_eq!(disk.calls.load(SeqCst), 2);
    assert_eq!(first, after);
    assert!(!Arc::ptr_eq(&first, &after));
}

#[test]
fn overlapping_or_low_memory_ranges_decline_before_device_access() {
    let (disk, mut file) = fixture();
    assert_eq!(file.try_shared_block(1), Err(FsError::Corrupted));
    assert_eq!(
        file.try_shared_block(usize::MAX - PAGE + 1),
        Err(FsError::Corrupted)
    );
    assert_eq!(file.try_shared_block(2 * GROUP), Err(FsError::Corrupted));
    file.free = || HEADROOM;
    assert!(file.try_shared_block(0).unwrap().is_none());
    assert_eq!(disk.calls.load(SeqCst), 0);
    file.free = || usize::MAX;
    let mut pair = vec![0; 2 * GROUP];
    assert_eq!(file.try_read_pair_at(0, &mut pair), Ok(Some(pair.len())));
    for offset in [0, PAGE, GROUP] {
        assert!(file.try_shared_block(offset).unwrap().is_none());
    }
    let mut part = vec![0; GROUP];
    assert_eq!(file.read_at(PAGE, &mut part), Ok(GROUP));
    assert_eq!(&part, &pair[PAGE..PAGE + GROUP]);
    assert_eq!(disk.calls.load(SeqCst), 1);
}

#[test]
fn a_failed_transfer_discards_other_cached_blocks_and_is_never_retried() {
    for damage in [true, false] {
        let (disk, file) = fixture();
        let first = file.try_shared_block(0).unwrap().unwrap();
        disk.corrupt.store(damage, SeqCst);
        disk.short.store(!damage, SeqCst);
        assert!(file.try_shared_block(GROUP).is_err());
        assert!(file.range_failed());
        assert_eq!(file.cache.lock().used, 0);
        assert_eq!(first[3], value(3));
        assert_eq!(file.try_shared_block(0), Err(FsError::InvalidHandle));
        assert_eq!(disk.calls.load(SeqCst), 2);
    }
}

#[test]
fn revocation_during_lookup_never_returns_a_live_pin() {
    let (disk, file) = fixture();
    let _ = file.try_shared_block(0).unwrap().unwrap();
    disk.retire_on.store(disk.checks.load(SeqCst) + 2, SeqCst);
    assert_eq!(file.try_shared_block(0), Err(FsError::InvalidHandle));
    assert_eq!(file.cache.lock().used, 0);
    assert_eq!(disk.calls.load(SeqCst), 1);
}
