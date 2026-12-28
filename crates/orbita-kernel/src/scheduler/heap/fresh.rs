//! A/B only. Invalidate every new, non-global leaf in a stopped private
//! root. The caller must have proved that the entire target was vacant.
//! Never use for a permission change, release, fork or root exchange.
use core::fmt::{self, Display};
use core::ops::Range;

pub(crate) const PAGE: u64 = 4096;
pub(crate) const CHUNK: u64 = 512 * PAGE;
const LIMIT: u64 = if cfg!(feature = "parallel-quantum") || !cfg!(feature = "test-sparse-invlpg") {
    0
} else if cfg!(feature = "test-sparse-invlpg4") {
    4
} else {
    16
};

#[derive(Clone, Copy)]
pub(crate) enum Source {
    Image,
    Exec,
    Anonymous,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Invalidate {
    Leaf(u64),
    Root,
}

#[derive(Default, Clone, Copy)]
struct Bin {
    calls: u64,
    pages: u64,
    ns: u64,
}

#[derive(Default, Clone, Copy)]
pub(crate) struct Stats {
    image: u64,
    exec: u64,
    anon: u64,
    cr3: u64,
    invlpg: u64,
    invalid: u64,
    bins: [Bin; 5],
}

impl Stats {
    /// Count only successful publications for the currently installed root.
    /// Bracket invalidation with the same clock in both arms of the test.
    #[inline]
    pub(crate) fn publish(
        &mut self,
        source: Source,
        at: u64,
        len: u64,
        valid: Range<u64>,
        mut clock: impl FnMut() -> u64,
        mut apply: impl FnMut(Invalidate),
    ) {
        let pages = len / PAGE;
        if !(PAGE..=CHUNK).contains(&len)
            || (at | len) & (PAGE - 1) != 0
            || at < valid.start
            || at.checked_add(len).is_none_or(|end| end > valid.end)
        {
            // An inconsistent proof must never skip the original flush.
            apply(Invalidate::Root);
            self.invalid += 1;
            return;
        }
        let bin = match pages {
            1 => 0,
            2..=4 => 1,
            5..=8 => 2,
            9..=16 => 3,
            _ => 4,
        };
        let start = clock();
        if pages <= LIMIT {
            for page in 0..pages {
                apply(Invalidate::Leaf(at + page * PAGE));
            }
        } else {
            apply(Invalidate::Root);
        }
        let ns = clock().saturating_sub(start);
        if pages <= LIMIT {
            self.invlpg += pages;
        } else {
            self.cr3 += 1;
        }
        match source {
            Source::Image => self.image += 1,
            Source::Exec => self.exec += 1,
            Source::Anonymous => self.anon += 1,
        }
        self.bins[bin].calls += 1;
        self.bins[bin].pages += pages;
        self.bins[bin].ns += ns;
    }
}

impl Display for Stats {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "limit={LIMIT} image={} exec={} anon={} cr3={} invlpg={} invalid={} bins=",
            self.image, self.exec, self.anon, self.cr3, self.invlpg, self.invalid,
        )?;
        for (i, bin) in self.bins.iter().enumerate() {
            if i != 0 {
                f.write_str(",")?;
            }
            write!(f, "{}/{}/{}", bin.calls, bin.pages, bin.ns)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Invalidate::{Leaf, Root};

    const BASE: u64 = 80 << 39;
    const END: u64 = 112 << 39;

    #[test]
    fn never_invalidates_neighbors_or_skips_a_leaf() {
        let mut stats = Stats::default();
        for pages in 1..=512 {
            for at in [BASE, BASE + CHUNK - PAGE, END - pages * PAGE] {
                let mut count = 0;
                let mut stamp = 7;
                stats.publish(
                    Source::Image,
                    at,
                    pages * PAGE,
                    BASE..END,
                    || {
                        stamp += 3;
                        stamp
                    },
                    |op| {
                        let expected = if pages <= LIMIT {
                            Leaf(at + count * PAGE)
                        } else {
                            Root
                        };
                        assert_eq!(op, expected);
                        count += 1;
                    },
                );
                assert_eq!(count, if pages <= LIMIT { pages } else { 1 });
            }
        }
        assert_eq!(stats.invalid, 0);
        assert_eq!(stats.image, 3 * 512);
        assert_eq!(stats.cr3, 3 * (512 - LIMIT));
        assert_eq!(stats.invlpg, 3 * LIMIT * (LIMIT + 1) / 2);
        assert_eq!(stats.bins.map(|b| b.calls), [3, 9, 12, 24, 1488]);
        assert_eq!(stats.bins.map(|b| b.ns), [9, 27, 36, 72, 4464]);
    }

    #[test]
    fn unexpected_range_always_requests_one_whole_root_flush() {
        let mut stats = Stats::default();
        for (at, len) in [
            (BASE, 0),
            (BASE + 1, PAGE),
            (BASE, PAGE + 1),
            (BASE - PAGE, PAGE),
            (END - PAGE, PAGE * 2),
            (BASE, CHUNK + PAGE),
            (u64::MAX - PAGE + 1, PAGE),
        ] {
            let mut count = 0;
            stats.publish(
                Source::Exec,
                at,
                len,
                BASE..END,
                || panic!(),
                |op| {
                    assert_eq!(op, Root);
                    count += 1;
                },
            );
            assert_eq!(count, 1);
        }
        assert_eq!(stats.invalid, 7);
        assert_eq!(stats.exec + stats.invlpg + stats.cr3, 0);
    }

    #[test]
    fn independent_snapshots_count_only_completed_work() {
        let mut stats = Stats::default();
        let mut clock = (0..).step_by(100);
        for (source, pages) in [
            (Source::Image, 1),
            (Source::Exec, 4),
            (Source::Anonymous, 16),
        ] {
            stats.publish(
                source,
                BASE,
                pages * PAGE,
                BASE..END,
                || clock.next().unwrap(),
                |_| {},
            );
        }
        let first = stats;
        stats.publish(Source::Image, BASE, CHUNK, BASE..END, || 0, |_| {});
        assert_eq!(first.image, 1);
        assert_eq!(stats.image, 2);
        let text = format!("{first}");
        let (cr3, invlpg) = match LIMIT {
            0 => (3, 0),
            4 => (1, 5),
            16 => (0, 21),
            _ => panic!("unexpected threshold"),
        };
        assert_eq!(
            text,
            format!(
                "limit={LIMIT} image=1 exec=1 anon=1 cr3={cr3} invlpg={invlpg} invalid=0 bins=1/1/100,1/4/100,0/0/0,1/16/100,0/0/0"
            )
        );
    }
}
