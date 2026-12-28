//! Private frame ownership. Neither the free queue nor its links live in
//! the page supplied by an application. One block covers 64 page frames,
//! and physical holes don't require backing storage. The kernel allocates
//! this directory once, after the boot heap is available.
extern crate alloc;
use crate::{MemoryRegion, MemoryRegionKind, PAGE_SIZE};
use alloc::vec::Vec;

const PAGE: u64 = PAGE_SIZE as u64;
const BLOCK: u64 = PAGE * u64::BITS as u64;
const NONE: usize = usize::MAX;

#[derive(Debug)]
struct Block {
    start: u64,
    live: u64,
    recycled: u64,
    next: usize,
}

#[derive(Debug)]
pub(super) struct Ledger {
    blocks: Vec<Block>,
    first: usize,
    last: usize,
    #[cfg(test)]
    pub(super) lookups: usize,
    #[cfg(test)]
    pub(super) issue_lookups: usize,
}

impl Ledger {
    pub fn new(regions: &[MemoryRegion]) -> Option<Self> {
        let mut blocks = Vec::new();
        for r in regions
            .iter()
            .filter(|r| r.kind == MemoryRegionKind::Usable && r.len_bytes != 0)
        {
            let start = r.start.0 & !(BLOCK - 1);
            let end = r.start.0.checked_add(r.len_bytes)?;
            let n = usize::try_from((end - start).div_ceil(BLOCK)).ok()?;
            blocks.try_reserve(n).ok()?;
            for i in 0..n {
                blocks.push(Block {
                    start: start + BLOCK * i as u64,
                    live: 0,
                    recycled: 0,
                    next: NONE,
                });
            }
        }
        blocks.sort_unstable_by_key(|b| b.start);
        blocks.dedup_by_key(|b| b.start);
        Some(Self {
            blocks,
            first: NONE,
            last: 0,
            #[cfg(test)]
            lookups: 0,
            #[cfg(test)]
            issue_lookups: 0,
        })
    }

    #[inline]
    fn locate(&mut self, addr: u64) -> Option<(usize, u64)> {
        #[cfg(test)]
        {
            self.lookups += 1;
        }
        if addr == 0 || addr & (PAGE - 1) != 0 {
            return None;
        }
        let start = addr & !(BLOCK - 1);
        if self.blocks.get(self.last)?.start != start {
            // Most walks are adjacent, including the release of entire page tables.
            let next = self.last + 1;
            self.last = if self.blocks.get(next).is_some_and(|b| b.start == start) {
                next
            } else {
                self.blocks.binary_search_by_key(&start, |b| b.start).ok()?
            };
        }
        Some((self.last, 1 << ((addr - start) / PAGE)))
    }

    #[inline]
    fn locate_for_issue(&mut self, addr: u64) -> Option<(usize, u64)> {
        #[cfg(test)]
        {
            self.issue_lookups += 1;
        }
        self.locate(addr)
    }

    pub fn issue(&mut self, addr: u64) -> bool {
        let Some((index, bit)) = self.locate_for_issue(addr) else {
            return false;
        };
        let b = &mut self.blocks[index];
        if (b.live | b.recycled) & bit != 0 {
            return false;
        }
        b.live |= bit;
        true
    }

    // The allocator limits this request to whole pages of one usable
    // descriptor. Stop at the first owned or recycled bit, or the word
    // boundary. A shifted-in zero cannot extend the run into the next block.
    pub(super) fn issue_prefix(&mut self, start: u64, limit: usize) -> usize {
        let Some((index, first)) = self.locate_for_issue(start) else {
            return 0;
        };
        let b = &mut self.blocks[index];
        let offset = first.trailing_zeros();
        let vacant = !(b.live | b.recycled) >> offset;
        let n = limit.min(vacant.trailing_ones() as usize);
        if n != 0 {
            // 1..=64 bits, so neither shift can reach 64.
            b.live |= (u64::MAX >> (u64::BITS as usize - n)) << offset;
        }
        n
    }

    pub fn owns(&mut self, addr: u64) -> bool {
        self.locate(addr)
            .is_some_and(|(i, bit)| self.blocks[i].live & bit != 0)
    }

