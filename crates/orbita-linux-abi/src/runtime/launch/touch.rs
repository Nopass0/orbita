//! Active only from profile_launch to the first accepted frame. Keep a
//! bounded list of relative page numbers, never the source bytes or a PTE.
//! Only aggregate counts leave this module.
#[cfg(test)]
extern crate alloc;
use alloc::vec::Vec;
use core::fmt;

const CAP: usize = 8192;
const PAGE: u64 = 4096;

/// Exact receipt of an already published hardware-fault group. Positions
/// are in pages relative to the primary image, not physical frame numbers.
#[derive(Clone, Copy)]
pub(crate) struct Publication {
    pub(crate) first: u64,
    pub(crate) count: u64,
    pub(crate) slot: u64,
    pub(crate) rights: u32,
    pub(crate) fault_ns: u64,
    pub(crate) publish_ns: u64,
}

#[derive(Default)]
struct Use {
    faults: u64,
    pages: u64,
    inspected: u64,
    anchors: u64,
    neighbors: u64,
    accessed: u64,
}

/// Numeric first-touch totals. Accessed flags are page-table observations,
/// not proof that a particular instruction retired or a byte was consumed.
#[derive(Default)]
pub struct Touch {
    rx: Use,
    ro: Use,
    fetches: u64,
    fault_ns: u64,
    publish_ns: u64,
    full: u64,
    windows: [u64; 3],
    pairs: u64,
    fours: u64,
    sequential2: u64,
    sequential4: u64,
    compared: u64,
    same_page: u64,
    same_pc: u64,
}

impl fmt::Display for Touch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (name, u) in [("rx", &self.rx), ("r", &self.ro)] {
            write!(
                f,
                " {name}_faults={} {name}_pages={} {name}_inspected={} {name}_anchors={} {name}_neighbors={} {name}_accessed={}",
                u.faults, u.pages, u.inspected, u.anchors, u.neighbors, u.accessed
            )?;
        }
        write!(
            f,
            " fetches={} fault_ns={} publish_ns={} full64={} windows8={} windows16={} windows32={} pair128={} quad256={} ordered128={} ordered256={} compared={} same_page={} same_pc={}",
            self.fetches,
            self.fault_ns,
            self.publish_ns,
            self.full,
            self.windows[0],
            self.windows[1],
            self.windows[2],
            self.pairs,
            self.fours,
            self.sequential2,
            self.sequential4,
            self.compared,
            self.same_page,
            self.same_pc
        )
    }
}

#[derive(Clone, Copy)]
struct Group {
    first: u32,
    rights: u8,
    count: u8,
    slot: u8,
    width: u8,
}
const _: () = assert!(CAP * core::mem::size_of::<Group>() <= 65536);

pub(crate) struct Trace {
    groups: Vec<Group>,
    totals: Touch,
}

impl Default for Trace {
    fn default() -> Self {
        let mut groups = Vec::new();
        // An unavailable observer must never fail the actual launch.
        let _ = groups.try_reserve_exact(CAP);
        Self {
            groups,
            totals: Touch::default(),
        }
    }
}

// Only complete, aligned 64 KiB groups are comparable. The true request
// always counts even if the access bit was never set before frame capture.
// Collapse pairs of adjacent bits, then pairs of those pairs, without any
// extra table or source reads. Each half-open subrange contributes once.
fn windows(mask: u16, anchor: u16) -> [u64; 3] {
    let pages = mask | anchor;
    let pairs = (pages | (pages >> 1)) & 0x5555;
    let fours = (pairs | (pairs >> 2)) & 0x1111;
    let eights = (fours | (fours >> 4)) & 0x0101;
    [pairs, fours, eights].map(|bits| u64::from(bits.count_ones()))
}

impl Trace {
    pub(crate) fn compare(&mut self, same_page: bool, same_offset: bool) {
        self.totals.compared += 1;
        self.totals.same_page += u64::from(same_page);
        self.totals.same_pc += u64::from(same_page && same_offset);
    }

