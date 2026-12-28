//! A USB READ(10) carries 64 KiB, one quarter of an authenticated block.
//! While the controller owns the next transfer, hash only the preceding
//! completed bytes in the private, append-only allocation.
use super::{BLOCK, CHUNK, Telegram, TelegramReader};
use crate::profile::HEADER;
use alloc::vec::Vec;
use core::cell::RefCell;
use sha2::{Digest, Sha256};

const _: () = assert!(BLOCK.is_multiple_of(CHUNK));

/// Progress inside a single block of the reader's immutable prefix.
pub(super) struct Partial {
    number: usize,
    used: usize,
    digest: Sha256,
}

impl Partial {
    fn new(number: usize) -> Self {
        Self {
            number,
            used: 0,
            digest: Sha256::new(),
        }
    }

    fn step(&mut self, prefix: &[u8], first: usize) -> Result<bool, &'static str> {
        // The last table sector can also contain the first payload bytes.
        // Digest boundaries are relative to the body, not the USB request.
        let start = first + self.number * BLOCK + self.used;
        let Some(chunk) = prefix.get(start..start + CHUNK) else {
            return Ok(false);
        };
        self.digest.update(chunk);
        self.used += CHUNK;
        if self.used != BLOCK {
            return Ok(false);
        }
        let slot = HEADER + self.number * 32;
        if self.digest.finalize_reset()[..] != prefix[slot..slot + 32] {
            return Err("profile data verification failed");
        }
        Ok(true)
    }
}

