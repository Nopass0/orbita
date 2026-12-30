//! One completed pair may be hashed while the next READ(10) is in
//! flight. Neither the device nor the callback ever sees both buffers.
use super::{Digest, FileSource, PAIR, Sha256, Vec};
use orbita_fs::FsError;

#[derive(Default)]
pub(super) struct Prior {
    bytes: Vec<u8>,
    pending: bool,
    #[cfg(test)]
    pub(super) active_bytes: usize,
}

impl Prior {
    // Called once after consent, outside the transport. With no spare
    // buffer the caller retains ordinary paired reads and synchronous SHA.
    pub(super) fn reserve(&mut self) {
        if self.bytes.try_reserve_exact(PAIR).is_ok() {
            self.bytes.resize(PAIR, 0);
        }
    }

    pub(super) fn accept(
        &mut self,
        current: &mut Vec<u8>,
        len: usize,
        remaining: usize,
        hash: &mut Sha256,
    ) {
        // A delayed block always has room for another pair in this turn.
        // If time expires first, advance() drains it before yielding.
        debug_assert!(!self.pending);
        if len == PAIR && remaining >= PAIR && self.bytes.len() == PAIR {
            core::mem::swap(current, &mut self.bytes);
            self.pending = true;
        } else {
            hash.update(&current[..len]);
        }
    }

    pub(super) fn flush(&mut self, hash: &mut Sha256) {
        if self.pending {
            hash.update(&self.bytes);
            self.pending = false;
        }
    }

    pub(super) fn read(
        &mut self,
        file: &dyn FileSource,
        at: usize,
        out: &mut [u8],
        hash: &mut Sha256,
    ) -> Result<Option<usize>, FsError> {
        if !self.pending {
            return file.try_read_pair_at(at, out);
        }
        let mut calls = 0u8;
        let result = file.try_read_pair_at_with_work(at, out, &mut || {
            // Pure CPU work on the previous successful transfer. The
            // current pair can still fail either data phase or its status.
            calls = calls.saturating_add(1);
            self.flush(hash);
            #[cfg(test)]
            if calls == 1 {
                self.active_bytes += PAIR;
            }
        });
        if calls > 1 || (calls != 0 && result == Ok(None)) {
            return Err(FsError::Corrupted);
        }
        // A backend may skip work or decline a non-contiguous pair.
        // Complete the earlier hash first, before an ordinary read.
        if matches!(result, Ok(Some(PAIR)) | Ok(None)) {
            self.flush(hash);
        }
        result
    }
}
