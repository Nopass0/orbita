//! A reader may lend workers copies of complete blocks after pinning the
//! table. The growing volume stays private to the reader. A short lock
//! protects the slots, never a device request, a block copy or a digest.
use super::{BLOCK, BodyReads, Telegram, TelegramReader};
#[cfg(test)]
use super::SECTOR;
use crate::profile::HEADER;
use alloc::{
    sync::{Arc, Weak},
    vec::Vec,
};
use core::mem;
use sha2::{Digest, Sha256};
use spin::Mutex;

#[cfg(feature = "paired-buffer")]
mod exchange;
#[cfg(feature = "paired-buffer")]
pub(super) use exchange::Exchange;

const SLOTS: usize = 3;
const FAILED: &str = "profile data verification failed";

struct Block {
    number: usize,
    expected: [u8; 32],
    #[cfg(feature = "paired-buffer")]
    window: Option<exchange::Window>,
    bytes: Vec<u8>,
}

enum Slot {
    Free(Vec<u8>),
    Busy, // An exclusive copy, inline check or worker claim.
    Ready(Block),
    Done { bytes: Vec<u8>, inline: bool },
}

struct Queue {
    // The front represents block 'verified'. Later successes stay in place
    // until the front is done. All free slots form a suffix.
    slots: Vec<Slot>,
    verified: usize,
    inline: usize, // Only the inline portion of the *contiguous* prefix.
    failed: bool,
    sealed: bool,
}

/// Bounded, single-volume work for idle processors during sector reads.
/// Workers cannot supply data or verification results to the reader.
pub struct ReadVerification {
    queue: Mutex<Queue>,
}

impl TelegramReader {
    /// Opt in immediately after reading and authenticating the table with
    /// [Self::with_block_reads]. Reserve at most three reusable 256 KiB
    /// buffers. If unavailable, the ordinary post-read check still applies.
    /// Queue the weak handle only. Upgrade it when the worker actually runs.
    pub fn enable_overlap(&mut self, workers: usize) -> Option<Weak<ReadVerification>> {
        self.enable_with(workers, || {
            let mut bytes = Vec::new();
            bytes.try_reserve_exact(BLOCK).ok()?;
            Some(bytes)
        })
    }

    /// Select overlap once, after reserving the verified table and destination.
    /// With one helper, try 512 KiB DMA before falling back to single blocks.
    /// A test override can force either preference, never the memory budget.
    /// No device command is issued by this method.
    pub fn enable_ahci_overlap(
        &mut self,
        workers: usize,
        free_bytes: usize,
        paired_override: Option<bool>,
        prepare: impl FnOnce() -> bool,
    ) -> Option<Weak<ReadVerification>> {
        if workers == 0 || free_bytes < (102 << 20) {
            return None;
        }
        if paired_override.unwrap_or(workers == 1) && free_bytes >= (103 << 20) {
            if let Some(source) = self.enable_paired_overlap(workers, prepare) {
                return Some(source);
            }
        }
        self.enable_overlap(workers)
    }

    /// Opt in at the same point as [Self::enable_overlap] on a transport
    /// that can reserve a 512 KiB window. Up to three slots cover one
    /// outstanding worker, one inline check and a queued successor.
    /// Failure leaves ordinary block reads or a smaller overlap possible.
    pub fn enable_paired_overlap(
        &mut self,
        workers: usize,
        prepare: impl FnOnce() -> bool,
    ) -> Option<Weak<ReadVerification>> {
        if workers == 0 || self.offset + 2 * BLOCK >= self.len {
            return None;
        }
        let work = self.enable_overlap(SLOTS)?;
        if !prepare() {
            self.cancel_overlap();
            return None;
        }
        self.body_reads = BodyReads::GroupedStream(2);
        Some(work)
    }

    /// Inline checks credited to the verified prefix by the paired
    /// overlap reader. Ordinary single-CPU DMA checks are not included.
    pub fn inline_overlap_blocks(&self) -> usize {
        self.overlap
            .as_ref()
            .map_or(self.sealed_inline, |work| work.queue.lock().inline)
    }