impl TelegramReader {
    /// Read body sectors after [Self::push] has authenticated the table.
    /// The transport must fill the entire destination or return false.
    /// It may call the work function during DMA, then finish the command
    /// and validate the device status before returning.
    ///
    /// Each request can hash at most 64 KiB of earlier data. Only a
    /// complete matching block advances the verified prefix. Skipped
    /// callbacks, partial hashes and the final block leave the ordinary
    /// immutable volume checks responsible for the remaining bytes.
    pub fn push_during_read(
        &mut self,
        read: impl FnOnce(&mut [u8], &mut dyn FnMut()) -> bool,
    ) -> Result<Option<Telegram>, &'static str> {
        // Legacy devices require an initialized mutable destination.
        self.usb_request(BLOCK, |bytes, len, check| {
            let start = bytes.len();
            bytes.resize(start + len, 0);
            let (prefix, out) = bytes.split_at_mut(start);
            read(out, &mut || check(prefix))
        })
    }

    /// Append exactly one successful USB READ(10) after [Self::push] has
    /// authenticated the table. The transport receives a sector-aligned
    /// size of up to 64 KiB, optional work for the data stage, and a
    /// synchronous consumer for the entire payload after status validation.
    /// A skipped, repeated or incorrectly sized delivery fails the read.
    pub fn push_usb_stream(
        &mut self,
        transfer: impl FnOnce(usize, &mut dyn FnMut(), &mut dyn FnMut(&[u8]) -> bool) -> bool,
    ) -> Result<Option<Telegram>, &'static str> {
        self.usb_request(CHUNK, |bytes, len, check| {
            let start = bytes.len();
            let bytes = RefCell::new(bytes);
            let mut delivered = None;
            // These callbacks are synchronous. Even late work can only
            // access bytes from before this command, never its new data.
            let mut work = || check(&bytes.borrow()[..start]);
            let mut receive = |chunk: &[u8]| {
                let valid = delivered.is_none() && chunk.len() == len;
                delivered = Some(valid);
                if valid {
                    bytes.borrow_mut().extend_from_slice(chunk);
                }
                valid
            };
            transfer(len, &mut work, &mut receive) && delivered == Some(true)
        })
    }

    fn usb_request(
        &mut self,
        limit: usize,
        read: impl FnOnce(&mut Vec<u8>, usize, &mut dyn FnMut(&[u8])) -> bool,
    ) -> Result<Option<Telegram>, &'static str> {
        self.advance(|reader| {
            let len = (reader.body_end()? - reader.offset).min(limit);
            let number = reader.sealed_blocks;
            let local =
                reader.overlap.is_none() && reader.first + (number + 1) * BLOCK < reader.len;
            let mut proof = None;
            let mut check = |prefix: &[u8]| {
                if local && proof.is_none() {
                    // A whole-block stream may have advanced the cursor
                    // between requests. Never reuse a stale partial hash.
                    let state = reader.partial.get_or_insert_with(|| Partial::new(number));
                    if state.number != number {
                        *state = Partial::new(number);
                    }
                    proof = Some(state.step(prefix, reader.first));
                }
            };
            // Even a failed proof must drain the bulk IN and its CSW.
            if !read(&mut reader.bytes, len, &mut check) {
                return Err("boot file read failed");
            }
            if proof.transpose()? == Some(true) {
                reader.sealed_blocks += 1;
                reader.partial = None;
            }
            reader.accept_body()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::{Verification, reader::SECTOR};
    use alloc::{format, vec, vec::Vec};

    fn opened(size: usize, damage: Option<usize>) -> (TelegramReader, Vec<u8>) {
        let mut body = vec![0; size];
        let mut file = b"ORBRDY01".to_vec();
        file.extend_from_slice(&(size as u64).to_le_bytes());
        file.extend_from_slice(&[0x97; 32]);
        for (i, chunk) in body.chunks_mut(CHUNK).enumerate() {
            chunk.fill(1 + i as u8);
        }
        for block in body.chunks(BLOCK) {
            file.extend_from_slice(&Sha256::digest(block));
        }
        let pin = format!("{size} {:x}", Sha256::digest(&file));
        if let Some(at) = damage {
            body[at] ^= 1;
        }
        file.extend_from_slice(&body);
        file.resize(file.len().next_multiple_of(SECTOR), 0x71);
        let mut reader = TelegramReader::new();
        let result = reader
            .push_pinned(&pin, |out| {
                out.copy_from_slice(&file[..SECTOR]);
                Ok(())
            })
            .unwrap();
        assert!(result.is_none());
        (reader, file)
    }

    fn read(
        reader: &mut TelegramReader,
        file: &[u8],
        run: bool,
    ) -> Result<Option<Telegram>, &'static str> {
        let at = reader.bytes_read() as usize;
        reader.push_during_read(|bytes, work| {
            assert!((SECTOR..=CHUNK).contains(&bytes.len()));
            assert!(bytes.len().is_multiple_of(SECTOR));
            if run {
                work();
                work(); // Only one completed chunk may be hashed per request.
            }
            bytes.copy_from_slice(&file[at..at + bytes.len()]);
            true
        })
    }

    #[test]
    fn usb_stream_appends_once_and_late_work_cannot_check_the_current_packet() {
        let size = 2 * BLOCK + 5 * SECTOR;
        let (mut reader, file) = opened(size, None);
        let base = reader.bytes.as_ptr();
        let mut image = loop {
            let at = reader.bytes_read() as usize;
            let ready = (at - reader.first) / BLOCK;
            let result = reader
                .push_usb_stream(|len, work, receive| {
                    assert_eq!(len, CHUNK.min(file.len() - at));
                    assert!(receive(&file[at..at + len]));
                    work();
                    work();
                    true
                })
                .unwrap();
            assert_eq!(reader.verified_blocks(), ready);
            if let Some(image) = result {
                break image;
            }
        };
        assert_eq!(image.volume.as_ptr(), base);
        assert_eq!(&image.volume[..], &file[..image.first + size]);
        assert_eq!(Verification::new(&image).unclaimed(), 1);
        assert!(image.mount().is_err());
        assert!(image.check_block().unwrap());
        assert!(reader.push_usb_stream(|_, _, _| panic!()).is_err());
    }

    #[test]
    fn usb_stream_rejects_missing_duplicate_or_malformed_packets_and_late_errors() {
        assert!(
            TelegramReader::new()
                .push_usb_stream(|_, _, _| panic!())
                .is_err()
        );
        for fault in 0..7 {
            let (mut reader, file) = opened(BLOCK + SECTOR, None);
            let at = reader.bytes_read() as usize;
            let result = reader.push_usb_stream(|len, work, receive| {
                let good = &file[at..at + len];
                work();
                match fault {
                    0 => return true,
                    1 => assert!(!receive(&[])),
                    2 => assert!(!receive(&good[..len - SECTOR])),
                    3 => assert!(!receive(&good[..len - 1])),
                    4 => assert!(!receive(&file[at..at + len + SECTOR])),
                    5 => assert!(receive(good)),
                    _ => {
                        assert!(receive(good));
                        return false;
                    }
                }
                assert!(!receive(good));
                true
            });
            assert_eq!(result.err(), Some("boot file read failed"));
            assert_eq!(reader.bytes_read(), at as u64);
            assert_eq!(reader.bytes.capacity(), 0);
            assert!(reader.push_usb_stream(|_, _, _| panic!()).is_err());
        }
    }

    #[test]
    fn usb_stream_drains_the_next_command_on_bad_digest_and_rejects_a_failed_tail() {
        for damage in [None, Some(CHUNK), Some(BLOCK - 1)] {
            let (mut reader, file) = opened(BLOCK + SECTOR, damage);
            for _ in 0..BLOCK / CHUNK {
                let at = reader.bytes_read() as usize;
                let result = reader.push_usb_stream(|len, work, receive| {
                    work();
                    receive(&file[at..at + len])
                });
                assert!(result.unwrap().is_none());
            }
            let mut drained = false;
            let result = reader.push_usb_stream(|len, work, receive| {
                assert_eq!(len, SECTOR);
                work();
                drained = true;
                damage.is_some() && receive(&file[file.len() - len..])
            });
            assert!(drained);
            let reason = if damage.is_some() {
                "profile data verification failed"
            } else {
                "boot file read failed"
            };
            assert_eq!(result.err(), Some(reason));
            assert_eq!(reader.verified_blocks(), 0);
            assert_eq!(reader.bytes.capacity(), 0);
            assert!(reader.push(|_| panic!("retried failed read")).is_err());
        }
    }

    #[test]
    fn only_complete_previous_blocks_are_sealed_and_the_final_block_is_checked_normally() {
        for size in [2 * BLOCK, 2 * BLOCK + SECTOR] {
            let (mut reader, file) = opened(size, None);
            let base = reader.bytes.as_ptr();
            let mut image = loop {
                let ready = reader.bytes_read() as usize - reader.first;
                let result = read(&mut reader, &file, true).unwrap();
                assert_eq!(reader.verified_blocks(), ready / BLOCK);
                if let Some(image) = result {
                    break image;
                }
            };
            assert_eq!(image.volume.as_ptr(), base);
            assert_eq!(&image.volume[..], &file[..image.first + size]);
            assert_eq!(Verification::new(&image).unclaimed(), 1);
            assert!(image.mount().is_err());
            assert!(image.check_block().unwrap());
            assert!(reader.push_during_read(|_, _| panic!()).is_err());
        }
    }

    #[test]
    fn missed_work_restarts_the_entire_unfinished_block_at_ordinary_verification() {
        for skip in [Some(1), Some(3), None] {
            let (mut reader, file) = opened(BLOCK + SECTOR, Some(0));
            let mut image = loop {
                let index = (reader.bytes_read() as usize - SECTOR) / CHUNK;
                let run = skip.is_some_and(|s| s != index);
                if let Some(image) = read(&mut reader, &file, run).unwrap() {
                    break image;
                }
            };
            assert_eq!(reader.verified_blocks(), 0);
            assert_eq!(Verification::new(&image).unclaimed(), 2);
            assert!(image.check_block().is_err());
            assert!(image.mount().is_err());
        }
    }

    #[test]
    fn corruption_in_the_table_sector_or_at_chunk_seams_drains_the_next_command_then_stops() {
        for at in [0, CHUNK - 1, CHUNK, BLOCK - 1] {
            let (mut reader, file) = opened(BLOCK + SECTOR, Some(at));
            for _ in 0..BLOCK / CHUNK {
                assert!(read(&mut reader, &file, true).unwrap().is_none());
            }
            let mut drained = false;
            let result = reader.push_during_read(|out, work| {
                work();
                out.copy_from_slice(&file[file.len() - SECTOR..]);
                drained = true;
                true
            });
            assert!(drained);
            assert_eq!(result.err(), Some("profile data verification failed"));
            assert_eq!(reader.verified_blocks(), 0);
            assert_eq!(reader.bytes.capacity(), 0);
            assert!(reader.push(|_| panic!("retry")).is_err());
        }
    }

    #[test]
    fn a_failed_transfer_cannot_commit_a_matching_digest_or_return_a_volume() {
        assert!(
            TelegramReader::new()
                .push_during_read(|_, _| panic!())
                .is_err()
        );
        let (mut reader, file) = opened(BLOCK + SECTOR, None);
        for _ in 0..BLOCK / CHUNK {
            assert!(read(&mut reader, &file, true).unwrap().is_none());
        }
        let result = reader.push_during_read(|out, work| {
            work();
            out.fill(0x71);
            false
        });
        assert_eq!(result.err(), Some("boot file read failed"));
        assert_eq!(reader.verified_blocks(), 0);
        assert_eq!(reader.bytes.capacity(), 0);
        assert!(reader.push_during_read(|_, _| panic!()).is_err());
    }

    #[test]
    fn switching_to_a_whole_block_check_never_reuses_a_partial_digest_for_the_next_block() {
        let (mut reader, file) = opened(2 * BLOCK + SECTOR, None);
        for _ in 0..BLOCK / CHUNK {
            assert!(read(&mut reader, &file, true).unwrap().is_none());
        }
        let start = reader.bytes_read() as usize;
        assert!(
            reader
                .push_stream(|len, work, receive| {
                    work();
                    receive(&file[start..start + len])
                })
                .unwrap()
                .is_none()
        );
        assert_eq!(reader.verified_blocks(), 1);
        let mut image = loop {
            if let Some(image) = read(&mut reader, &file, true).unwrap() {
                break image;
            }
        };
        assert_eq!(reader.verified_blocks(), 2);
        assert!(image.check_block().unwrap());
    }

    #[test]
    #[ignore = "requires ORBITA_TELEGRAM_READY, the exact optional desktop image"]
    fn original_telegram_usb_reads_overlap_all_complete_nonfinal_blocks() {
        use std::io::Read;
        let mut file =
            std::fs::File::open(std::env::var_os("ORBITA_TELEGRAM_READY").unwrap()).unwrap();
        let len = file.metadata().unwrap().len();
        assert_eq!(Telegram::volume_len(), Ok(len));
        let mut reader = TelegramReader::new();
        assert!(
            reader
                .push(|out| {
                    file.read_exact(out).unwrap();
                    Ok(())
                })
                .unwrap()
                .is_none()
        );
        let first = reader.bytes_read();
        let allocation = reader.bytes.as_ptr();
        let mut reads = 0;
        let mut packet = vec![0; CHUNK];
        let mut appended = 0;
        let mut image = loop {
            let left = (len - reader.bytes_read()) as usize;
            let result = reader
                .push_usb_stream(|size, work, receive| {
                    reads += 1;
                    assert_eq!(size, left.next_multiple_of(SECTOR).min(CHUNK));
                    work();
                    file.read_exact(&mut packet[..left.min(CHUNK)]).unwrap();
                    appended += size;
                    receive(&packet[..size])
                })
                .unwrap();
            if let Some(image) = result {
                break image;
            }
        };
        assert_eq!(reader.bytes_read(), len);
        assert_eq!(image.volume.as_ptr(), allocation);
        assert_eq!(
            appended,
            (len - first).next_multiple_of(SECTOR as u64) as usize
        );
        assert_eq!(reads, (len - first).div_ceil(CHUNK as u64));
        assert_eq!(
            reader.verified_blocks(),
            (len as usize - image.first - 1) / BLOCK
        );
        assert_eq!(Verification::new(&image).unclaimed(), 1);
        assert!(image.mount().is_err());
        assert!(image.check_block().unwrap());
        let fs = image.mount().unwrap();
        assert_eq!(Telegram::inventory(&fs).unwrap(), (4, 384));
        std::println!(
            "USB header={first} reads={reads} bytes={len} appended={appended} verified_prefix={} tail=1",
            reader.verified_blocks()
        );
    }
}