    // Validate every bit of an ascending physical run with one lookup per
    // touched block. A missing block or even one recycled page breaks it.
    pub fn owns_run(&mut self, mut start: u64, mut pages: usize) -> bool {
        if pages == 0 || (pages as u64) > (u64::MAX - start) / PAGE {
            return false;
        }
        while pages != 0 {
            let Some((i, first)) = self.locate(start) else {
                return false;
            };
            let offset = first.trailing_zeros();
            let n = pages.min((u64::BITS - offset) as usize);
            // Shift by at most 63 even when the run fills a whole block.
            let mask = (u64::MAX >> (u64::BITS as usize - n)) << offset;
            if self.blocks[i].live & mask != mask {
                return false;
            }
            start += n as u64 * PAGE;
            pages -= n;
        }
        true
    }

    pub fn release(&mut self, addr: u64) -> bool {
        let Some((index, bit)) = self.locate(addr) else {
            return false;
        };
        let b = &mut self.blocks[index];
        if b.live & bit == 0 {
            return false;
        }
        b.live &= !bit;
        if b.recycled == 0 {
            b.next = self.first;
            self.first = index;
        }
        b.recycled |= bit;
        true
    }

    pub fn pop(&mut self) -> Option<u64> {
        let b = self.blocks.get_mut(self.first)?;
        let bit = b.recycled.trailing_zeros();
        b.recycled &= b.recycled - 1;
        b.live |= 1 << bit;
        if b.recycled == 0 {
            self.first = core::mem::replace(&mut b.next, NONE);
        }
        Some(b.start + u64::from(bit) * PAGE)
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use crate::{PageFrame, PersistentFrameAllocator, PhysAddr};
    use std::vec;

    fn run(start: u64, len_bytes: u64) -> MemoryRegion {
        MemoryRegion {
            start: PhysAddr(start),
            len_bytes,
            kind: MemoryRegionKind::Usable,
        }
    }

    #[test]
    fn issuing_a_word_stops_at_every_live_or_recycled_bit_and_at_the_limit() {
        let mut ledger = Ledger::new(&[run(BLOCK, BLOCK * 2)]).unwrap();
        for invalid in [0, BLOCK - PAGE, BLOCK + 1, BLOCK * 3, u64::MAX] {
            assert_eq!(ledger.issue_prefix(invalid, 64), 0);
        }
        for offset in 0..64 {
            for stop in offset..=64 {
                for recycled in [false, true] {
                    let occupied = if stop == 64 { 0 } else { 1u64 << stop };
                    for limit in [0, 1, 17, 64, 65] {
                        // A recycled and a live bit are equally unavailable
                        // to a fresh issue, even at the start of the word.
                        let block = &mut ledger.blocks[0];
                        block.live = if recycled { 0 } else { occupied };
                        block.recycled = if recycled { occupied } else { 0 };
                        let mut expected = block.live;
                        let saved = block.recycled;
                        let n = limit.min(stop - offset);
                        for i in offset..offset + n {
                            expected |= 1 << i;
                        }
                        let at = BLOCK + offset as u64 * PAGE;
                        assert_eq!(ledger.issue_prefix(at, limit), n);
                        assert_eq!(ledger.blocks[0].live, expected);
                        assert_eq!(ledger.blocks[0].recycled, saved);
                        assert_eq!(ledger.blocks[1].live, 0);
                    }
                }
            }
        }
    }

    fn same_state(old: &PersistentFrameAllocator, new: &PersistentFrameAllocator) {
        assert_eq!(old.cursor(), new.cursor());
        assert_eq!(old.available(), new.available());
        assert_eq!(old.stats(), new.stats());
        assert_eq!(old.ledger.first, new.ledger.first);
        assert_eq!(old.ledger.last, new.ledger.last);
        assert_eq!(old.ledger.blocks.len(), new.ledger.blocks.len());
        for (a, b) in old.ledger.blocks.iter().zip(&new.ledger.blocks) {
            assert_eq!(
                (a.start, a.live, a.recycled, a.next),
                (b.start, b.live, b.recycled, b.next)
            );
        }
    }

    // Use the original single-frame path as an independent reference.
    // Both sides operate on metadata only. Neither touches a synthetic VA.
    fn compare_issue(
        old: &mut PersistentFrameAllocator,
        new: &mut PersistentFrameAllocator,
        len: usize,
    ) -> Vec<u64> {
        let mut expected = vec![u64::MAX; len + 2];
        let mut actual = expected.clone();
        let n = old.take_individually(&mut expected[1..1 + len]);
        assert_eq!(new.take_batch(&mut actual[1..1 + len]), n);
        assert_eq!(actual, expected);
        assert_eq!(actual[0], u64::MAX);
        assert!(actual[1 + n..].iter().all(|&a| a == u64::MAX));
        same_state(old, new);
        actual[1..1 + n].to_vec()
    }

    fn release_both(
        old: &mut PersistentFrameAllocator,
        new: &mut PersistentFrameAllocator,
        at: u64,
    ) {
        let frame = PageFrame {
            start: PhysAddr(at),
        };
        assert!(old.free_frame(frame) && new.free_frame(frame));
        assert!(!old.free_frame(frame) && !new.free_frame(frame));
    }

    #[test]
    fn the_sdk_window_issues_one_prefix_per_touched_word_at_every_page_offset() {
        const PAGES: usize = ((orbita_abi::APP_END - orbita_abi::APP_BASE) / PAGE) as usize;
        assert_eq!(PAGES, 4096);
        let high = 1u64 << 44;
        let region = run(high, PAGES as u64 * PAGE + BLOCK);
        for offset in 0..64 {
            let start = high + offset * PAGE;
            let mut old = PersistentFrameAllocator::new(&[region], 0, start);
            let mut new = PersistentFrameAllocator::new(&[region], 0, start);
            for i in 0..PAGES / 64 {
                let batch = compare_issue(&mut old, &mut new, 64);
                assert_eq!(batch.len(), 64);
                assert_eq!(batch[0], start + i as u64 * BLOCK);
            }
            assert_eq!(old.ledger.issue_lookups, PAGES);
            assert_eq!(new.ledger.issue_lookups, if offset == 0 { 64 } else { 128 });
            assert_eq!(new.available(), 64 - offset);
        }
    }

    #[test]
    fn mixed_batches_match_the_cursor_queue_and_bitmap_across_fragments_and_exhaustion() {
        let high = 1u64 << 44;
        let regions = [
            run(0, 3 * PAGE + 1),
            MemoryRegion {
                kind: MemoryRegionKind::Reserved,
                ..run(3 * PAGE + 1, 6 * PAGE)
            },
            run(high + 12 * PAGE + 1, 125 * PAGE - 3),
            run(9 * PAGE + 1, 66 * PAGE - 1),
            run(high, 174 * PAGE), // overlaps a live run in the middle of a word
            run(5 * BLOCK, PAGE - 1),
            run(7 * BLOCK + 63 * PAGE, 67 * PAGE),
            run(5 * BLOCK + 6 * PAGE, 12 * PAGE),
        ];
        for (index, cursor) in [
            (0, 0),
            (1, PAGE),
            (2, high + 17 * PAGE + 7),
            (4, high),
            (7, 0),
        ] {
            let mut old = PersistentFrameAllocator::new(&regions, index, cursor);
            let mut new = PersistentFrameAllocator::new(&regions, index, cursor);
            let mut live = Vec::new();
            for (round, len) in [0, 3, 64, 1, 63, 65, 2, 127, 4, 512, 11, 0, 64, 100]
                .into_iter()
                .enumerate()
            {
                for i in 0..live.len() / 4 {
                    let at = live.swap_remove((i * 17 + round) % live.len());
                    release_both(&mut old, &mut new, at);
                }
                for at in compare_issue(&mut old, &mut new, len) {
                    assert_ne!(at, 0);
                    assert!(!live.contains(&at));
                    live.push(at);
                }
                assert_eq!(new.stats().1, live.len() as u64);
            }
            live.extend(compare_issue(&mut old, &mut new, 512));
            assert!(compare_issue(&mut old, &mut new, 8).is_empty());
            assert_eq!(new.available(), 0);
            for &at in live.iter().rev() {
                release_both(&mut old, &mut new, at);
            }
            same_state(&old, &new);
            assert_eq!(
                compare_issue(&mut old, &mut new, live.len() + 1).len(),
                live.len()
            );
        }
    }

    #[derive(Clone)]
    #[repr(C, align(4096))]
    struct Page([u8; PAGE_SIZE]);

    #[test]
    fn mixed_recycled_and_fresh_zeroing_preserves_live_pages_and_untouched_neighbors() {
        let mut ram = vec![Page([0xa5; PAGE_SIZE]); 146];
        let base = ram.as_mut_ptr() as u64;
        let regions = [run(base + PAGE, 144 * PAGE)];
        let mut old = PersistentFrameAllocator::new(&regions, 0, 0);
        let mut new = PersistentFrameAllocator::new(&regions, 0, 0);
        let live = compare_issue(&mut old, &mut new, 70);
        for &at in live.iter().step_by(2) {
            release_both(&mut old, &mut new, at);
        }
        let mut expected = [u64::MAX; 145];
        let mut got = expected;
        let n = old.take_individually(&mut expected);
        assert_eq!(n, 35 + 74);
        assert_eq!(new.allocate_batch(&mut got), n);
        assert_eq!(got, expected);
        same_state(&old, &new);
        for (i, page) in ram.iter().enumerate() {
            let keep = i == 145 || (i <= 70 && i % 2 == 0);
            assert_eq!(page.0, [if keep { 0xa5 } else { 0 }; PAGE_SIZE]);
        }
        // Roll back exactly the unpublished prefix, then compare a retry.
        for &at in &got[..n] {
            release_both(&mut old, &mut new, at);
        }
        assert_eq!(compare_issue(&mut old, &mut new, n + 5).len(), n);
    }

    // Paired host timings include the test-only ledger counters. Exclude
    // pool setup, fixture dirtying, locking, image copy and page-table work.
    // Keep both selectors on the very same memory and the same zeroing code.
    #[test]
    #[ignore = "paired release microbenchmark for SDK-sized frame batches"]
    fn sdk_frame_issue_timing() {
        use core::hint::black_box;
        use std::time::Instant;
        const PAGES: usize = ((orbita_abi::APP_END - orbita_abi::APP_BASE) / PAGE) as usize;
        const PAIRS: usize = 41;
        let mut ram = vec![Page([0xa5; PAGE_SIZE]); PAGES + 64];
        let page = ram.as_ptr() as usize / PAGE_SIZE;
        let methods: [fn(&mut PersistentFrameAllocator, &mut [u64]) -> usize; 2] = [
            PersistentFrameAllocator::take_individually,
            PersistentFrameAllocator::take_batch,
        ];
        for (offset, recycled, zero) in [
            (0, false, false),
            (17, false, false),
            (17, true, false),
            (0, false, true),
            (17, false, true),
        ] {
            let skip = (64 + offset - page % 64) % 64;
            let pages = &mut ram[skip..skip + PAGES];
            let mut output = vec![0; PAGES];
            let mut reference = Vec::new();
            let mut samples = [[0u128; PAIRS]; 2];
            for pair in 0..PAIRS {
                for mode in [pair % 2, 1 - pair % 2] {
                    if zero {
                        for p in pages.iter_mut() {
                            p.0.fill(0xa5);
                        }
                        black_box(&*pages);
                    }
                    let region = run(pages.as_mut_ptr() as u64, PAGES as u64 * PAGE);
                    let mut pool = PersistentFrameAllocator::new(&[region], 0, 0);
                    if recycled {
                        assert_eq!(pool.take_individually(&mut output), PAGES);
                        for &at in &output {
                            assert!(pool.free_frame(PageFrame {
                                start: PhysAddr(at)
                            }));
                        }
                    }
                    output.fill(u64::MAX);
                    let take = black_box(methods[mode]);
                    let mut total = 0;
                    let started = Instant::now();
                    for batch in output.chunks_mut(64) {
                        let n = take(&mut pool, batch);
                        if zero {
                            // SAFETY: both policies issue only exclusive
                            // pages of this test's aligned backing store.
                            unsafe { PersistentFrameAllocator::zero_issued(&batch[..n]) };
                        }
                        total += n;
                    }
                    black_box((&pool, &output));
                    samples[mode][pair] = started.elapsed().as_nanos();
                    assert_eq!(total, PAGES);
                    assert_eq!(pool.stats(), (0, PAGES as u64));
                    if reference.is_empty() {
                        reference = output.clone();
                    }
                    assert_eq!(output, reference);
                    if zero {
                        assert!(pages.iter().all(|p| p.0 == [0; PAGE_SIZE]));
                    }
                }
            }
            for (name, times) in ["scalar", "batch"].into_iter().zip(&mut samples) {
                times.sort_unstable();
                std::println!(
                    "SDK pages={PAGES} chunk=64 offset={offset} recycled={recycled} zero={zero} \
                     {name} pairs={PAIRS} p50={} p95={} ns",
                    times[PAIRS / 2],
                    times[(PAIRS * 95).div_ceil(100) - 1]
                );
            }
        }
    }

    #[test]
    fn adjacent_runs_and_sparse_high_memory_use_one_bit_per_state() {
        let high = 1u64 << 44;
        let regions = [
            run(high, BLOCK),
            run(PAGE, PAGE),
            run(PAGE * 2, BLOCK + PAGE),
        ];
        let mut ledger = Ledger::new(&regions).unwrap();
        assert_eq!(ledger.blocks.len(), 3);
        for address in [0, PAGE + 1, high + BLOCK, high + 3, u64::MAX] {
            assert!(!ledger.issue(address));
            assert!(!ledger.owns(address));
            assert!(!ledger.release(address));
        }
        let addresses = [
            high,
            PAGE,
            2 * PAGE,
            63 * PAGE,
            BLOCK,
            64 * PAGE + PAGE,
            high + 63 * PAGE,
        ];
        for a in addresses {
            assert!(!ledger.release(a));
            assert!(ledger.issue(a));
            assert!(!ledger.issue(a));
            assert!(ledger.owns(a));
        }
        for a in addresses {
            assert!(ledger.release(a));
            assert!(!ledger.release(a));
            assert!(!ledger.issue(a));
            assert!(!ledger.owns(a));
        }
        let mut back = addresses.map(|_| ledger.pop().unwrap());
        let mut expected = addresses;
        expected.sort_unstable();
        back.sort_unstable();
        assert_eq!(back, expected);
        assert_eq!(ledger.pop(), None);
        for a in back {
            assert!(ledger.owns(a));
            assert!(ledger.release(a));
            assert_eq!(ledger.pop(), Some(a));
        }
    }

    #[test]
    fn ownership_masks_cover_each_block_and_reject_holes_and_overflow() {
        let mut ledger = Ledger::new(&[run(BLOCK, BLOCK * 3), run(BLOCK * 5, PAGE)]).unwrap();
        let at = |i| BLOCK + i * PAGE;
        for i in 0..192 {
            assert!(ledger.issue(at(i)));
        }
        assert!(ledger.issue(at(256)));
        for (start, pages, blocks) in [
            (0, 1, 1),
            (0, 64, 1),
            (0, 65, 2),
            (63, 1, 1),
            (63, 2, 2),
            (63, 65, 2),
            (63, 66, 3),
            (0, 192, 3),
        ] {
            let before = ledger.lookups;
            assert!(ledger.owns_run(at(start), pages));
            assert_eq!(ledger.lookups - before, blocks);
        }
        for missing in [0, 1, 31, 63, 64, 65, 127, 128, 191] {
            assert!(ledger.release(at(missing)));
            assert!(!ledger.owns_run(at(0), 192));
            assert!(!ledger.owns_run(at(missing), 1));
            if missing > 0 {
                assert!(ledger.owns_run(at(0), missing as usize));
            }
            assert_eq!(ledger.pop(), Some(at(missing)));
            assert!(ledger.owns_run(at(0), 192));
        }
        for missing in [16, 17, 63, 64, 80, 81] {
            assert!(ledger.release(at(missing)));
            assert_eq!(ledger.owns_run(at(17), 64), !(17..81).contains(&missing));
            assert_eq!(ledger.pop(), Some(at(missing)));
        }
        assert!(!ledger.owns_run(at(191), 66));
        assert!(!ledger.owns_run(0, 1));
        assert!(!ledger.owns_run(at(0) + 1, 1));
        assert!(!ledger.owns_run(at(0), 0));
        assert!(!ledger.owns_run(at(0), usize::MAX));
        assert!(!ledger.owns_run(u64::MAX - PAGE + 1, 1));
    }
}
