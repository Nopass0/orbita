//! CLONE_FS shares the working directory and umask. Only one process of
//! the family runs at a time. Publish successful changes to every parked
//! peer now, including blocked parents. Reads and context switches stay
//! allocation-free. A directory rename already reroots all parked paths.
use super::{FS, Family, Machine, Scope};
use alloc::rc::Rc;
#[cfg(not(feature = "tools"))]
use crate::prelude::*;

impl Family {
    pub(in crate::runtime) fn root_owner(&self) -> Option<u64> {
        self.active.fd_root
    }

    // A child may only reduce visibility in a private PID and user
    // namespace shared with its direct parent. Never detach a single
    // member or let another address-space peer keep a broader view.
    fn can_narrow(&self, group: u32) -> bool {
        if self.root_owner().is_some()
            || self.scope() == Scope::ROOT
            || self.local_pid() == 1
            || self.userns().initial()
            || self.userns().mapped(false).is_none()
            || self.userns().mapped(true).is_none()
        {
            return false;
        }
        let mut parent = false;
        for b in &self.queue {
            if b.identity.fs_group != Some(group) {
                if Rc::ptr_eq(&b.identity.space, &self.active.space) {
                    return false;
                }
                continue;
            }
            if b.identity.scope != self.scope()
                || b.identity.userns.inode() != self.userns().inode()
                || b.identity.fd_root.is_some()
                || b.tasks.siblings().len() != 1
                || Rc::strong_count(&b.identity.space) > 1 && self.queue.iter().any(|other| {
                    other.identity.fs_group != Some(group)
                        && Rc::ptr_eq(&other.identity.space, &b.identity.space)
                })
            {
                return false;
            }
            parent |= b.identity.pid == self.parent();
        }
        parent
    }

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
    pub(in crate::runtime) fn narrow_root(&mut self) -> super::Result<u64> {
        let group = self.family.active.fs_group.ok_or(1)?;
        if self.tasks.has_siblings() || !self.family.can_narrow(group) {
            return Err(1);
        }
        // All peers are stopped. Complete every check first. The owner
        // ID remains unique even after its descriptor table is gone.
        let owner = self.family.pid();
        self.family.active.fd_root = Some(owner);
        for b in &mut self.family.queue {
            if b.identity.fs_group == Some(group) {
                b.identity.fd_root = Some(owner);
            }
        }
        self.commit_cwd("/".into());
        Ok(0)
    }

    // The caller has resolved the directory and checked search permission.
    pub(in crate::runtime) fn commit_cwd(&mut self, path: String) {
        // The pinned virtual tree contains only its root directory.
        let path = if self.family.root_owner().is_some() { "/".into() } else { path };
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
