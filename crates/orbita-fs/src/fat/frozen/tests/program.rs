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
