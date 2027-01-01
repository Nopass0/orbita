use super::*;
use crate::{BlockSize, FsCapabilities, MemoryVolume, VolumeId};

const BLOCK: usize = 1024 * SECTOR;
const TOTAL: usize = BLOCK + SECTOR;

fn disk(split: bool) -> (Partition, Arc<Signals>, FatDirEntry) {
    let mut disk = Partition::new(&MediaEpoch::new(SECTORS));
    let signals = Arc::get_mut(&mut disk.events).unwrap();
    signals.test_len = Some(TOTAL);
    signals.swap = split;
    let events = disk.events.clone();
    let mut entry = Partition::entry();
    entry.size = TOTAL as u32;
    (disk, events, entry)
}

#[test]
fn program_512k_requires_handle_driver_existing_map_and_exact_shape() {
    let (device, events, entry) = disk(false);
    let mount = FatReadMount::new(Wide(Overlap(device))).unwrap();
    let file = mount.deferred(PATH, &entry).unwrap().with_program_512k();
    let mut dst = vec![0; BLOCK];
    assert_eq!(file.try_read_512k_at(0, &mut dst), Ok(None));
    assert_eq!(events.headers.load(Ordering::SeqCst), 0);
    assert_eq!(file.read_at(0, &mut [0; 64]), Ok(64));
    let before = file.counts().unwrap();
    let narrow = mount.open(PATH, &entry).unwrap().with_program_quads();
    assert_eq!(narrow.try_read_512k_at(0, &mut dst), Ok(None));
    assert_eq!(file.try_read_512k_at(1, &mut dst), Ok(None));
    assert_eq!(
        file.try_read_512k_at(0, &mut dst[..BLOCK - SECTOR]),
        Ok(None)
    );
    assert_eq!(
        file.try_read_512k_at(usize::MAX, &mut dst),
        Err(FsError::Corrupted)
    );
    assert_eq!(
        file.try_read_512k_at(SECTOR + 1, &mut dst),
        Err(FsError::Corrupted)
    );
    assert_eq!(file.counts(), Some(before));
    let (limited, _, _) = disk(false);
    let limited = FatReadMount::new(Overlap(limited)).unwrap();
    let no_driver = limited.open(PATH, &entry).unwrap().with_program_512k();
    assert_eq!(no_driver.try_read_512k_at(0, &mut dst), Ok(None));
    assert_eq!(file.try_read_quad_at(0, &mut dst), Ok(None));
    assert_eq!(file.try_read_512k_at(SECTOR, &mut dst), Ok(Some(BLOCK)));
    assert!(
        dst.iter()
            .enumerate()
            .all(|(i, &b)| b == ((SECTOR + i) % 251) as u8)
    );
    let after = file.counts().unwrap();
    assert_eq!(after.commands - before.commands, 1);
    assert_eq!(after.sectors - before.sectors, 1024);
    assert_eq!((after.reads_512k, after.quads, after.pairs), (1, 0, 0));
    assert_eq!(
        file.try_read_quad_at(0, &mut dst[..BLOCK / 2]),
        Ok(Some(BLOCK / 2))
    );
}

#[test]
fn program_512k_may_decline_before_io_but_never_retry_partial_data() {
    let trials = [(true, 0, 0), (false, 0, 0)]
        .into_iter()
        .chain((1..=8).flat_map(|n| [(false, n, 0), (false, 0, n)]));
    for (split, fail, replace) in trials {
        let (device, events, entry) = disk(split);
        let mount = FatReadMount::new(Wide(Overlap(device))).unwrap();
        let file = Arc::new(mount.open(PATH, &entry).unwrap().with_program_512k());
        let block_size = BlockSize(512);
        let mut fs = MemoryVolume::new(
            VolumeId(1),
            block_size,
            2048,
            FsCapabilities {
                block_size,
                features: &[],
            },
        );
        fs.install_source(PATH, TOTAL, file.clone()).unwrap();
        let handle = fs.file_source(PATH).unwrap();
        let mut dst = vec![1; BLOCK];
        assert_eq!(handle.try_read_512k_at(1, &mut dst), Ok(None));
        assert_eq!(handle.try_read_512k_at(0, &mut dst[..BLOCK / 2]), Ok(None));
        assert_eq!(events.body.load(Ordering::SeqCst), 0);
        events.fail.store(fail, Ordering::SeqCst);
        events.change.store(replace, Ordering::SeqCst);
        let result = handle.try_read_512k_at(0, &mut dst);
        if split {
            assert_eq!(result, Ok(None));
            assert_eq!(events.body.load(Ordering::SeqCst), 0);
            assert_eq!(file.counts().unwrap().commands, 0);
            assert_eq!(handle.read_at(0, &mut dst[..SECTOR]), Ok(SECTOR));
        } else if fail == 0 && replace == 0 {
            assert_eq!(result, Ok(Some(BLOCK)));
            assert!(dst.iter().enumerate().all(|(i, &b)| b == (i % 251) as u8));
            assert_eq!(file.counts().unwrap().reads_512k, 1);
        } else {
            assert!(result.is_err());
            assert!(dst.iter().all(|&b| b == 0));
            assert!(handle.range_failed() && !mount.is_live());
            assert!(handle.try_read_quad_at(0, &mut dst[..BLOCK / 2]).is_err());
            assert_eq!(events.body.load(Ordering::SeqCst), fail + replace);
            let counts = file.counts().unwrap();
            assert_eq!(
                (counts.commands, counts.reads_512k, counts.errors),
                (1, 0, 1)
            );
        }
    }
}
