use super::*;
use crate::profile::{Telegram, Verification, reader::tests::block_file as sample};

fn next(
    reader: &mut TelegramReader,
    file: &[u8],
    pin: &str,
) -> Result<Option<Telegram>, &'static str> {
    let at = reader.bytes_read() as usize;
    reader.push_pinned(pin, |out| {
        let take = out.len().min(file.len() - at);
        out[..take].copy_from_slice(&file[at..at + take]);
        out[take..].fill(0xa5);
        Ok(())
    })
}

fn start(file: &[u8], pin: &str) -> (TelegramReader, Arc<ReadVerification>) {
    let mut reader = TelegramReader::with_block_reads();
    assert!(next(&mut reader, file, pin).unwrap().is_none());
    let work = reader
        .enable_overlap(usize::MAX)
        .unwrap()
        .upgrade()
        .unwrap();
    assert!(reader.enable_overlap(1).is_none());
    assert_eq!(reader.pending_checks(), 0);
    assert!(!work.check_one());
    (reader, work)
}

#[test]
fn opt_in_requires_the_pinned_table_and_falls_back_if_a_buffer_cannot_be_reserved() {
    let (file, pin) = sample(3 * BLOCK, None);
    let mut normal = TelegramReader::new();
    assert!(next(&mut normal, &file, &pin).unwrap().is_none());
    assert!(normal.enable_overlap(1).is_none());
    let mut reader = TelegramReader::with_block_reads();
    assert!(reader.enable_overlap(1).is_none());
    assert!(next(&mut reader, &file, &pin).unwrap().is_none());
    assert!(reader.enable_overlap(0).is_none());
    let mut calls = 0;
    let worker = reader.enable_with(3, || {
        calls += 1;
        (calls == 1).then(|| Vec::with_capacity(BLOCK))
    });
    assert_eq!(calls, 2);
    assert!(worker.is_none());
    assert!(reader.overlap.is_none());
    assert!(next(&mut reader, &file, &pin).unwrap().is_none());
    assert!(reader.enable_overlap(2).is_none());
    assert!(next(&mut reader, &file, &pin).unwrap().is_none());
    let image = next(&mut reader, &file, &pin).unwrap().unwrap();
    assert_eq!(image.percent(), 0);
    assert!(reader.enable_overlap(2).is_none());
    assert_eq!(Verification::new(&image).unclaimed(), 3);
}

#[test]
fn aligned_and_short_final_blocks_always_require_a_check_on_the_same_allocation() {
    for size in [3 * BLOCK, 2 * BLOCK + SECTOR] {
        for damage in [None, Some(size - 1)] {
            let (file, pin) = sample(size, damage);
            let (mut reader, work) = start(&file, &pin);
            let base = reader.bytes.as_ptr();
            for n in 1..=2 {
                assert!(next(&mut reader, &file, &pin).unwrap().is_none());
                assert_eq!(reader.pending_checks(), 1);
                assert!(work.check_one());
                assert_eq!(reader.verified_blocks(), n);
                assert!(!work.check_one());
            }
            let mut image = next(&mut reader, &file, &pin).unwrap().unwrap();
            assert_eq!(image.volume.as_ptr(), base);
            assert_eq!(image.volume.as_slice(), file);
            assert_eq!(reader.verified_blocks(), 2);
            assert_eq!(reader.pending_checks(), 0);
            assert!(!work.check_one());
            assert!(!image.complete());
            assert!(image.mount().is_err());
            let tail = Verification::new(&image);
            assert_eq!(tail.unclaimed(), 1);
            if damage.is_some() {
                assert!(!tail.check_one());
                assert!(tail.finish().is_err());
                assert!(image.check_block().is_err());
                assert!(!image.complete());
            } else {
                assert!(tail.check_one());
                assert!(tail.finish().unwrap().unwrap().matches(&image.volume));
                assert_eq!(image.check_block(), Ok(true));
            }
        }
    }
}

#[test]
fn a_full_pool_resumes_at_the_gap_even_when_disk_reads_are_ahead() {
    let (file, pin) = sample(5 * BLOCK + SECTOR, None);
    let (mut reader, work) = start(&file, &pin);
    for _ in 0..4 {
        assert!(next(&mut reader, &file, &pin).unwrap().is_none());
    }
    assert_eq!(reader.pending_checks(), SLOTS);
    let first = work.claim().unwrap();
    let first_buffer = first.bytes.as_ptr();
    assert!(work.check_one());
    assert!(work.check_one());
    assert_eq!(reader.pending_checks(), 0);
    assert_eq!(reader.verified_blocks(), 0);
    assert!(work.verify(first));
    assert_eq!(reader.verified_blocks(), 3);
    assert!(next(&mut reader, &file, &pin).unwrap().is_none());
    let fourth = work.claim().unwrap();
    assert_eq!(fourth.number, 3);
    assert_eq!(fourth.bytes.as_ptr(), first_buffer);
    assert!(work.verify(fourth));
    let image = next(&mut reader, &file, &pin).unwrap().unwrap();
    assert_eq!(reader.verified_blocks(), 4);
    let tail = Verification::new(&image);
    assert_eq!(tail.unclaimed(), 2);
    while tail.check_one() {}
    assert!(tail.finish().unwrap().unwrap().complete());
}

