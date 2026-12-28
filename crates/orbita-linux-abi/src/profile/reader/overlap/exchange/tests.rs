use super::super::ReadVerification;
use super::*;
use crate::profile::{Telegram, reader::tests::block_file};
use alloc::vec;

fn opened(size: usize, damage: Option<usize>) -> (TelegramReader, Vec<u8>, Arc<ReadVerification>) {
    let (mut file, pin) = block_file(size, damage);
    file.resize(file.len().next_multiple_of(SECTOR), 0xa5);
    let mut reader = TelegramReader::with_block_reads();
    assert!(!reader.enable_paired_buffer(|| panic!("no table")));
    reader
        .push_pinned(&pin, |dst| {
            dst.copy_from_slice(&file[..dst.len()]);
            Ok(())
        })
        .unwrap();
    assert!(!reader.enable_paired_buffer(|| panic!("no helper")));
    let job = reader
        .enable_paired_overlap(1, || true)
        .unwrap()
        .upgrade()
        .unwrap();
    assert!(!reader.enable_paired_buffer(|| None));
    assert!(!reader.enable_paired_buffer(|| Some(vec![0; WORDS - 1])));
    assert!(reader.enable_paired_buffer(|| Some(vec![0; WORDS])));
    assert!(!reader.enable_paired_buffer(|| panic!("already active")));
    (reader, file, job)
}

fn transfer(
    reader: &mut TelegramReader,
    file: &[u8],
    posted: bool,
    late: bool,
) -> Result<bool, &'static str> {
    let old = reader.offset;
    reader.try_paired_buffer(posted, |work, receive| {
        let mut words = vec![0u16; WORDS];
        if !late {
            work()
        }
        for (word, pair) in words.iter_mut().zip(file[old..old + PAIR].chunks_exact(2)) {
            *word = u16::from_ne_bytes([pair[0], pair[1]]);
        }
        let accepted = receive(&mut words);
        work();
        work();
        accepted
    })
}

fn step(
    reader: &mut TelegramReader,
    file: &[u8],
    posted: bool,
) -> Result<Option<Telegram>, &'static str> {
    if transfer(reader, file, posted, false)? {
        return Ok(None);
    }
    let old = reader.offset;
    reader.push_stream_after_dispatch(posted, |n, work, receive| {
        work();
        receive(&file[old..old + n])
    })
}

#[test]
fn checked_prefix_covers_split_blocks_and_a_late_work_callback() {
    for size in [
        5 * BLOCK,
        6 * BLOCK + SECTOR,
        15 * BLOCK,
        20 * BLOCK + SECTOR,
    ] {
        let (mut reader, file, job) = opened(size, None);
        let fragment = reader.offset - reader.first;
        let mut count = 0;
        while transfer(&mut reader, &file, true, count % 2 == 0).unwrap() {
            let block = job.claim().unwrap();
            assert_eq!(block.bytes.len(), fragment);
            assert_eq!(block.number, count * 2);
            assert!(block.window.is_some());
            assert_eq!(reader.verified_blocks(), count * 2);
            assert!(job.verify(block));
            count += 1;
        }
        assert!(count > 0);
        let mut image = loop {
            if let Some(image) = step(&mut reader, &file, true).unwrap() {
                break image;
            }
            job.check_one();
        };
        let state = reader.exchange.as_ref().unwrap().0.lock();
        assert_eq!(state.stats.transferred, count);
        assert_eq!(state.stats.offered, count);
        assert_eq!(state.stats.matched, count);
        assert_eq!(state.stats.busy, 0);
        assert_eq!(state.stats.prefix, count * fragment);
        assert!(state.spare.is_some());
        drop(state);
        assert_eq!(&image.volume[..], &file[..image.first + size]);
        assert!(!image.complete());
        while !image.check_block().unwrap() {}
        assert!(image.complete());
    }
}

#[test]
fn delayed_worker_keeps_its_own_buffer_and_does_not_stop_the_next_read() {
    let (mut reader, file, job) = opened(11 * BLOCK, None);
    assert!(transfer(&mut reader, &file, true, false).unwrap());
    let block = job.claim().unwrap();
    let held = block.window.as_ref().unwrap().words.as_ptr();
    let old = reader.offset;
    assert!(step(&mut reader, &file, true).unwrap().is_none());
    assert_eq!(reader.offset, old + PAIR);
    assert_eq!(reader.verified_blocks(), 0);
    assert!(reader.exchange.as_ref().unwrap().0.lock().spare.is_none());
    assert!(job.verify(block));
    let state = reader.exchange.as_ref().unwrap().0.lock();
    assert_eq!(state.spare.as_ref().unwrap().as_ptr(), held);
    assert_eq!(state.stats.busy, 1);
    drop(state);
    while job.check_one() {}
    let mut image = loop {
        if let Some(image) = step(&mut reader, &file, true).unwrap() {
            break image;
        }
        job.check_one();
    };
    while !image.check_block().unwrap() {}
    assert!(image.complete());
}

