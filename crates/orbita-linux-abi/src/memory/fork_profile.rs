//! Classify the first operation on each successfully inherited range.
//! The existing launch-profile walk supplies the completed child layout.
//! No addresses, filenames, descriptors or guest strings survive the walk.
use super::{Area, PAGE};
use core::fmt;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct Layout {
    reserved: u64,
    zero: u64,
    direct: u64,
    cow_request: u64,
    copy_lendable: u64,
    copy_then_alias: u64,
    copy_other_rw: u64,
    copy_other: u64,
}

impl Layout {
    pub(super) fn include(&mut self, area: &Area) {
        // Mirror Memory::fork_chunk. The policy selects requests, the
        // kernel's per-root counters confirm actual COW publications.
        // A non-desktop root can fall back to a private copy.
        let pages = (area.hi - area.lo) / PAGE;
        let field = if !area.backed {
            &mut self.reserved
        } else if area.wipe_on_fork {
            &mut self.zero
        } else if area.private_fork() {
            &mut self.cow_request
        } else if area.direct_fork() {
            &mut self.direct
        } else if area.shared.is_some() || area.immutable {
            &mut self.copy_then_alias
        } else if area.can_lend() {
            &mut self.copy_lendable
        } else if matches!(area.prot, 2 | 3) {
            &mut self.copy_other_rw
        } else {
            &mut self.copy_other
        };
        *field = field.saturating_add(pages);
    }
}

impl fmt::Display for Layout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "reserved={} zero={} direct={} cow_request={} copy_lendable={} copy_then_alias={} copy_other_rw={} copy_other={}",
            self.reserved, self.zero, self.direct, self.cow_request,
            self.copy_lendable, self.copy_then_alias, self.copy_other_rw, self.copy_other,
        )
    }
}
