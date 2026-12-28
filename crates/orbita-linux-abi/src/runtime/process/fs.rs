//! CLONE_FS shares the working directory and umask. Only one process of
//! the family runs at a time. Publish successful changes to every parked
//! peer now, including blocked parents. Reads and context switches stay
//! allocation-free. A directory rename already reroots all parked paths.
use super::{FS, Family, Machine};
#[cfg(not(feature = "tools"))]
use crate::prelude::*;

impl Family {
    // A monotonic child ID names the group. It is never looked up as a
    // process and remains unambiguous after the original peers exit.
    pub(super) fn fork_fs(&mut self, flags: u64, child: u32) -> Option<u32> {
        if flags & FS == 0 {
            return None;
        }
        Some(*self.active.fs_group.get_or_insert(child))
    }

    pub(in crate::runtime) fn set_umask(&mut self, mask: u64) -> u64 {
        let mask = mask & 0o777;
        let old = core::mem::replace(&mut self.active.umask, mask);
        if old != mask
            && let Some(group) = self.active.fs_group
        {
            for peer in &mut self.queue {
                if peer.identity.fs_group == Some(group) {
                    peer.identity.umask = mask;
                }
            }
        }
        old
    }
}

impl Machine<'_> {
    // The caller has resolved the directory and checked search permission.
    pub(in crate::runtime) fn commit_cwd(&mut self, path: String) {
        if let Some(group) = self.family.active.fs_group {
            for peer in &mut self.family.queue {
                if peer.identity.fs_group == Some(group) {
                    peer.cwd.clone_from(&path);
                }
            }
        }
        self.cwd = path;
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod vfork;
