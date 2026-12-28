//! Sector reads from a contiguous, length-checked boot file.
use super::{BLOCK, PIN, Telegram};
use alloc::{sync::Arc, vec::Vec};

mod overlap;
#[cfg(all(test, feature = "pinned-rx"))]
mod pinned;
mod stream;
mod usb;
pub use overlap::ReadVerification;

const SECTOR: usize = 512;
const CHUNK: usize = 64 << 10;

#[derive(Default, PartialEq, Eq)]
enum BodyReads {
    #[default]
    Chunk,
    Block,
    GroupedStream(usize),
}

/// Incrementally load one pinned Telegram volume. Body verification begins
/// at zero unless [Self::enable_overlap], [Self::push_stream] or
/// [Self::push_during_read] verified a contiguous prefix.
#[derive(Default)]
pub struct TelegramReader {
    bytes: Vec<u8>,
    first: usize,
    len: usize,
    offset: usize,
    // Optional space between the pinned table and the first body byte.
    // Only in-memory offsets include it. Disk reads always count sectors.
    #[cfg(feature = "pinned-rx")]
    padding: Option<usize>,
    body_reads: BodyReads,
    overlap: Option<Arc<ReadVerification>>,
    #[cfg(feature = "paired-buffer")]
    exchange: Option<overlap::Exchange>,
    sealed_blocks: usize,
    sealed_inline: usize,
    partial: Option<usb::Partial>,
    stopped: Option<&'static str>,
}

impl TelegramReader {
    /// Create an empty reader without allocating or touching the device.
    pub const fn new() -> Self {
        Self {
            bytes: Vec::new(),
            first: 0,
            len: 0,
            offset: 0,
            #[cfg(feature = "pinned-rx")]
            padding: None,
            body_reads: BodyReads::Chunk,
            overlap: None,
            #[cfg(feature = "paired-buffer")]
            exchange: None,
            sealed_blocks: 0,
            sealed_inline: 0,
            partial: None,
            stopped: None,
        }
    }

    /// Read up to 256 KiB per body request on a transport that can combine
    /// those sectors. The first request still ends at the table's last sector.
    pub fn with_block_reads() -> Self {
        let mut reader = Self::new();
        reader.body_reads = BodyReads::Block;
        reader
    }

    /// File bytes accepted so far, excluding any padding in the last sector.
    pub fn bytes_read(&self) -> u64 {
        (self.offset - self.pad()) as u64
    }

    fn pad(&self) -> usize {
        #[cfg(feature = "pinned-rx")]
        { self.padding.unwrap_or(0) }
        #[cfg(not(feature = "pinned-rx"))]
        { 0 }
    }

    // Round a memory offset in the coordinate system of the original file.
    fn sector_end(&self, at: usize) -> usize {
        let pad = self.pad();
        (at - pad).next_multiple_of(SECTOR) + pad
    }

    /// Align complete primary executable pages in the immutable allocation.
    /// Call before the first sector. Verification still covers the original
    /// table and every body block in the original order.
    #[cfg(feature = "pinned-rx")]
    pub fn align_primary(mut self) -> Self {
        if self.offset == 0 {
            self.padding = Some(0);
        }
        self
    }

