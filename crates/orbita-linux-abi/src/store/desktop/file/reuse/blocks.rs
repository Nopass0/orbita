//! Temporary file bytes from a single, sequential identity check. Heap
//! buffers are never exposed as executable mappings or shared user pages.
use super::{MIN_FREE, Range, Vec};
use crate::store::desktop::file::MAX_DESKTOP_FILE;

// Do not depend on finding one contiguous allocation as large as the file.
pub(super) const BLOCK: usize = 2 << 20;

pub(super) struct Blocks {
    len: usize,
    filled: usize,
    data: Vec<Vec<u8>>,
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
        })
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

    // A pair crossing an allocation boundary declines the combined read.
    // Its two normal faults still copy from these same verified blocks.
    pub(super) fn get(&self, span: &Range<usize>) -> Option<&[u8]> {
        if !self.complete() || span.is_empty() || span.end > self.len {
            return None;
        }
        let start = span.start % BLOCK;
        self.data
            .get(span.start / BLOCK)?
            .get(start..start + span.len())
    }

    pub(super) fn copy(&self, mut at: usize, mut out: &mut [u8]) -> bool {
        if !self.complete() || at > self.len || out.len() > self.len - at {
            return false;
        }
        while !out.is_empty() {
            let offset = at % BLOCK;
            let n = out.len().min(BLOCK - offset);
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
