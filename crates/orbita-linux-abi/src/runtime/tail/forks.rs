//! Fixed, saturating process-launch observations after the primary opens
//! app.asar. These distinguish IPC setup, process creation and image changes.
//! Never acquire new guest references, look up paths or infer application intent.
use core::fmt;

#[derive(Default)]
pub(in crate::runtime) struct Forks {
    pairs: u8,
    credentials: u8,
    children: u8,
    after_info: u8,
    vfork: u8,
    descendants: u8,
    accepted: u8,
    rejected: u8,
    exits: u8,
    accepted_roles: u8,
    rejected_roles: u8,
    owner_failure: Failure,
    setup_failure: Failure,
    exec_errno: u8,
    leader_children: u8,
    leader_after_info: u8,
    leader_threads_after_info: u8,
    leader_ipc: u8,
    signals: u8,
    other_setup: Failure,
    other_accepted: u8,
    other_rejected: u8,
    self_accepted: u8,
    self_rejected: u8,
    other_errno: u8,
    pending: Option<Caller>,
    tag: u8,
}

enum Caller {
    Leader,
    Worker,
    Preparing,
    AfterSelfLink,
    Other,
}

#[derive(Default)]
struct Failure {
    number: u16,
    errno: u8,
}

impl Failure {
    fn first(&mut self, number: u64, errno: u8) {
        if self.errno == 0 {
            self.number = number.min(512) as u16;
            self.errno = errno;
        }
    }
}

fn increment(value: &mut u8) {
    *value = value.saturating_add(1);
}

impl Forks {
    // Capture the caller before a successful exec replaces its image.
    // New descendants and attempts by an existing image stay separate.
    pub(in crate::runtime) fn begin(
        &mut self, number: u64, primary: bool, leader: bool, preparing: bool, self_link: bool,
    ) {
        self.pending = if primary && (matches!(number, 53 | 54 | 56..=58 | 435) || leader && number == 41) {
            Some(if leader { Caller::Leader } else { Caller::Worker })
        } else if preparing {
            Some(Caller::Preparing)
        } else if !primary && matches!(number, 59 | 322) {
            Some(if self_link { Caller::AfterSelfLink } else { Caller::Other })
        } else {
            None
        };
        self.tag = 0;
    }

    // clone3 already copied and decoded the flags. A bad copy or a short
    // argument block cannot be classified as a process or thread request.
    pub(in crate::runtime) fn clone3(&mut self, flags: u64) {
        if self.pending.is_some() && flags & 0x10000 == 0 {
            self.tag = if flags & 0x4000 != 0 { 2 } else { 1 };
        }
    }

    pub(in crate::runtime) fn target(&mut self, role: u8) {
        if self.pending.is_some() {
            self.tag = role;
        }
    }

