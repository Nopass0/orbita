use super::*;
use crate::profile::{Verification, reader::tests::block_file};

fn opened(size: usize, damage: Option<usize>) -> (TelegramReader, Vec<u8>) {
    let (mut file, pin) = block_file(size, damage);
    file.resize(file.len().next_multiple_of(SECTOR), 0xa5);
    let mut reader = TelegramReader::with_block_reads();
    assert!(
        reader
            .push_pinned(&pin, |out| {
                out.copy_from_slice(&file[..SECTOR]);
                Ok(())
            })
            .unwrap()
            .is_none()
    );
    (reader, file)
}

fn shared(reader: &mut TelegramReader) -> Arc<ReadVerification> {
    reader
        .enable_paired_overlap(1, || true)
        .unwrap()
        .upgrade()
        .unwrap()
}

fn next(reader: &mut TelegramReader, file: &[u8]) -> Result<Option<Telegram>, &'static str> {
    let at = reader.offset;
    reader.push_stream(|len, work, receive| {
        work();
        work();
        file[at..at + len].chunks(17 * SECTOR).all(receive)
    })
}

#[test]
fn default_ahci_overlap_widens_only_for_one_helper_with_headroom() {
    let mib = 1 << 20;
    for (workers, free, preference, dma, requested, blocks) in [
        (0, 104 * mib, Some(true), true, false, 0),
        (1, 102 * mib - 1, None, true, false, 0),
        (1, 102 * mib, None, true, false, 1),
        (1, 103 * mib - 1, Some(true), true, false, 1),
        (1, 103 * mib, None, true, true, 2),
        (1, 103 * mib, None, false, true, 1),
        (1, 104 * mib, Some(false), true, false, 1),
        (2, 104 * mib, None, true, false, 1),
        (2, 104 * mib, Some(true), true, true, 2),
    ] {
        let (mut reader, file) = opened(5 * BLOCK, None);
        let before = reader.offset;
        let mut called = false;
        let source = reader.enable_ahci_overlap(workers, free, preference, || {
            called = true;
            dma
        });
        assert_eq!(called, requested);
        assert_eq!(reader.offset, before);
        assert_eq!(source.is_some(), blocks != 0);
        if let Some(source) = source {
            assert!(source.upgrade().is_some());
            assert!(next(&mut reader, &file).unwrap().is_none());
            assert_eq!(reader.offset - before, blocks * BLOCK);
            assert!(reader.enable_ahci_overlap(1, 104 * mib, None, || panic!()).is_none());
        }
    }
}

#[test]
fn window_reservation_requires_a_helper_and_a_pair_before_the_tail() {
    let mut reader = TelegramReader::with_block_reads();
    assert!(reader.enable_paired_overlap(1, || panic!()).is_none());
    let (mut short, _) = opened(2 * BLOCK, None);
    assert!(short.enable_paired_overlap(1, || panic!()).is_none());
    let (mut reader, file) = opened(3 * BLOCK, None);
    assert!(reader.enable_paired_overlap(0, || panic!()).is_none());
    assert!(reader.enable_paired_overlap(1, || false).is_none());
    assert!(reader.enable_overlap(1).is_some());
    assert!(reader.enable_paired_overlap(1, || panic!()).is_none());
    let before = reader.offset;
    assert!(next(&mut reader, &file).unwrap().is_none());
    assert_eq!(reader.offset - before, BLOCK);
    let (mut reader, file) = opened(3 * BLOCK, None);
    let _job = shared(&mut reader);
    assert!(!reader.enable_quad_stream(|| panic!()));
    assert!(reader.enable_paired_overlap(1, || panic!()).is_none());
    assert!(next(&mut reader, &file).unwrap().is_none());
    assert_eq!(reader.offset, SECTOR + 2 * BLOCK);
}

