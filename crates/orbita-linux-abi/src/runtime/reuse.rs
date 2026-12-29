//! First-frame totals of actual 4 KiB publications. A clustered miss may
//! resolve several pages or fall back to just the required page. These
//! are neither device operations nor a count of distinct physical frames.
use core::fmt;

#[derive(Default)]
struct Counts {
    exec: u64,
    rx: u64,
    ro: u64,
    rx_shared: u64,
    ro_shared: u64,
}

#[derive(Default)]
pub(super) struct Report {
    root: Counts,
    child: Counts,
}

impl Report {
    fn group(&mut self, pid: u64) -> &mut Counts {
        // This is the family-wide ID, never a namespace-local init PID.
        if pid == 1 {
            &mut self.root
        } else {
            &mut self.child
        }
    }

    pub(super) fn executed(&mut self, pid: u64) {
        let group = self.group(pid);
        group.exec = group.exec.saturating_add(1);
    }

    pub(super) fn published(&mut self, pid: u64, rights: u32, pages: u64, shared: bool) {
        let group = self.group(pid);
        let counter = match (rights, shared) {
            (5, false) => &mut group.rx,
            (1, false) => &mut group.ro,
            (5, true) => &mut group.rx_shared,
            (1, true) => &mut group.ro_shared,
            _ => return,
        };
        *counter = counter.saturating_add(pages);
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (a, b) = (&self.root, &self.child);
        write!(
            f,
            "root_exec={} child_exec={} root_rx={} root_ro={} child_rx={} child_ro={} \
            root_rx_shared={} root_ro_shared={} child_rx_shared={} child_ro_shared={}",
            a.exec,
            b.exec,
            a.rx,
            a.ro,
            b.rx,
            b.ro,
            a.rx_shared,
            a.ro_shared,
            b.rx_shared,
            b.ro_shared
        )
    }
}
