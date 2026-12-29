//! Anonymous private memory owned by one Linux ABI process. This state never
//! stores physical addresses. The actual mappings are Orbita scheduler pages.
use core::ops::Range;

#[cfg(test)]
mod brk_tests;
mod ledger;
mod reserve;

const PAGE: u64 = 4096;
const CHUNK_PAGES: usize = 512;
const PRESENT: u8 = 8;
const INVALID: u64 = -22i64 as u64;
const DENIED: u64 = -13i64 as u64;
const NO_MEMORY: u64 = -12i64 as u64;
const NOSYS: u64 = -38i64 as u64;
const BASE: u64 = (80 << 39) + (2 << 30);
const BRK: u64 = BASE + (1 << 30);
const LIMIT: u64 = BRK + (256 << 20);
const MAX_PAGES: usize = ((LIMIT - BASE) / PAGE) as usize;
const MAX_ANON: usize = ((BRK - BASE) / PAGE) as usize;

/// Operations on the calling thread's shared, private user address space.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Change {
    /// Allocate fresh zeroed pages.
    Commit,
    /// Revoke or restore read and write rights. The data stays non-executable.
    Protect,
    /// Return the underlying frames immediately.
    Release,
    /// Discard writable anonymous contents without releasing the mapping.
    Clear,
}

/// A high-water ledger. Unused virtual addresses consume no physical frames.
/// One byte per page records independent presence and user protection.
#[derive(Default)]
pub struct Heap {
    pages: ledger::Ledger,
    brk: u64,
    gap: usize,
    sparse: reserve::Sparse,
}

fn page_count(length: u64) -> Option<usize> {
    (1..=LIMIT - BASE)
        .contains(&length)
        .then(|| length.div_ceil(PAGE) as usize)
}

fn extent(address: u64, length: u64) -> Option<Range<usize>> {
    if address % PAGE != 0 || !(BASE..LIMIT).contains(&address) {
        return None;
    }
    let from = ((address - BASE) / PAGE) as usize;
    let end = from + page_count(length)?;
    (end <= MAX_PAGES).then_some(from..end)
}

fn address(index: usize) -> u64 {
    BASE + index as u64 * PAGE
}

type Apply<'a> = dyn FnMut(Change, u64, u64, u64) -> bool + 'a;

impl Heap {
    /// brk high-water pages, initialized and reserved bytes of metadata.
    /// The test counter contains no process addresses or user data.
    #[cfg(feature = "brk-profile")]
    pub fn ledger_usage(&self) -> (usize, usize, usize) {
        self.pages.usage()
    }

    /// Check every page touched, including unaligned start and end bytes.
    pub fn allows(&self, start: u64, len: usize, write: bool) -> bool {
        let Some(end) = start.checked_add(len as u64) else {
            return false;
        };
        if reserve::owns(start) {
            return self.sparse.allows(start, end, write);
        }
        if !(BASE..LIMIT).contains(&start) || end > LIMIT {
            return false;
        }
        let first = ((start - BASE) / PAGE) as usize;
        let last = (end - BASE).div_ceil(PAGE) as usize;
        self.pages.all(first..last, |pages| {
            pages
                .iter()
                .all(|p| p & PRESENT != 0 && p & (if write { 2 } else { 3 }) != 0)
        })
    }

    fn free(&self, r: &Range<usize>) -> bool {
        self.pages.vacant(r)
    }

    fn vacant(&self, count: usize) -> Option<Range<usize>> {
        let mut start = self.gap;
        while start + count <= MAX_ANON {
            let end = start + count;
            if start >= self.pages.low.len() {
                return Some(start..end);
            }
            let Some(used) = self.pages.low[start..end.min(self.pages.low.len())]
                .iter()
                .rposition(|p| *p != 0)
            else {
                return Some(start..end);
            };
            start += used + 1;
        }
        None
    }

    fn publish(&mut self, r: Range<usize>, rights: u64, apply: &mut Apply<'_>) -> bool {
        if !self.free(&r) {
            return false;
        }
        let (pages, base) = self.pages.section_mut(&r);
        let required = r.end - base;
        if pages.len() < required {
            if pages.try_reserve(required - pages.len()).is_err() {
                return false;
            }
            pages.resize(required, 0);
        }
        let mut cursor = r.start;
        while cursor < r.end {
            let n = (r.end - cursor).min(CHUNK_PAGES);
            if !apply(Change::Commit, address(cursor), n as u64 * PAGE, rights) {
                for page in (r.start..cursor).step_by(CHUNK_PAGES) {
                    // A rollback failure keeps the surviving pages accounted
                    // for. A subsequent launch cannot inherit this root.
                    let end = (page + CHUNK_PAGES).min(cursor);
                    if apply(
                        Change::Release,
                        address(page),
                        (end - page) as u64 * PAGE,
                        0,
                    ) {
                        pages[page - base..end - base].fill(0);
                    }
                }
                return false;
            }
            pages[cursor - base..cursor - base + n].fill(PRESENT | rights as u8);
            cursor += n;
        }
        if r.start == self.gap && r.end <= MAX_ANON {
            self.gap = r.end;
        }
        true
    }

