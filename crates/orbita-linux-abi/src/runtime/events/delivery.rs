//! Bounded epoll delivery. A short result buffer must not let a permanently
//! readable level-triggered prefix starve the rest of the ready set.
use super::{BTreeMap, EDGE, Key, Memory, ONESHOT, Result, Source, Waiting, Watch};
use alloc::{boxed::Box, vec::Vec};
use core::ops::Bound::{Excluded, Included, Unbounded};

#[derive(Clone, Default)]
pub(super) struct Queue {
    pub(super) watches: BTreeMap<Key, Watch>,
    pub(super) rebound: bool,
    // A position between keys survives deletion of the last delivered key.
    // The queue and this position are shared by all duplicates of its fd.
    pub(super) after: Option<Key>,
    pub(super) signals: Option<Box<super::nested::Signals>>,
}

impl Queue {
    pub(super) fn deliver(
        &mut self,
        sources: &BTreeMap<i32, Source>,
        vm: &mut Memory,
        wait: Waiting,
    ) -> Result<u64> {
        let start = self.after.map_or(Unbounded, Excluded);
        let wrap = self.after.map(|fd| (Unbounded, Included(fd)));
        // Keep an isolated wakeup on the stack. Larger batches only need
        // space for actual deliveries, never for the caller's maxevents.
        let mut nested = super::nested::Scan::default();
        let mut first = None;
        let mut extra = Vec::new();
        'batch: for bounds in core::iter::once((start, Unbounded)).chain(wrap) {
            for (&key, watch) in self.watches.range_mut(bounds) {
                if watch.mask == 0 {
                    continue;
                }
                let Some(source) = sources.get(&key.live) else {
                    continue;
                };
                let (current, mask, generation) = watch.probe(source, sources, &mut nested);
                // A duplicate or a peer can drain the endpoint without
                // going through this descriptor's reset_edge.
                watch.last &= current;
                if mask == 0 {
                    continue;
                }
                let item = (key, mask, generation);
                if first.is_none() {
                    first = Some(item);
                } else {
                    extra.try_reserve(1).map_err(|_| 12)?;
                    extra.push(item);
                }
                if extra.len() + 1 == wait.count {
                    break 'batch;
                }
            }
        }
        let Some(first) = first else {
            return Ok(0);
        };
        let count = 1 + extra.len();
        // Validate the entire output before consuming any ready edge,
        // disarming any watch or advancing the shared position.
        vm.writable(wait.address, count * 12)?;
        let mut last = None;
        for (i, (key, mask, generation)) in core::iter::once(first).chain(extra).enumerate() {
            let watch = self.watches.get_mut(&key).unwrap();
            let mut row = [0; 12];
            row[..4].copy_from_slice(&mask.to_le_bytes());
            row[4..].copy_from_slice(&watch.data.to_le_bytes());
            vm.write(wait.address + 12 * i as u64, &row)?;
            if watch.mask & EDGE != 0 {
                watch.last |= mask;
                watch.generation = generation;
            }
            if watch.mask & ONESHOT != 0 {
                watch.mask = 0;
            }
            last = Some(key);
        }
        if count == wait.count || self.after.is_some() {
            self.after = last;
        }
        Ok(count as u64)
    }
}
