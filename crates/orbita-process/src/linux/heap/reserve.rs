//! Unbacked address reservations for large arenas. Keeping an interval
//! per protection run makes reserving tens of GiB independent of RAM size.
//! Only the touched subranges receive physical pages in the private root.
use super::{Apply, Change, DENIED, INVALID, NO_MEMORY, PAGE};
use alloc::vec::Vec;
use core::ops::Range;

// Disjoint from the initial mappings, stack, brk and eager mmap pool.
const FIRST: u64 = 82 << 39;
const END: u64 = 112 << 39;
const MAX_RUNS: usize = 32768;
const CHUNK: u64 = 2 << 20;
const EXISTS: u64 = -17i64 as u64;
pub(super) fn owns(address: u64) -> bool {
    (FIRST..END).contains(&address)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Run {
    lo: u64,
    hi: u64,
    // None reserves addresses but has no corresponding page table leaf.
    rights: Option<u8>,
}

#[derive(Default)]
pub(super) struct Sparse(Vec<Run>);

fn extent(start: u64, size: u64) -> Option<Range<u64>> {
    let end = start.checked_add(size.checked_next_multiple_of(PAGE)?)?;
    (owns(start) && start % PAGE == 0 && size != 0 && end <= END).then_some(start..end)
}

impl Sparse {
    fn index(&self, address: u64) -> usize {
        self.0.partition_point(|r| r.hi <= address)
    }

    fn covers(&self, mut at: u64, end: u64, access: u8) -> bool {
        for run in &self.0[self.index(at)..] {
            if run.lo > at || access != 0 && run.rights.unwrap_or(0) & access == 0 {
                return false;
            }
            if run.hi >= end {
                return true;
            }
            at = run.hi;
        }
        false
    }

    pub(super) fn allows(&self, start: u64, end: u64, write: bool) -> bool {
        self.covers(start, end, if write { 2 } else { 3 })
    }

    fn space(&mut self, n: usize) -> bool {
        self.0.len() + n <= MAX_RUNS && self.0.try_reserve(n).is_ok()
    }

    pub(super) fn reserve(&mut self, hint: u64, size: u64) -> u64 {
        let Some(len) = size
            .checked_next_multiple_of(PAGE)
            .filter(|n| *n != 0 && *n <= END - FIRST)
        else {
            return NO_MEMORY;
        };
        if !self.space(1) {
            return NO_MEMORY;
        }
        let hint = extent(hint, size).filter(|r| {
            self.0
                .get(self.index(r.start))
                .is_none_or(|next| next.lo >= r.end)
        });
        let (index, lo) = if let Some(h) = hint {
            (self.index(h.start), h.start)
        } else {
            // Prefer a natural boundary for pointer-compressed runtimes.
            let align = if len >= 4 << 30 { 4 << 30 } else { 64 << 10 };
            let mut cursor = FIRST;
            let mut i = 0;
            for r in &self.0 {
                if r.lo >= cursor + len {
                    break;
                }
                cursor = r.hi.next_multiple_of(align);
                i += 1;
            }
            if cursor + len > END {
                return NO_MEMORY;
            }
            (i, cursor)
        };
        self.0.insert(
            index,
            Run {
                lo,
                hi: lo + len,
                rights: None,
            },
        );
        lo
    }

    fn join(&mut self, at: usize) {
        if at + 1 < self.0.len()
            && self.0[at].hi == self.0[at + 1].lo
            && self.0[at].rights == self.0[at + 1].rights
        {
            self.0[at].hi = self.0.remove(at + 1).hi;
        }
    }

    // Split only after a successful page operation. Even if a later
    // chunk fails, the ledger still describes every installed PTE.
    fn publish(&mut self, i: usize, lo: u64, hi: u64, keep: bool, rights: Option<u8>) {
        let old = self.0.remove(i);
        if hi < old.hi {
            self.0.insert(i, Run { lo: hi, ..old });
        }
        if keep {
            self.0.insert(i, Run { lo, hi, rights });
        }
        if lo > old.lo {
            self.0.insert(i, Run { hi: lo, ..old });
        }
        self.join(i + 1);
        self.join(i);
        if i > 0 {
            self.join(i - 1);
        }
    }

    pub(super) fn replace(
        &mut self,
        at: u64,
        len: u64,
        rights: u64,
        flags: u64,
        apply: &mut Apply<'_>,
    ) -> u64 {
        if flags & 0x100000 != 0 {
            return EXISTS;
        }
        if rights > 3 {
            return DENIED;
        }
        // Only addresses already reserved by this process can be replaced.
        let Some(range) = extent(at, len) else {
            return INVALID;
        };
        if !self.covers(at, range.end, 0) {
            return NO_MEMORY;
        }
        let drop_pages = self.update(range.clone(), true, true, 0, apply);
        if drop_pages != 0 {
            return drop_pages;
        }
        if rights != 0 {
            let result = self.update(range, true, false, rights as u8, apply);
            if result != 0 {
                return result;
            }
        }
        at
    }

    pub(super) fn change(
        &mut self,
        nr: u64,
        start: u64,
        size: u64,
        value: u64,
        apply: &mut Apply<'_>,
    ) -> u64 {
        if nr == 10 && size == 0 && start % PAGE == 0 {
            return 0;
        }
        let Some(range) = extent(start, size) else {
            return INVALID;
        };
        if nr == 11 {
            return self.update(range, false, true, 0, apply);
        }
        if !self.covers(start, range.end, 0) {
            return NO_MEMORY;
        }
        if nr == 28 {
            return match value {
                4 if self.allows(start, range.end, true) => {
                    let mut at = start;
                    while at < range.end {
                        let n = (range.end - at).min(CHUNK);
                        if !apply(Change::Clear, at, n, 0) {
                            return NO_MEMORY;
                        }
                        at += n;
                    }
                    0
                }
                4 => DENIED,
                0..=3 | 8 | 14..=16 => 0,
                _ => INVALID,
            };
        }
        if nr != 10 {
            return INVALID;
        }
        if value > 3 {
            return DENIED;
        }
        self.update(range, true, false, value as u8, apply)
    }

    fn update(
        &mut self,
        range: Range<u64>,
        keep: bool,
        discard: bool,
        prot: u8,
        apply: &mut Apply<'_>,
    ) -> u64 {
        let mut at = range.start;
        while at < range.end {
            let i = self.index(at);
            let Some(&run) = self.0.get(i) else {
                break;
            };
            if run.lo >= range.end {
                break;
            }
            at = at.max(run.lo);
            let mut end = range.end.min(run.hi);
            let target = if discard || (run.rights.is_none() && prot == 0) {
                None
            } else {
                Some(prot)
            };
            if keep && run.rights == target {
                at = end;
                continue;
            }
            if !self.space(2) {
                return NO_MEMORY;
            }
            let op = match (run.rights, target) {
                (Some(_), None) => Some(Change::Release),
                (Some(_), Some(_)) => Some(Change::Protect),
                (None, Some(_)) => Some(Change::Commit),
                (None, None) => None,
            };
            if let Some(op) = op {
                end = end.min(at + CHUNK);
                if !apply(op, at, end - at, u64::from(prot)) {
                    return NO_MEMORY;
                }
            }
            self.publish(i, at, end, keep, target);
            at = end;
        }
        0
    }
}

#[cfg(test)]
mod tests {
    use super::super::Heap;
    use super::*;
    const SIZE: u64 = (48 << 30) - PAGE;

    #[test]
    fn huge_reservations_need_no_page_tables_until_touched() {
        let mut h = Heap::default();
        let base = h.syscall(9, [0, SIZE, 0, 0x4022, u64::MAX, 0], |_, _, _, _| {
            panic!("eager commit")
        });
        assert_eq!(base, FIRST);
        assert!(h.pages.is_empty());
        assert_eq!(h.sparse.0.len(), 1);
        assert!(!h.allows(base, 1, false));
        let p = base + (32 << 20);
        let mut seen = Vec::new();
        let mut op = |c, a, b, d| {
            seen.push((c, a, b, d));
            true
        };
        assert_eq!(h.syscall(10, [p, 128 << 10, 3, 0, 0, 0], &mut op), 0);
        assert_eq!(seen, [(Change::Commit, p, 128 << 10, 3)]);
        assert!(!h.allows(p - 1, 2, false));
        assert!(h.allows(p, 128 << 10, true));
        assert!(!h.allows(p, (128 << 10) + 1, false));
        assert_eq!(
            h.syscall(10, [p, PAGE, 7, 0, 0, 0], |_, _, _, _| panic!()),
            DENIED
        );
        assert_eq!(
            h.syscall(11, [base, SIZE, 0, 0, 0, 0], |c, a, b, _| {
                assert_eq!((c, a, b), (Change::Release, p, 128 << 10));
                true
            }),
            0
        );
        assert!(h.sparse.0.is_empty());
    }

    #[test]
    fn unmap_holes_fixed_discards_and_no_replace_honor_the_reservation() {
        let mut h = Heap::default();
        let b = h.syscall(
            9,
            [FIRST + PAGE, SIZE, 0, 0x4022, 0, 0],
            |_, _, _, _| panic!(),
        );
        let p = b + PAGE;
        assert_eq!(b, FIRST + PAGE);
        assert_eq!(
            h.syscall(10, [p, PAGE * 3, 3, 0, 0, 0], |_, _, _, _| true),
            0
        );
        assert_eq!(
            h.syscall(9, [p, PAGE, 0, 0x100022, 0, 0], |_, _, _, _| panic!()),
            EXISTS
        );
        assert_eq!(
            h.syscall(9, [p, PAGE, 0, 0x32, 0, 0], |c, _, n, _| {
                assert_eq!((c, n), (Change::Release, PAGE));
                true
            }),
            p
        );
        assert!(!h.allows(p, 1, false));
        assert!(h.allows(p + PAGE, 1, true));
        assert_eq!(
            h.syscall(11, [p + PAGE, PAGE, 0, 0, 0, 0], |_, _, _, _| true),
            0
        );
        assert_eq!(
            h.syscall(10, [p, PAGE * 3, 3, 0, 0, 0], |_, _, _, _| panic!()),
            NO_MEMORY
        );
        assert_eq!(
            h.syscall(9, [p + PAGE, PAGE, 3, 0x32, 0, 0], |_, _, _, _| panic!()),
            NO_MEMORY
        );
        assert!(h.allows(p + PAGE * 2, 1, true));
    }

    #[test]
    fn denied_commit_never_grants_a_user_pointer_and_preserves_old_mappings() {
        let mut h = Heap::default();
        let b = h.syscall(9, [u64::MAX, SIZE, 0, 0x4022, 0, 0], |_, _, _, _| panic!());
        assert_eq!(
            h.syscall(10, [b, CHUNK * 2, 3, 0, 0, 0], |_, a, _, _| a == b),
            NO_MEMORY
        );
        assert!(h.allows(b, CHUNK as usize, true));
        assert!(!h.allows(b, CHUNK as usize + 1, true));
        assert_eq!(
            h.syscall(10, [b, PAGE, 0, 0, 0, 0], |c, _, _, _| c == Change::Protect),
            0
        );
        assert!(!h.allows(b, 1, false));
        assert_eq!(
            h.syscall(10, [b, PAGE, 1, 0, 0, 0], |c, _, _, _| c == Change::Protect),
            0
        );
        assert!(h.allows(b, CHUNK as usize, false));
        assert!(!h.allows(b, CHUNK as usize, true));
        assert_eq!(
            h.syscall(9, [0, u64::MAX, 0, 0x4022, 0, 0], |_, _, _, _| panic!()),
            NO_MEMORY
        );
        assert_eq!(
            h.syscall(10, [b, u64::MAX, 3, 0, 0, 0], |_, _, _, _| panic!()),
            INVALID
        );
    }
}
