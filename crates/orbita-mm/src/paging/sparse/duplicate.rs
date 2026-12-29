//! Initialize a private fork copy while its frames are still unpublished.
use super::super::{ENTRIES, alloc::vec::Vec};
use super::{
    ADDR_MASK, FrameMemory, LEVELS, PAGE, Runs, checked_path, missing_tables, publish,
    runs, valid_frames,
};
use crate::{PERSISTENT_FRAMES, PageFrame, PersistentFrameAllocator, PhysAddr};
use spin::Mutex;

const BATCH: usize = 64;
pub(super) type Pool = Mutex<Option<PersistentFrameAllocator>>;

// The caller pins all frames for the complete operation. Only inspect
// PTE values while holding the pool lock. Never borrow physical data or
// invoke the frame-access backend inside the critical section.
pub(super) fn owned_leaves(pool: &Pool, entries: &[u64]) -> Option<()> {
    for batch in entries.chunks(BATCH) {
        let mut guard = pool.lock();
        let owner = guard.as_mut()?;
        // Only a valid physical successor can join a run. Check each
        // head too, so an invalid interior PTE invalidates the batch.
        let mut spans = batch
            .chunk_by(|&a, &b| (a & ADDR_MASK) + PAGE == (b & ADDR_MASK) && runs::valid(b));
        if !spans.all(|span| {
            runs::valid(span[0]) && owner.ledger.owns_run(span[0] & ADDR_MASK, span.len())
        }) {
            return None;
        }
    }
    Some(())
}

#[cfg(test)]
mod tests;

/// Duplicate a committed sparse range into an inactive root. The caller
/// owns both stopped roots, including their private page tables, and supplies
/// the available frame budget after reservations. Existing sparse links and
/// leaves must refer to live persistent frames. The active root itself may
/// have been allocated at boot. Keep all validated frames pinned and
/// their access stable until return. In particular, once `frame_mut`
/// succeeds for a destination table, it must keep succeeding throughout
/// publication, including when two existing tables are being updated.
///
/// Return the number of frames transferred to the destination. On failure
/// neither mapping changes and every unpublished frame goes back to the pool.
pub fn duplicate_persistent<M: FrameMemory + ?Sized>(
    mem: &mut M,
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

fn duplicate_with<M: FrameMemory + ?Sized>(
    pool: &Pool,
    mem: &mut M,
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
            owned_leaves(pool, batch)?;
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

    // Validate all raw addresses before staging inherited rights. Leave
    // the table prefixes untouched, including any between the two runs.
    if !valid_frames(mem, &pending.frames) {
        return None;
    }
    // On a late failure, recover the original addresses even if only
    // the first run carries flags. Before validation no bits can be lost.
    pending.release_mask = ADDR_MASK;
    let mut rest = &mut pending.frames[..];
    for (part, (_, slots)) in parts.into_iter().zip(runs.clone()) {
        let (data, tail) = rest[part.tables..].split_at_mut(slots.len());
        for (frame, &old) in data.iter_mut().zip(&mem.frame(part.source)?[slots]) {
            *frame |= super::private::copy_flags(old);
        }
        rest = tail;
    }
    // Each destination leaf is written once, after all copies are ready
    // and while the caller still owns both stopped roots.
    publish(mem, parked, runs, pending.frames.iter().copied(), 0)?;
    pending.issued = 0;
    Some(count)
}

// Until publication, own exactly the issued prefix, including any short
// final allocation. Dropping the guard never needs additional storage.
struct Pending<'a> {
    pool: &'a Pool,
    frames: Vec<u64>,
    issued: usize,
    release_mask: u64,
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
            release_mask: u64::MAX,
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
                    start: PhysAddr(addr & self.release_mask),
                });
                debug_assert!(released);
            }
        }
    }
}
