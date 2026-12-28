//! Give one verifier a completed controller allocation, never a borrow of
//! the growing profile. There is exactly one spare. While it is busy the
//! normal stream and copy path remains available without waiting for an AP.
use super::super::SECTOR;
use super::{Arc, BLOCK, BodyReads, Digest, Mutex, Sha256, TelegramReader, Vec};
use core::{cell::RefCell, fmt, mem};

const PAIR: usize = 2 * BLOCK;
const WORDS: usize = PAIR / size_of::<u16>();
const FAILED: &str = "boot file read failed";

// No reference to a DMA buffer is formed until the driver has finished
// and handed its allocation over by value.
fn bytes(words: &[u16]) -> &[u8] {
    // SAFETY: u16 has no padding, u8 is byte-aligned, and all bit patterns
    // are valid. The result lives no longer than this shared borrow.
    unsafe { core::slice::from_raw_parts(words.as_ptr().cast(), size_of_val(words)) }
}

#[derive(Default)]
struct State {
    spare: Option<Vec<u16>>,
    stats: Counters,
}

#[derive(Clone, Copy, Default)]
struct Counters {
    transferred: usize,
    offered: usize,
    prefix: usize,
    matched: usize,
    busy_entry: usize,
    busy: usize,
}

pub(in super::super) struct Exchange(Arc<Mutex<State>>);

impl fmt::Display for Counters {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self;
        let saved = state.offered * BLOCK - state.prefix;
        write!(
            f,
            "transferred={} offered={} prefix_bytes={} avoided_bytes={saved} matched={} busy_entry={} busy={}",
            state.transferred,
            state.offered,
            state.prefix,
            state.matched,
            state.busy_entry,
            state.busy
        )
    }
}

// Some complete blocks straddle the transfer boundary. Only a trailing
// fragment of the preceding sector is copied into the ordinary slot.
// A delayed job that fell farther behind uses the old full-copy path.
pub(super) struct Window {
    owner: Arc<Mutex<State>>,
    words: Vec<u16>,
    start: usize,
}

impl Window {
    pub(super) fn verify(self, prefix: &[u8], expected: &[u8; 32]) -> bool {
        if prefix.len() >= SECTOR {
            return false;
        }
        let Some(chunk) = bytes(&self.words).get(self.start..self.start + BLOCK - prefix.len())
        else {
            return false;
        };
        let mut hash = Sha256::new();
        hash.update(prefix);
        hash.update(chunk);
        let valid = hash.finalize()[..] == *expected;
        if valid {
            self.owner.lock().stats.matched += 1;
        }
        valid
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // The worker has ended every borrow before this allocation can
        // become the next spare. No controller operation takes this lock.
        let mut state = self.owner.lock();
        debug_assert!(state.spare.is_none());
        state.spare = Some(mem::take(&mut self.words));
    }
}

impl TelegramReader {
    /// Reserve an independent, controller-approved spare after admission.
    /// The reader never gives the disk access to its final storage.
    pub fn enable_paired_buffer(&mut self, prepare: impl FnOnce() -> Option<Vec<u16>>) -> bool {
        if self.body_reads != BodyReads::GroupedStream(2)
            || self.first == 0
            || self.offset != self.sector_end(self.first)
            || self.stopped.is_some()
            || self.overlap.is_none()
            || self.exchange.is_some()
        {
            return false;
        }
        let Some(spare) = prepare().filter(|words| words.len() == WORDS) else {
            return false;
        };
        self.exchange = Some(Exchange(Arc::new(Mutex::new(State {
            spare: Some(spare),
            ..State::default()
        }))));
        true
    }

    /// Monitor physical copies only. These numbers never grant verification
    /// credit. Only the contiguous checked prefix can contribute to a mount.
    pub fn paired_buffer_stats(&self) -> Option<impl fmt::Display> {
        self.exchange.as_ref().map(|pool| pool.0.lock().stats)
    }

    /// Try one complete nonterminal pair. False means no device call was
    /// made. On any error the reader is stopped and no retry is permitted.
    pub fn try_paired_buffer(
        &mut self,
        posted: bool,
        transfer: impl FnOnce(&mut dyn FnMut(), &mut dyn FnMut(&mut Vec<u16>) -> bool) -> bool,
    ) -> Result<bool, &'static str> {
        if let Some(reason) = self.stopped {
            return Err(reason);
        }
        let Some(exchange) = &self.exchange else {
            return Ok(false);
        };
        if self.offset + PAIR >= self.len || self.overlap.is_none() {
            return Ok(false);
        }
        let owner = Arc::clone(&exchange.0);
        {
            let mut state = owner.lock();
            if state.spare.is_none() {
                state.stats.busy_entry += 1;
            }
        }
        self.advance(|reader| {
            let job = reader.overlap.as_ref().ok_or(FAILED)?;
            job.status()?;
            let offset = reader.offset;
            let first = reader.first;
            if reader.bytes.len() != offset || reader.bytes.capacity() - offset < PAIR {
                return Err(FAILED);
            }
            let mut proof = None;
            let mut completed = None;
            let mut valid = true;
            let mut received = false;
            let ok = {
                let dst = RefCell::new(&mut reader.bytes);
                let mut work = || {
                    if proof.is_none() {
                        proof = Some(job.during_pair(&dst.borrow()[..offset], first, posted));
                    }
                };
                let mut receive = |words: &mut Vec<u16>| {
                    valid &= words.len() == WORDS && !received;
                    if !valid {
                        return false;
                    }
                    received = true;
                    dst.borrow_mut().extend_from_slice(bytes(words));
                    // A helper can complete during this DMA and even during
                    // the append. Only now decide whether to rotate. If the
                    // spare is still busy, leave this allocation on the disk.
                    let mut state = owner.lock();
                    if let Some(spare) = state.spare.take() {
                        completed = Some(mem::replace(words, spare));
                        state.stats.transferred += 1;
                    } else {
                        state.stats.busy += 1;
                    }
                    true
                };
                transfer(&mut work, &mut receive)
            };
            if !ok || !valid || !received {
                return Err(FAILED);
            }
            proof.transpose()?;
            let Some(words) = completed else {
                return job.offer(&reader.bytes, first);
            };
            // If the queue is full Drop returns the unused allocation.
            let mut window = Window {
                owner,
                words,
                start: 0,
            };
            job.offer_with(&reader.bytes, first, move |block, start, data| {
                let prefix = offset.saturating_sub(start);
                let skip = start.saturating_sub(offset);
                window.start = skip;
                if prefix >= SECTOR || skip + BLOCK - prefix > PAIR {
                    block.bytes.extend_from_slice(data);
                    return;
                }
                block.bytes.extend_from_slice(&data[..prefix]);
                {
                    let mut state = window.owner.lock();
                    state.stats.offered += 1;
                    state.stats.prefix += prefix;
                }
                block.window = Some(window);
            })
        })?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests;