#[test]
fn each_pair_shares_one_copy_and_a_direct_check_even_with_a_full_tail() {
    for size in [
        2 * BLOCK + SECTOR,
        5 * BLOCK,
        5 * BLOCK + SECTOR,
        6 * BLOCK + SECTOR,
    ] {
        let (mut reader, file) = opened(size, None);
        let job = shared(&mut reader);
        let base = reader.bytes.as_ptr();
        let mut copied = 0;
        let mut commands = 0;
        let mut image = loop {
            commands += 1;
            if let Some(image) = next(&mut reader, &file).unwrap() {
                break image;
            }
            assert_eq!(reader.pending_checks(), 1);
            assert!(job.check_one());
            assert!(!job.check_one());
            copied += 1;
        };
        let full = (size - 1) / BLOCK;
        assert_eq!(commands, full.div_ceil(2) + 1);
        assert_eq!(copied, full.div_ceil(2));
        assert_eq!(reader.inline_overlap_blocks(), full / 2);
        assert_eq!(reader.verified_blocks(), full);
        assert_eq!(image.volume.as_ptr(), base);
        assert_eq!(&image.volume[..], &file[..image.first + size]);
        assert_eq!(Verification::new(&image).unclaimed(), 1);
        assert!(image.mount().is_err());
        assert!(image.check_block().unwrap());
    }
}

#[test]
fn a_busy_helper_never_credits_later_inline_successes_over_a_hole() {
    for damage in [None, Some(0)] {
        let (mut reader, file) = opened(6 * BLOCK + SECTOR, damage);
        let job = shared(&mut reader);
        assert!(next(&mut reader, &file).unwrap().is_none());
        let held = job.claim().unwrap();
        assert_eq!(held.number, 0);
        let image = loop {
            if let Some(image) = next(&mut reader, &file).unwrap() {
                break image;
            }
            assert_eq!(reader.verified_blocks(), 0);
            assert_eq!(reader.inline_overlap_blocks(), 0);
        };
        assert_eq!(reader.verified_blocks(), 0);
        assert_eq!(reader.inline_overlap_blocks(), 0);
        assert!(!job.verify(held));
        let checks = Verification::new(&image);
        assert_eq!(checks.unclaimed(), 7);
        while checks.check_one() {}
        assert_eq!(checks.finish().is_err(), damage.is_some());
    }
}

#[test]
fn late_and_duplicate_callbacks_may_reclaim_only_an_unclaimed_old_block() {
    let (mut reader, file) = opened(6 * BLOCK + SECTOR, None);
    let job = shared(&mut reader);
    for n in 0..4 {
        let at = reader.offset;
        let result = reader
            .push_stream(|size, work, receive| {
                assert!(receive(&file[at..at + size]));
                work();
                work();
                true
            })
            .unwrap();
        assert_eq!(reader.verified_blocks(), 2 * n);
        assert_eq!(reader.inline_overlap_blocks(), 2 * n);
        if n == 3 {
            let mut image = result.unwrap();
            assert!(!job.check_one());
            assert!(!image.complete());
            assert!(image.check_block().unwrap());
        } else {
            assert!(result.is_none());
            assert_eq!(reader.pending_checks(), 1);
        }
    }
}

#[test]
fn failed_inline_check_drains_the_device_and_drops_all_work() {
    let (mut reader, file) = opened(4 * BLOCK + SECTOR, Some(BLOCK + 17));
    let job = shared(&mut reader);
    assert!(next(&mut reader, &file).unwrap().is_none());
    assert!(job.check_one());
    let offset = reader.offset;
    let mut drained = false;
    let error = reader
        .push_stream(|len, work, receive| {
            work();
            assert!(receive(&file[offset..offset + len]));
            drained = true;
            true
        })
        .err();
    assert!(drained);
    assert_eq!(error, Some(FAILED));
    assert!(!job.check_one());
    assert_eq!(reader.bytes.capacity(), 0);
    assert_eq!(reader.push_stream(|_, _, _| panic!()).err(), Some(FAILED));
}

