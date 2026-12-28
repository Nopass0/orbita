use super::*;
use crate::profile::{HEADER, Verification, reader::tests::block_file, tests::sample};
use alloc::vec::Vec;

fn opened() -> (TelegramReader, Vec<u8>) {
    let (mut file, pin) = sample();
    file.resize(file.len().next_multiple_of(SECTOR), 0x71);
    let mut reader = TelegramReader::with_block_reads();
    reader
        .push_pinned(&pin, |out| {
            out.copy_from_slice(&file[..SECTOR]);
            Ok(())
        })
        .unwrap();
    (reader, file)
}

fn deliver(
    reader: &mut TelegramReader,
    file: &[u8],
    run: bool,
) -> Result<Option<Telegram>, &'static str> {
    let offset = reader.bytes_read() as usize;
    reader.push_stream(|size, work, receive| {
        if run {
            work();
            work();
        }
        file[offset..offset + size].chunks(11 * SECTOR).all(receive)
    })
}

#[test]
fn checking_uses_the_previous_complete_block_including_the_table_sector_payload() {
    let (mut reader, file) = opened();
    let ptr = reader.bytes.as_ptr();
    assert!(deliver(&mut reader, &file, true).unwrap().is_none());
    assert_eq!(reader.verified_blocks(), 0);
    let mut image = deliver(&mut reader, &file, true).unwrap().unwrap();
    assert_eq!(ptr, image.volume.as_ptr());
    assert_eq!(reader.verified_blocks(), 1);
    assert_eq!(image.checked, BLOCK);
    assert_eq!(image.volume.len(), image.first + BLOCK + SECTOR);
    assert_eq!(&file[..image.volume.len()], &image.volume[..]);
    assert!(image.mount().is_err());
    assert_eq!(Verification::new(&image).unclaimed(), 1);
    assert!(image.check_block().unwrap());
    assert!(reader.push_stream(|_, _, _| panic!()).is_err());
}

#[test]
fn a_missed_callback_or_failed_final_block_never_skips_authentication() {
    for skip in [true, false] {
        let (mut reader, mut file) = opened();
        file[reader.first + BLOCK + 7] ^= 1;
        assert!(deliver(&mut reader, &file, true).unwrap().is_none());
        let mut image = deliver(&mut reader, &file, !skip).unwrap().unwrap();
        if skip {
            assert_eq!(image.checked, 0);
            assert!(!image.check_block().unwrap());
        }
        assert!(image.check_block().is_err());
        assert!(!image.complete());
        assert!(image.mount().is_err());
    }
}

#[test]
fn failure_in_a_previous_block_still_drains_the_next_dma_before_discarding_it() {
    for at in [0, BLOCK - 1] {
        let (mut reader, file) = opened();
        assert!(deliver(&mut reader, &file, true).unwrap().is_none());
        reader.bytes[reader.first + at] ^= 1;
        assert!(reader.first > HEADER);
        let mut drained = false;
        let result = reader.push_stream(|size, work, receive| {
            work();
            assert_eq!(size, SECTOR);
            drained = true;
            receive(&file[file.len() - SECTOR..])
        });
        assert!(drained);
        assert!(matches!(result, Err("profile data verification failed")));
        assert!(reader.bytes.is_empty());
        assert!(reader.push_stream(|_, _, _| panic!()).is_err());
    }
}

#[test]
fn invalid_fragments_device_failure_and_wrong_phase_permanently_stop_the_reader() {
    assert!(
        TelegramReader::new()
            .push_stream(|_, _, _| panic!())
            .is_err()
    );
    for bad in 0..5 {
        let (mut reader, file) = opened();
        let result = reader.push_stream(|size, work, receive| {
            work();
            match bad {
                0 => assert!(!receive(&[])),
                1 => assert!(!receive(&file[..size + SECTOR])),
                2 => assert!(!receive(&file[..size - 1])),
                3 => return receive(&file[..size - SECTOR]),
                _ => {
                    assert!(receive(&file[..size]));
                    return false;
                }
            }
            // The producer cannot conceal an invalid callback by retrying.
            assert!(!receive(&file[..size]));
            true
        });
        assert!(result.is_err());
        assert_eq!(reader.bytes.capacity(), 0);
        assert!(reader.push(|_| panic!()).is_err());
    }
}

