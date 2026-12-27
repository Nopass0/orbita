//! The disk owns its DMA buffer. Only completed sectors can enter the
//! pre-reserved profile, and the controller never sees a movable Vec.
use super::{BLOCK, SECTOR, Telegram, TelegramReader};
use core::cell::RefCell;

impl TelegramReader {
    /// Append the next body request after [Self::push] accepted the header.
    /// The transport receives the requested byte count, a work callback
    /// for the time between issuing and completing DMA, and a sink for
    /// consecutive whole sectors. Every byte must arrive exactly once.
    ///
    /// Work verifies at most one complete, previously received block unless
    /// the parallel verifier owns that job. Skipping the callback is safe,
    /// as any unverified suffix must pass the normal checks before mounting.
    /// The driver must finish the DMA operation even if the check fails.
    pub fn push_stream(
        &mut self,
        transfer: impl FnOnce(usize, &mut dyn FnMut(), &mut dyn FnMut(&[u8]) -> bool) -> bool,
    ) -> Result<Option<Telegram>, &'static str> {
        self.advance(|reader| {
            let end = reader.body_end()?;
            let first = reader.first;
            let at = reader.sealed_blocks * BLOCK;
            let previous = reader.overlap.is_none()
                && first + at + BLOCK <= reader.offset
                && first + at + BLOCK < reader.len;
            let mut proof = None;
            let mut valid = true;
            let complete = {
                // Both callbacks run synchronously. A shared scope allows
                // sequential access without exposing uninitialized capacity
                // or borrowing from the vector across an append.
                let bytes = RefCell::new(&mut reader.bytes);
                let mut work = || {
                    if previous && proof.is_none() {
                        proof = Some(Telegram::check_bytes(&bytes.borrow(), first, at));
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
            if let Some(size) = proof.transpose()? {
                if size != BLOCK {
                    return Err("incomplete profile block");
                }
                reader.sealed_blocks += 1;
            }
            reader.accept_body()
        })
    }
}

#[cfg(test)]
mod tests;