    fn enable_with(
        &mut self,
        workers: usize,
        mut allocate: impl FnMut() -> Option<Vec<u8>>,
    ) -> Option<Weak<ReadVerification>> {
        if self.body_reads != super::BodyReads::Block
            || self.first == 0
            || self.stopped.is_some()
            || self.overlap.is_some()
            || self.offset != self.sector_end(self.first)
        {
            return None;
        }
        // A final block (even if full) always remains for the normal check.
        let count = workers.min(SLOTS).min((self.len - self.first - 1) / BLOCK);
        if count == 0 {
            return None;
        }
        let mut slots = Vec::new();
        slots.try_reserve_exact(count).ok()?;
        for _ in 0..count {
            slots.push(Slot::Free(allocate()?));
        }
        let work = Arc::new(ReadVerification {
            queue: Mutex::new(Queue {
                slots,
                verified: 0,
                inline: 0,
                failed: false,
                sealed: false,
            }),
        });
        let weak = Arc::downgrade(&work);
        self.overlap = Some(work);
        Some(weak)
    }

    /// Scheduling hint only. Zero can include checks currently in progress.
    pub fn pending_checks(&self) -> usize {
        self.overlap.as_ref().map_or(0, |work| {
            let queue = work.queue.lock();
            if queue.failed {
                return 0;
            }
            queue
                .slots
                .iter()
                .filter(|s| matches!(s, Slot::Ready(_)))
                .count()
        })
    }

    /// Number of successfully checked consecutive blocks starting at byte
    /// zero of the body. The result is frozen when the volume is returned.
    pub fn verified_blocks(&self) -> usize {
        self.overlap
            .as_ref()
            .map_or(self.sealed_blocks, |work| work.queue.lock().verified)
    }

    pub(super) fn cancel_overlap(&mut self) {
        if let Some(work) = self.overlap.take() {
            let _ = work.seal();
        }
        #[cfg(feature = "paired-buffer")]
        {
            self.exchange = None;
        }
    }
}

impl Drop for TelegramReader {
    fn drop(&mut self) {
        self.cancel_overlap();
    }
}