#[test]
fn background_and_local_verification_never_claim_the_same_block() {
    let (mut reader, file) = opened();
    let work = reader.enable_overlap(1).unwrap().upgrade().unwrap();
    assert!(deliver(&mut reader, &file, true).unwrap().is_none());
    assert!(work.check_one());
    assert_eq!(reader.verified_blocks(), 1);
    let mut image = deliver(&mut reader, &file, true).unwrap().unwrap();
    assert_eq!(reader.verified_blocks(), 1);
    assert_eq!(image.checked, BLOCK);
    assert!(image.check_block().unwrap());
}

fn header(mut reader: TelegramReader, size: usize, damage: Option<usize>) -> (TelegramReader, Vec<u8>) {
    let (mut file, pin) = block_file(size, damage);
    file.resize(file.len().next_multiple_of(SECTOR), 0x71);
    let result = reader.push_pinned(&pin, |out| {
        assert_eq!(out.len(), SECTOR);
        out.copy_from_slice(&file[..SECTOR]);
        Ok(())
    });
    assert!(result.unwrap().is_none());
    (reader, file)
}

#[test]
fn pairing_requires_a_pinned_block_reader_and_excludes_parallel_checks() {
    let mut fresh = TelegramReader::with_block_reads();
    assert!(!fresh.enable_paired_stream(|| panic!("before header")));
    assert!(fresh.push(|_| Ok(())).is_err());
    assert!(!fresh.enable_paired_stream(|| panic!("failed header")));

    let size = 3 * BLOCK + SECTOR;
    let (mut small, _) = header(TelegramReader::new(), size, None);
    assert!(!small.enable_paired_stream(|| panic!("small reads")));
    let (mut short, _) = header(TelegramReader::with_block_reads(), 2 * BLOCK, None);
    assert!(!short.enable_paired_stream(|| panic!("no pair before the last block")));

    let (mut workers, _) = header(TelegramReader::with_block_reads(), size, None);
    assert!(workers.enable_overlap(1).is_some());
    assert!(!workers.enable_paired_stream(|| panic!("parallel checks")));
    let (mut paired, _) = header(TelegramReader::with_block_reads(), size, None);
    assert!(paired.enable_paired_stream(|| true));
    assert!(!paired.enable_paired_stream(|| panic!("duplicate reservation")));
    assert!(paired.enable_overlap(1).is_none());
}

#[test]
fn declined_window_preserves_single_block_reads_without_restarting() {
    let (mut reader, file) = header(TelegramReader::with_block_reads(), 3 * BLOCK + SECTOR, None);
    let base = reader.bytes.as_ptr();
    assert!(!reader.enable_paired_stream(|| false));
    for n in 0..3 {
        assert!(deliver(&mut reader, &file, true).unwrap().is_none());
        assert_eq!(reader.verified_blocks(), n);
        assert_eq!(reader.offset, SECTOR + (n + 1) * BLOCK);
        assert!(!reader.enable_paired_stream(|| panic!("late reservation")));
    }
    let mut image = deliver(&mut reader, &file, true).unwrap().unwrap();
    assert_eq!(image.volume.as_ptr(), base);
    assert_eq!(image.checked, 3 * BLOCK);
    assert!(image.check_block().unwrap());
}

#[test]
fn paired_requests_check_only_previous_blocks_and_always_leave_the_last_one() {
    const PAIR: usize = 2 * BLOCK;
    for requests in [
        &[PAIR, SECTOR][..],
        &[PAIR, BLOCK][..],
        &[PAIR, BLOCK, SECTOR][..],
        &[PAIR, BLOCK, BLOCK][..],
        &[PAIR, PAIR, SECTOR][..],
        &[PAIR, PAIR, BLOCK, BLOCK - SECTOR][..],
    ] {
        check_requests(requests, false);
    }
}

