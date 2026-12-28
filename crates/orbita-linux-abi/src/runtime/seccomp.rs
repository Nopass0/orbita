//! Seccomp mode 2 in kernel-owned x86-64 address spaces.
//!
//! A filter can only further constrain the current system-call handler.
//! User bytes are copied while the complete address space is stopped.
//! No process can supply a kernel pointer, callback or unbounded loop.
use super::{Machine, Registers, Result};
use alloc::sync::Arc;

mod bpf;
use bpf::{Action, Program};

const SET_MODE_FILTER: u32 = 1;
const GET_ACTION_AVAIL: u32 = 2;
const TSYNC: u64 = 1;
const MAX_CHAIN: usize = 32;
const MAX_COST: usize = 32_768;
const SIGSYS: u64 = 31;

// Synchronous SIGSYS has its own payload. Never coalesce it with a
// user-generated SIGSYS, select it via sigwait, or inherit it at fork.
pub(super) struct Trap {
    nr: u64,
    ip: u64,
    data: u16,
}

impl Trap {
    pub(super) fn into_signal(self) -> (usize, [u8; 128], Option<u64>) {
        let mut info = [0u8; 128];
        info[..4].copy_from_slice(&(SIGSYS as u32).to_le_bytes());
        info[4..8].copy_from_slice(&u32::from(self.data).to_le_bytes());
        info[8..12].copy_from_slice(&1u32.to_le_bytes()); // SYS_SECCOMP
        info[16..24].copy_from_slice(&self.ip.to_le_bytes());
        info[24..28].copy_from_slice(&(self.nr as u32).to_le_bytes());
        info[28..32].copy_from_slice(&bpf::X86_64.to_le_bytes());
        (SIGSYS as usize - 1, info, Some(self.nr))
    }
}

#[derive(Clone, Default)]
pub(super) struct Filters(Option<Arc<Node>>);

struct Node {
    parent: Filters,
    code: Program,
    depth: usize,
    cost: usize,
}

impl Filters {
    pub(super) fn count(&self) -> usize {
        self.0.as_ref().map_or(0, |node| node.depth)
    }

    pub(super) fn active(&self) -> bool {
        self.0.is_some()
    }

    // TSYNC may only append to a sibling's existing chain. An independently
    // installed filter is not an ancestor, even with identical instructions.
    pub(super) fn extends(&self, previous: &Self) -> bool {
        let Some(wanted) = previous.0.as_ref() else {
            return true;
        };
        let mut link = self;
        while let Some(node) = &link.0 {
            if Arc::ptr_eq(node, wanted) {
                return true;
            }
            link = &node.parent;
        }
        false
    }

    fn append(&self, raw: &[u8]) -> Result<Self> {
        let (depth, prior) = self
            .0
            .as_ref()
            .map_or((1, 0), |n| (n.depth + 1, n.cost + 4));
        let cost = prior + raw.len() / 8;
        if depth > MAX_CHAIN || cost > MAX_COST {
            return Err(12);
        }
        Ok(Self(Some(Arc::new(Node {
            parent: self.clone(),
            code: Program::parse(raw)?,
            depth,
            cost,
        }))))
    }

    fn resolve(&self, nr: u64, ip: u64, args: &[u64; 6]) -> Action {
        // Linux runs the newest filter first. Equal-priority results keep
        // its data, but an older kill always takes precedence over errno.
        let mut outcome = Action::Allow;
        let mut link = self;
        while let Some(node) = &link.0 {
            match node.code.evaluate(nr, ip, args) {
                Action::Kill => return Action::Kill,
                Action::KillThread => outcome = Action::KillThread,
                trap @ Action::Trap(_) if matches!(outcome, Action::Allow | Action::Error(_)) => {
                    outcome = trap;
                }
                denied @ Action::Error(_) if outcome == Action::Allow => outcome = denied,
                _ => {}
            }
            link = &node.parent;
        }
        outcome
    }
}

impl Machine<'_> {
    pub(super) fn seccomp(&mut self, nr: u64, [a, b, c, _, _, _]: [u64; 6]) -> Result<u64> {
        match (nr, a as u32) {
            (157, 21) => Ok(if self.local.filters.active() { 2 } else { 0 }),
            (157, 22) if b == 2 => self.attach_filter(c, false),
            (317, SET_MODE_FILTER) if b == 0 || b == TSYNC => self.attach_filter(c, b == TSYNC),
            (317, GET_ACTION_AVAIL) if b == 0 => {
                let mut action = [0; 4];
                self.vm.copy_out(c, &mut action)?;
                match u32::from_le_bytes(action) {
                    bpf::ALLOW | bpf::KILL_PROCESS | bpf::KILL_THREAD | bpf::TRAP | bpf::ERRNO => {
                        Ok(0)
                    }
                    _ => Err(95),
                }
            }
            _ => Err(22),
        }
    }

    fn attach_filter(&mut self, address: u64, sync: bool) -> Result<u64> {
        // Native x86-64 sock_fprog. Copy also the six opaque alignment
        // bytes, and never follow a user-provided pointer a second time.
        let mut header = [0; 16];
        self.vm.copy_out(address, &mut header)?;
        let n = usize::from(u16::from_le_bytes([header[0], header[1]]));
        if !(1..=bpf::MAX_INSNS).contains(&n) {
            return Err(22);
        }
        if !self.local.no_new_privs {
            return Err(13);
        }
        let pointer = u64::from_le_bytes(header[8..].try_into().map_err(|_| 14)?);
        let raw = self.vm.read(pointer, n * 8)?;
        let next = self.local.filters.append(&raw)?;
        // From this point there is no guest access, allocation, or
        // scheduling until every affected thread has the new chain.
        if sync && let Some(tid) = self.tasks.synchronize_filters(&self.local.filters, &next) {
            return Ok(tid);
        }
        self.local.filters = next;
        Ok(0)
    }

    // A denied call must not reach a device handler, an EAGAIN requeue,
    // mapping accounting, or the missing-call counter.
    #[inline]
    pub(super) fn check_filter(&mut self, r: &Registers, args: &[u64; 6]) -> Result<()> {
        if !self.local.filters.active() {
            return Ok(());
        }
        match self.local.filters.resolve(r.rax, r.rip, args) {
            Action::Allow => Ok(()),
            Action::Error(errno) => Err(errno),
            Action::Trap(data) => {
                // Like an ordinary signal, build the frame just before
                // returning to this thread. A delayed delivery restores
                // orig_rax before constructing ucontext. No disposition
                // or signal mask can let this call execute.
                self.local.seccomp_trap = Some(Trap {
                    nr: r.rax,
                    ip: r.rip,
                    data,
                });
                Err(38)
            }
            Action::KillThread if self.tasks.has_siblings() => {
                self.exit_thread(128 + SIGSYS as i32);
                Err(1)
            }
            Action::Kill | Action::KillThread => {
                self.terminate_signal(SIGSYS);
                Err(1)
            }
        }
    }
}

#[cfg(test)]
mod tests;
