//! Numeric accounting for one immutable desktop primary. Forked mappings
//! share its exact identity through Rc<Member>. No addresses, application
//! bytes, CPU flags, or references to a volume leave the observer.
use core::{cell::Cell, fmt};

const PAGE: u64 = 4096;
#[derive(Clone, Copy, Default)]
struct Class {
    reads: u64,
    bytes: u64,
    max: u64,
    pages: u64,
}

/// True requested bytes are distinct from published pages on ENOMEM.
#[derive(Clone, Copy, Default)]
pub struct GroupReport {
    rx: Class,
    ro: Class,
    #[cfg(feature = "source-r128-profile")]
    wide: u64,
    fault_ns: u64,
    publish_ns: u64,
}

#[cfg(feature = "source-r128-profile")]
impl GroupReport {
    /// Logical 128 KiB R reads, including an ENOMEM single-page publication.
    pub fn wide_reads(&self) -> u64 { self.wide }
}

#[derive(Clone, Copy, Default)]
struct Active {
    report: GroupReport,
    pending: u64,
}

#[derive(Default)]
pub(crate) struct GroupProbe(Cell<Option<Active>>);

impl GroupProbe {
    pub(crate) fn begin(&self) {
        self.0.set(Some(Active::default()));
    }

    pub(crate) fn read(&self, rights: Option<u32>, len: usize, pages: u64) {
        let Some(mut a) = self.0.take() else { return };
        let n = len as u64;
        let wide = cfg!(feature = "source-r128") && rights == Some(1) && n == 32 * PAGE;
        if a.pending != 0
            || !n.is_multiple_of(PAGE)
            || (!wide && !(PAGE..=16 * PAGE).contains(&n))
            || (pages != 1 && pages != n / PAGE)
        {
            return;
        }
        let row = match rights {
            Some(5) => &mut a.report.rx,
            Some(1) => &mut a.report.ro,
            _ => return,
        };
        let (Some(reads), Some(bytes), Some(published)) = (
            row.reads.checked_add(1),
            row.bytes.checked_add(n),
            row.pages.checked_add(pages),
        ) else {
            return;
        };
        *row = Class {
            reads,
            bytes,
            max: row.max.max(n),
            pages: published,
        };
        #[cfg(feature = "source-r128-profile")]
        if wide {
            let Some(total) = a.report.wide.checked_add(1) else { return };
            a.report.wide = total;
        }
        a.pending = pages;
        self.0.set(Some(a));
    }

    pub(crate) fn committed(&self, pages: u64, fault_ns: u64, publish_ns: u64) {
        let Some(mut a) = self.0.take() else { return };
        if a.pending == 0 || a.pending != pages || publish_ns > fault_ns {
            return;
        }
        let (Some(total), Some(published)) = (
            a.report.fault_ns.checked_add(fault_ns),
            a.report.publish_ns.checked_add(publish_ns),
        ) else {
            return;
        };
        a.report.fault_ns = total;
        a.report.publish_ns = published;
        a.pending = 0;
        self.0.set(Some(a));
    }

    pub(crate) fn finish(&self) -> Option<GroupReport> {
        let a = self.0.take()?;
        (a.pending == 0).then_some(a.report)
    }
}

impl fmt::Display for GroupReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let limit = if cfg!(feature = "source-rx32") {
            8 * PAGE
        } else {
            16 * PAGE
        };
        write!(f, "rx_limit={limit}")?;
        for (kind, c) in [("rx", self.rx), ("r", self.ro)] {
            write!(
                f,
                " {kind}_reads={} {kind}_bytes={} {kind}_max={} {kind}_pages={}",
                c.reads, c.bytes, c.max, c.pages
            )?;
        }
        write!(
            f,
            " fault_ns={} publish_ns={}",
            self.fault_ns, self.publish_ns
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actual_read_precedes_single_page_fallback_and_no_old_report_survives() {
        let p = GroupProbe::default();
        p.read(Some(5), 32768, 8);
        assert!(p.finish().is_none());
        p.begin();
        p.read(Some(5), 32768, 1);
        p.committed(1, 60, 3);
        p.read(Some(1), 65536, 16);
        p.committed(16, 80, 20);
        let v = p.finish().unwrap();
        assert_eq!(
            (v.rx.reads, v.rx.max, v.rx.bytes, v.rx.pages),
            (1, 32768, 32768, 1)
        );
        assert_eq!(
            (v.ro.reads, v.ro.max, v.ro.bytes, v.ro.pages),
            (1, 65536, 65536, 16)
        );
        assert_eq!((v.fault_ns, v.publish_ns), (140, 23));
        assert!(p.finish().is_none());
    }

    #[cfg(feature = "source-r128-profile")]
    #[test]
    fn only_enabled_exact_ro_pairs_count_and_they_count_even_on_one_leaf_retry() {
        for (rights, length, pages) in [(5, 32, 32), (1, 17, 17), (1, 32, 16), (1, 32, 1), (1, 32, 32)] {
            let p = GroupProbe::default();
            p.begin();
            p.read(Some(rights), length * PAGE as usize, pages);
            p.committed(pages, 7, 3);
            if cfg!(feature = "source-r128") && rights == 1 && length == 32 && pages != 16 {
                let r = p.finish().unwrap();
                assert_eq!((r.ro.bytes, r.ro.pages, r.wide_reads()), (131072, pages, 1));
            } else {
                assert!(p.finish().is_none());
            }
        }
    }

    #[test]
    fn incomplete_impossible_and_overflowing_counts_are_dropped() {
        for which in 0..11 {
            let p = GroupProbe::default();
            p.begin();
            match which {
                0 => p.read(Some(5), 4096, 1),
                1 => p.committed(1, 10, 1),
                2 => {
                    p.read(Some(5), 8192, 2);
                    p.committed(1, 5, 1);
                }
                3 => {
                    p.read(Some(1), 4096, 1);
                    p.committed(1, 3, 4);
                }
                4 => {
                    p.read(Some(1), 4096, 1);
                    p.read(Some(1), 4096, 1);
                }
                5 => p.read(None, 4096, 1),
                6 => p.read(Some(3), 4096, 1),
                7 => p.read(Some(5), 65537, 1),
                8 => p.read(Some(5), 12288, 2),
                9 => p.read(Some(5), 4095, 1),
                _ => {
                    p.read(Some(5), 4096, 1);
                    p.committed(1, u64::MAX, 0);
                    p.read(Some(1), 4096, 1);
                    p.committed(1, 1, 0);
                }
            }
            assert!(p.finish().is_none());
        }
    }
}