    fn release(&mut self, r: Range<usize>, apply: &mut Apply<'_>) -> bool {
        let mut at = r.start;
        let (pages, base) = self.pages.section_mut(&r);
        let limit = r.end.min(base + pages.len());
        while at < limit {
            if pages[at - base] == 0 {
                at += 1;
                continue;
            }
            let mut end = at + 1;
            while end < limit && end - at < CHUNK_PAGES && pages[end - base] != 0 {
                end += 1;
            }
            if !apply(Change::Release, address(at), (end - at) as u64 * PAGE, 0) {
                return false;
            }
            pages[at - base..end - base].fill(0);
            self.gap = self.gap.min(at);
            at = end;
        }
        true
    }

    fn protect(&mut self, r: Range<usize>, rights: u64, apply: &mut Apply<'_>) -> u64 {
        if rights > 3 {
            return DENIED;
        }
        if !self.pages.all(r.clone(), |pages| !pages.contains(&0)) {
            return NO_MEMORY;
        }
        for at in r.clone().step_by(CHUNK_PAGES) {
            let end = (at + CHUNK_PAGES).min(r.end);
            if !apply(
                Change::Protect,
                address(at),
                (end - at) as u64 * PAGE,
                rights,
            ) {
                return NO_MEMORY;
            }
            self.pages.protect(at..end, PRESENT | rights as u8);
        }
        0
    }

    fn resize(&mut self, addr: u64, apply: &mut Apply<'_>) -> u64 {
        let old = self.brk.max(BRK);
        if !(BRK..=LIMIT).contains(&addr) {
            return old;
        }
        let a = (old - BASE).div_ceil(PAGE) as usize;
        let b = (addr - BASE).div_ceil(PAGE) as usize;
        if b > a && !self.publish(a..b, 3, apply) || b < a && !self.release(b..a, apply) {
            return old;
        }
        self.brk = addr;
        addr
    }

