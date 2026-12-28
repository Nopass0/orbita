//! The disk owns its DMA buffer. Only completed sectors can enter the
//! pre-reserved profile, and the controller never sees a movable Vec.
use super::{BLOCK, BodyReads, SECTOR, Telegram, TelegramReader};
use core::cell::RefCell;

impl TelegramReader {
    /// Ask the disk for one 512 KiB window only after [Self::with_block_reads]
    /// has authenticated the table and reserved the image. This is exclusive
    /// with [Self::enable_overlap]. A refused reservation leaves the ordinary
    /// 256 KiB stream unchanged. Other read methods keep their existing limits.
    pub fn enable_paired_stream(&mut self, prepare: impl FnOnce() -> bool) -> bool {
        self.enable_grouped_stream(2, prepare)
    }

    /// Request 1 MiB DMA reads for four consecutive complete blocks.
    /// An unsuccessful reservation leaves the reader ready to try
    /// [Self::enable_paired_stream] or continue with one block per read.
    pub fn enable_quad_stream(&mut self, prepare: impl FnOnce() -> bool) -> bool {
        self.enable_grouped_stream(4, prepare)
    }

    fn enable_grouped_stream(&mut self, blocks: usize, prepare: impl FnOnce() -> bool) -> bool {
        if self.body_reads != BodyReads::Block
            || self.first == 0
            || self.stopped.is_some()
            || self.overlap.is_some()
            || self.offset != self.first.next_multiple_of(SECTOR)
            || self.offset + blocks * BLOCK >= self.len
            || !prepare()
        {
            return false;
        }
        self.body_reads = BodyReads::GroupedStream(blocks);
        true
    }

    // Keep the last request separate, even if the final block is full.
    // A shorter transfer at the end may still need to check a full
    // previous group. No data received by this request is eligible.
    fn stream_plan(&self) -> Result<(usize, usize), &'static str> {
        let mut end = self.body_end()?;
        let mut limit = 1;
        if let BodyReads::GroupedStream(blocks) = self.body_reads {
            limit = blocks;
            if self.offset + blocks * BLOCK < self.len {
                end = self.offset + blocks * BLOCK;
            } else if self.offset + 2 * BLOCK < self.len {
                end = self.offset + 2 * BLOCK;
            }
        }
        if self.overlap.is_some() {
            return Ok((end, 0));
        }
        let full = (self.offset.min(self.len - 1) - self.first) / BLOCK;
        let checks = (full - self.sealed_blocks).min(limit);
        Ok((end, checks))
    }

    /// Append the next body request after [Self::push] accepted the header.
    /// The transport receives the requested byte count, a work callback
    /// for the time between issuing and completing DMA, and a sink for
    /// consecutive whole sectors. Every byte must arrive exactly once.
    ///
    /// Work verifies at most one complete, previously received block,
    /// two with [Self::enable_paired_stream], or four with
    /// [Self::enable_quad_stream]. The parallel verifier retains
    /// exclusive ownership when enabled. With [Self::enable_paired_overlap]
    /// its queue can also grant the reader up to two blocks to verify
    /// directly from the previous prefix. Skipping the callback is safe,
    /// as any unverified suffix must pass the normal checks before mounting.
    /// The driver must finish the DMA operation even if the check fails.
    pub fn push_stream(
        &mut self,
        transfer: impl FnOnce(usize, &mut dyn FnMut(), &mut dyn FnMut(&[u8]) -> bool) -> bool,
    ) -> Result<Option<Telegram>, &'static str> {
        self.push_stream_after_dispatch(false, transfer)
    }

    /// Same transfer contract as [Self::push_stream]. If an idle worker
    /// accepted a callback on the preceding step, give it one more transfer
    /// to claim the most recent copy. This never grants verification credit
    /// and does not wait for a callback. The tail is always checked.
    pub fn push_stream_after_dispatch(
        &mut self,
        posted: bool,
        transfer: impl FnOnce(usize, &mut dyn FnMut(), &mut dyn FnMut(&[u8]) -> bool) -> bool,
    ) -> Result<Option<Telegram>, &'static str> {
        self.advance(|reader| {
            let (end, checks) = reader.stream_plan()?;
            let first = reader.first;
            let at = reader.sealed_blocks * BLOCK;
            let mut proof = None;
            let mut valid = true;
            let complete = {
                // Both callbacks run synchronously. A shared scope allows
                // sequential access without exposing uninitialized capacity
                // or borrowing from the vector across an append.
                let bytes = RefCell::new(&mut reader.bytes);
                let mut work = || {
                    if proof.is_some() {
                        return;
                    }
                    if let Some(job) = &reader.overlap
                        && reader.body_reads == BodyReads::GroupedStream(2)
                    {
                        // A transport may call work late. Even after a receive
                        // the current DMA bytes are ineligible for this check.
                        proof = Some(job.during_pair(
                            &bytes.borrow()[..reader.offset],
                            first,
                            posted && end < reader.len,
                        ));
                    } else if checks != 0 {
                        let prefix = bytes.borrow();
                        proof = Some((0..checks).try_for_each(|index| {
                            if Telegram::check_bytes(&prefix, first, at + index * BLOCK)? != BLOCK {
                                return Err("incomplete profile block");
                            }
                            Ok(())
                        }));
                    }
                };
                let mut receive = |chunk: &[u8]| {
                    let mut data = bytes.borrow_mut();
                    valid &= !chunk.is_empty()
                        && chunk.len().is_multiple_of(SECTOR)
                        && chunk.len() <= end - data.len();
                    if valid {
                        data.extend_from_slice(chunk);
                    }
                    valid
                };
                transfer(end - reader.offset, &mut work, &mut receive)
            };
            if !complete || !valid || reader.bytes.len() != end {
                return Err("boot file read failed");
            }
            if proof.transpose()?.is_some() {
                reader.sealed_blocks += checks;
            }
            reader.accept_body()
        })
    }
}

#[cfg(test)]
mod tests;