impl ReadVerification {
    pub(super) fn status(&self) -> Result<(), &'static str> {
        if self.queue.lock().failed {
            Err(FAILED)
        } else {
            Ok(())
        }
    }

    // Only the reader produces work. If the pool is full, the next call
    // resumes at the first missing block, never at the latest disk offset.
    pub(super) fn offer(&self, file: &[u8], first: usize) -> Result<(), &'static str> {
        self.offer_with(file, first, |block, _, bytes| block.bytes.extend_from_slice(bytes))
    }

    fn offer_with(
        &self,
        file: &[u8],
        first: usize,
        fill: impl FnOnce(&mut Block, usize, &[u8]),
    ) -> Result<(), &'static str> {
        let (number, mut bytes) = {
            let mut queue = self.queue.lock();
            if queue.failed {
                return Err(FAILED);
            }
            let Some(i) = queue.slots.iter().position(|s| matches!(s, Slot::Free(_))) else {
                return Ok(());
            };
            let number = queue.verified + i;
            if first + (number + 1) * BLOCK > file.len() {
                return Ok(());
            }
            let Slot::Free(bytes) = mem::replace(&mut queue.slots[i], Slot::Busy) else {
                unreachable!()
            };
            (number, bytes)
        };
        // The last table sector already contained the start of block zero.
        let start = first + number * BLOCK;
        let slot = HEADER + number * 32;
        let mut expected = [0; 32];
        expected.copy_from_slice(&file[slot..slot + 32]);
        bytes.clear();
        let mut block = Block {
            number,
            expected,
            bytes,
            #[cfg(feature = "paired-buffer")]
            window: None,
        };
        fill(&mut block, start, &file[start..start + BLOCK]);

        let mut queue = self.queue.lock();
        if queue.failed {
            return Err(FAILED);
        }
        // Earlier blocks may have finished during the copy. A busy slot
        // cannot be retired until this worker publishes a successful check.
        let i = number - queue.verified;
        queue.slots[i] = Slot::Ready(block);
        Ok(())
    }

    fn claim(&self) -> Option<Block> {
        let mut queue = self.queue.lock();
        if queue.sealed || queue.failed {
            return None;
        }
        let slot = queue
            .slots
            .iter_mut()
            .find(|s| matches!(s, Slot::Ready(_)))?;
        let Slot::Ready(block) = mem::replace(slot, Slot::Busy) else {
            unreachable!()
        };
        Some(block)
    }

    fn verify(&self, block: Block) -> bool {
        #[cfg(feature = "paired-buffer")]
        let valid = match block.window {
            Some(window) => window.verify(&block.bytes, &block.expected),
            None => Sha256::digest(&block.bytes)[..] == block.expected,
        };
        #[cfg(not(feature = "paired-buffer"))]
        let valid = Sha256::digest(&block.bytes)[..] == block.expected;
        self.finish(block.number, block.bytes, valid, false)
    }

    fn finish(&self, number: usize, bytes: Vec<u8>, valid: bool, inline: bool) -> bool {
        let mut queue = self.queue.lock();
        if queue.sealed || queue.failed {
            return false;
        }
        if !valid {
            queue.failed = true;
            return false;
        }
        let i = number - queue.verified;
        queue.slots[i] = Slot::Done { bytes, inline };
        while let Slot::Done { bytes, inline } = &mut queue.slots[0] {
            let bytes = mem::take(bytes);
            let local = *inline;
            queue.slots[0] = Slot::Free(bytes);
            queue.slots.rotate_left(1);
            queue.verified += 1;
            queue.inline += usize::from(local);
        }
        true
    }

    // Only the owner of the growing Vec calls this. Prefer an unassigned
    // block so that a dispatched helper can still claim its copy. A delayed
    // callback can lose an unclaimed Ready slot, never a Busy one. Always
    // read the owner's immutable prefix, even when reclaiming a slot.
    fn inline_claim(
        &self,
        full: usize,
        posted: bool,
    ) -> Result<Option<(usize, Vec<u8>)>, &'static str> {
        let mut queue = self.queue.lock();
        if queue.sealed || queue.failed {
            return Err(FAILED);
        }
        let available = full.saturating_sub(queue.verified).min(queue.slots.len());
        let slots = &mut queue.slots[..available];
        let Some(i) = slots
            .iter()
            .position(|s| matches!(s, Slot::Free(_)))
            .or_else(|| {
                // If the helper has just been posted, do not race it for
                // the new copy after our own first check. Older holes are
                // still reclaimed, even if the helper never started.
                slots
                    .iter()
                    .position(|s| matches!(s, Slot::Ready(b) if !posted || b.number + 2 < full))
            })
        else {
            return Ok(None);
        };
        let bytes = match mem::replace(&mut slots[i], Slot::Busy) {
            Slot::Free(bytes) | Slot::Ready(Block { bytes, .. }) => bytes,
            _ => unreachable!(),
        };
        Ok(Some((queue.verified + i, bytes)))
    }

    pub(super) fn during_pair(
        &self,
        prefix: &[u8],
        first: usize,
        posted: bool,
    ) -> Result<(), &'static str> {
        let full = (prefix.len() - first) / BLOCK;
        // One ordinary check per pair. A second is allowed for an older
        // backlog or a helper that never started. Never spin on a claim.
        for pass in 0..2 {
            let Some((number, bytes)) = self.inline_claim(full, posted && pass == 1)? else {
                break;
            };
            let valid = Telegram::check_bytes(prefix, first, number * BLOCK) == Ok(BLOCK);
            if !self.finish(number, bytes, valid, true) {
                return Err(FAILED);
            }
        }
        Ok(())
    }

    /// Claim and hash at most one block. A false result means the worker
    /// should return. The reader reports errors and decides when to seal.
    pub fn check_one(&self) -> bool {
        self.claim().is_some_and(|block| self.verify(block))
    }

    // Completion and sealing linearize under one lock. Any unfinished
    // range, plus all ranges beyond it, will be checked on the final Arc.
    pub(super) fn seal(&self) -> Result<(usize, usize), &'static str> {
        let mut queue = self.queue.lock();
        queue.sealed = true;
        let result = if queue.failed {
            Err(FAILED)
        } else {
            Ok((queue.verified, queue.inline))
        };
        #[cfg(feature = "paired-buffer")]
        {
            // A cancelled reader must not pin an unclaimed window merely
            // because an old worker still owns a queue handle. Any active
            // claim owns its own storage and finish rejects sealed queues.
            let retired = mem::take(&mut queue.slots);
            drop(queue);
            drop(retired);
        }
        result
    }
}

#[cfg(test)]
mod paired;
#[cfg(test)]
mod tests;
