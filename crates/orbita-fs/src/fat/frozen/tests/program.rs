use super::*;

const WIDE: usize = 256 * SECTOR;

fn open(swapped: bool) -> (FatReadMount<Overlap>, Arc<Signals>) {
    let mut disk = Overlap(Partition::new(&MediaEpoch::new(SECTORS)));
    Arc::get_mut(&mut disk.0.events).unwrap().swap = swapped;
    let events = disk.0.events.clone();
    (FatReadMount::new(disk).unwrap(), events)
}

#[test]
fn program_pairs_require_an_opted_in_handle_and_an_existing_verified_map() {
    let (mount, events) = open(false);
    let file = mount.deferred(PATH, &Partition::entry()).unwrap().with_program_pairs();
    let mut dst = vec![0; WIDE];
    assert_eq!(file.try_read_pair_at(0, &mut dst), Ok(None));
    assert_eq!(file.counts(), Some(ReadCounts::default()));
    assert_eq!(events.headers.load(Ordering::SeqCst), 0);
    let plain = mount.open(PATH, &Partition::entry()).unwrap();
    assert_eq!(plain.try_read_pair_at(0, &mut dst), Ok(None));
    assert_eq!(events.body.load(Ordering::SeqCst), 0);
    // First read builds and validates the full map as before.
    assert_eq!(file.read_at(0, &mut [0; 64]), Ok(64));
    let initial = file.counts().unwrap();
    assert_eq!(file.try_read_pair_at(1, &mut dst), Ok(None));
    assert_eq!(file.try_read_pair_at(0, &mut dst[..WIDE - SECTOR]), Ok(None));
    assert_eq!(file.try_read_pair_at(usize::MAX, &mut dst), Err(FsError::Corrupted));
    assert_eq!(file.try_read_pair_at(LEN - WIDE + 1, &mut dst), Err(FsError::Corrupted));
    assert_eq!(file.counts(), Some(initial));
    for at in [0, WIDE] {
        assert_eq!(file.try_read_pair_at(at, &mut dst), Ok(Some(WIDE)));
        assert!(dst.iter().enumerate().all(|(i, &b)| b == ((at + i) % 251) as u8));
    }
    let complete = file.counts().unwrap();
    assert_eq!((complete.commands, complete.pairs, complete.sectors), (3, 2, 513));
    assert_eq!((complete.reads, complete.bytes), (3, 64 + 2 * WIDE as u64));
    assert_eq!(complete.metadata_commands, initial.metadata_commands);
    assert_eq!(events.body.load(Ordering::SeqCst), 5);
    // Even on this handle, a regular read is still two bounded commands.
    assert_eq!(file.read_at(0, &mut dst), Ok(WIDE));
    let final_counts = file.counts().unwrap();
    assert_eq!((final_counts.commands, final_counts.pairs), (5, 2));
}

#[test]
fn fragmented_wide_range_falls_back_before_io_only() {
    let (mount, events) = open(true);
    let file = mount.open(PATH, &Partition::entry()).unwrap().with_program_pairs();
    let mut dst = vec![0; WIDE];
    assert!(file.counts().unwrap().extents > 1);
    assert_eq!(file.try_read_pair_at(0, &mut dst), Ok(None));
    assert_eq!(events.body.load(Ordering::SeqCst), 0);
    assert_eq!(file.read_at(0, &mut dst[..WIDE / 2]), Ok(WIDE / 2));
    assert_eq!(file.try_read_pair_at(WIDE, &mut dst), Ok(Some(WIDE)));
    let counts = file.counts().unwrap();
    assert_eq!((counts.commands, counts.pairs, counts.sectors), (2, 1, 384));
}

#[test]
fn program_pair_fault_or_epoch_change_in_either_half_is_terminal() {
    for replaced in [false, true] {
        for nth in [1, 2] {
            let (mount, events) = open(false);
            let file = mount.open(PATH, &Partition::entry()).unwrap().with_program_pairs();
            let other = mount.open(PATH, &Partition::entry()).unwrap();
            let mut dst = vec![1; WIDE];
            (if replaced { &events.change } else { &events.fail }).store(nth, Ordering::SeqCst);
            assert_eq!(file.try_read_pair_at(0, &mut dst), Err(FsError::Device(BlockDeviceError::IoError)));
            assert!(dst.iter().all(|&b| b == 0));
            let counters = file.counts().unwrap();
            assert_eq!((counters.commands, counters.pairs, counters.sectors, counters.errors), (1, 0, 0, 1));
            assert!(file.range_failed() && other.range_failed() && !mount.is_live());
            assert!(file.try_read_pair_at(0, &mut dst).is_err());
            assert!(other.read_at(0, &mut dst[..WIDE / 2]).is_err());
            assert_eq!(events.body.load(Ordering::SeqCst), nth);
        }
    }
}

#[cfg(feature = "protected-file-work")]
#[test]
fn checked_handle_runs_work_only_during_eligible_pairs_and_never_retries() {
    use crate::{BlockSize, FsCapabilities, MemoryVolume, VolumeId};

    for (split, fail, replace) in [
        (true, 0, 0), (false, 0, 0), (false, 1, 0), (false, 2, 0),
        (false, 0, 1), (false, 0, 2),
    ] {
        let (mount, events) = open(split);
        let file = Arc::new(mount.open(PATH, &Partition::entry()).unwrap().with_program_pairs());
        let block_size = BlockSize(512);
        let mut fs = MemoryVolume::new(VolumeId(1), block_size, 1024, FsCapabilities {
            block_size, features: &[],
        });
        fs.install_source(PATH, LEN, file.clone()).unwrap();
        let handle = fs.file_source(PATH).unwrap();
        let mut dst = vec![1; WIDE];
        let never = &mut || panic!("no eligible transport");
        assert_eq!(handle.try_read_pair_at_with_work(1, &mut dst, never), Ok(None));
        assert_eq!(handle.try_read_pair_at_with_work(0, &mut dst[..WIDE / 2], never), Ok(None));
        assert_eq!(events.body.load(Ordering::SeqCst), 0);
        events.fail.store(fail, Ordering::SeqCst);
        events.change.store(replace, Ordering::SeqCst);
        let mut called = 0;
        let result = handle.try_read_pair_at_with_work(0, &mut dst, &mut || {
            // Overlap runs its hook after the first data buffer, before the
            // second and before the status of this pair is known.
            assert_eq!(events.body.load(Ordering::SeqCst), 1);
            called += 1;
        });
        assert_eq!(called, usize::from(!split && fail != 1));
        if split {
            assert_eq!(result, Ok(None));
            assert_eq!(events.body.load(Ordering::SeqCst), 0);
            assert_eq!(file.counts().unwrap().commands, 0);
        } else if fail == 0 && replace == 0 {
            assert_eq!(result, Ok(Some(WIDE)));
            assert!(dst.iter().enumerate().all(|(i, &b)| b == (i % 251) as u8));
            assert_eq!(file.counts().unwrap().pairs, 1);
        } else {
            assert!(result.is_err());
            assert!(dst.iter().all(|&b| b == 0));
            assert!(handle.range_failed() && !mount.is_live());
            assert!(handle.try_read_pair_at_with_work(0, &mut dst, never).is_err());
            assert_eq!(events.body.load(Ordering::SeqCst), fail + replace);
            let counts = file.counts().unwrap();
            assert_eq!((counts.commands, counts.pairs, counts.errors), (1, 0, 1));
        }
    }
}
