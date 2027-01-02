//! Temporary file bytes from a single, sequential identity check. Heap
//! buffers are never exposed as executable mappings or shared user pages.
use super::{MIN_FREE, Range, Vec};
use crate::store::desktop::file::MAX_DESKTOP_FILE;

// Do not depend on finding one contiguous allocation as large as the file.
pub(super) const BLOCK: usize = if cfg!(feature = "source-tcp-slices") {
    256 << 10
} else {
    2 << 20
};

#[cfg(all(
    feature = "source-tcp-reopen",
    not(any(feature = "tools", target_os = "orbita"))
))]
use core::sync::atomic::{AtomicU8, Ordering};
#[cfg(all(
    feature = "source-tcp-reopen",
    not(any(feature = "tools", target_os = "orbita"))
))]
const BLOCKS: usize = MAX_DESKTOP_FILE.div_ceil(BLOCK);

pub(super) struct Blocks {
    len: usize,
    filled: usize,
    data: Vec<Vec<u8>>,
    #[cfg(all(
        feature = "source-tcp-reopen",
        not(any(feature = "tools", target_os = "orbita"))
    ))]
    touched: [AtomicU8; BLOCKS.div_ceil(8)],
}

impl Blocks {
    pub(super) fn new(len: usize, free: usize) -> Option<Self> {
        if len == 0 || len > MAX_DESKTOP_FILE || len > free / 2 || free - len < MIN_FREE {
            return None;
        }
        Some(Self {
            len,
            filled: 0,
            data: Vec::new(),
            #[cfg(all(
                feature = "source-tcp-reopen",
                not(any(feature = "tools", target_os = "orbita"))
            ))]
            touched: [const { AtomicU8::new(0) }; BLOCKS.div_ceil(8)],
        })
    }

    #[cfg(all(
        feature = "source-tcp-reopen",
        not(any(feature = "tools", target_os = "orbita"))
    ))]
    pub(super) fn length(&self) -> usize {
        self.len
    }

    pub(super) fn complete(&self) -> bool {
        self.filled == self.len
    }

    pub(super) fn append(&mut self, at: usize, mut bytes: &[u8]) -> Option<()> {
        if at != self.filled || bytes.len() > self.len - at {
            return None;
        }
        while !bytes.is_empty() {
            let offset = self.filled % BLOCK;
            if offset == 0 {
                self.data.try_reserve(1).ok()?;
                let mut part = Vec::new();
                part.try_reserve_exact(BLOCK.min(self.len - self.filled))
                    .ok()?;
                self.data.push(part);
            }
            let n = bytes.len().min(BLOCK - offset);
            self.data.last_mut()?.extend_from_slice(&bytes[..n]);
            self.filled += n;
            bytes = &bytes[n..];
        }
        Some(())
    }

    // Return only the private, read-only source blocks actually accessed.
    // No executable mappings, dirty pages or identities are copied.
    #[cfg(all(
        feature = "source-tcp-reopen",
        not(any(feature = "tools", target_os = "orbita"))
    ))]
    pub(super) fn keep_recent(&mut self, budget: usize) -> usize {
        if !self.complete() {
            return 0;
        }
        let mut kept = 0;
        for (index, part) in self.data.iter_mut().enumerate() {
            let used = *self.touched[index / 8].get_mut() & (1 << (index % 8)) != 0;
            if used && part.capacity() <= budget - kept {
                kept += part.capacity();
            } else {
                *part = Vec::new();
            }
        }
        kept
    }

    #[cfg(all(
        feature = "source-tcp-reopen",
        not(any(feature = "tools", target_os = "orbita"))
    ))]
    #[cfg(any(test, feature = "source-r128"))]
    pub(super) fn resident(&self, span: &Range<usize>) -> bool {
        self.complete()
            && !span.is_empty()
            && span.end <= self.len
            && self.data[span.start / BLOCK..=(span.end - 1) / BLOCK]
                .iter()
                .any(|p| !p.is_empty())
    }

    #[cfg(all(
        feature = "source-tcp-reopen",
        not(any(feature = "tools", target_os = "orbita"))
    ))]
    fn touch(&self, index: usize) {
        // One mark per allocation. Independent readers may mark the same
        // byte, so never overwrite other bits with a load/store pair.
        let flags = &self.touched[index / 8];
        let mask = 1 << (index % 8);
        if flags.load(Ordering::Relaxed) & mask == 0 {
            flags.fetch_or(mask, Ordering::Relaxed);
        }
    }

    // A pair crossing an allocation boundary declines the combined read.
    // Its two normal faults still copy from these same verified blocks.
    pub(super) fn get(&self, span: &Range<usize>) -> Option<&[u8]> {
        if !self.complete() || span.is_empty() || span.end > self.len {
            return None;
        }
        let start = span.start % BLOCK;
        let index = span.start / BLOCK;
        let bytes = self.data.get(index)?.get(start..start + span.len())?;
        #[cfg(all(
            feature = "source-tcp-reopen",
            not(any(feature = "tools", target_os = "orbita"))
        ))]
        self.touch(index);
        Some(bytes)
    }

    pub(super) fn copy(&self, mut at: usize, mut out: &mut [u8]) -> bool {
        if !self.complete() || at > self.len || out.len() > self.len - at {
            return false;
        }
        // Once some blocks were evicted, a miss must leave the entire
        // destination unchanged for the ordinary reader.
        #[cfg(all(
            feature = "source-tcp-reopen",
            not(any(feature = "tools", target_os = "orbita"))
        ))]
        if !out.is_empty()
            && self.data[at / BLOCK..=(at + out.len() - 1) / BLOCK]
                .iter()
                .any(Vec::is_empty)
        {
            return false;
        }
        while !out.is_empty() {
            let offset = at % BLOCK;
            let n = out.len().min(BLOCK - offset);
            #[cfg(all(
                feature = "source-tcp-reopen",
                not(any(feature = "tools", target_os = "orbita"))
            ))]
            self.touch(at / BLOCK);
            out[..n].copy_from_slice(&self.data[at / BLOCK][offset..offset + n]);
            at += n;
            out = &mut out[n..];
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(all(
        feature = "source-tcp-reopen",
        not(any(feature = "tools", target_os = "orbita"))
    ))]
    #[test]
    fn retain_only_touched_chunks_with_no_partial_writes_on_misses() {
        let mut blocks = Blocks::new(3 * BLOCK + 3, usize::MAX).unwrap();
        for i in 0..3 {
            blocks
                .append(i * BLOCK, &alloc::vec![i as u8; BLOCK])
                .unwrap();
        }
        assert_eq!(blocks.keep_recent(2 * BLOCK), 0);
        blocks.append(3 * BLOCK, &[3; 3]).unwrap();
        // A failed read and a pair which crosses a boundary mark nothing.
        assert!(blocks.get(&(BLOCK - 1..BLOCK + 1)).is_none());
        assert!(blocks.get(&(BLOCK..BLOCK + 3)).is_some());
        let mut out = [7; 4];
        assert!(blocks.copy(3 * BLOCK - 2, &mut out));
        assert_eq!(out, [2, 2, 3, 3]);
        assert_eq!(blocks.keep_recent(2 * BLOCK + 3), 2 * BLOCK + 3);
        assert!(blocks.data[0].is_empty());
        assert!(!blocks.resident(&(0..BLOCK)));
        assert!(blocks.resident(&(BLOCK - 1..BLOCK + 1)));
        assert!(!blocks.copy(BLOCK - 1, &mut out));
        assert_eq!(out, [2, 2, 3, 3]);
        assert!(blocks.copy(BLOCK, &mut out));
        assert_eq!(out, [1; 4]);
        assert_eq!(blocks.keep_recent(BLOCK), BLOCK);
        assert!(blocks.data[2].is_empty());
        assert!(!blocks.copy(2 * BLOCK - 2, &mut out));
        assert_eq!(out, [1; 4]);
        assert!(blocks.get(&(2 * BLOCK..2 * BLOCK + 2)).is_none());
        assert!(!blocks.resident(&(2 * BLOCK..2 * BLOCK + 2)));
        assert_eq!(blocks.keep_recent(0), 0);
        assert!(blocks.copy(0, &mut []));
    }

    #[cfg(all(
        feature = "source-tcp-reopen",
        not(any(feature = "tools", target_os = "orbita"))
    ))]
    #[test]
    fn adjacent_bits_and_bytes_keep_only_the_requested_ranges_within_budget() {
        let len = BLOCK * 9 + 13;
        let mut plan = Blocks::new(len, usize::MAX).unwrap();
        for i in 0..9 {
            plan.append(i * BLOCK, &alloc::vec![i as u8; BLOCK])
                .unwrap();
        }
        plan.append(9 * BLOCK, &[9; 13]).unwrap();
        // Several marks share a byte. A read crosses the byte boundary.
        assert_eq!(plan.get(&(BLOCK..BLOCK + 1)).unwrap(), [1]);
        assert_eq!(plan.get(&(BLOCK..BLOCK + 1)).unwrap(), [1]);
        let mut pair = [0; 2];
        assert!(plan.copy(8 * BLOCK - 1, &mut pair));
        assert_eq!(pair, [7, 8]);
        assert_eq!(plan.get(&(len - 2..len)).unwrap(), [9, 9]);
        let budget = 2 * BLOCK + 13;
        assert_eq!(plan.keep_recent(budget), budget);
        assert_eq!(plan.get(&(BLOCK..BLOCK + 1)).unwrap(), [1]);
        assert_eq!(plan.get(&(7 * BLOCK..7 * BLOCK + 1)).unwrap(), [7]);
        assert_eq!(plan.get(&(len - 2..len)).unwrap(), [9, 9]);
        assert!(!plan.resident(&(2 * BLOCK..7 * BLOCK)));
        assert!(!plan.copy(8 * BLOCK - 1, &mut pair));
        assert_eq!(pair, [7, 8]);
        assert_eq!(plan.keep_recent(0), 0);
        assert!(!plan.resident(&(0..len)));
    }

    #[cfg(all(
        feature = "source-tcp-slices",
        not(any(feature = "tools", target_os = "orbita"))
    ))]
    #[test]
    fn sparse_256k_reads_preserve_coverage_for_a_small_budget() {
        assert_eq!(BLOCK, 256 << 10);
        assert_eq!(BLOCKS.div_ceil(8), 160);
        let mut plan = Blocks::new(32 * BLOCK, usize::MAX).unwrap();
        for i in 0..32 {
            plan.append(i * BLOCK, &alloc::vec![i as u8; BLOCK])
                .unwrap();
        }
        for i in [2, 10, 18, 26] {
            assert_eq!(plan.get(&(i * BLOCK..i * BLOCK + 1)).unwrap(), [i as u8]);
        }
        assert_eq!(plan.keep_recent(1 << 20), 1 << 20);
        for i in 0..32 {
            let mut buf = [0; 1];
            assert_eq!(plan.copy(i * BLOCK + 5, &mut buf), i % 8 == 2);
            assert_eq!(buf, [if i % 8 == 2 { i as u8 } else { 0 }]);
        }
    }

    #[test]
    fn accepts_only_the_complete_ordered_stream_with_memory_to_spare() {
        let len = BLOCK + 11;
        assert!(Blocks::new(0, usize::MAX).is_none());
        assert!(Blocks::new(len, MIN_FREE + len - 1).is_none());
        assert!(Blocks::new(MIN_FREE + 1, 2 * MIN_FREE + 1).is_none());
        assert!(Blocks::new(usize::MAX, usize::MAX).is_none());
        let mut all = Blocks::new(len, MIN_FREE + len).unwrap();
        assert!(all.data.is_empty());
        assert!(all.append(1, &[1]).is_none());
        all.append(0, &alloc::vec![7; BLOCK - 3]).unwrap();
        assert!(all.get(&(0..1)).is_none());
        assert!(all.append(0, &[8]).is_none());
        assert!(all.append(BLOCK - 3, &[8; 15]).is_none());
        let mut result = [2; 10];
        assert!(!all.copy(0, &mut result));
        assert_eq!(result, [2; 10]);
        all.append(BLOCK - 3, &[8; 14]).unwrap();
        assert_eq!(all.data.len(), 2);
        assert!(all.get(&(BLOCK - 1..BLOCK + 1)).is_none());
        assert_eq!(all.get(&(BLOCK..len)), Some(&[8; 11][..]));
        assert!(all.copy(BLOCK - 6, &mut result));
        assert_eq!(result, [7, 7, 7, 8, 8, 8, 8, 8, 8, 8]);
        assert!(!all.copy(len - 9, &mut result));
        assert!(!all.copy(usize::MAX, &mut result));
        assert_eq!(result, [7, 7, 7, 8, 8, 8, 8, 8, 8, 8]);
    }
}
