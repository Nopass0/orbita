//! Initialize an SDK reservation through the kernel identity map. The new
//! root stays inactive, including while its leaf tables are being filled.
use super::{
    ADDR_MASK, ENTRIES, FrameMemory, PAGE_SIZE, PAGE_SIZE_2M, PRESENT, USER, UserSpaceLayout,
    WRITABLE, alloc::vec::Vec, clone_low_chain,
};
use crate::{PERSISTENT_FRAMES, PageFrame, PersistentFrameAllocator, PhysAddr};
use core::mem::MaybeUninit;
use spin::Mutex;

const BATCH: usize = 64;

/// Build a fresh private user root from sorted, non-overlapping pairs of
/// (byte offset from the reservation base, initialized bytes). All remaining
/// bytes, including gaps and the user stack, are zero. The caller validates
/// the image format, segment sizes and entry point before calling this.
///
/// On success the new root owns its persistent leaves. On failure every
/// issued leaf is returned to the pool. In either case the caller owns the
/// table frames allocated through `memory` and must track them separately.
pub fn map_image_user_space(
    memory: &mut dyn FrameMemory,
    source: u64,
    layout: UserSpaceLayout,
    regions: &[(usize, &[u8])],
) -> Option<u64> {
    map_image(&PERSISTENT_FRAMES, memory, source, layout, regions)
}

pub(super) fn map_image(
    frames: &Mutex<Option<PersistentFrameAllocator>>,
    memory: &mut dyn FrameMemory,
    source: u64,
    layout: UserSpaceLayout,
    regions: &[(usize, &[u8])],
) -> Option<u64> {
    if !layout.is_valid() || layout.base == 0 || layout.base.checked_add(layout.size)? > 1 << 30 {
        return None;
    }
    let size = usize::try_from(layout.size).ok()?;
    let mut image = ImageData::new(regions, size)?;
    let pages = size / PAGE_SIZE;
    let mut leaves = Vec::new();
    leaves.try_reserve_exact(pages).ok()?;
    leaves.resize(pages, 0);
    let mut issued = 0;
    for chunk in leaves.chunks_mut(BATCH) {
        let mut guard = frames.lock();
        let Some(pool) = guard.as_mut() else { break };
        let count = image.allocate_batch(pool, chunk);
        issued += count;
        if count != chunk.len() {
            break;
        }
    }

    // Table allocation also uses the frame pool. No pool guard survives
    // the loop, and no user mapping can observe a partially filled batch.
    if issued == pages
        && let Some(root) = map_leaves(memory, source, layout.base, &leaves)
    {
        return Some(root);
    }
    for chunk in leaves[..issued].chunks(BATCH) {
        let mut guard = frames.lock();
        let pool = guard.as_mut()?;
        for &address in chunk {
            let released = pool.free_frame(PageFrame {
                start: PhysAddr(address),
            });
            debug_assert!(released);
        }
    }
    None
}

struct ImageData<'a> {
    regions: &'a [(usize, &'a [u8])],
    cursor: usize,
}

impl<'a> ImageData<'a> {
    fn new(regions: &'a [(usize, &'a [u8])], size: usize) -> Option<Self> {
        let mut end = 0;
        for &(offset, bytes) in regions {
            if offset < end {
                return None;
            }
            end = offset.checked_add(bytes.len())?;
            if end > size {
                return None;
            }
        }
        Some(Self { regions, cursor: 0 })
    }

    fn allocate_batch(&mut self, pool: &mut PersistentFrameAllocator, output: &mut [u64]) -> usize {
        let limit = self.cursor + output.len() * PAGE_SIZE;
        if self.regions.first().is_none_or(|&(at, _)| at >= limit) {
            // Entirely zero batches can coalesce in either physical order.
            let count = pool.allocate_batch(output);
            self.cursor += count * PAGE_SIZE;
            return count;
        }
        let count = pool.take_batch(output);
        // Only ascending neighbours preserve the image's byte order.
        for run in output[..count].chunk_by(|&a, &b| a.checked_add(PAGE_SIZE as u64) == Some(b)) {
            // SAFETY: this entire contiguous run is identity mapped, newly
            // owned, and disjoint from the live package. No reference is
            // formed to an initialized u8 until that byte has been written.
            let bytes = unsafe {
                core::slice::from_raw_parts_mut(
                    run[0] as *mut MaybeUninit<u8>,
                    run.len() * PAGE_SIZE,
                )
            };
            self.fill_run(bytes);
        }
        count
    }

    // A region may straddle runs, or several regions may share a page.
    // Advance only after writing both the gap and the initialized bytes.
    fn fill_run(&mut self, dest: &mut [MaybeUninit<u8>]) {
        let base = self.cursor;
        let limit = base + dest.len();
        while let Some((&(at, data), rest)) = self.regions.split_first() {
            if at >= limit {
                break;
            }
            let from = self.cursor.max(at);
            let to = limit.min(at + data.len());
            dest[self.cursor - base..from - base].fill(MaybeUninit::new(0));
            dest[from - base..to - base].write_copy_of_slice(&data[from - at..to - at]);
            self.cursor = to;
            if to < at + data.len() {
                break;
            }
            self.regions = rest;
        }
        dest[self.cursor - base..].fill(MaybeUninit::new(0));
        self.cursor = limit;
    }
}

fn map_leaves(memory: &mut dyn FrameMemory, source: u64, base: u64, leaves: &[u64]) -> Option<u64> {
    let (root, pd) = clone_low_chain(memory, source)?;
    let first = (base / PAGE_SIZE_2M) as usize;
    let flags = PRESENT | WRITABLE | USER;
    for (index, pages) in leaves.chunks(ENTRIES).enumerate() {
        let table = memory.alloc_frame()?;
        memory.frame_mut(pd)?[first + index] = table | flags;
        // All leaves are already initialized. No callback needs to allocate
        // memory or move the backing while we hold this single table borrow.
        let entries = memory.frame_mut(table)?;
        for (entry, &frame) in entries.iter_mut().zip(pages) {
            if frame == 0 || frame & !ADDR_MASK != 0 {
                return None;
            }
            *entry = frame | flags;
        }
    }
    Some(root)
}