    pub(in crate::runtime) fn complete(
        &mut self,
        number: u64,
        args: &[u64; 6],
        error: Option<i32>,
        info: bool,
    ) {
        let Some(caller) = self.pending.take() else { return };
        let tag = core::mem::take(&mut self.tag);
        let errno = error.map_or(0, |e| u8::try_from(e).unwrap_or(255));
        let process = match number {
            56 => args[0] & 0x10000 == 0,
            57 | 58 => true,
            435 => tag != 0,
            _ => false,
        };
        if matches!(caller, Caller::Other | Caller::AfterSelfLink) {
            let after_self_link = matches!(caller, Caller::AfterSelfLink);
            if errno == 0 {
                self.other_accepted |= 1 << tag;
                if after_self_link {
                    self.self_accepted |= 1 << tag;
                }
            } else {
                self.other_rejected |= 1 << tag;
                if after_self_link {
                    self.self_rejected |= 1 << tag;
                }
                if self.other_errno == 0 {
                    self.other_errno = errno;
                }
            }
        } else if matches!(caller, Caller::Leader | Caller::Worker) {
            let leader = matches!(caller, Caller::Leader);
            if leader && info && errno == 0 && !process && matches!(number, 56 | 435) {
                increment(&mut self.leader_threads_after_info);
            }
            let pair = number == 53 && args[0] == 1 && args[1] & 15 == 5;
            let credentials = number == 54 && args[1] == 1 && args[2] == 16;
            if leader && info {
                // One bit per outcome in the same primary thread as the
                // reference. No descriptor, peer, address or option value.
                self.leader_ipc |= match (number, args[0], args[2], errno) {
                    (41, 16, 0, 0) => 2,
                    (41, 16, 0, 97) => 4,
                    (41, 16, 0, _) => 8,
                    (41, 16, _, _) => 1,
                    _ if pair => if errno == 0 { 16 } else { 32 },
                    _ if credentials => if errno == 0 { 64 } else { 128 },
                    _ => 0,
                };
            }
            if !(pair || credentials || process) {
                return;
            }
            if errno != 0 {
                self.owner_failure.first(number, errno);
            } else if pair {
                increment(&mut self.pairs);
            } else if credentials {
                increment(&mut self.credentials);
            } else {
                increment(&mut self.children);
                if leader {
                    increment(&mut self.leader_children);
                    if info {
                        increment(&mut self.leader_after_info);
                    }
                }
                if info {
                    increment(&mut self.after_info);
                }
                if number == 58 || number == 56 && args[0] & 0x4000 != 0 || number == 435 && tag == 2 {
                    increment(&mut self.vfork);
                }
            }
        } else if matches!(number, 59 | 322) {
            // Tag zero covers failures before classifying the request,
            // including an unreadable path. Never reuse an earlier role.
            if errno == 0 {
                increment(&mut self.accepted);
                self.accepted_roles |= 1 << tag;
            } else {
                increment(&mut self.rejected);
                self.rejected_roles |= 1 << tag;
                if self.exec_errno == 0 {
                    self.exec_errno = errno;
                }
            }
        } else if errno != 0 {
            self.setup_failure.first(number, errno);
            if number == 13 && errno == 22 {
                let reason = match args[0] {
                    _ if args[3] != 8 => 4,
                    9 if args[1] != 0 => 1,
                    19 if args[1] != 0 => 2,
                    value if value as u32 as u64 != value && (1..=64).contains(&(value as u32)) => 8,
                    _ => 16,
                };
                self.signals |= reason;
                if reason <= 2 {
                    return;
                }
            }
            self.other_setup.first(number, errno);
        } else if process {
            increment(&mut self.descendants);
        } else if number == 231 {
            increment(&mut self.exits);
        }
    }

    pub(in crate::runtime) fn write(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, " forks={}/{}/{}/{}/{}/{}/{}/{}/{}/{}/{}/{}/{}/{}/{}/{}",
            self.pairs, self.credentials, self.children, self.after_info, self.vfork,
            self.descendants, self.accepted, self.rejected, self.exits,
            self.accepted_roles, self.rejected_roles, self.owner_failure.number,
            self.owner_failure.errno, self.setup_failure.number, self.setup_failure.errno,
            self.exec_errno)?;
        write!(f, "/{}/{}/{}/{}/{}/{}/{}/{}/{}/{}/{}",
            self.leader_children, self.leader_after_info, self.leader_threads_after_info,
            self.signals, self.other_setup.number, self.other_setup.errno,
            self.other_accepted, self.other_rejected, self.self_accepted,
            self.self_rejected, self.other_errno)?;
        write!(f, "/{}", self.leader_ipc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_leader_calls_after_build_information_can_mark_the_ipc_outcomes() {
        let mut sample = Forks::default();
        let route = [16, 0x80003, 0, 0, 0, 0];
        for (primary, leader, info) in [(false, true, true), (true, false, true), (true, true, false)] {
            sample.begin(41, primary, leader, false, false);
            sample.complete(41, &route, Some(97), info);
        }
        for (number, args) in [
            (41, [2, 3, 0, 0, 0, 0]),
            (53, [1, 1, 0, 0, 0, 0]),
            (54, [0, 2, 16, 0, 0, 0]),
        ] {
            sample.begin(number, true, true, false, false);
            sample.complete(number, &args, None, true);
        }
        assert_eq!(sample.leader_ipc, 0);
        let pair = [1, 0x80805, 0, 0, 0, 0];
        let option = [0, 1, 16, 0, 0, 0];
        for (number, args, error, bit) in [
            (41, [16, 3, 15, 0, 0, 0], Some(97), 1),
            (41, route, None, 2),
            (41, route, Some(97), 4),
            (41, route, Some(13), 8),
            (53, pair, None, 16),
            (53, pair, Some(14), 32),
            (54, option, None, 64),
            (54, option, Some(9), 128),
        ] {
            let before = sample.leader_ipc;
            for _ in 0..2 {
                sample.begin(number, true, true, false, false);
                sample.complete(number, &args, error, true);
                assert_eq!(sample.leader_ipc, before | bit);
            }
        }
        assert_eq!(sample.leader_ipc, u8::MAX);
        assert_eq!((sample.pairs, sample.credentials), (2, 2));
        assert_eq!((sample.owner_failure.number, sample.owner_failure.errno), (53, 14));
    }
}