#[test]
fn quad_requests_only_credit_previous_groups_and_handle_every_tail() {
    const PAIR: usize = 2 * BLOCK;
    const QUAD: usize = 4 * BLOCK;
    for requests in [
        &[QUAD, SECTOR][..],
        &[QUAD, BLOCK][..],
        &[QUAD, BLOCK, SECTOR][..],
        &[QUAD, PAIR, BLOCK][..],
        &[QUAD, PAIR, BLOCK, BLOCK - SECTOR][..],
        &[QUAD, QUAD, BLOCK, SECTOR][..],
    ] {
        check_requests(requests, true);
    }
}

fn check_requests(requests: &[usize], quad: bool) {
    let size = requests.iter().sum();
    let (mut reader, file) = header(TelegramReader::with_block_reads(), size, None);
    let base = reader.bytes.as_ptr();
    if quad {
        assert!(reader.enable_quad_stream(|| true));
    } else {
        assert!(reader.enable_paired_stream(|| true));
    }
    let mut image = None;
    for &expected in requests {
        let at = reader.offset;
        let eligible = (at - reader.first) / BLOCK;
        assert!(image.is_none());
        image = reader.push_stream(|bytes, work, receive| {
            assert_eq!(bytes, expected);
            assert!(receive(&file[at..at + bytes]));
            // Even a late or duplicate callback cannot check this transfer.
            work();
            work();
            true
        }).unwrap();
        assert_eq!(reader.verified_blocks(), eligible);
    }
    let mut image = image.unwrap();
    assert_eq!(image.volume.as_ptr(), base);
    assert_eq!(&image.volume[..], &file[..reader.len]);
    assert_eq!(image.checked, (size - 1) / BLOCK * BLOCK);
    assert!(image.mount().is_err());
    assert_eq!(Verification::new(&image).unclaimed(), 1);
    assert!(image.check_block().unwrap());
}

#[test]
fn quad_setup_requires_a_pinned_table_and_keeps_the_pair_fallback() {
    let mut fresh = TelegramReader::with_block_reads();
    assert!(!fresh.enable_quad_stream(|| panic!("unverified table")));
    let size = 4 * BLOCK + SECTOR;
    let (mut short, _) = header(TelegramReader::with_block_reads(), 4 * BLOCK, None);
    assert!(!short.enable_quad_stream(|| panic!("no sector left for the tail")));
    let (mut reader, _) = header(TelegramReader::with_block_reads(), size, None);
    assert!(!reader.enable_quad_stream(|| false));
    assert!(reader.enable_paired_stream(|| true));
    assert!(!reader.enable_quad_stream(|| panic!("replacing a pair")));
    let (mut quad, _) = header(TelegramReader::with_block_reads(), size, None);
    assert!(quad.enable_quad_stream(|| true));
    assert!(quad.enable_overlap(1).is_none());
    assert!(!quad.enable_paired_stream(|| panic!("replacing a quad")));
    let (mut parallel, _) = header(TelegramReader::with_block_reads(), size, None);
    assert!(parallel.enable_overlap(1).is_some());
    assert!(!parallel.enable_quad_stream(|| panic!("parallel checks")));
}

#[test]
fn each_bad_quad_block_drains_the_transfer_without_credit_or_retry() {
    for at in [0, BLOCK, 2 * BLOCK, 3 * BLOCK, 4 * BLOCK - 1] {
        let (mut reader, file) = header(
            TelegramReader::with_block_reads(), 8 * BLOCK + SECTOR, Some(at),
        );
        assert!(reader.enable_quad_stream(|| true));
        assert!(deliver(&mut reader, &file, true).unwrap().is_none());
        let offset = reader.offset;
        let mut drained = false;
        let result = reader.push_stream(|count, work, receive| {
            assert_eq!(count, 4 * BLOCK);
            work();
            drained = true;
            receive(&file[offset..offset + count])
        });
        assert!(drained);
        assert_eq!(result.err(), Some("profile data verification failed"));
        assert_eq!(reader.verified_blocks(), 0);
        assert_eq!(reader.bytes.capacity(), 0);
        assert!(reader.push_stream(|_, _, _| panic!("retried DMA")).is_err());
    }
}

