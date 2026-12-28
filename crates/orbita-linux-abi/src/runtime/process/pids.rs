//! A private PID namespace and at most one additional child level.
//! The allocator is
//! monotonic across the invocation. A local ID is therefore a stable offset,
//! possibly with gaps. An offset alone never establishes visibility.
//!
//! Thread IDs stored by Tasks are local already, including the futex owner
//! and clear_child_tid words. Process ownership, parked address spaces,
//! wait targets, map writers, locks and pidfds always use global IDs.
use super::{Family, NEWUSER, SIGCHLD};
#[cfg(not(feature = "tools"))]
use crate::prelude::*;

pub(in crate::runtime) const PID: &str = "/proc/self/ns/pid";
pub(super) const NEWPID: u64 = 0x2000_0000;

pub(in crate::runtime) fn namespace_clone(flags: u64) -> bool {
    flags == NEWUSER | SIGCHLD || flags == NEWUSER | NEWPID | SIGCHLD
        || flags == NEWPID | SIGCHLD
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::runtime) struct Scope {
    init: u32,
    parent: u32,
}

// Keep the sender's namespace even if a queued datagram or a listening
// socket outlives the sender. No task lookup or PID reuse can change it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::runtime) struct Actor {
    raw: u32,
    scope: Scope,
}

impl From<u32> for Actor {
    fn from(raw: u32) -> Self {
        Self { raw, scope: Scope::ROOT }
    }
}

impl Actor {
    pub(super) fn id(self) -> u64 {
        self.raw.into()
    }
}

impl Scope {
    pub(in crate::runtime) const ROOT: Self = Self { init: 1, parent: 0 };

    pub(super) fn child(self, init: u32) -> Self {
        Self { init, parent: self.init }
    }

    pub(in crate::runtime) fn first_level(self) -> bool {
        self.parent == Self::ROOT.init
    }

    pub(super) fn actor(self, id: u64) -> Actor {
        Actor { raw: id as u32, scope: self }
    }

    pub(super) fn init(self) -> u64 {
        self.init.into()
    }

    pub(in crate::runtime) fn inode(self) -> u64 {
        (1 << 41) | self.init()
    }

    pub(in crate::runtime) fn target(self) -> String {
        format!("pid:[{}]", self.inode())
    }

    pub(super) fn sees(self, other: Self) -> bool {
        self == Self::ROOT || self == other || self.init == other.parent
    }

    pub(in crate::runtime) fn visible(self, actor: Actor) -> u64 {
        if self.sees(actor.scope) { self.local(actor.id()) } else { 0 }
    }

    // For an already selected member. Zero is reserved for an invisible
    // parent, e.g. the creator of the namespace's init.
    pub(in crate::runtime) fn local(self, id: u64) -> u64 {
        id.saturating_sub(self.init() - 1)
    }

    // A candidate only. Each caller must also verify membership or
    // ownership, e.g. the parent check performed for every wait target.
    pub(super) fn candidate(self, local: u64) -> u64 {
        if local == 0 || local > i32::MAX as u64 {
            return 0;
        }
        local + self.init() - 1
    }
}

impl Family {
    pub(in crate::runtime) fn scope(&self) -> Scope {
        self.active.scope
    }

    pub(in crate::runtime) fn actor(&self) -> Actor {
        Actor { raw: self.pid() as u32, scope: self.scope() }
    }

    pub(in crate::runtime) fn local_pid(&self) -> u64 {
        self.scope().local(self.pid())
    }

    pub(in crate::runtime) fn local_parent(&self) -> u64 {
        self.scope().local(self.parent())
    }

    pub(in crate::runtime) fn lock_owner(&self, raw: u64) -> u64 {
        if self.scope() == Scope::ROOT || self.queue.iter().any(|b| {
            b.identity.pid == raw && self.scope().sees(b.identity.scope)
        }) {
            self.scope().local(raw)
        } else {
            0
        }
    }

    // All new namespaces are private forks. The complete vfork peer set
    // of a reaped member is in the same namespace. Drop parked images
    // before selecting another process, never resume a survivor of init.
    pub(super) fn retire_namespace(&mut self) {
        let scope = self.scope();
        if scope == Scope::ROOT || self.pid() != scope.init() {
            return;
        }
        self.zombies.retain(|pid, child| {
            if child.parent == scope.init() || self.queue.iter().any(|b| {
                b.identity.pid == child.parent && scope.sees(b.identity.scope)
            }) {
                if let Some(handle) = self.pidfds.remove(pid) {
                    handle.reaped();
                }
                return false;
            }
            true
        });
        self.queue.retain(|b| {
            if !scope.sees(b.identity.scope) {
                return true;
            }
            let id = b.identity.pid;
            for desc in b.fds.values() {
                desc.release_pid(id);
            }
            if let Some(handle) = self.pidfds.remove(&id) {
                handle.reaped();
            }
            false
        });
    }
}

#[cfg(test)]
mod tests;
