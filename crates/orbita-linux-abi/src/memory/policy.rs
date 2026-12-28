//! Metadata only. Ranges are classified before mprotect, without reading,
//! materializing or splitting any pages, including inaccessible reservations.
use super::{Area, Memory, extent};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    Unmapped,
    Anonymous,
    Private,
    Shared,
    NoExec,
    Mixed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Access {
    Unknown,
    None,
    R,
    W,
    Rw,
    X,
    Rx,
    Mixed,
}

impl Area {
    fn policy(&self) -> (Source, Access) {
        let kind = if self.noexec {
            Source::NoExec
        } else if self.shared.is_some() {
            Source::Shared
        } else if self.anonymous {
            Source::Anonymous
        } else {
            Source::Private
        };
        let access = match self.prot {
            0 => Access::None,
            1 => Access::R,
            2 => Access::W,
            3 => Access::Rw,
            4 => Access::X,
            5 => Access::Rx,
            _ => Access::Unknown,
        };
        (kind, access)
    }
}

impl Memory {
    pub(crate) fn policy_range(&self, at: u64, len: u64) -> (Source, Access) {
        const UNMAPPED: (Source, Access) = (Source::Unmapped, Access::Unknown);
        let Ok(end) = extent(at, len) else { return UNMAPPED };
        let mut ranges = self.areas[self.first(at)..].iter();
        let Some(first) = ranges.next().filter(|a| a.lo <= at) else { return UNMAPPED };
        let (mut source, mut access) = first.policy();
        let mut cursor = first.hi;
        while cursor < end {
            let Some(area) = ranges.next().filter(|a| a.lo == cursor) else { return UNMAPPED };
            let (kind, rights) = area.policy();
            if source != kind {
                source = Source::Mixed;
            }
            if access != rights {
                access = Access::Mixed;
            }
            cursor = area.hi;
        }
        (source, access)
    }
}