#[test]
fn missing_quad_callback_never_skips_the_unchecked_suffix() {
    let (mut reader, file) = header(
        TelegramReader::with_block_reads(), 8 * BLOCK + SECTOR, Some(7 * BLOCK),
    );
    assert!(reader.enable_quad_stream(|| true));
    assert!(deliver(&mut reader, &file, true).unwrap().is_none());
    assert!(deliver(&mut reader, &file, false).unwrap().is_none());
    let mut image = deliver(&mut reader, &file, true).unwrap().unwrap();
    assert_eq!(image.checked, 4 * BLOCK);
    for _ in 4..7 {
        assert!(!image.check_block().unwrap());
    }
    assert!(image.check_block().is_err());
    assert!(image.mount().is_err());
}

#[test]
fn either_corrupt_block_drains_the_next_command_without_credit_for_the_pair() {
    for damage in [0, BLOCK - 1, BLOCK, 2 * BLOCK - 1] {
        let (mut reader, file) = header(
            TelegramReader::with_block_reads(), 4 * BLOCK + SECTOR, Some(damage),
        );
        assert!(reader.enable_paired_stream(|| true));
        assert!(deliver(&mut reader, &file, true).unwrap().is_none());
        let at = reader.offset;
        let mut drained = false;
        let result = reader.push_stream(|bytes, work, receive| {
            assert_eq!(bytes, 2 * BLOCK);
            work();
            drained = true;
            receive(&file[at..at + bytes])
        });
        assert!(drained);
        assert_eq!(result.err(), Some("profile data verification failed"));
        assert_eq!(reader.verified_blocks(), 0);
        assert_eq!(reader.bytes.capacity(), 0);
        assert!(reader.push_stream(|_, _, _| panic!("retry")).is_err());
    }
}

#[test]
fn skipped_work_does_not_skip_a_hole_or_verify_the_tail_early() {
    for damage in [3 * BLOCK, 4 * BLOCK + SECTOR - 1] {
        let (mut reader, file) = header(
            TelegramReader::with_block_reads(), 4 * BLOCK + SECTOR, Some(damage),
        );
        assert!(reader.enable_paired_stream(|| true));
        assert!(deliver(&mut reader, &file, true).unwrap().is_none());
        assert!(deliver(&mut reader, &file, false).unwrap().is_none());
        let mut image = deliver(&mut reader, &file, true).unwrap().unwrap();
        assert_eq!(reader.verified_blocks(), 2);
        assert_eq!(image.checked, 2 * BLOCK);
        while image.checked / BLOCK < damage / BLOCK {
            assert!(!image.check_block().unwrap());
        }
        assert!(image.check_block().is_err());
        assert!(image.mount().is_err());
    }
}

#[test]
fn paired_transport_failure_or_short_delivery_never_commits_a_proof_or_retries() {
    for short in [false, true] {
        let (mut reader, file) = header(TelegramReader::with_block_reads(), 4 * BLOCK + SECTOR, None);
        assert!(reader.enable_paired_stream(|| true));
        assert!(deliver(&mut reader, &file, true).unwrap().is_none());
        let at = reader.offset;
        let result = reader.push_stream(|bytes, work, receive| {
            work();
            let len = if short { bytes - SECTOR } else { bytes };
            assert!(receive(&file[at..at + len]));
            short // claim success on short delivery, fail after complete delivery
        });
        assert_eq!(result.err(), Some("boot file read failed"));
        assert_eq!(reader.offset, at);
        assert_eq!(reader.verified_blocks(), 0);
        assert_eq!(reader.bytes.capacity(), 0);
        assert!(reader.push_stream(|_, _, _| panic!("retry")).is_err());
    }
}

#[test]
#[ignore = "requires ORBITA_TELEGRAM_READY, the exact optional desktop image"]
fn original_telegram_paired_stream_verifies_the_same_volume_with_one_tail_check() {
    read_original(2, Schedule::Solo);
}

#[test]
#[ignore = "requires ORBITA_TELEGRAM_READY, the exact optional desktop image"]
fn original_telegram_quad_stream_verifies_the_same_volume_with_one_tail_check() {
    read_original(4, Schedule::Solo);
}

#[test]
#[ignore = "requires ORBITA_TELEGRAM_READY, the exact optional desktop image"]
fn original_telegram_shared_reader_checks_one_copy_per_pair_and_the_full_inventory() {
    read_original(2, Schedule::Early);
}

