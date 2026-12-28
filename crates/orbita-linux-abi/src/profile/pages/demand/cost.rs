//! Per-open counters only. Never retain a package buffer, a descriptor,
//! a process address or a timestamp beyond this desktop session.
use super::{BLOCK, Cell, LibraryTraffic};
use crate::store::pending::Installed;

#[derive(Default, Clone, Copy)]
struct Totals {
    blocks: u64,
    repeated: u64,
    repeated_bytes: u64,
    io: u64,
    verify: u64,
    publish: u64,
    fault: u64,
    peak: u64,
}

#[derive(Default)]
pub(super) struct Meter {
    #[cfg(feature = "demand-block")]
    pub(super) coverage: core::cell::OnceCell<super::coverage::Coverage>,
    // 1,408 distinct 256 KiB body blocks cover the entire pinned profile.
    seen: [Cell<u64>; 22],
    totals: Cell<Totals>,
    #[cfg(feature = "demand-borrow")]
    borrowed: Cell<(u64, u64, u64)>,
    #[cfg(feature = "demand-cluster")]
    clusters: Cell<(u64, u64, u64)>,
    #[cfg(feature = "demand-reuse")]
    reuse: Cell<(u64, u64)>,
}

impl Meter {
    #[cfg(feature = "demand-borrow")]
    pub(super) fn borrowed(&self, pages: u64, joined: bool) {
        let (faults, published, split) = self.borrowed.get();
        self.borrowed.set(if joined {
            (faults, published, split.saturating_add(1))
        } else {
            (
                faults.saturating_add(1),
                published.saturating_add(pages),
                split,
            )
        });
    }

    pub(super) fn verified(&self, start: usize, bytes: usize, elapsed_ns: u64) {
        let mut t = self.totals.get();
        t.blocks = t.blocks.saturating_add(1);
        t.verify = t.verify.saturating_add(elapsed_ns);
        let index = start / BLOCK;
        if let Some(word) = self.seen.get(index / 64) {
            let mask = 1 << (index % 64);
            if word.get() & mask != 0 {
                t.repeated = t.repeated.saturating_add(1);
                t.repeated_bytes = t.repeated_bytes.saturating_add(bytes as u64);
            }
            word.set(word.get() | mask);
        }
        self.totals.set(t);
    }

    pub(super) fn sectors(&self, elapsed_ns: u64) {
        let mut t = self.totals.get();
        t.io = t.io.saturating_add(elapsed_ns);
        self.totals.set(t);
    }

    pub(super) fn published(&self, event: Installed) {
        debug_assert!(matches!(event.rights, 1 | 5));
        #[cfg(feature = "demand-cluster")]
        if event.hardware.is_some() && event.pages > 1 {
            let (batches, pages, maximum) = self.clusters.get();
            self.clusters.set((
                batches.saturating_add(1),
                pages.saturating_add(event.pages),
                maximum.max(event.pages),
            ));
        }
        #[cfg(feature = "demand-reuse")]
        if event.reused {
            let (faults, pages) = self.reuse.get();
            self.reuse
                .set((faults.saturating_add(1), pages.saturating_add(event.pages)));
        }
        let mut t = self.totals.get();
        t.publish = t.publish.saturating_add(event.publish_ns);
        t.fault = t.fault.saturating_add(event.fault_ns);
        t.peak = t.peak.max(event.fault_ns);
        self.totals.set(t);
    }
}

impl LibraryTraffic {
    /// Hardware faults and pages served directly from a verified block,
    /// plus one-page joins requiring a temporary buffer across two blocks.
    /// Does not count initial population or immutable aliases from peers.
    #[cfg(feature = "demand-borrow")]
    pub fn borrowed(&self) -> (u64, u64, u64) {
        self.2.borrowed.get()
    }

    /// Successful faults and leaves mapped from a stopped relative's
    /// immutable image. A fork alone does not count as a reuse fault.
    #[cfg(feature = "demand-reuse")]
    pub fn reuse(&self) -> (u64, u64) {
        self.2.reuse.get()
    }

    /// Number of faults publishing multiple leaves, all pages installed
    /// by these faults and the largest individual batch in pages.
    #[cfg(feature = "demand-cluster")]
    pub fn clusters(&self) -> (u64, u64, u64) {
        self.2.clusters.get()
    }

    /// Verified body blocks, repeats and repeated sector bytes. The five
    /// durations are cumulative device I/O (including the table), body
    /// verification, primary publication, successful hardware fault service
    /// and the longest such service, in microseconds. Fault service includes
    /// its own reads and publication. Do not add those times together.
    pub fn paging(&self) -> [u64; 8] {
        let t = self.2.totals.get();
        [
            t.blocks,
            t.repeated,
            t.repeated_bytes,
            t.io / 1000,
            t.verify / 1000,
            t.publish / 1000,
            t.fault / 1000,
            t.peak / 1000,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn charges_only_issued_blocks_and_aggregates_fractional_durations_before_rounding() {
        let traffic = LibraryTraffic::default();
        let meter = &traffic.2;
        let last = crate::profile::Telegram::volume_len().unwrap() as usize / BLOCK;
        assert!(last < meter.seen.len() * 64);
        for i in [0, 1, 63, 64, 65, last, 0, last] {
            meter.verified(i * BLOCK, BLOCK + 512, 750);
            meter.sectors(1250);
        }
        for fault_ns in [0, 8000, 9000, 5500] {
            meter.published(Installed {
                #[cfg(feature = "demand-block")]
                first_page: 0,
                hardware: (fault_ns != 0).then_some(20),
                rights: 5,
                pages: 1,
                publish_ns: 750,
                fault_ns,
                #[cfg(feature = "demand-reuse")]
                reused: false,
            });
        }
        assert_eq!(
            traffic.paging(),
            [8, 2, 2 * (BLOCK + 512) as u64, 10, 6, 3, 22, 9]
        );
        assert_eq!(LibraryTraffic::default().paging(), [0; 8]);
    }
}
