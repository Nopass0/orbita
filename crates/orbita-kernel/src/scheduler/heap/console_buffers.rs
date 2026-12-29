//! Bounded scratch storage for a stopped direct launch. The physical frames,
//! their contents and the lifetime of the image are never cached here.
extern crate alloc;
use alloc::vec::Vec;
use core::fmt;

const FRAME_SLOTS: usize = 16;
const SPAN_SLOTS: usize = 8;

/// Actual successful scratch acquisitions in this installation only.
/// A missing table frame and a data frame each use one address slot.
#[derive(Default)]
pub(crate) struct Stats {
    small: bool,
    frames: usize,
    tables: usize,
    spans: usize,
    inline: usize,
    heap: usize,
}

impl Stats {
    /// Select the comparison policy once, before installing any mappings.
    pub(super) fn new(small: bool) -> Self {
        Self {
            small,
            ..Self::default()
        }
    }

    /// Supply zeroed address slots, never pages from another process.
    pub(super) fn addresses(
        &mut self,
        count: usize,
        tables: usize,
        publish: impl FnOnce(&mut [u64]) -> Option<()>,
    ) -> Option<()> {
        if tables > count {
            return None;
        }
        self.with::<_, _, FRAME_SLOTS>(count, |_| Some(0), publish)?;
        self.frames += count;
        self.tables += tables;
        Some(())
    }

    /// Validate every region in order, including the last one, before
    /// handing any part of the image to the existing publication routine.
    pub(super) fn image<T: Copy, R>(
        &mut self,
        count: usize,
        region: impl FnMut(usize) -> Option<T>,
        publish: impl FnOnce(&[T]) -> Option<R>,
    ) -> Option<R> {
        let result = self.with::<_, _, SPAN_SLOTS>(count, region, |s| publish(s))?;
        self.spans += count;
        Some(result)
    }

    fn with<T: Copy, R, const CAP: usize>(
        &mut self,
        count: usize,
        mut item: impl FnMut(usize) -> Option<T>,
        publish: impl FnOnce(&mut [T]) -> Option<R>,
    ) -> Option<R> {
        if count == 0 {
            return None;
        }
        if self.small && count <= CAP {
            let mut slots = [item(0)?; CAP];
            for (i, slot) in slots[1..count].iter_mut().enumerate() {
                *slot = item(i + 1)?;
            }
            self.inline += 1;
            publish(&mut slots[..count])
        } else {
            let mut slots = Vec::new();
            slots.try_reserve_exact(count).ok()?;
            for i in 0..count {
                slots.push(item(i)?);
            }
            self.heap += 1;
            publish(&mut slots)
        }
    }
}

impl fmt::Display for Stats {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "frames={} tables={} spans={} inline={} heap={}",
            self.frames, self.tables, self.spans, self.inline, self.heap
        )
    }
}
