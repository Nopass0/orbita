use super::*;

const WIDE: usize = 512 * SECTOR;

fn open(swapped: bool) -> (FatReadMount<Wide>, Arc<Signals>) {
    let mut disk = Overlap(Partition::new(&MediaEpoch::new(SECTORS)));
    Arc::get_mut(&mut disk.0.events).unwrap().swap = swapped;
    let events = disk.0.events.clone();
    (FatReadMount::new(Wide(disk)).unwrap(), events)
}

#[test]
fn program_quads_require_an_opted_in_handle_and_an_existing_verified_map() {
    let (mount, events) = open(false);
    let file = mount
        .deferred(PATH, &Partition::entry())
        .unwrap()
        .with_program_quads();
    let mut dst = vec![0; WIDE];
    assert_eq!(file.try_read_quad_at(0, &mut dst), Ok(None));
    assert_eq!(file.counts(), Some(ReadCounts::default()));
    assert_eq!(events.headers.load(Ordering::SeqCst), 0);
    let plain = mount
        .open(PATH, &Partition::entry())
        .unwrap()
        .with_program_pairs();
    assert_eq!(plain.try_read_quad_at(0, &mut dst), Ok(None));
    assert_eq!(events.body.load(Ordering::SeqCst), 0);
    // First read builds and validates the full map as before.
    assert_eq!(file.read_at(0, &mut [0; 64]), Ok(64));
    let initial = file.counts().unwrap();
    assert_eq!(file.try_read_quad_at(1, &mut dst), Ok(None));
    assert_eq!(
        file.try_read_quad_at(0, &mut dst[..WIDE - SECTOR]),
        Ok(None)
    );
    assert_eq!(
        file.try_read_quad_at(usize::MAX, &mut dst),
        Err(FsError::Corrupted)
    );
    assert_eq!(
        file.try_read_quad_at(LEN - WIDE + 1, &mut dst),
        Err(FsError::Corrupted)
    );
    assert_eq!(file.counts(), Some(initial));
    let narrow = FatReadMount::new(Overlap(Partition::new(&MediaEpoch::new(SECTORS)))).unwrap();
    let no_driver = narrow
        .open(PATH, &Partition::entry())
        .unwrap()
        .with_program_quads();
    assert_eq!(no_driver.try_read_quad_at(0, &mut dst), Ok(None));
    assert_eq!(no_driver.counts().unwrap().commands, 0);
    assert_eq!(file.try_read_pair_at(0, &mut dst), Ok(None));
    assert_eq!(file.try_read_quad_at(SECTOR, &mut dst), Ok(Some(WIDE)));
    assert!(
        dst.iter()
            .enumerate()
            .all(|(i, &b)| b == ((SECTOR + i) % 251) as u8)
    );
    let done = file.counts().unwrap();
    assert_eq!(
        (
            done.commands - initial.commands,
            done.sectors - initial.sectors
        ),
        (1, 512)
    );
    assert_eq!((done.quads, done.pairs, done.errors), (1, 0, 0));
    assert_eq!(
        file.try_read_pair_at(0, &mut dst[..WIDE / 2]),
        Ok(Some(WIDE / 2))
    );
    assert_eq!(file.counts().unwrap().pairs, 1);
}

#[test]
fn checked_quad_never_exposes_a_partial_command_or_retries_after_io() {
    checked_read(false);
}

#[cfg(feature = "protected-file-work")]
#[test]
fn overlapping_quad_runs_once_after_submission_and_never_on_early_refusal() {
    checked_read(true);
}

fn checked_read(_overlap: bool) {
    use crate::{BlockSize, FsCapabilities, MemoryVolume, VolumeId};

    for (split, fail, replace) in [
        (true, 0, 0),
        (false, 0, 0),
        (false, 1, 0),
        (false, 2, 0),
        (false, 3, 0),
        (false, 4, 0),
        (false, 0, 3),
        (false, 0, 4),
        (false, 0, 1),
        (false, 0, 2),
    ] {
        let (mount, events) = open(split);
        let file = Arc::new(
            mount
                .open(PATH, &Partition::entry())
                .unwrap()
                .with_program_quads(),
        );
        let block_size = BlockSize(512);
        let mut fs = MemoryVolume::new(
            VolumeId(1),
            block_size,
            1024,
            FsCapabilities {
                block_size,
                features: &[],
            },
        );
        fs.install_source(PATH, LEN, file.clone()).unwrap();
        let handle = fs.file_source(PATH).unwrap();
        let mut dst = vec![1; WIDE];
        assert_eq!(handle.try_read_quad_at(1, &mut dst), Ok(None));
        assert_eq!(handle.try_read_quad_at(0, &mut dst[..WIDE / 2]), Ok(None));
        assert_eq!(events.body.load(Ordering::SeqCst), 0);
        events.fail.store(fail, Ordering::SeqCst);
        events.change.store(replace, Ordering::SeqCst);
        #[cfg(feature = "protected-file-work")]
        let result = if _overlap {
            let never = &mut || panic!("work before a valid transfer");
            assert_eq!(handle.try_read_quad_at_with_work(1, &mut dst, never), Ok(None));
            assert_eq!(handle.try_read_quad_at_with_work(0, &mut dst[..WIDE / 2], never), Ok(None));
            let mut calls = 0;
            let result = handle.try_read_quad_at_with_work(0, &mut dst, &mut || {
                calls += 1;
                assert_eq!(events.body.load(Ordering::SeqCst), 1);
            });
            assert_eq!(calls, usize::from(!split && fail != 1));
            result
        } else {
            handle.try_read_quad_at(0, &mut dst)
        };
        #[cfg(not(feature = "protected-file-work"))]
        let result = handle.try_read_quad_at(0, &mut dst);
        if split {
            assert_eq!(result, Ok(None));
            assert_eq!(events.body.load(Ordering::SeqCst), 0);
            assert_eq!(file.counts().unwrap().commands, 0);
        } else if fail == 0 && replace == 0 {
            assert_eq!(result, Ok(Some(WIDE)));
            assert!(dst.iter().enumerate().all(|(i, &b)| b == (i % 251) as u8));
            assert_eq!(file.counts().unwrap().quads, 1);
        } else {
            assert!(result.is_err());
            assert!(dst.iter().all(|&b| b == 0));
            assert!(handle.range_failed() && !mount.is_live());
            assert!(handle.try_read_quad_at(0, &mut dst).is_err());
            assert_eq!(events.body.load(Ordering::SeqCst), fail + replace);
            let counts = file.counts().unwrap();
            assert_eq!((counts.commands, counts.quads, counts.errors), (1, 0, 1));
        }
    }
}
