//! A capability in a private user namespace belongs to that namespace.
//! Only creation of a further private PID namespace consults it. Host
//! devices, files, networking, scheduling, mounts and policy checks have
//! no route from this credential to a privileged operation.
use super::{EMPTY, sets::Sets};
use crate::runtime::{
    process::{Family, pids::Scope},
    userns::Namespace,
};

const SYS_ADMIN: u64 = 1 << 21;

// The two identities are monotonic within an invocation. Neither can
// be chosen by a task, reused or reconstructed from its local UID/PID.
#[derive(Clone, Copy, Default)]
pub(in crate::runtime) struct Private {
    user_namespace: u64,
    pid_namespace: u64,
    pending: bool,
    effective: bool,
}

impl Private {
    pub(in crate::runtime) fn new(ns: &Namespace, scope: Scope) -> Self {
        Self {
            user_namespace: ns.inode(),
            pid_namespace: scope.inode(),
            pending: true,
            effective: true,
        }
    }

    // Pending authority cannot leave the creating task. Recheck
    // exclusivity on the successful write completing both immutable maps.
    pub(in crate::runtime) fn inherited(self) -> Self {
        if self.pending { Self::default() } else { self }
    }

    pub(in crate::runtime) fn after_mapping(&mut self, family: &Family, blocked: bool) {
        let ns = family.userns();
        if !self.pending || ns.mapped(false).is_none() || ns.mapped(true).is_none() {
            return;
        }
        if blocked || !family.exclusive_pid_owner() || ns.inode() != self.user_namespace {
            *self = Self::default();
        } else {
            self.pending = false;
        }
    }

    pub(in crate::runtime) fn grants(self, family: &Family) -> Sets {
        let ns = family.userns();
        if self.pending
            || self.user_namespace == 0
            || self.user_namespace != ns.inode()
            || self.pid_namespace != family.scope().inode()
            || !family.scope().first_level()
            || ns.initial()
            || ns.mapped(false).is_none()
            || ns.mapped(true).is_none()
        {
            return EMPTY;
        }
        Sets {
            effective: if self.effective { SYS_ADMIN } else { 0 },
            permitted: SYS_ADMIN,
            ..EMPTY
        }
    }

    pub(in crate::runtime) fn can_create_pid(self, family: &Family) -> bool {
        self.grants(family).effective & SYS_ADMIN != 0
    }

    // Only the low effective and permitted words may be nonzero. The
    // high words and both inheritable words fail closed. Commit after all
    // checks, so a failed request can neither drop nor add a right.
    pub(super) fn restrict(&mut self, family: &Family, data: &[u8]) -> bool {
        if data[8..].iter().any(|&b| b != 0) {
            return false;
        }
        let effective = u64::from(u32::from_le_bytes([data[0], data[1], data[2], data[3]]));
        let permitted = u64::from(u32::from_le_bytes([data[4], data[5], data[6], data[7]]));
        if effective & !permitted != 0 || permitted & !self.grants(family).permitted != 0 {
            return false;
        }
        if permitted == 0 {
            // Dropping before the maps are written also discards the
            // pending credential. A later map cannot resurrect it.
            *self = Self::default();
        } else {
            self.effective = effective != 0;
        }
        true
    }
}