#[test]
#[ignore = "requires ORBITA_TELEGRAM_READY, the exact optional desktop image"]
fn original_telegram_late_worker_can_claim_a_posted_copy_without_extra_io() {
    read_original(2, Schedule::Late);
    read_original(2, Schedule::Posted);
}

#[derive(Debug, PartialEq)]
enum Schedule {
    Solo,
    Early,
    Late,
    Posted,
}

fn read_original(group: usize, schedule: Schedule) {
    use std::io::Read;
    let mut file = std::fs::File::open(std::env::var_os("ORBITA_TELEGRAM_READY").unwrap()).unwrap();
    let len = file.metadata().unwrap().len() as usize;
    assert_eq!(Telegram::volume_len(), Ok(len as u64));
    let mut reader = TelegramReader::with_block_reads();
    assert!(reader.push(|out| {
        file.read_exact(out).unwrap();
        Ok(())
    }).unwrap().is_none());
    let header = reader.offset;
    let base = reader.bytes.as_ptr();
    let blocks = (len - reader.first).div_ceil(BLOCK);
    let helper = if schedule != Schedule::Solo {
        Some(reader.enable_paired_overlap(1, || true).unwrap().upgrade().unwrap())
    } else {
        if group == 4 {
            assert!(reader.enable_quad_stream(|| true));
        } else {
            assert!(reader.enable_paired_stream(|| true));
        }
        None
    };
    let mut copied = 0;
    let mut buffer = alloc::vec![0; group * BLOCK];
    let (mut commands, mut paired, mut quads, mut bytes) = (0, 0, 0, 0);
    let mut image = loop {
        let left = len - reader.offset;
        let posted = schedule == Schedule::Posted && reader.pending_checks() != 0;
        let result = reader.push_stream_after_dispatch(posted, |count, work, receive| {
            commands += 1;
            paired += usize::from(count == 2 * BLOCK);
            quads += usize::from(count == 4 * BLOCK);
            bytes += count;
            work();
            // Delay the AP until the BSP has exhausted its inline work,
            // but let it run before the next DMA buffer is offered.
            if matches!(schedule, Schedule::Late | Schedule::Posted)
                && helper.as_ref().unwrap().check_one()
            {
                copied += 1;
            }
            file.read_exact(&mut buffer[..count.min(left)]).unwrap();
            receive(&buffer[..count])
        }).unwrap();
        if let Some(image) = result {
            break image;
        }
        if let Some(job) = &helper {
            // Repeatable ownership schedule, not a timing measurement.
            assert_eq!(reader.pending_checks(), 1);
            if schedule == Schedule::Early {
                assert!(job.check_one());
                copied += 1;
            }
        }
    };
    if helper.is_some() {
        // The final command always reclaims an unclaimed predecessor.
        let expected = match schedule {
            Schedule::Early => commands - 1,
            Schedule::Late => 0,
            Schedule::Posted => commands - 2,
            Schedule::Solo => unreachable!(),
        };
        assert_eq!(copied, expected);
        assert_eq!(reader.inline_overlap_blocks() + copied, blocks - 1);
        std::println!(
            "AHCI shared {schedule:?} helper={copied} helper_bytes={} main={}",
            copied * BLOCK, reader.inline_overlap_blocks()
        );
    }
    assert_eq!(header + bytes, len.next_multiple_of(SECTOR));
    let expected_quads = if group == 4 { (blocks - 1) / 4 } else { 0 };
    let remaining = blocks - 1 - 4 * expected_quads;
    assert_eq!(quads, expected_quads);
    assert_eq!(paired, remaining / 2);
    assert_eq!(commands, expected_quads + remaining.div_ceil(2) + 1);
    assert_eq!(image.volume.as_ptr(), base);
    assert_eq!(image.volume.len(), len);
    assert_eq!(reader.verified_blocks(), blocks - 1);
    assert_eq!(Verification::new(&image).unclaimed(), 1);
    assert!(image.mount().is_err());
    assert!(image.check_block().unwrap());
    assert_eq!(Telegram::inventory(&image.mount().unwrap()).unwrap(), (4, 384));
    std::println!(
        "AHCI header={header} commands={commands} paired={paired} quads={quads} bytes={bytes} verified_prefix={} tail=1",
        reader.verified_blocks()
    );
}
