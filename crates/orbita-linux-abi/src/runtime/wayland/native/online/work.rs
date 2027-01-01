//! One completed command may be hashed while the next READ(10) is in
//! flight. Neither the device nor the callback ever sees both buffers.
use super::{Digest, FileSource, PAIR, Sha256, Vec};
use orbita_fs::FsError;

#[derive(Default)]
pub(super) struct Prior {
    bytes: Vec<u8>,
    // A 128 KiB fallback may have filled only half of a wide buffer.
    pending: usize,
    #[cfg(test)]
    pub(super) active_bytes: usize,
}

impl Prior {
    // Called once after consent, outside the transport. With no spare
    // buffer the caller retains ordinary reads and synchronous SHA.
    pub(super) fn reserve(&mut self, width: usize) {
        if self.bytes.try_reserve_exact(width).is_ok() {
            self.bytes.resize(width, 0);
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
        debug_assert_eq!(self.pending, 0);
        if len >= PAIR && remaining >= PAIR && self.bytes.len() == current.len() {
            core::mem::swap(current, &mut self.bytes);
            self.pending = len;
        } else {
            hash.update(&current[..len]);
        }
    }

    pub(super) fn flush(&mut self, hash: &mut Sha256) {
        if self.pending != 0 {
            hash.update(&self.bytes[..self.pending]);
            self.pending = 0;
        }
    }

    pub(super) fn read(
        &mut self,
        file: &dyn FileSource,
        at: usize,
        out: &mut [u8],
        hash: &mut Sha256,
    ) -> Result<Option<usize>, FsError> {
        let width = out.len();
        if self.pending == 0 {
            return match width {
                PAIR => file.try_read_pair_at(at, out),
                #[cfg(feature = "source-tcp-quad")]
                super::QUAD => file.try_read_quad_at(at, out),
                _ => Err(FsError::Corrupted),
            };
        }
        #[cfg(test)]
        let pending = self.pending;
        let mut calls = 0u8;
        let mut work = || {
            // Pure CPU work on the previous successful transfer. The
            // next command can still fail at any data stage or its status.
            calls = calls.saturating_add(1);
            self.flush(hash);
            #[cfg(test)]
            if calls == 1 {
                self.active_bytes += pending;
            }
        };
        let result = match width {
            PAIR => file.try_read_pair_at_with_work(at, out, &mut work),
            #[cfg(feature = "source-tcp-quad")]
            super::QUAD => file.try_read_quad_at_with_work(at, out, &mut work),
            _ => return Err(FsError::Corrupted),
        };
        if calls > 1 || (calls != 0 && result == Ok(None)) {
            return Err(FsError::Corrupted);
        }
        // On an early quad refusal, transfer() always tries a pair
        // at the same offset and can still offer it the pending work.
        // Finish synchronously before any ordinary read or publication.
        if result == Ok(Some(width)) || (width == PAIR && result == Ok(None)) {
            self.flush(hash);
        }
        result
    }
}