#[test]
fn lost_callback_can_be_reclaimed_without_granting_unchecked_credit() {
    let (mut reader, file, _) = opened(9 * BLOCK, None);
    let mut image = loop {
        if let Some(image) = step(&mut reader, &file, false).unwrap() {
            break image;
        }
    };
    let s = reader.exchange.as_ref().unwrap().0.lock();
    assert_eq!(s.stats.matched, 0);
    assert!(s.stats.busy_entry > 0);
    assert_eq!(s.stats.busy, 0);
    assert_eq!(reader.verified_blocks(), reader.inline_overlap_blocks());
    drop(s);
    while !image.check_block().unwrap() {}
    assert!(image.complete());
}

#[test]
fn cancelled_reader_cannot_credit_an_inflight_buffer_to_a_later_launch() {
    let (mut reader, file, job) = opened(7 * BLOCK, None);
    assert!(transfer(&mut reader, &file, true, false).unwrap());
    let worker = job.claim().unwrap();
    let owner = Arc::downgrade(&reader.exchange.as_ref().unwrap().0);
    drop(reader);
    let (next, _, _) = opened(7 * BLOCK, None);
    assert!(!job.verify(worker));
    assert!(owner.upgrade().is_none());
    assert_eq!(next.verified_blocks(), 0);
    assert_eq!(next.pending_checks(), 0);
}

#[test]
fn malformed_or_failed_delivery_is_terminal_even_after_an_accepted_receive() {
    for failure in 0..5 {
        let (mut reader, _, job) = opened(7 * BLOCK, None);
        let result = reader.try_paired_buffer(false, |work, receive| {
            let mut spare = vec![0u16; WORDS];
            work();
            match failure {
                0 => false,
                1 => true,
                2 => {
                    spare.pop();
                    receive(&mut spare);
                    true
                }
                3 => {
                    assert!(receive(&mut spare));
                    false
                }
                4 => {
                    assert!(receive(&mut spare));
                    assert!(!receive(&mut vec![0; WORDS]));
                    true
                }
                _ => unreachable!(),
            }
        });
        assert_eq!(result, Err(FAILED));
        assert!(reader.bytes.is_empty());
        assert!(reader.exchange.is_none());
        assert!(!job.check_one());
        assert_eq!(
            reader.try_paired_buffer(false, |_, _| panic!("no retry")),
            Err(FAILED)
        );
        assert!(reader.push_stream(|_, _, _| panic!("no fallback")).is_err());
    }
}

#[test]
fn no_damaged_prefix_interior_seam_or_final_tail_can_be_mounted() {
    let size = 7 * BLOCK + SECTOR;
    for damage in [
        0,
        1,
        SECTOR,
        BLOCK - 1,
        BLOCK + 4,
        2 * BLOCK,
        4 * BLOCK + 993,
        size - 1,
    ] {
        let (mut reader, file, job) = opened(size, Some(damage));
        loop {
            match step(&mut reader, &file, true) {
                Err(_) => break,
                Ok(None) => {
                    job.check_one();
                }
                Ok(Some(mut image)) => {
                    while matches!(image.check_block(), Ok(false)) {}
                    assert!(!image.complete(), "accepted damage at {damage}");
                    assert!(image.mount().is_err());
                    break;
                }
            }
        }
    }
}

// A real full-volume load, without scheduling a guest. The worker is
// called at deterministic points so exact copied byte counts are testable.
#[test]
#[ignore = "requires the pinned ORBITA_TELEGRAM_READY volume"]
fn ordinary_full_profile_avoids_the_second_copy_with_controlled_worker_schedules() {
    for timing in ["immediate", "during", "late"] {
        check_full_profile(timing);
    }
}