    pub(crate) fn fault(&mut self, p: Publication, fetch: bool) {
        let class = match p.rights {
            1 if !fetch => &mut self.totals.ro,
            5 => &mut self.totals.rx,
            _ => return,
        };
        class.faults += 1;
        class.pages = class.pages.saturating_add(p.count);
        self.totals.fetches += u64::from(fetch);
        self.totals.fault_ns = self.totals.fault_ns.saturating_add(p.fault_ns);
        self.totals.publish_ns = self.totals.publish_ns.saturating_add(p.publish_ns);
        if p.count > 16
            || p.slot >= p.count
            || self.groups.len() >= self.groups.capacity().min(CAP)
            || p.first > u64::from(u32::MAX) - p.count
        {
            return;
        }
        self.groups.push(Group {
            first: p.first as u32,
            rights: p.rights as u8,
            count: p.count as u8,
            slot: p.slot as u8,
            width: 0,
        });
    }

    pub(crate) fn clear(&mut self) {
        // Preserve totals for already issued work. A replacement or exit
        // cannot attribute its Accessed flags to the original mapping.
        self.groups.clear();
    }

    pub(crate) fn invalidate(&mut self, base: u64, at: u64, len: u64) {
        let Some(end) = at.checked_add(len) else {
            return self.clear();
        };
        // Keep a gap in request order even if an intervening group has
        // been remapped. Its replacement can never donate Accessed flags.
        for g in &mut self.groups {
            let lo = base.checked_add(u64::from(g.first) * PAGE);
            if !lo.is_some_and(|start| {
                start >= end
                    || start
                        .checked_add(u64::from(g.count) * PAGE)
                        .is_some_and(|hi| hi <= at)
            }) {
                g.count = 0;
            }
        }
    }

    pub(crate) fn finish(
        mut self,
        mut sample: impl FnMut(u64, u8, u32) -> Option<(u16, u8)>,
    ) -> Touch {
        // One check per group. Never guess on a missing page, a detached
        // parent, changed permissions, or an observer unable to allocate.
        for g in &mut self.groups {
            if g.count == 0 {
                continue;
            }
            let Some((mask, width)) = sample(u64::from(g.first), g.count, u32::from(g.rights))
            else {
                continue;
            };
            if u32::from(mask) >> g.count != 0 || !matches!(width, 0 | 1 | 2 | 4) {
                continue;
            }
            let class = if g.rights == 5 {
                &mut self.totals.rx
            } else {
                &mut self.totals.ro
            };
            let anchor = 1u16 << g.slot;
            class.inspected += 1;
            class.anchors += u64::from(mask & anchor != 0);
            class.neighbors += u64::from(g.count - 1);
            class.accessed += u64::from((mask & !anchor).count_ones());
            if g.count == 16 && width != 0 {
                self.totals.full += 1;
                for (sum, n) in self.totals.windows.iter_mut().zip(windows(mask, anchor)) {
                    *sum += n;
                }
                g.width = width;
            }
        }
        self.totals.sequential2 = self.runs(2);
        self.totals.sequential4 = self.runs(4);
        self.groups.retain(|g| g.count != 0);
        self.groups.sort_unstable_by_key(|g| g.first);
        self.totals.pairs = self.runs(2);
        self.totals.fours = self.runs(4);
        self.totals
    }

    // Each aligned 128/256 KiB virtual interval must fit a single PT, live
    // VMA and original contiguous file extent. All constituent 64 KiB
    // requests must actually have occurred and still be inspectable.
    fn runs(&self, width: u8) -> u64 {
        self.groups
            .windows(usize::from(width))
            .filter(|run| {
                let first = run[0];
                first.width >= width
                    && run.iter().enumerate().all(|(i, g)| {
                        g.width != 0
                            && g.rights == first.rights
                            && Some(g.first) == first.first.checked_add(i as u32 * 16)
                    })
            })
            .count() as u64
    }
}

#[cfg(test)]
#[path = "touch/tests.rs"]
mod tests;
