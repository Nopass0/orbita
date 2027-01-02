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
    pending: Option<bool>,
    tag: u8,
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
    // Capture the caller before a successful exec replaces its identity.
    // A child which already switched images cannot contribute preparation
    // events, nor can any of its future children.
    pub(in crate::runtime) fn begin(&mut self, number: u64, primary: bool, preparing: bool) {
        self.pending = (preparing || primary && matches!(number, 53 | 54 | 56..=58 | 435))
            .then_some(primary);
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
        if self.pending == Some(false) {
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
        let Some(primary) = self.pending.take() else { return };
        let tag = core::mem::take(&mut self.tag);
        let errno = error.map_or(0, |e| u8::try_from(e).unwrap_or(255));
        let process = match number {
            56 => args[0] & 0x10000 == 0,
            57 | 58 => true,
            435 => tag != 0,
            _ => false,
        };
        if primary {
            let pair = number == 53 && args[0] == 1 && args[1] & 15 == 5;
            let credentials = number == 54 && args[1] == 1 && args[2] == 16;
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
            self.exec_errno)
    }
}