#[test]
fn corrupt_first_sector_or_middle_block_stops_io_even_with_a_delayed_claim() {
    for at in [0, BLOCK - 1, BLOCK + 17] {
        let (file, pin) = sample(3 * BLOCK + SECTOR, Some(at));
        let (mut reader, work) = start(&file, &pin);
        for _ in 0..3 {
            assert!(next(&mut reader, &file, &pin).unwrap().is_none());
        }
        let first = work.claim().unwrap();
        let second = work.claim().unwrap();
        assert!(work.check_one());
        let (bad, good) = if at < BLOCK {
            (first, second)
        } else {
            (second, first)
        };
        assert!(!work.verify(bad));
        assert!(!work.verify(good));
        assert_eq!(reader.verified_blocks(), 0);
        for _ in 0..2 {
            assert_eq!(
                reader.push(|_| panic!("read after failed hash")).err(),
                Some(FAILED)
            );
        }
        assert_eq!(reader.bytes.capacity(), 0);
    }
}

#[test]
fn sealing_at_a_hole_rechecks_the_whole_suffix_and_ignores_late_results() {
    for damage in [None, Some(BLOCK + 13)] {
        let (file, pin) = sample(3 * BLOCK + SECTOR, damage);
        let (mut reader, work) = start(&file, &pin);
        for _ in 0..3 {
            assert!(next(&mut reader, &file, &pin).unwrap().is_none());
        }
        assert!(work.check_one());
        let middle = work.claim().unwrap();
        assert!(work.check_one());
        let image = next(&mut reader, &file, &pin).unwrap().unwrap();
        assert!(!work.verify(middle));
        assert_eq!(reader.verified_blocks(), 1);
        assert!(!image.complete());
        let tail = Verification::new(&image);
        assert_eq!(tail.unclaimed(), 3);
        while tail.check_one() {}
        if damage.is_some() {
            assert!(tail.finish().is_err());
        } else {
            assert!(tail.finish().unwrap().unwrap().complete());
        }
    }
}

#[test]
fn cancelled_or_interrupted_read_cannot_credit_a_new_reader() {
    let (file, pin) = sample(2 * BLOCK + SECTOR, None);
    for interrupted in [false, true] {
        let (mut reader, work) = start(&file, &pin);
        let weak = Arc::downgrade(&work);
        assert!(next(&mut reader, &file, &pin).unwrap().is_none());
        assert!(next(&mut reader, &file, &pin).unwrap().is_none());
        let delayed = work.claim().unwrap();
        if interrupted {
            let failure = reader.push(|out| {
                out[0] = 0xff;
                Err("device error")
            });
            assert_eq!(failure.err(), Some("device error"));
            assert_eq!(reader.bytes.capacity(), 0);
            assert!(reader.push(|_| panic!("unexpected retry")).is_err());
        }
        drop(reader);
        let (mut fresh, _) = start(&file, &pin);
        assert!(!work.verify(delayed));
        assert!(!work.check_one());
        drop(work);
        assert!(weak.upgrade().is_none());
        let image = loop {
            if let Some(image) = next(&mut fresh, &file, &pin).unwrap() {
                break image;
            }
        };
        assert_eq!(fresh.verified_blocks(), 0);
        assert_eq!(Verification::new(&image).unclaimed(), 3);
    }
}

#[test]
fn failure_racing_the_final_read_cannot_be_credited() {
    let (file, pin) = sample(BLOCK + SECTOR, Some(0));
    let (mut reader, work) = start(&file, &pin);
    assert!(next(&mut reader, &file, &pin).unwrap().is_none());
    let claim = work.claim().unwrap();
    let start = std::sync::Barrier::new(2);
    let result = std::thread::scope(|threads| {
        let ap = threads.spawn(|| {
            start.wait();
            work.verify(claim)
        });
        start.wait();
        let result = next(&mut reader, &file, &pin);
        assert!(!ap.join().unwrap());
        result
    });
    match result {
        Err(reason) => assert_eq!(reason, FAILED),
        Ok(Some(mut image)) => {
            assert_eq!(image.percent(), 0);
            assert!(image.check_block().is_err());
            assert!(!image.complete());
        }
        Ok(None) => panic!("missing final sector"),
    }
}

#[test]
fn a_helper_result_racing_an_inline_check_can_never_credit_a_failed_first_block() {
    for damage in [None, Some(0)] {
        let (file, pin) = sample(6 * BLOCK + SECTOR, damage);
        let mut reader = TelegramReader::with_block_reads();
        assert!(next(&mut reader, &file, &pin).unwrap().is_none());
        let job = reader.enable_paired_overlap(1, || true).unwrap().upgrade().unwrap();
        let pair = |reader: &mut TelegramReader| {
            let at = reader.bytes_read() as usize;
            reader.push_stream(|len, work, receive| {
                work();
                receive(&file[at..at + len])
            })
        };
        assert!(pair(&mut reader).unwrap().is_none());
        let held = job.claim().unwrap();
        let start = std::sync::Barrier::new(2);
        let result = std::thread::scope(|threads| {
            let ap = threads.spawn(|| {
                start.wait();
                job.verify(held)
            });
            start.wait();
            let result = pair(&mut reader);
            assert_eq!(ap.join().unwrap(), damage.is_none());
            result
        });
        if damage.is_some() {
            assert!(matches!(result, Ok(None) | Err(FAILED)));
            assert_eq!(reader.push_stream(|_, _, _| panic!()).err(), Some(FAILED));
            assert_eq!(reader.inline_overlap_blocks(), 0);
        } else {
            assert!(result.unwrap().is_none());
            assert_eq!(reader.verified_blocks(), 2);
            assert_eq!(reader.inline_overlap_blocks(), 1);
            assert!(job.check_one());
            assert_eq!(reader.verified_blocks(), 3);
        }
    }
}