    /// Execute mmap, mprotect, munmap, brk or madvise. The backend changes
    /// at most 2 MiB per operation and may never commit executable pages.
    /// Each successful call has completed its TLB invalidations on return.
    pub fn syscall(
        &mut self,
        nr: u64,
        [a, b, c, d, _, off]: [u64; 6],
        mut apply: impl FnMut(Change, u64, u64, u64) -> bool,
    ) -> u64 {
        if reserve::owns(a) && matches!(nr, 10 | 11 | 28) {
            return self.sparse.change(nr, a, b, c, &mut apply);
        }
        match nr {
            9 => {
                if c > 3 {
                    return DENIED;
                }
                if d & 0x20 == 0 {
                    return -9i64 as u64;
                }
                if d & 3 != 2 || off % PAGE != 0 || b == 0 {
                    return INVALID;
                }
                let fixed = d & (0x10 | 0x100000) != 0;
                if !fixed && c == 0 && b >= 2 << 20 {
                    return self.sparse.reserve(a, b);
                }
                if fixed && reserve::owns(a) {
                    return self.sparse.replace(a, b, c, d, &mut apply);
                }
                let Some(count) = page_count(b) else {
                    return NO_MEMORY;
                };
                let hint = extent(a, b).filter(|r| r.end <= MAX_ANON);
                if fixed && hint.is_none() {
                    return INVALID;
                }
                let r = if let Some(hint) = hint.filter(|r| self.free(r)) {
                    hint
                } else if fixed && d & 0x100000 != 0 {
                    return -17i64 as u64;
                } else if fixed {
                    let range = extent(a, b).expect("fixed range was checked");
                    if !self.release(range.clone(), &mut apply) {
                        return NO_MEMORY;
                    }
                    range
                } else if let Some(first) = self.vacant(count) {
                    first
                } else {
                    return NO_MEMORY;
                };
                let ptr = address(r.start);
                if self.publish(r, c, &mut apply) {
                    ptr
                } else {
                    NO_MEMORY
                }
            }
            10 if b == 0 && a % PAGE == 0 => 0,
            10 => extent(a, b)
                .map(|r| self.protect(r, c, &mut apply))
                .unwrap_or(INVALID),
            11 => match extent(a, b) {
                Some(r) if r.end <= MAX_ANON => {
                    if self.release(r, &mut apply) {
                        0
                    } else {
                        NO_MEMORY
                    }
                }
                _ => INVALID,
            },
            12 => self.resize(a, &mut apply),
            28 => {
                let Some(r) = extent(a, b) else {
                    return INVALID;
                };
                if !self.pages.all(r.clone(), |p| !p.contains(&0)) {
                    return NO_MEMORY;
                }
                match c {
                    4 => {
                        if !self.allows(a, b as usize, true) {
                            return DENIED;
                        }
                        for at in r.clone().step_by(CHUNK_PAGES) {
                            let end = (at + CHUNK_PAGES).min(r.end);
                            if !apply(Change::Clear, address(at), (end - at) as u64 * PAGE, 0) {
                                return NO_MEMORY;
                            }
                        }
                        0
                    }
                    0..=3 | 8 | 14 | 15 | 16 => 0,
                    _ => INVALID,
                }
            }
            _ => NOSYS,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;
    fn ok(_: Change, _: u64, len: u64, prot: u64) -> bool {
        assert!(len > 0 && len % PAGE == 0 && len <= 2 << 20);
        assert!(prot < 4);
        true
    }
    #[test]
    fn zero_fill_mappings_guard_pages_and_permissions_are_distinct() {
        let mut heap = Heap::default();
        let base = heap.syscall(9, [0, 3 * PAGE - 1, 0, 0x4022, u64::MAX, 0], ok);
        assert_eq!(base, BASE);
        assert!(!heap.allows(base, 1, false));
        assert_eq!(heap.syscall(10, [base + PAGE, 2 * PAGE, 3, 0, 0, 0], ok), 0);
        assert!(heap.allows(base + PAGE, 2 * PAGE as usize, true));
        assert!(!heap.allows(base + PAGE - 1, 2, true));
        assert!(!heap.allows(base + PAGE, usize::MAX, true));
        assert_eq!(
            heap.syscall(10, [base + PAGE, 2 * PAGE, 7, 0, 0, 0], ok),
            DENIED
        );
        assert_eq!(heap.syscall(10, [base + PAGE, PAGE, 1, 0, 0, 0], ok), 0);
        assert!(heap.allows(base + PAGE, PAGE as usize + 1, false));
        assert!(!heap.allows(base + PAGE, PAGE as usize + 1, true));
        assert_eq!(
            heap.syscall(9, [base, PAGE, 3, 0x100022, 0, 0], ok),
            -17i64 as u64
        );
    }
    #[test]
    fn a_failed_large_allocation_releases_committed_chunks_in_order() {
        let mut heap = Heap::default();
        let mut seen = Vec::new();
        let ptr = heap.syscall(9, [0, 5 << 20, 3, 0x22, 0, 0], |change, at, len, _| {
            seen.push((change, at, len));
            at != BASE + (4 << 20)
        });
        assert_eq!(ptr, NO_MEMORY);
        assert_eq!(seen.len(), 5);
        assert_eq!(seen[3], (Change::Release, BASE, 2 << 20));
        assert!(!heap.allows(BASE, 1, false));
        assert_eq!(heap.syscall(9, [0, PAGE, 3, 0x22, 0, 0], ok), BASE);
    }
    #[test]
    fn freed_pages_are_reused_without_overwriting_neighbors_or_brk() {
        let mut heap = Heap::default();
        let base = heap.syscall(9, [0, 3 * PAGE, 3, 0x22, 0, 0], ok);
        assert_eq!(heap.syscall(11, [base + PAGE, PAGE, 0, 0, 0, 0], ok), 0);
        assert!(!heap.allows(base, 3 * PAGE as usize, false));
        assert_eq!(heap.syscall(9, [0, 5, 3, 0x22, 0, 0], ok), base + PAGE);
        assert_eq!(heap.syscall(12, [0; 6], ok), BRK);
        assert_eq!(heap.syscall(12, [BRK + 3; 6], ok), BRK + 3);
        assert!(heap.allows(BRK, 3, true));
        assert_eq!(heap.syscall(11, [BRK, PAGE, 0, 0, 0, 0], ok), INVALID);
        assert_eq!(heap.syscall(12, [BRK; 6], ok), BRK);
        assert!(!heap.allows(BRK, 1, true));
    }
}