fn check_full_profile(timing: &str) {
    use std::io::Read;
    let path = std::env::var_os("ORBITA_TELEGRAM_READY").unwrap();
    let mut source = std::fs::File::open(path).unwrap();
    let size = Telegram::volume_len().unwrap();
    assert_eq!(source.metadata().unwrap().len(), size);
    let mut reader = TelegramReader::with_block_reads();
    assert!(
        reader
            .push(|dst| {
                source.read_exact(dst).unwrap();
                Ok(())
            })
            .unwrap()
            .is_none()
    );
    let shape = reader.offset - reader.first;
    let worker = reader
        .enable_ahci_overlap(1, 104 << 20, None, || true)
        .unwrap()
        .upgrade()
        .unwrap();
    assert!(reader.enable_paired_buffer(|| Some(vec![0; WORDS])));
    let mut ordinary = vec![0u8; PAIR];
    let mut controller = vec![0u16; WORDS];
    let mut transfers = 0;
    let mut ordinary_count = 0;
    let mut posted = false;
    let mut pending = None;
    let mut image = loop {
        let mut finish = || {
            if let Some(block) = pending.take() {
                assert!(worker.verify(block));
            }
        };
        let handled = reader
            .try_paired_buffer(posted, |work, receive| {
                work();
                if timing == "during" {
                    finish()
                }
                // SAFETY: the mock port has exclusive ownership of these
                // plain integer words. Every byte value is valid.
                let data = unsafe {
                    core::slice::from_raw_parts_mut(controller.as_mut_ptr().cast::<u8>(), PAIR)
                };
                source.read_exact(data).unwrap();
                let accepted = receive(&mut controller);
                finish();
                accepted
            })
            .unwrap();
        if handled {
            transfers += 1;
        } else {
            let remain = (size - reader.bytes_read()) as usize;
            let result = reader
                .push_stream_after_dispatch(posted, |len, work, receive| {
                    work();
                    finish();
                    let copied = len.min(remain);
                    source.read_exact(&mut ordinary[..copied]).unwrap();
                    ordinary[copied..len].fill(0xa5);
                    receive(&ordinary[..len])
                })
                .unwrap();
            ordinary_count += 1;
            if let Some(image) = result {
                break image;
            }
        }
        pending = worker.claim();
        posted = pending.is_some();
        if timing == "immediate"
            && let Some(block) = pending.take()
        {
            assert!(worker.verify(block));
        }
    };
    assert_eq!(reader.bytes_read(), size);
    assert_eq!(source.read(&mut [0]).unwrap(), 0);
    assert!(!image.complete());
    assert!(image.mount().is_err());
    while !image.check_block().unwrap() {}
    assert_eq!(Telegram::inventory(&image.mount().unwrap()), Ok((4, 384)));
    let stats = reader.exchange.as_ref().unwrap().0.lock().stats;
    assert_eq!(stats.transferred + stats.busy, transfers);
    assert_eq!(stats.offered, stats.transferred);
    assert_eq!(stats.matched, stats.offered);
    assert_eq!(stats.prefix, stats.offered * shape);
    assert_eq!((transfers, ordinary_count), (676, 2));
    assert_eq!(reader.verified_blocks(), 1353);
    assert_eq!(reader.inline_overlap_blocks(), 676);
    let available = match timing {
        "immediate" => (0, 0),
        "during" => (675, 0),
        "late" => (338, 338),
        _ => unreachable!(),
    };
    assert_eq!((stats.busy_entry, stats.busy), available);
    std::println!(
        "full body {timing} {} ordinary_tail={} verified_prefix={} inline={}",
        stats,
        ordinary_count,
        reader.verified_blocks(),
        reader.inline_overlap_blocks()
    );
}

#[test]
fn the_controller_cannot_overwrite_a_claimed_transfer_or_the_authenticated_prefix() {
    let (mut reader, file, job) = opened(5 * BLOCK, None);
    let mut active = vec![0u16; WORDS];
    let before = active.as_ptr();
    let start = reader.offset;
    for (word, pair) in active
        .iter_mut()
        .zip(file[start..start + PAIR].chunks_exact(2))
    {
        *word = u16::from_ne_bytes([pair[0], pair[1]]);
    }
    assert!(
        reader
            .try_paired_buffer(false, |work, receive| {
                work();
                assert!(receive(&mut active));
                assert_ne!(active.as_ptr(), before);
                active.fill(0xeeee);
                true
            })
            .unwrap()
    );
    let claim = job.claim().unwrap();
    assert_eq!(claim.window.as_ref().unwrap().words.as_ptr(), before);
    assert!(job.verify(claim));
    assert_eq!(reader.verified_blocks(), 1);
    assert_eq!(&reader.bytes[..], &file[..start + PAIR]);
}

#[test]
fn cancellation_releases_unclaimed_buffers_even_if_the_worker_holds_the_queue() {
    let (mut reader, file, job) = opened(7 * BLOCK, None);
    assert!(transfer(&mut reader, &file, true, false).unwrap());
    let storage = Arc::downgrade(&reader.exchange.as_ref().unwrap().0);
    assert_eq!(reader.pending_checks(), 1);
    drop(reader);
    assert!(storage.upgrade().is_none());
    assert!(job.queue.lock().slots.is_empty());
    assert!(!job.check_one());
}
