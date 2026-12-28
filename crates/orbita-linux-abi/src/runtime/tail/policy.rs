//! Aggregate only completed operations. A seccomp denial never reaches this
//! path. No register, address, byte count or descriptor escapes the call.
use super::activity::Domain;
use crate::memory::{Result, policy::{Access, Source}};
use crate::runtime::Machine;
use core::fmt;

#[derive(Debug)]
enum Denied {
    Map,
    Protect(Source, Access),
}

#[derive(Debug)]
enum Requested {
    Wx,
    Rwx,
}

#[derive(Default)]
pub(in crate::runtime) struct Policy {
    first: Option<(Denied, Requested, Domain)>,
    rw_rx: u32,
    rx_rw: u32,
    map_wx: u32,
    map_rwx: u32,
    protect_wx: u32,
    protect_rwx: u32,
    memfd_exec: u32,
    memfd_overlap: u32,
    anon_name: u32,
    version: u32,
    errata: u32,
    create: u32,
    other: u32,
    add: u32,
    restrict: u32,
}

impl Policy {
    pub(in crate::runtime) fn report(&self) -> Option<&Self> {
        (self.first.is_some()
            || self.rw_rx | self.rx_rw | self.memfd_exec | self.anon_name | self.version
                | self.errata | self.create | self.other | self.add | self.restrict != 0)
            .then_some(self)
    }
}

impl fmt::Display for Policy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "rw_rx={} rx_rw={} map_wx={} map_rwx={} protect_wx={} protect_rwx={} first_wx=",
            self.rw_rx, self.rx_rw, self.map_wx, self.map_rwx, self.protect_wx, self.protect_rwx)?;
        match &self.first {
            None => f.write_str("none")?,
            Some((Denied::Map, req, domain)) => write!(f, "Map/{req:?}/{domain:?}")?,
            Some((Denied::Protect(src, old), req, domain)) => {
                write!(f, "Protect/{req:?}/{domain:?}/{src:?}/{old:?}")?;
            }
        }
        write!(f, " memfd_exec={} memfd_overlap={} anon_name={} landlock_version={} errata={} create={} other={} add={} restrict={}",
            self.memfd_exec, self.memfd_overlap, self.anon_name, self.version, self.errata,
            self.create, self.other, self.add, self.restrict)
    }
}

impl Machine<'_> {
    fn memfd_alias_request(&self, fd: i32, offset: u64, len: u64) -> bool {
        let Some(end) = crate::memory::up(len).and_then(|n| offset.checked_add(n)) else {
            return false;
        };
        let Some(desc) = self.fds.get(&fd) else { return false };
        let Some(inode) = self.locks.known_inode(&desc.current_path()) else { return false };
        self.vm.shared_writer_overlap(inode, offset, end)
            || self.family.parked_memory().any(|vm| vm.shared_writer_overlap(inode, offset, end))
    }

    pub(in crate::runtime) fn record_policy(
        &mut self,
        nr: u64,
        [a, b, c, flags, fd, offset]: [u64; 6],
        prior: Option<(Source, Access)>,
        result: Result<u64>,
    ) {
        let p = &mut self.tail.policy;
        // Linux takes an unsigned int for the Landlock flags. In particular
        // a null attribute, zero length and VERSION is a query, not a request
        // to install restrictions. All unavailable operations remain ENOSYS.
        let counter = match (nr, result) {
            (444, Err(38)) => match (a, b, c as u32) {
                (0, 0, 1) => &mut p.version,
                (0, 0, 2) => &mut p.errata,
                (1.., 8.., 0) => &mut p.create,
                _ => &mut p.other,
            },
            (445, Err(38)) => &mut p.add,
            (446, Err(38)) => &mut p.restrict,
            (157, Err(22)) if a as u32 == 0x5356_4d41 && b == 0 => &mut p.anon_name,
            (10, Ok(0)) => match (prior, c) {
                (Some((_, Access::Rw)), 5) => &mut p.rw_rx,
                (Some((_, Access::Rx)), 3) => &mut p.rx_rw,
                _ => return,
            },
            (9 | 10, Err(13)) if matches!(c, 6 | 7) => {
                if p.first.is_none() {
                    let site = match (nr, prior) {
                        (9, _) => Denied::Map,
                        (10, Some((kind, rights))) => Denied::Protect(kind, rights),
                        _ => return,
                    };
                    p.first = Some((
                        site,
                        if c == 6 { Requested::Wx } else { Requested::Rwx },
                        Domain::new(self.family.scope(), self.family.local_pid() == 1),
                    ));
                }
                match (nr, c) {
                    (9, 6) => &mut p.map_wx,
                    (9, _) => &mut p.map_rwx,
                    (10, 6) => &mut p.protect_wx,
                    _ => &mut p.protect_rwx,
                }
            }
            (9, Err(1)) if flags & 32 == 0 && c & 4 != 0 => {
                if self.is_memfd(fd as i32) {
                    // Count a denied request for an additional shared X
                    // view only when a writer covers the same file pages.
                    // MAP_FIXED can replace a view instead of adding one.
                    let overlap = matches!(flags & 3, 1 | 3)
                        && flags & 0x10 == 0
                        && self.memfd_alias_request(fd as i32, offset, b);
                    let p = &mut self.tail.policy;
                    p.memfd_exec = p.memfd_exec.saturating_add(1);
                    if overlap {
                        p.memfd_overlap = p.memfd_overlap.saturating_add(1);
                    }
                }
                return;
            }
            _ => return,
        };
        *counter = counter.saturating_add(1);
    }
}

#[cfg(test)]
mod tests;
