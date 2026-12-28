//! Initialize a private fork copy while its frames are still unpublished.
use super::super::{ENTRIES, alloc::vec::Vec};
use super::{
    ADDR_MASK, COPY_FLAGS, CommitPlan, FrameMemory, LEVELS, PRESENT, PRIVATE, Runs, checked_path,
    committed_table, missing_tables, runs,
};
use crate::{PERSISTENT_FRAMES, PageFrame, PersistentFrameAllocator, PhysAddr};
use spin::Mutex;

const BATCH: usize = 64;
type Pool = Mutex<Option<PersistentFrameAllocator>>;

#[cfg(test)]
mod tests;

/// Duplicate a committed sparse range into an inactive root. The caller
/// owns both stopped roots, including their private page tables, and supplies
/// the available frame budget after reservations. Existing sparse links and
/// leaves must refer to live persistent frames. The active root itself may
/// have been allocated at boot.
///
/// Return the number of frames transferred to the destination. On failure
/// neither mapping changes and every unpublished frame goes back to the pool.
pub fn duplicate_persistent(
    mem: &mut dyn FrameMemory,
    active: u64,
    parked: u64,
    start: u64,
    len: u64,
    budget: usize,
) -> Option<usize> {
    duplicate_with(&PERSISTENT_FRAMES, mem, active, parked, start, len, budget)
}

#[derive(Clone, Copy, Default)]
struct Part {
    source: u64,
    parents: [u64; 4],
    depth: usize,
    tables: usize,
}

fn duplicate_with(
    pool: &Pool,
    mem: &mut dyn FrameMemory,
    active: u64,
    parked: u64,
    start: u64,
    len: u64,
    budget: usize,
) -> Option<usize> {
    let runs = Runs::new(start, len)?;
    let live = |frame| pool.lock().as_mut().is_some_and(|p| p.ledger.owns(frame));
    if active == parked || !live(parked) {
        return None;
    }

    // Validate both sides completely before allocating. Never follow an
    // unchecked physical link or use a user VA, even for PROT_NONE.
    let mut parts = [Part::default(); 2];
    let mut count = 0;
    for (i, (at, slots)) in runs.clone().enumerate() {
        let (chain, depth) = checked_path(mem, active, at, live)?;
        if depth != LEVELS.len() {
            return None;
        }
        let source = chain[depth];
        for batch in mem.frame(source)?[slots.clone()].chunks(BATCH) {
            {
                let mut guard = pool.lock();
                let owner = guard.as_mut()?;
                if batch
                    .iter()
                    .any(|&entry| !runs::valid(entry) || !owner.ledger.owns(entry & ADDR_MASK))
                {
                    return None;
                }
            }
            for &entry in batch {
                mem.frame(entry & ADDR_MASK)?;
            }
        }
        let (parents, depth) = checked_path(mem, parked, at, live)?;
        if depth == LEVELS.len()
            && mem.frame(parents[depth])?[slots.clone()]
                .iter()
                .any(|&v| v != 0)
        {
            return None;
        }
        let tables = missing_tables(start, at, depth);
        count += tables + slots.len();
        *parts.get_mut(i)? = Part {
            source,
            parents,
            depth,
            tables,
        };
    }
    if count > budget {
        return None;
    }

    // CommitPlan consumes [tables, data] per run. A second PT can need
    // additional tables *after* data for the first one. Keep one transaction.
    let mut pending = Pending::new(pool, count)?;
    for (part, (_, slots)) in parts.into_iter().zip(runs.clone()) {
        for &parent in &part.parents[..=part.depth] {
            mem.frame_mut(parent)?;
        }
        if part.tables != 0 {
            let first = pending.issued;
            pending.add(part.tables, None)?;
            for &table in &pending.frames[first..pending.issued] {
                mem.frame_mut(table)?;
            }
        }
        for entries in mem.frame(part.source)?[slots].chunks(BATCH) {
            // Only page references live on the syscall stack. Copy under
            // the pool lock without calling FrameMemory from inside it.
            let mut pages = [mem.frame(entries[0] & ADDR_MASK)?; BATCH];
            for (page, &entry) in pages.iter_mut().zip(entries).skip(1) {
                *page = mem.frame(entry & ADDR_MASK)?;
            }
            pending.add(entries.len(), Some(&pages[..entries.len()]))?;
        }
    }

    // All writable tables were checked and stay pinned. Commit the entire
    // range with supervisor-only leaves, then restore just the inherited
    // rights while both roots are stopped. No further allocation or failure.
    CommitPlan {
        mem,
        root: parked,
        start,
        len,
        rights: 0,
        leaf: PRESENT | PRIVATE,
        count,
    }
    .commit(&pending.frames)?;
    pending.issued = 0;
    for (part, (at, slots)) in parts.into_iter().zip(runs) {
        let target = committed_table(mem, parked, at).expect("committed table");
        for first in slots.clone().step_by(BATCH) {
            let span = first..slots.end.min(first + BATCH);
            let mut flags = [0; BATCH];
            flags[..span.len()]
                .copy_from_slice(&mem.frame(part.source).expect("source")[span.clone()]);
            for (entry, old) in mem.frame_mut(target).expect("destination")[span]
                .iter_mut()
                .zip(flags)
            {
                *entry = (*entry & ADDR_MASK) | (old & COPY_FLAGS);
            }
        }
    }
    Some(count)
}

// Until publication, own exactly the issued prefix, including any short
// final allocation. Dropping the guard never needs additional storage.
struct Pending<'a> {
    pool: &'a Pool,
    frames: Vec<u64>,
    issued: usize,
}

impl<'a> Pending<'a> {
    fn new(pool: &'a Pool, count: usize) -> Option<Self> {
        let mut frames = Vec::new();
        frames.try_reserve_exact(count).ok()?;
        frames.resize(count, 0);
        Some(Self {
            pool,
            frames,
            issued: 0,
        })
    }

    fn add(&mut self, n: usize, pages: Option<&[&[u64; ENTRIES]]>) -> Option<()> {
        let output = self.frames.get_mut(self.issued..self.issued + n)?;
        let mut guard = self.pool.lock();
        let pool = guard.as_mut()?;
        let issued = match pages {
            Some(pages) => pool.allocate_copied_batch(output, pages),
            None => pool.allocate_batch(output),
        };
        self.issued += issued;
        (issued == n).then_some(())
    }
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        for chunk in self.frames[..self.issued].chunks(BATCH) {
            let mut guard = self.pool.lock();
            let pool = guard.as_mut().expect("installed persistent pool");
            for &addr in chunk {
                let released = pool.free_frame(PageFrame {
                    start: PhysAddr(addr),
                });
                debug_assert!(released);
            }
        }
    }
}
