use super::*;
use crate::profile::{HEADER, Verification, tests::sample};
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
