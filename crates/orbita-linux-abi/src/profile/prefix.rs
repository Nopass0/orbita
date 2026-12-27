//! Idle time on a single CPU is interruptible between small input slices.
//! Only complete, validated blocks can be transferred to the launch cursor.
use super::{BLOCK, Telegram};
use sha2::{Digest, Sha256};

const SLICE: usize = 8 * 1024;

/// Incremental verification of a pinned read-only desktop profile. No
/// executable mappings, process state or decompressed copies are prepared.
pub struct IdlePrefix {
    source: Telegram,
    digest: Sha256,
    offset: usize,
    failed: bool,
}

impl IdlePrefix {
    /// Keep a reference to the original immutable boot allocation.
    pub fn new(source: &Telegram) -> Self {
        Self {
            source: source.clone(),
            digest: Sha256::new(),
            offset: 0,
            failed: false,
        }
    }

    /// Check at most 8 KiB. Returns whether another idle turn is useful.
    /// Always leave the final block for the launch path. A mismatch stops
    /// speculation, and can never move the cursor beyond the bad block.
    pub fn advance(&mut self) -> bool {
        let start = self.source.first + self.source.checked;
        let remaining = self.source.volume.len() - start;
        if remaining <= BLOCK || self.failed {
            return false;
        }
        let end = (self.offset + SLICE).min(BLOCK);
        self.digest
            .update(&self.source.volume[start + self.offset..start + end]);
        self.offset = end;
        if end != BLOCK {
            return true;
        }

        let digest = core::mem::take(&mut self.digest).finalize();
        self.offset = 0;
        if !self.source.matches_block(self.source.checked, &digest) {
            self.failed = true;
            return false;
        }
        self.source.checked += BLOCK;
        remaining - BLOCK > BLOCK
    }

    /// Advance the matching boot version, discarding the unfinished part.
    /// Return the number of blocks saved. The caller must still check the
    /// remainder through the normal verification path, including any error.
    pub fn transfer(self, target: &mut Telegram) -> usize {
        if !target.matches(&self.source.volume) || self.source.checked <= target.checked {
            return 0;
        }
        let blocks = (self.source.checked - target.checked) / BLOCK;
        target.checked = self.source.checked;
        blocks
    }
}