#[test]
fn mixed_claims_missing_callbacks_and_the_tail_never_accept_damaged_bytes() {
    for bad in 0..=5 {
        let (mut reader, file) = opened(5 * BLOCK + SECTOR, Some(bad * BLOCK));
        let job = shared(&mut reader);
        let mut command = 0;
        let error = loop {
            let at = reader.offset;
            let result = reader.push_stream(|len, work, receive| {
                if command != 1 {
                    work();
                }
                receive(&file[at..at + len])
            });
            match result {
                Err(reason) => break Some(reason),
                Ok(Some(image)) => {
                    let checks = Verification::new(&image);
                    while checks.check_one() {}
                    break checks.finish().err();
                }
                Ok(None) => {
                    if command % 2 == 1 {
                        job.check_one();
                    }
                }
            }
            command += 1;
        };
        assert_eq!(error, Some(FAILED));
    }
}

// The callback may stay queued for the entire following DMA operation.
// A duplicate work invocation must not consume a second turn.
fn posted(reader: &mut TelegramReader, file: &[u8]) -> Result<Option<Telegram>, &'static str> {
    let at = reader.offset;
    reader.push_stream_after_dispatch(true, |len, work, receive| {
        work();
        work();
        receive(&file[at..at + len])
    })
}

#[test]
fn a_late_helper_can_still_claim_its_copy_after_the_next_pair_arrives() {
    let (mut reader, file) = opened(4 * BLOCK + SECTOR, None);
    let job = shared(&mut reader);
    assert!(next(&mut reader, &file).unwrap().is_none());
    assert!(posted(&mut reader, &file).unwrap().is_none());
    assert_eq!(reader.pending_checks(), 2);
    assert_eq!(reader.verified_blocks(), 0);
    let first = job.claim().unwrap();
    assert_eq!(first.number, 0);
    assert!(job.verify(first));
    assert_eq!(reader.verified_blocks(), 2);
    assert_eq!(reader.inline_overlap_blocks(), 1);
    assert!(job.check_one());
    assert_eq!(reader.verified_blocks(), 3);
    let mut image = posted(&mut reader, &file).unwrap().unwrap();
    assert_eq!(reader.verified_blocks(), 4);
    assert_eq!(reader.inline_overlap_blocks(), 2);
    assert!(!image.complete());
    assert!(image.check_block().unwrap());
}

#[test]
fn posted_callbacks_never_hold_an_older_hole_or_let_damage_through() {
    for damage in [
        None,
        Some(0),
        Some(2 * BLOCK),
        Some(7 * BLOCK + 1),
        Some(8 * BLOCK),
    ] {
        let (mut reader, file) = opened(8 * BLOCK + SECTOR, damage);
        let job = shared(&mut reader);
        assert!(next(&mut reader, &file).unwrap().is_none());
        for n in 1..=4 {
            let result = posted(&mut reader, &file);
            if result.is_err() {
                assert!(damage.is_some_and(|i| i < 8 * BLOCK));
                assert_eq!(result.err(), Some(FAILED));
                assert!(!job.check_one());
                assert_eq!(reader.bytes.capacity(), 0);
                break;
            }
            if n < 4 {
                assert!(result.unwrap().is_none());
                assert!(reader.verified_blocks() >= 2 * (n - 1));
                if n == 1 {
                    assert_eq!(reader.verified_blocks(), 0);
                }
            } else {
                let image = result.unwrap().unwrap();
                assert!(!job.check_one());
                assert!(!image.complete());
                let checks = Verification::new(&image);
                while checks.check_one() {}
                assert_eq!(checks.finish().is_err(), damage.is_some());
            }
        }
    }
}

#[test]
fn hint_expires_after_one_transfer_and_is_ignored_before_sealing() {
    for size in [2 * BLOCK + SECTOR, 4 * BLOCK + SECTOR] {
        let (mut reader, file) = opened(size, None);
        let job = shared(&mut reader);
        assert!(next(&mut reader, &file).unwrap().is_none());
        let mut result = posted(&mut reader, &file).unwrap();
        if result.is_none() {
            assert_eq!(reader.verified_blocks(), 0);
            result = next(&mut reader, &file).unwrap();
        }
        let image = result.unwrap();
        assert!(reader.verified_blocks() >= 2);
        assert_eq!(reader.verified_blocks(), reader.inline_overlap_blocks());
        assert!(!image.complete());
        assert!(!job.check_one());
        let checks = Verification::new(&image);
        while checks.check_one() {}
        assert!(checks.finish().is_ok());
    }
}