    /// Fill one consecutive span at [Self::bytes_read], in whole 512-byte
    /// sectors up to 64 KiB, or 256 KiB with [Self::with_block_reads].
    /// The caller must fill the entire slice or fail.
    /// After an error or the final image, no further reads are issued.
    /// The returned image still requires [Telegram::check_block] or
    /// [super::Verification] before it can be mounted.
    pub fn push(
        &mut self,
        read: impl FnMut(&mut [u8]) -> Result<(), &'static str>,
    ) -> Result<Option<Telegram>, &'static str> {
        self.push_pinned(PIN, read)
    }

    fn push_pinned(
        &mut self,
        pin: &str,
        read: impl FnMut(&mut [u8]) -> Result<(), &'static str>,
    ) -> Result<Option<Telegram>, &'static str> {
        self.advance(|reader| reader.read_chunk(pin, read))
    }

    fn advance(
        &mut self,
        fill: impl FnOnce(&mut Self) -> Result<(), &'static str>,
    ) -> Result<Option<Telegram>, &'static str> {
        if let Some(reason) = self.stopped {
            return Err(reason);
        }
        if let Err(reason) = fill(self) {
            self.cancel_overlap();
            self.stopped = Some(reason);
            self.bytes = Vec::new();
            return Err(reason);
        }
        self.offset = self.bytes.len().min(self.len);
        if self.offset < self.len {
            return Ok(None);
        }
        self.stopped = Some("profile already read");
        self.bytes.truncate(self.len);
        Ok(Some(Telegram {
            volume: Arc::new(core::mem::take(&mut self.bytes)),
            first: self.first,
            checked: self.sealed_blocks * BLOCK,
        }))
    }

    fn read_chunk(
        &mut self,
        pin: &str,
        mut read: impl FnMut(&mut [u8]) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        if self.offset == 0 {
            let (size, first, digest) = Telegram::layout(pin)?;
            let prefix = first.next_multiple_of(SECTOR);
            if prefix > CHUNK {
                return Err("unsupported profile table size");
            }
            self.bytes
                .try_reserve_exact(prefix)
                .map_err(|_| "profile memory")?;
            self.bytes.resize(prefix, 0);
            read(&mut self.bytes)?;
            if !Telegram::header(&self.bytes[..first], size, digest) {
                return Err("profile table verification failed");
            }
            self.first = first;
            self.len = first + size;
            // The final table sector also contains unchecked payload.
            // Keep those bytes and reserve the rest without zeroing it yet.
            let reserve = self.len.next_multiple_of(SECTOR) - prefix;
            #[cfg(feature = "pinned-rx")]
            if self.padding.is_some() {
                let page = crate::memory::PAGE as usize;
                if self.bytes.try_reserve_exact(reserve + page - 1).is_ok() {
                    // Only the unverified suffix of the last table sector
                    // moves. The pinned header and digest slots never move
                    // relative to the start of the allocation.
                    let start = self.bytes.as_ptr() as usize + first + super::PRIMARY;
                    let pad = start.wrapping_neg() % page;
                    self.bytes.resize(prefix + pad, 0);
                    self.bytes.copy_within(first..prefix, first + pad);
                    self.bytes[first..first + pad].fill(0);
                    self.padding = Some(pad);
                    self.first += pad;
                    self.len += pad;
                    return Ok(());
                }
                // Fragmentation can still allow the original allocation.
                self.padding = None;
            }
            self.bytes.try_reserve_exact(reserve).map_err(|_| "profile memory")?;
        } else {
            let end = self.body_end()?;
            self.bytes.resize(end, 0);
            read(&mut self.bytes[self.offset..])?;
            self.accept_body()?;
        }
        Ok(())
    }

    fn body_end(&self) -> Result<usize, &'static str> {
        if self.first == 0 || self.offset == 0 {
            return Err("profile header required");
        }
        if let Some(work) = &self.overlap {
            work.status()?;
        }
        let limit = if self.body_reads == BodyReads::Chunk { CHUNK } else { BLOCK };
        Ok((self.offset + limit).min(self.sector_end(self.len)))
    }

    fn accept_body(&mut self) -> Result<(), &'static str> {
        if let Some(work) = &self.overlap {
            if self.bytes.len() >= self.len {
                // Seal before publishing this allocation. Even a full final
                // block is left to the ordinary immutable check.
                (self.sealed_blocks, self.sealed_inline) = work.seal()?;
                self.overlap = None;
            } else {
                work.offer(&self.bytes, self.first)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::{HEADER, Verification, tests::sample};
    use alloc::{format, string::String, vec};
    use sha2::{Digest, Sha256};

    pub(super) fn block_file(size: usize, damage: Option<usize>) -> (Vec<u8>, String) {
        let mut body = vec![0; size];
        let mut file = b"ORBRDY01".to_vec();
        file.extend_from_slice(&(size as u64).to_le_bytes());
        file.extend_from_slice(&[0x97; 32]);
        for (i, chunk) in body.chunks_mut(BLOCK).enumerate() {
            chunk.fill(1 + i as u8);
            file.extend_from_slice(&Sha256::digest(chunk));
        }
        let pin = format!("{size} {:x}", Sha256::digest(&file));
        if let Some(at) = damage {
            body[at] ^= 1;
        }
        file.extend_from_slice(&body);
        (file, pin)
    }

    fn load(file: &[u8], pin: &str) -> Telegram {
        let mut reader = TelegramReader::new();
        assert_eq!(reader.bytes.capacity(), 0);
        assert_eq!(reader.bytes_read(), 0);
        let mut allocation = core::ptr::null();
        let mut offset = 0;
        loop {
            let mut count = 0;
            let image = reader
                .push_pinned(pin, |out| {
                    assert_eq!(count, 0);
                    count = out.len();
                    assert!((SECTOR..=CHUNK).contains(&count));
                    assert!(count.is_multiple_of(SECTOR));
                    let take = count.min(file.len() - offset);
                    out[..take].copy_from_slice(&file[offset..offset + take]);
                    out[take..].fill(0xa5);
                    Ok(())
                })
                .unwrap();
            assert_ne!(count, 0);
            if offset == 0 {
                assert_eq!(count, SECTOR);
                allocation = reader.bytes.as_ptr();
            }
            offset += count;
            assert_eq!(reader.bytes_read(), offset.min(file.len()) as u64);
            if let Some(image) = image {
                assert_eq!(offset, file.len().next_multiple_of(SECTOR));
                assert_eq!(image.volume.as_ptr(), allocation);
                assert_eq!(image.volume.as_slice(), file);
                assert!(reader.push(|_| panic!("read past EOF")).is_err());
                return image;
            }
            assert!(offset < file.len());
        }
    }

    #[test]
    fn one_read_per_step_preserves_the_allocation_and_trims_padding() {
        let (file, pin) = sample();
        let image = load(&file, &pin);
        assert_eq!(image.percent(), 0);
        assert!(image.mount().is_err());
        let work = Verification::new(&image);
        assert_eq!(work.unclaimed(), 2);
        while work.check_one() {}
        assert!(work.finish().unwrap().unwrap().matches(&image.volume));
    }

    #[test]
    fn block_reads_keep_the_table_separate_and_require_a_complete_body_check() {
        let (mut file, pin) = sample();
        for damaged in [false, true] {
            if damaged {
                *file.last_mut().unwrap() ^= 1;
            }
            let mut reader = TelegramReader::with_block_reads();
            let mut offset = 0;
            let mut image = None;
            for expected in [SECTOR, BLOCK, SECTOR] {
                assert!(image.is_none());
                image = reader.push_pinned(&pin, |out| {
                    assert_eq!(out.len(), expected);
                    let take = expected.min(file.len() - offset);
                    out[..take].copy_from_slice(&file[offset..offset + take]);
                    out[take..].fill(0xa5);
                    offset += take;
                    Ok(())
                }).unwrap();
                assert_eq!(reader.bytes_read(), offset as u64);
            }
            let mut image = image.unwrap();
            assert_eq!(image.volume.as_slice(), file);
            assert_eq!(image.percent(), 0);
            assert_eq!(image.check_block(), Ok(false));
            assert!(!image.complete());
            if damaged {
                assert!(image.check_block().is_err());
                assert!(!image.complete());
            } else {
                assert_eq!(image.check_block(), Ok(true));
            }
        }
    }

    #[test]
    fn body_is_unchecked_even_in_the_first_and_last_sector() {
        let (mut file, pin) = sample();
        for at in [HEADER + 64, file.len() - 1] {
            file[at] ^= 1;
            let image = load(&file, &pin);
            let work = Verification::new(&image);
            assert_eq!(work.percent(), 0);
            while work.check_one() {}
            assert!(work.finish().is_err());
            assert!(image.mount().is_err());
            file[at] ^= 1;
        }
    }

    #[test]
    fn bad_boot_table_never_reserves_the_body() {
        let mut reader = TelegramReader::new();
        let (size, first, _) = Telegram::layout(PIN).unwrap();
        assert_eq!(Telegram::volume_len(), Ok((first + size) as u64));
        let result = reader.read_chunk(PIN, |out| {
            assert_eq!(out.len(), first.next_multiple_of(SECTOR));
            out[..8].copy_from_slice(b"ORBRDY01");
            out[8..16].copy_from_slice(&(size as u64).to_le_bytes());
            Ok(())
        });
        assert_eq!(result, Err("profile table verification failed"));
        // Inspect before push discards the failed buffer.
        assert!(reader.bytes.capacity() <= CHUNK);
    }

    #[test]
    fn invalid_table_stops_at_its_sector_boundary() {
        let (mut file, pin) = sample();
        for at in [0, 8, 16, HEADER, HEADER + 63] {
            file[at] ^= 1;
            let mut reader = TelegramReader::new();
            let result = reader.push_pinned(&pin, |out| {
                assert_eq!(out.len(), SECTOR);
                out.copy_from_slice(&file[..SECTOR]);
                Ok(())
            });
            let error = Some("profile table verification failed");
            assert_eq!(result.err(), error);
            assert_eq!(
                reader.push(|_| panic!("retried invalid table")).err(),
                error
            );
            assert_eq!(reader.bytes.capacity(), 0);
            file[at] ^= 1;
        }
    }

    #[test]
    fn failed_io_drops_partial_data_and_cannot_be_retried() {
        let (file, pin) = sample();
        for (mut reader, stop) in [
            (TelegramReader::new(), 0),
            (TelegramReader::new(), SECTOR),
            (TelegramReader::new(), SECTOR + CHUNK),
            (TelegramReader::with_block_reads(), SECTOR),
            (TelegramReader::with_block_reads(), SECTOR + BLOCK),
        ] {
            while reader.bytes_read() < stop as u64 {
                let offset = reader.bytes_read() as usize;
                let result = reader.push_pinned(&pin, |out| {
                    out.copy_from_slice(&file[offset..offset + out.len()]);
                    Ok(())
                });
                assert!(result.unwrap().is_none());
            }
            let failed = reader
                .push_pinned(&pin, |out| {
                    out[0] = 0xff;
                    Err("device error")
                })
                .err();
            assert_eq!(failed, Some("device error"));
            assert_eq!(reader.bytes_read(), stop as u64);
            assert_eq!(reader.bytes.capacity(), 0);
            assert_eq!(reader.push(|_| panic!("retried IO")).err(), failed);
        }
    }
}
