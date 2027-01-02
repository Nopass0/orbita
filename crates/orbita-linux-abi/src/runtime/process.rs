//! Process groups within one invocation. A parked process has no active
//! register references. Sparse page tables belong to the kernel. A group
//! created with CLONE_VM | CLONE_VFORK has a single address space until
//! exec. Its members never hold concurrent references to that memory.
//! Only the invoking thread is inherited by fork. Files and pipe endpoints
//! are shared by open description, while FD_CLOEXEC is descriptor-local.
use super::{
    Machine, Memory, Registers, Result, events::Events, files::Descriptor, signals::Action,
    tasks::Tasks, userns::{Namespace, NEWUSER},
};
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use crate::store::{Bytes, Store};
use alloc::collections::{BTreeMap, VecDeque};
use alloc::rc::Rc;
use core::mem;

#[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
mod census;
#[cfg(all(feature = "source-child-proof", not(feature = "tools")))]
mod child_proof;
#[cfg(not(feature = "tools"))]
mod fault;
mod fs;
mod native_exec;
pub(super) mod pidfd;
pub(super) mod pids;
use pids::{Actor, NEWPID, Scope};
mod priority;
#[cfg(all(feature = "source-outcome", not(feature = "tools")))]
mod reaped;
#[cfg(not(feature = "tools"))]
pub(super) mod usage;
pub(super) mod scripts;
#[cfg(test)]
mod vfork;
#[cfg(all(test, feature = "source-reexec", not(any(feature = "tools", target_os = "orbita"))))]
mod selected;

const EXEC_SLOT: u32 = crate::context::PARKED_SPACES as u32;
const SIGCHLD: u64 = 17;
const WNOHANG: u64 = 1;
const MAX_ARGUMENTS: usize = 4096;
const MAX_ARG_BYTES: usize = 2 << 20;
const VM: u64 = 0x100;
const FS: u64 = 0x200;
const PIDFD: u64 = 0x1000;
const VFORK: u64 = 0x4000;
const SETTLS: u64 = 0x80000;
const FS_FORK: u64 = FS | SIGCHLD;
const FS_VFORK: u64 = FS_FORK | VM | VFORK;
const FS_VFORK_TLS: u64 = FS_VFORK | SETTLS;
const PARENT_TID: u64 = 0x100000;
const CLEAR_TID: u64 = 0x200000;
const CHILD_TID: u64 = 0x1000000;

#[derive(Clone, Copy, Debug)]
enum Target {
    Any,
    Pid(u64),
    Group(u64),
}

#[derive(Clone, Copy, Debug)]
enum Report {
    ResumeOnExec,
    Status(u64),
    Info { address: u64, keep: bool },
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Wait {
    target: Target,
    report: Report,
    usage: u64,
}

#[cfg(all(feature = "parallel-quantum", not(feature = "tools")))]
impl Wait {
    pub(super) fn vfork(self) -> bool {
        matches!(self.report, Report::ResumeOnExec)
    }
}

#[derive(Default, Clone)]
struct ProcFiles {
    exe: Option<String>,
    aux: Option<Bytes>,
    cmd: Option<Bytes>,
}
impl ProcFiles {
    fn save(&mut self, fs: &Store) {
        self.exe = fs.links.get("/proc/self/exe").cloned();
        self.aux = fs.files.get("/proc/self/auxv").cloned();
        self.cmd = fs.files.get("/proc/self/cmdline").cloned();
    }
    fn install(&self, fs: &mut Store) {
        let key = "/proc/self/exe";
        if let Some(path) = &self.exe {
            fs.links.insert(key.into(), path.clone());
        } else {
            fs.links.remove(key);
        }
        for (k, v) in [
            ("/proc/self/auxv", &self.aux),
            ("/proc/self/cmdline", &self.cmd),
        ] {
            if let Some(v) = v {
                fs.files.insert(k.into(), v.clone());
            } else {
                fs.files.remove(k);
            }
        }
    }
}

struct Identity {
    #[cfg(all(feature = "source-outcome", feature = "source-tools", not(feature = "tools")))]
    io: super::tail::tool_io::ToolIo,
    #[cfg(not(feature = "tools"))]
    usage: usage::Group,
    // Equality is by pointer. A PID may outlive or detach from its old
    // image, including a sibling exec while a vfork child is still alive.
    space: Rc<()>,
    pid: u64,
    umask: u64,
    fs_group: Option<u32>,
    // Raw owner ID of a pinned, read-only fdinfo root, if narrowed.
    fd_root: Option<u64>,
    parent: u64,
    scope: Scope,
    group: Actor,
    session: Actor,
    child_tid: u64,
    execed: bool,
    #[cfg(all(feature = "source-key-proof", feature = "source-origin",
              not(any(feature = "tools", target_os = "orbita"))))]
    after_archive: bool,
    // A successful exec seals only maps created before that exec.
    initializing_maps: bool,
    proc: ProcFiles,
    #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
    diagnostics: super::tail::History,
    #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
    activity: super::tail::Activity,
    #[cfg(all(feature = "source-outcome", not(feature = "tools")))]
    request: super::tail::Request,
    userns: Namespace,
}

// Exactly one copy per inactive address space. A peer of the active
// process has no parked memory. The program break follows the mappings.
struct Parked {
    vm: Memory,
    brk_min: u64,
    brk_max: u64,
    brk: u64,
}

struct Branch {
    identity: Identity,
    parked: Option<Parked>,
    fds: BTreeMap<i32, Descriptor>,
    events: Events,
    tasks: Tasks,
    actions: [Action; 64],
    cwd: String,
    limits: [(u64, u64); 16],
}

#[derive(Clone, Copy)]
struct Zombie {
    #[cfg(all(feature = "source-outcome", feature = "source-tools", not(feature = "tools")))]
    io: super::tail::tool_io::ToolIo,
    #[cfg(all(feature = "source-outcome", not(feature = "tools")))]
    end: super::tail::Ended,
    #[cfg(all(feature = "source-outcome", not(feature = "tools")))]
    execed: bool,
    parent: u64,
    group: u64,
    status: i32,
    #[cfg(not(feature = "tools"))]
    usage: usage::Counts,
}

pub(super) struct Family {
    #[cfg(all(feature = "source-outcome", not(feature = "tools")))]
    receipt: reaped::Receipt,
    #[cfg(all(feature = "source-child-proof", not(feature = "tools")))]
    pub(super) child_proof: child_proof::Proof,
    active: Identity,
    queue: VecDeque<Branch>,
    zombies: BTreeMap<u64, Zombie>,
    pidfds: BTreeMap<u64, Rc<pidfd::Handle>>,
    next: u32,
    pub(super) rotate: bool,
    #[cfg(test)]
    pub(super) exchanges: usize,
}

impl Default for Family {
    fn default() -> Self {
        Self {
            active: Identity {
                #[cfg(all(feature = "source-outcome", feature = "source-tools", not(feature = "tools")))]
                io: super::tail::tool_io::ToolIo::default(),
                #[cfg(not(feature = "tools"))]
                usage: usage::Group::default(),
                space: Rc::new(()),
                pid: 1,
                umask: 0o022,
                fs_group: None,
                fd_root: None,
                parent: 0,
                scope: Scope::ROOT,
                group: Actor::from(1),
                session: Actor::from(1),
                child_tid: 0,
                execed: false,
                #[cfg(all(feature = "source-key-proof", feature = "source-origin",
                          not(any(feature = "tools", target_os = "orbita"))))]
                after_archive: false,
                initializing_maps: false,
                proc: ProcFiles::default(),
                #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
                diagnostics: super::tail::History::default(),
                #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
                activity: super::tail::Activity::default(),
                #[cfg(all(feature = "source-outcome", not(feature = "tools")))]
                request: super::tail::Request::default(),
                userns: Namespace::default(),
            },
            queue: VecDeque::new(),
            #[cfg(all(feature = "source-outcome", not(feature = "tools")))]
            receipt: reaped::Receipt::default(),
            #[cfg(all(feature = "source-child-proof", not(feature = "tools")))]
            child_proof: child_proof::Proof::default(),
            zombies: BTreeMap::new(),
            pidfds: BTreeMap::new(),
            next: 1,
            rotate: false,
            #[cfg(test)]
            exchanges: 0,
        }
    }
}

impl Family {
    #[cfg(all(feature = "source-outcome", not(feature = "tools")))]
    pub(super) fn current_lookups(&self) -> &super::tail::History {
        &self.active.diagnostics
    }

    // Each identity, including the primary, owns a bounded history. Fork
    // starts a fresh one. Recording the primary cannot replace child data.
    #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
    pub(super) fn probe_file(&mut self, op: super::tail::Operation, path: &str) {
        #[cfg(all(feature = "source-outcome", feature = "source-tools"))]
        if self.pid() != 1 && self.active.execed && matches!(op, super::tail::Operation::Open) {
            self.active.io.opening(path);
        }
        self.active.diagnostics.observe(op, path);
    }

    #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
    pub(super) fn probe_access(&mut self, path: &str, mask: u64, fs: &Store) {
        self.active.diagnostics.access(path, mask, fs);
    }

    #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
    pub(super) fn probe_capset(&mut self, denial: super::capabilities::Rejected) {
        self.active.diagnostics.capset = Some(denial);
    }

    #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
    pub(super) fn probe_pressure(&mut self, reason: super::tail::Pressure) {
        self.active.diagnostics.pressure = Some(reason);
    }

    #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
    pub(super) fn probe_received(&mut self, rights: bool, credentials: bool, truncated: bool, closed: bool) {
        self.active.diagnostics.received(rights, credentials, truncated, closed);
    }

    // A vfork peer may share the active space without a parked root.
    #[cfg(all(feature = "parallel-quantum", not(feature = "tools")))]
    pub(super) fn private_primary(&self) -> bool {
        self.pid() == 1 && Rc::strong_count(&self.active.space) == 1
    }

    pub(super) fn process_count(&self) -> u16 {
        let count = if self.scope() == Scope::ROOT {
            self.queue.len()
        } else {
            self.queue.iter().filter(|b| self.scope().sees(b.identity.scope)).count()
        };
        (count + 1).min(u16::MAX as usize) as u16
    }

    pub(super) fn parked_dirs(&mut self) -> impl Iterator<Item = &mut String> {
        self.queue.iter_mut().map(|b| &mut b.cwd)
    }

    pub(super) fn userns(&self) -> &Namespace {
        &self.active.userns
    }

    pub(super) fn exclusive_pid_owner(&self) -> bool {
        self.scope().first_level()
            && self.scope().init() == self.pid()
            && self.active.fs_group.is_none()
            && self.active.fd_root.is_none()
            && Rc::strong_count(&self.active.space) == 1
            && !self.queue.iter().any(|b| self.scope().sees(b.identity.scope))
    }

    pub(super) fn can_map(&self, owner: u64) -> bool {
        self.pid() == owner && self.active.initializing_maps
    }

    pub(super) fn pid(&self) -> u64 {
        self.active.pid
    }
    pub(super) fn parent(&self) -> u64 {
        self.active.parent
    }

    // PID-directed signals never escape this runtime or address a sibling
    // through a descriptor inherited from the common parent.
    pub(super) fn direct_child(&mut self, pid: u64) -> Result<(&mut Tasks, &[Action; 64], u64)> {
        let caller = self.actor();
        let pid = self.scope().candidate(pid);
        let child = self
            .queue
            .iter_mut()
            .find(|p| p.identity.pid == pid && p.identity.parent == caller.id())
            .ok_or(3)?;
        Ok((&mut child.tasks, &child.actions, child.identity.scope.visible(caller)))
    }

    fn member(&self, pid: u64) -> Result<&Identity> {
        if pid == 0 || pid == self.local_pid() {
            return Ok(&self.active);
        }
        self.queue
            .iter()
            .map(|b| &b.identity)
            .find(|i| self.scope().sees(i.scope) && i.pid == self.scope().candidate(pid))
            .ok_or(3)
    }

    /// Sessions and process groups exist only inside this invocation.
    /// A detached helper remains a child that the same parent can reap.
    pub(super) fn groups(&mut self, n: u64, pid: u64, group: u64) -> Result<u64> {
        match n {
            111 => Ok(self.scope().visible(self.active.group)),
            121 => Ok(self.scope().visible(self.member(pid)?.group)),
            124 => Ok(self.scope().visible(self.member(pid)?.session)),
            112 => {
                let pid = self.actor();
                if self.active.group == pid || self.queue.iter().any(|b| b.identity.group == pid) {
                    return Err(1);
                }
                self.active.session = pid;
                self.active.group = pid;
                Ok(self.local_pid())
            }
            109 => {
                if (group as i32) < 0 {
                    return Err(22);
                }
                let target = self.member(pid)?;
                let id = target.pid;
                if id != self.pid() {
                    if target.parent != self.pid() {
                        return Err(3);
                    }
                    if target.execed {
                        return Err(13);
                    }
                }
                if target.session != self.active.session || target.session.id() == id {
                    return Err(1);
                }
                let requested = if group == 0 || self.scope().candidate(group) == id {
                    target.scope.actor(id)
                } else if self.scope().visible(self.active.group) == group {
                    self.active.group
                } else {
                    self.queue
                        .iter()
                        .map(|b| &b.identity)
                        .find(|i| {
                            self.scope().sees(i.scope)
                                && self.scope().visible(i.group) == group
                                && i.session == self.active.session
                        })
                        .ok_or(1)?
                        .group
                };
                if id == self.pid() {
                    self.active.group = requested;
                } else {
                    self.queue
                        .iter_mut()
                        .find(|b| b.identity.pid == id)
                        .ok_or(3)?
                        .identity
                        .group = requested;
                }
                Ok(0)
            }
            _ => Err(38),
        }
    }
    pub(super) fn mode(&self, requested: u64) -> u64 {
        requested & !self.active.umask & 0o777
    }

    pub(super) fn id(&mut self) -> Result<u32> {
        let id = self
            .next
            .checked_add(1)
            .filter(|i| *i <= i32::MAX as u32)
            .ok_or(11)?;
        self.next = id;
        Ok(id)
    }
    pub(super) fn count(&self) -> usize {
        self.queue.len()
    }

    // Missing ownership means a shared vfork image. Keep the ordinary
    // switch path for those peers and any outstanding child-TID store.
    pub(super) fn others_blocked_at_tick(&self, now: super::Instant) -> bool {
        self.queue.iter().all(|b| {
            b.parked.is_some()
                && b.identity.child_tid == 0
                && b.tasks.blocked_at_tick(now, &b.events)
        })
    }

    pub(super) fn parked_memory(&self) -> impl Iterator<Item = &Memory> + Clone {
        self.queue
            .iter()
            .filter_map(|b| b.parked.as_ref().map(|p| &p.vm))
    }

    fn slot(&self) -> Result<u32> {
        // Each stopped root occupies one slot even if its image is
        // shared by vfork. Visit each owner once. Zero is the active
        // root and EXEC_SLOT must remain free for atomic image exchange.
        let mut used = [false; EXEC_SLOT as usize];
        used[0] = true;
        for vm in self.parked_memory() {
            *used.get_mut(vm.slot() as usize).ok_or(11)? = true;
        }
        used.iter().position(|&taken| !taken).map(|v| v as u32).ok_or(11)
    }

    fn peer(&self, space: &Rc<()>) -> Option<usize> {
        self.queue
            .iter()
            .position(|b| Rc::ptr_eq(&b.identity.space, space))
    }

    pub(super) fn collect(&mut self, vm: &mut Memory, req: Wait) -> Result<Option<u64>> {
        let parent = self.pid();
        // Even a duplicated or inherited pidfd cannot reap another
        // process's child. Select only from this parent's own children.
        let matches = |n: u64, p: u64, g: u64| {
            p == parent
                && match req.target {
                    Target::Any => true,
                    Target::Pid(id) => id == n,
                    Target::Group(group) => group == g,
                }
        };
        let alive = self
            .queue
            .iter()
            .find(|b| matches(b.identity.pid, b.identity.parent, b.identity.group.id()));
        if let (Report::ResumeOnExec, Target::Pid(id)) = (req.report, req.target) {
            return Ok(alive.is_none_or(|b| b.identity.execed).then_some(self.scope().local(id)));
        }
        if let Some((&id, &child)) = self
            .zombies
            .iter()
            .find(|&(&id, z)| matches(id, z.parent, z.group))
        {
            let status = child.status;
            if req.usage != 0 {
                vm.writable(req.usage, 144)?;
            }
            // Complete every guest write before consuming the child's status.
            match req.report {
                Report::Status(p) if p != 0 => vm.write(p, &status.to_le_bytes())?,
                Report::Info { address, .. } if address != 0 => {
                    let info = super::signals::Local::exit_info(self.scope().local(id), status, self.userns().uid());
                    vm.write(address, &info)?;
                }
                _ => {}
            }
            if req.usage != 0 {
                #[cfg(not(feature = "tools"))]
                vm.write(req.usage, &child.usage.encoded())?;
                #[cfg(feature = "tools")]
                vm.write(req.usage, &[0; 144])?;
            }
            if !matches!(req.report, Report::Info { keep: true, .. }) {
                #[cfg(not(feature = "tools"))]
                self.active.usage.children.include(child.usage);
                #[cfg(all(feature = "source-outcome", not(feature = "tools")))]
                self.record_wait(req.report, child);
                self.zombies.remove(&id);
                if let Some(handle) = self.pidfds.remove(&id) {
                    handle.reaped();
                }
            }
            return Ok(Some(if matches!(req.report, Report::Info { .. }) {
                0
            } else {
                self.scope().local(id)
            }));
        }
        if alive.is_some() { Ok(None) } else { Err(10) }
    }
}

impl Machine<'_> {
    pub(super) fn fork_process(&mut self, regs: &Registers, args: [u64; 6]) -> Result<u64> {
        self.spawn_process(regs, args, false)
    }

    pub(super) fn unshare(&mut self, flags: u64) -> Result<u64> {
        if flags == 0 {
            return Ok(0);
        }
        if flags != NEWUSER {
            return Err(22);
        }
        #[cfg(any(feature = "v8-worker", all(feature = "tools", test)))]
        if self.script.is_some() {
            return Err(1);
        }
        // A vfork peer shares this address space even if the calling
        // process has no sibling threads. Never detach either side.
        if self.tasks.has_siblings() || Rc::strong_count(&self.family.active.space) != 1 {
            return Err(22);
        }
        // Only the exclusive owner creating a new user namespace below
        // its own private PID namespace may administer a further PID level.
        // NoNewPrivs constrains execve and survives namespace changes.
        // unshare does not execute another image. This credential only
        // creates a more restricted descendant of the caller's own PID
        // namespace and is discarded on every successful exec.
        let owns_private = self.family.exclusive_pid_owner()
            && self.family.userns().direct_owner(self.family.pid());
        let active = &mut self.family.active;
        let detached = active.userns.parent()?.child(active.pid);
        self.local.private = if owns_private {
            super::capabilities::Private::new(&detached, active.scope)
        } else {
            Default::default()
        };
        active.userns = detached;
        // NEWUSER implies a private filesystem context. Detach only
        // after every fallible check so failure cannot split a group.
        active.fs_group = None;
        active.initializing_maps = true;
        Ok(0)
    }

    #[cfg(all(feature = "source-key-proof", feature = "source-origin",
              not(any(feature = "tools", target_os = "orbita"))))]
    pub(super) fn preparing_image(&self) -> bool {
        self.family.active.after_archive && !self.family.active.execed
    }

    #[cfg(all(feature = "source-key-proof", feature = "source-origin",
              not(any(feature = "tools", target_os = "orbita"))))]
    pub(super) fn begin_launch_observation(&mut self, number: u64) {
        let leader = self.tid == self.family.local_pid();
        if matches!(number, 257 | 332) && self.family.pid() == 1 && self.fs.pending.origin.is_some() {
            self.tail.probes.begin(number);
        }
        self.tail.forks.begin(number, self.family.pid() == 1, leader, self.preparing_image(),
                              self.family.active.request.loaded_self_link);
    }

    #[cfg(all(feature = "source-key-proof", feature = "source-origin",
              not(any(feature = "tools", target_os = "orbita"))))]
    pub(super) fn finish_launch_observation(&mut self, number: u64, args: &[u64; 6], error: Option<i32>) {
        // Remember only the class of the last successful exec by this
        // identity. Neither failed retries nor a fork inherit a new class.
        if number == 59 && error.is_none() {
            let request = &mut self.family.active.request;
            request.loaded_self_link = request.target() == 1;
        }
        if self.tail.origin.opened_archive() {
            if matches!(number, 257 | 332) {
                self.tail.probes.complete(error);
            }
            self.tail.forks.complete(number, args, error, self.tail.origin.opened_build_info());
        }
    }

    pub(super) fn spawn_process(
        &mut self,
        regs: &Registers,
        [flags, stack, ptid, ctid, tls, _]: [u64; 6],
        clear_handlers: bool,
    ) -> Result<u64> {
        // Both clone ABIs must preserve the dedicated worker's no-child policy.
        #[cfg(any(feature = "v8-worker", all(feature = "tools", test)))]
        if self.script.is_some() {
            return Err(1);
        }
        // A standalone NEWPID is meaningful only inside the owning
        // private domain. Validate before allocating an ID or address space.
        let new_pid = flags & NEWPID != 0;
        let new_user = if flags & (NEWUSER | NEWPID) != 0 {
            if !pids::namespace_clone(flags) || clear_handlers {
                return Err(22);
            }
            if flags & NEWUSER == 0 {
                if self.family.scope() == Scope::ROOT {
                    return Err(22);
                }
                if !self.local.private.can_create_pid(&self.family) {
                    return Err(1);
                }
                None
            } else {
                if new_pid && self.family.scope() != Scope::ROOT {
                    return Err(22);
                }
                Some(self.family.userns().parent()?)
            }
        } else {
            None
        };
        if flags & PIDFD != 0 && flags & PARENT_TID != 0 {
            return Err(22);
        }
        if flags & FS != 0
            && (!matches!(flags, FS_FORK | FS_VFORK | FS_VFORK_TLS) || clear_handlers)
        {
            return Err(22);
        }
        if flags & 255 != SIGCHLD
            || flags & !(255 | VM | FS | PIDFD | VFORK | PARENT_TID | CLEAR_TID | CHILD_TID
                | NEWUSER | NEWPID | SETTLS) != 0
            || flags & SETTLS != 0 && flags != FS_VFORK_TLS
            || flags & VM != 0 && flags & VFORK == 0
        {
            return Err(38);
        }
        if self.family.count() + self.family.zombies.len() + 1 >= self.limits[6].0 as usize {
            #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
            self.family.probe_pressure(super::tail::Pressure::ProcessLimit);
            return Err(11);
        }
        // A parent output may legally live in a MADV_DONTFORK page.
        // The child must still have a writable stack, TID destination
        // and inherited restart record when it first runs.
        let child_writable = |at, len| {
            if flags & VM != 0 {
                self.vm.writable(at, len)
            } else {
                self.vm.fork_writable(at, len)
            }
        };
        if stack != 0 {
            child_writable(stack.checked_sub(8).ok_or(14)?, 8)?;
        }
        if flags & (PARENT_TID | PIDFD) != 0 {
            self.vm.writable(ptid, 4)?;
        }
        if flags & (CHILD_TID | CLEAR_TID) != 0 {
            child_writable(ctid, 4)?;
        }
        // On x86-64 CLONE_SETTLS names the child's FS base directly.
        // Validate the guest pointer before allocating an ID or sharing
        // a filesystem context. A null base clears the register.
        if flags & SETTLS != 0 && tls != 0 {
            self.vm.readable(tls, 8)?;
        }
        if flags & VM == 0 {
            self.check_fork_rseq()?;
        }
        // Preserve the process limit even when vfork needs no parked slot.
        if self.family.count() >= (EXEC_SLOT - 1) as usize {
            #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
            self.family.probe_pressure(if new_pid {
                super::tail::Pressure::PrivatePidLimit
            } else {
                super::tail::Pressure::FamilyLimit
            });
            return Err(11);
        }
        #[cfg(all(feature = "stack-pages", not(any(feature = "tools", target_os = "orbita"))))]
        {
            if flags & (PARENT_TID | PIDFD) != 0 {
                self.vm.prepare_tid(ptid)?;
            }
            if flags & (CHILD_TID | CLEAR_TID) != 0 {
                self.vm.prepare_tid(ctid)?;
            }
        }
        let (space, parked) = if flags & VM != 0 {
            (self.family.active.space.clone(), None)
        } else {
            let slot = self.family.slot()?;
            #[cfg(all(feature = "fork-profile", not(feature = "tools")))]
            let vm = launch_time!(self, Fork, self.vm.fork(slot))?;
            #[cfg(not(all(feature = "fork-profile", not(feature = "tools"))))]
            let vm = self.vm.fork(slot)?;
            #[cfg(all(feature = "launch-profile", not(feature = "tools")))]
            self.launch.forked(&vm);
            let parked = Parked {
                vm,
                brk_min: self.brk_min,
                brk_max: self.brk_max,
                brk: self.brk,
            };
            (Rc::new(()), Some(parked))
        };
        let id = self.family.id()?;
        let pid = u64::from(id);
        let scope = if new_pid { self.family.scope().child(id) } else { self.family.scope() };
        let visible = self.family.scope().local(pid);
        let mut child = *regs;
        child.rax = 0;
        if flags & SETTLS != 0 {
            child.fs_base = tls;
        }
        if stack != 0 {
            child.rsp = stack;
        }
        let mut proc = ProcFiles::default();
        proc.save(&self.fs);
        let mut local = self.local.forked();
        if new_user.is_some() || new_pid || flags & VM != 0 {
            // Credentials never cross a namespace boundary or enter
            // a shared-image process lending its parent's memory.
            local.private = Default::default();
        }
        if flags & VM == 0 {
            local.rseq = self.local.rseq;
        }
        let tasks = Tasks::forked(
            child,
            local,
            scope.local(pid),
            if flags & CLEAR_TID != 0 { ctid } else { 0 },
        );
        // The child's descriptor table predates the parent's new pidfd.
        let fds = self.fds.clone();
        let events = self.events.clone();
        if flags & PARENT_TID != 0 {
            self.vm.write(ptid, &(visible as u32).to_le_bytes())?;
        } else if flags & PIDFD != 0 {
            self.clone_pidfd(pid, ptid)?;
        }
        let mut actions = self.dispositions;
        if clear_handlers {
            // CLONE_CLEAR_SIGHAND, like exec, keeps ignored dispositions.
            actions.iter_mut().for_each(Action::after_exec);
        }
        let fs_group = self.family.fork_fs(flags, id);
        self.family.queue.push_front(Branch {
            identity: Identity {
                #[cfg(all(feature = "source-outcome", feature = "source-tools", not(feature = "tools")))]
                io: super::tail::tool_io::ToolIo::default(),
                #[cfg(not(feature = "tools"))]
                usage: usage::Group::default(),
                space,
                pid,
                umask: self.family.active.umask,
                fs_group,
                fd_root: self.family.root_owner(),
                parent: self.family.pid(),
                scope,
                group: self.family.active.group,
                session: self.family.active.session,
                child_tid: if flags & CHILD_TID != 0 { ctid } else { 0 },
                execed: false,
                #[cfg(all(feature = "source-key-proof", feature = "source-origin",
                          not(any(feature = "tools", target_os = "orbita"))))]
                after_archive: self.tail.origin.opened_archive()
                    && (self.family.pid() == 1 || self.preparing_image()),
                initializing_maps: new_user.is_some(),
                proc,
                #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
                diagnostics: super::tail::History::default(),
                #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
                activity: super::tail::Activity::default(),
                #[cfg(all(feature = "source-outcome", not(feature = "tools")))]
                request: super::tail::Request::default(),
                userns: new_user.map_or_else(|| self.family.userns().clone(), |p| p.child(pid)),
            },
            parked,
            tasks,
            fds,
            events,
            actions,
            cwd: self.cwd.clone(),
            limits: self.limits,
        });
        if flags & VFORK != 0 {
            self.wait_child(Wait {
                target: Target::Pid(pid),
                report: Report::ResumeOnExec,
                usage: 0,
            });
        }
        self.family.rotate = true;
        Ok(visible)
    }

    pub(super) fn wait4(&mut self, [pid, status, options, usage, _, _]: [u64; 6]) -> Result<u64> {
        if options & !(1 | 2 | 8 | 0x20000000 | 0x40000000) != 0 {
            return Err(22);
        }
        if pid as i32 == i32::MIN {
            return Err(3);
        }
        let req = Wait {
            target: match pid as i32 {
                -1 => Target::Any,
                0 => Target::Group(self.family.active.group.id()),
                id if id < -1 => Target::Group(self.family.scope().candidate(id.unsigned_abs().into())),
                id => Target::Pid(self.family.scope().candidate(id as u64)),
            },
            report: Report::Status(status),
            usage,
        };
        if let Some(id) = self.family.collect(&mut self.vm, req)? {
            return Ok(id);
        }
        if options & WNOHANG == 0 {
            self.wait_child(req);
        }
        Ok(0)
    }

    /// The executing thread must already be saved into its process queue
    /// or have exited. Receives a ready-to-poll queue, never another stack.
    pub(super) fn switch_process(&mut self, dead: Option<i32>) -> core::result::Result<(), String> {
        #[cfg(not(feature = "tools"))]
        let peak = self.vm.peak_resident_kib();
        if dead.is_some() {
            self.family.retire_namespace();
        }
        let mut b = self.family.queue.pop_front().ok_or("process queue empty")?;
        if !Rc::ptr_eq(&self.family.active.space, &b.identity.space) {
            // The first queued member need not be the one that last parked
            // this space. Consume the single owner before resuming a peer.
            let mut parked = b
                .parked
                .take()
                .or_else(|| {
                    self.family
                        .queue
                        .iter_mut()
                        .find(|peer| {
                            peer.parked.is_some()
                                && Rc::ptr_eq(&peer.identity.space, &b.identity.space)
                        })
                        .and_then(|peer| peer.parked.take())
                })
                .ok_or("lost parked address space")?;
            self.vm
                .exchange(&mut parked.vm)
                .map_err(|e| format!("switching address spaces errno={e}"))?;
            #[cfg(test)]
            {
                self.family.exchanges += 1;
            }
            mem::swap(&mut self.brk_min, &mut parked.brk_min);
            mem::swap(&mut self.brk_max, &mut parked.brk_max);
            mem::swap(&mut self.brk, &mut parked.brk);
            if dead.is_none() {
                b.parked = Some(parked);
            } else if let Some(i) = self.family.peer(&self.family.active.space) {
                self.family.queue[i].parked = Some(parked);
            }
        }
        self.family.active.proc.save(&self.fs);
        mem::swap(&mut self.family.active, &mut b.identity);
        self.family.active.proc.install(&mut self.fs);
        mem::swap(&mut self.fds, &mut b.fds);
        mem::swap(&mut self.events, &mut b.events);
        mem::swap(&mut self.tasks, &mut b.tasks);
        mem::swap(&mut self.dispositions, &mut b.actions);
        mem::swap(&mut self.cwd, &mut b.cwd);
        mem::swap(&mut self.limits, &mut b.limits);
        if let Some(status) = dead {
            let id = b.identity.pid;
            let parent = b.identity.parent;
            let reaper = b.identity.scope.init();
            for desc in b.fds.values() {
                desc.release_pid(id);
            }
            // The parent may be parked behind an unrelated process. Use
            // its current action, not the child's inherited disposition.
            let mut keep = true;
            if self.family.parent() == id {
                self.family.active.parent = reaper;
            }
            if self.family.pid() == parent {
                keep = self.dispositions[SIGCHLD as usize - 1]
                    .report_child_exit(&mut self.tasks, self.family.scope().local(id), status);
            }
            for branch in &mut self.family.queue {
                if branch.identity.parent == id {
                    branch.identity.parent = reaper;
                }
                if branch.identity.pid == parent {
                    keep = branch.actions[SIGCHLD as usize - 1]
                        .report_child_exit(&mut branch.tasks, branch.identity.scope.local(id), status);
                }
            }
            #[cfg(all(feature = "source-child-proof", not(feature = "tools")))]
            if id != 1 {
                self.family.child_proof.child(status, b.identity.execed, keep);
            }
            if keep {
                self.family.zombies.insert(id, Zombie {
                    #[cfg(all(feature = "source-outcome", feature = "source-tools", not(feature = "tools")))]
                    io: b.identity.io,
                    #[cfg(all(feature = "source-outcome", not(feature = "tools")))]
                    execed: b.identity.execed,
                    #[cfg(all(feature = "source-outcome", not(feature = "tools")))]
                    end: b.identity.request.ended(&b.identity.activity),
                    parent,
                    group: b.identity.group.id(),
                    status,
                    #[cfg(not(feature = "tools"))]
                    usage: b.identity.usage.at_exit(peak),
                });
                if let Some(handle) = self.family.pidfds.get(&id) {
                    handle.exited();
                }
            } else if let Some(handle) = self.family.pidfds.remove(&id) {
                handle.reaped();
            }
            for z in self.family.zombies.values_mut() {
                if z.parent == id {
                    z.parent = reaper;
                }
            }
        } else {
            self.family.queue.push_back(b);
        }
        let tid = mem::take(&mut self.family.active.child_tid);
        if tid != 0 {
            self.vm
                .write(tid, &(self.family.local_pid() as u32).to_le_bytes())
                .map_err(|_| "copying child tid")?;
        }
        Ok(())
    }

    fn arguments(&self, at: u64, remaining: &mut usize) -> Result<Vec<String>> {
        if at == 0 {
            return Ok(Vec::new());
        }
        let mut result = Vec::new();
        for i in 0..=MAX_ARGUMENTS {
            let addr = self.vm.word(at.checked_add((i * 8) as u64).ok_or(14)?)?;
            if addr == 0 {
                return Ok(result);
            }
            if i == MAX_ARGUMENTS {
                return Err(7);
            }
            let s = self.vm.argument(addr, *remaining)?;
            *remaining = remaining.checked_sub(s.len() + 1).ok_or(7)?;
            result.push(s);
        }
        Err(7)
    }
    pub(super) fn execve(
        &mut self,
        regs: &mut Registers,
        path: u64,
        argv: u64,
        envp: u64,
    ) -> Result<u64> {
        // In the read-only fdinfo view no program, script, interpreter
        // or built-in is reachable. Reject before inspecting the store.
        if self.family.root_owner().is_some() {
            return Err(13);
        }
        let requested = self.vm.string(path)?;
        #[cfg(all(feature = "source-origin", feature = "source-outcome",
                  not(any(feature = "tools", target_os = "orbita"))))]
        if self.family.pid() != 1 && self.fs.pending.origin.is_some() {
            self.tail.origin.reporter(&requested, &self.cwd);
        }
        #[cfg(all(feature = "source-outcome", not(feature = "tools")))]
        self.family.active.request.record_exec(
            &requested, self.fs.links.get("/proc/self/exe").map(|name| name.as_str()),
        );
        #[cfg(all(feature = "source-key-proof", feature = "source-origin",
                  not(any(feature = "tools", target_os = "orbita"))))]
        self.tail.forks.target(self.family.active.request.target());
        if self.trace {
            // Keep the trace useful for optional helper discovery. Avoid
            // printing the parent directory, argv or the environment.
            let name = requested.rsplit('/').next().unwrap_or_default();
            if name.len() <= 96
                && name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._+-".contains(&c))
            {
                println!("elf: exec program={name} pid={}", self.family.pid());
            }
        }
        let mut remaining = MAX_ARG_BYTES;
        let mut args = self.arguments(argv, &mut remaining)?;
        let env = self.arguments(envp, &mut remaining)?;
        if args.is_empty() {
            args.push(String::new());
        }
        // Only a direct request may select the private tool. Interpreters,
        // built-ins and renamed aliases still go through code_file.
        #[cfg(all(feature = "source-tools", not(any(feature = "tools", target_os = "orbita"))))]
        if let Some(files) = self.fs.resources.clone().filter(|data| data.has_tool()) {
            let (literal, key) = self.source_exec_paths(&requested)?;
            #[cfg(feature = "source-outcome")]
            self.family.next_target(&self.fs, &key, files.is_tool(&key));
            if let Some(plan) = files.program(
                &self.fs, self.resource_access.as_ref(), &requested, &literal, &key,
            )? {
                if self.fs.command(&key).is_some() { return Err(13); }
                #[cfg(feature = "source-crashpad")]
                if !files.authorizes_caller(&self.fs, &self.vm) { return Err(13); }
                return self.exec_resolved(
                    regs, key, alloc::borrow::Cow::Borrowed(&args), env, Some(plan),
                );
            }
        }
        // This capability is not inherited by script interpreters, shell
        // commands or aliases. Preserve the ordinary resolver in their case.
        #[cfg(all(feature = "source-reexec", not(any(feature = "tools", target_os = "orbita"))))]
        if let Some(selected) = self.fs.pending.selected.clone()
            && selected.requested(&requested)
        {
            let (literal, key) = self.source_exec_paths(&requested)?;
            if literal != requested || !selected.active(&self.fs, &self.vm, &key) {
                return Err(13);
            }
            #[cfg(feature = "source-resources")]
            if let Some(data) = &self.fs.resources {
                data.open(self.resource_access.as_ref(), &requested, &literal, &key, 0)?;
            }
            return self.exec_resolved(
                regs, key, alloc::borrow::Cow::Borrowed(&args), env, Some(&selected.main),
            );
        }
        let (path, args) = scripts::resolve(self, &requested, &args, &env)?;
        if self.fs.command(&path).is_some() {
            // A built-in can consume inherited descriptors synchronously,
            // or tail-call a binary whose loader can still fail.
            #[cfg(not(feature = "tools"))]
            if self.local.filters.active() {
                // Built-in I/O has no guest syscall frame for this filter.
                return Err(13);
            }
            return self.with_native_fds(|m| m.exec_resolved(
                regs, path, args, env,
                #[cfg(all(any(feature = "source-tools", feature = "source-reexec"), not(any(feature = "tools", target_os = "orbita"))))]
                None,
            ));
        }
        self.exec_resolved(
            regs, path, args, env,
            #[cfg(all(any(feature = "source-tools", feature = "source-reexec"), not(any(feature = "tools", target_os = "orbita"))))]
            None,
        )
    }

    fn exec_resolved(
        &mut self,
        regs: &mut Registers,
        path: String,
        args: alloc::borrow::Cow<'_, [String]>,
        env: Vec<String>,
        #[cfg(all(any(feature = "source-tools", feature = "source-reexec"), not(any(feature = "tools", target_os = "orbita"))))]
        source: Option<&crate::runtime::console::linked::SourceMain>,
    ) -> Result<u64> {
        let (path, args, env) = if let Some(name) = self.fs.command(&path) {
            // A built-in executes synchronously and may write to inherited
            // descriptors. Revoke map initialization during dispatch, then
            // restore the previous image's status if this exec rolls back.
            let initializing = mem::take(&mut self.family.active.initializing_maps);
            let credential = mem::take(&mut self.local.private);
            let launch = self.native(name, &args, &env, 0);
            self.local.private = credential;
            self.family.active.initializing_maps = initializing;
            match launch? {
                super::files::native::Launch::Exit(code) => {
                    self.local.private = Default::default();
                    self.family.active.execed = true;
                    self.family.active.initializing_maps = false;
                    self.exit = Some(code);
                    return Ok(0);
                }
                super::files::native::Launch::Image(key, words, vars) => {
                    (key, alloc::borrow::Cow::Owned(words), vars)
                }
            }
        } else {
            (path, args, env)
        };
        // Reserve a separate slot so malformed interpreters or allocation
        // failures can restore the entire calling image, including TLS.
        #[cfg(all(feature = "demand-primary", not(any(feature = "tools", target_os = "orbita"))))]
        let verified = self.fs.primary_plan(&path)?.is_some();
        #[cfg(not(all(feature = "demand-primary", not(any(feature = "tools", target_os = "orbita")))))]
        let verified = false;
        #[cfg(all(any(feature = "source-tools", feature = "source-reexec"), not(any(feature = "tools", target_os = "orbita"))))]
        let verified = verified || source.is_some();
        if !verified {
            let image = self.fs.file(&path)?;
            super::Image::from_file(&image).map_err(|_| 8)?;
        }
        // A shared old image must survive success. Give it a durable slot
        // now, leaving EXEC_SLOT available for subsequent atomic loads.
        let peer = self.family.peer(&self.family.active.space);
        let slot = if peer.is_some() {
            self.family.slot()?
        } else {
            EXEC_SLOT
        };
        let mut old = Memory::empty_slot(slot)?;
        self.vm.exchange(&mut old)?;
        let saved = (self.brk_min, self.brk_max, self.brk);
        let mut local = self.local.child();
        #[cfg(not(feature = "tools"))]
        { local.usage = self.local.usage; }
        local.private = Default::default();
        let previous = mem::replace(&mut self.local, local);
        #[cfg(all(any(feature = "source-tools", feature = "source-reexec"), not(any(feature = "tools", target_os = "orbita"))))]
        let loaded = if let Some(main) = source {
            main.exec(self, &path, &args, &env)
        } else {
            self.load_path(&path, &args, &env, Some(&old))
        };
        #[cfg(not(all(any(feature = "source-tools", feature = "source-reexec"), not(any(feature = "tools", target_os = "orbita")))))]
        let loaded = self.load_path(&path, &args, &env, Some(&old));
        match loaded {
            Ok(next) => {
                *regs = next;
            }
            Err(reason) => {
                if self.trace {
                    println!("elf: exec {path}: {reason}");
                }
                self.local = previous;
                (self.brk_min, self.brk_max, self.brk) = saved;
                self.vm.exchange(&mut old)?;
                return Err(8);
            }
        }
        #[cfg(not(feature = "tools"))]
        self.family.active.usage.remember_image(old.peak_resident_kib());
        if let Some(i) = peer {
            let (brk_min, brk_max, brk) = saved;
            self.family.queue[i].parked = Some(Parked {
                vm: old,
                brk_min,
                brk_max,
                brk,
            });
            self.family.active.space = Rc::new(());
        }
        self.tid = self.family.local_pid();
        #[cfg(all(feature = "parallel-quantum", not(feature = "tools")))]
        if self.parallel.enabled() {
            // A successful exec has already discarded rseq and TLS.
            self.local.cpu = if self.family.pid() == 1 { 1 } else { previous.cpu };
        }
        self.local.keep_pending(previous);
        self.clear_tid = 0;
        self.family.active.execed = true;
        #[cfg(all(feature = "source-reuse-stats", not(any(feature = "tools", target_os = "orbita"))))]
        if let (Some(main), Some(selected)) = (source, &self.fs.pending.selected)
            && core::ptr::eq(main, &selected.main)
        {
            self.reuse.executed(self.family.pid());
        }
        self.family.active.initializing_maps = false;
        self.tasks = Tasks::default();
        self.dispositions.iter_mut().for_each(Action::after_exec);
        let owner = self.family.pid();
        self.fds.retain(|fd, desc| {
            if desc.cloexec {
                desc.release_pid(owner);
                self.events.close(*fd);
            }
            !desc.cloexec
        });
        self.locks.collect(&mut self.fs, false);
        self.family.rotate = true;
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::tests::sample;

    #[cfg(all(feature = "demand-stack", not(any(feature = "tools", feature = "parallel-quantum", target_os = "orbita"))))]
    #[test]
    fn pending_stack_respects_mmap_replacement_and_tid_allocation_failure() {
        use crate::image::command::tests::helper_fixture;
        use crate::kernel::PrimaryFault;
        use crate::memory::PAGE;
        use alloc::sync::Arc;
        let (mut fs, main) = Store::from_command(Arc::new(helper_fixture())).unwrap();
        let mut machine = Machine::new(&mut fs, false);
        let mut regs = machine.load(&[main], &[]).unwrap();
        let span = machine.vm.stack_range().unwrap();
        let p = span.start + 19 * PAGE;
        let c = p + 5 * PAGE;
        let count = machine.family.count();
        machine.vm.page_probe = Some(|op, _, _, _| op != crate::context::COMMIT);
        let fork = [SIGCHLD | CHILD_TID | PARENT_TID, 0, p, c, 0, 0];
        assert_eq!(machine.fork_process(&regs, fork), Err(12));
        assert_eq!(machine.family.count(), count);
        assert_eq!(machine.vm.word(p), Ok(0));
        assert_eq!(machine.vm.word(c), Ok(0));
        machine.vm.page_probe = None;
        let child = machine.fork_process(&regs, fork).unwrap();
        assert_eq!(machine.vm.word(p), Ok(child));
        regs.rax = child;
        machine.rotate(&mut regs, false).unwrap();
        assert_eq!(machine.family.pid(), child);
        assert_eq!(machine.vm.word(c), Ok(child));
        let at = span.start + 44 * PAGE;
        regs.rax = 10;
        assert_eq!(machine.syscall(&mut regs, [at, PAGE, 1, 0, 0, 0]), Ok(0));
        assert_eq!(machine.primary_fault(at, 6), PrimaryFault::Denied);
        regs.rax = 11;
        assert_eq!(machine.syscall(&mut regs, [at, PAGE, 0, 0, 0, 0]), Ok(0));
        assert_eq!(machine.primary_fault(at, 4), PrimaryFault::Denied);
        regs.rax = 9;
        assert_eq!(machine.syscall(&mut regs, [at, PAGE, 3, 0x32, u64::MAX, 0]), Ok(at));
        machine.vm.write(at, b"new").unwrap();
        assert_eq!(machine.primary_fault(at, 6), PrimaryFault::Failed);
        assert_eq!(machine.vm.read(at, 3).unwrap(), b"new");
        machine.exit = Some(0);
        machine.rotate(&mut regs, false).unwrap();
        assert_eq!(machine.family.pid(), 1);
        assert_eq!(machine.vm.word(c), Ok(0));
        assert_eq!(machine.vm.read(at, 3).unwrap(), [0; 3]);
        assert_eq!(machine.primary_fault(at, 6), PrimaryFault::Resolved);
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn child_executes_only_the_mounted_helper_with_its_original_linker() {
        use crate::image::command::{INTERPRETER, tests::helper_fixture};
        use alloc::sync::Arc;
        let (mut fs, main) = Store::from_command(Arc::new(helper_fixture())).unwrap();
        let path = "/opt/hello/report";
        let mut m = Machine::new(&mut fs, false);
        let mut regs = m.load(core::slice::from_ref(&main), &[]).unwrap();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"/opt/hello/report\0").unwrap();
        m.vm.put(p + 128, p).unwrap();
        let id = m.fork_process(&regs, [SIGCHLD, 0, 0, 0, 0, 0]).unwrap();
        regs.rax = id;
        m.rotate(&mut regs, false).unwrap();
        assert_eq!(m.family.pid(), id);
        use crate::image::command::passes::{Counts, take};
        take();
        assert_eq!(m.execve(&mut regs, p, p + 128, 0), Ok(0));
        // The helper is checked before the address-space exchange and
        // again during load, followed by the pinned command linker.
        assert_eq!(take(), Counts { borrowed: 3, ..Counts::default() });
        assert_eq!(m.fs.resolve("/proc/self/exe").unwrap(), path);
        assert_eq!(m.vm.read(regs.rip, 1).unwrap(), [0xcc]);
        let aux = m.fs.file("/proc/self/auxv").unwrap();
        let entry = aux
            .chunks_exact(16)
            .find(|row| row[..8] == 9u64.to_le_bytes())
            .unwrap();
        let entry = u64::from_le_bytes(entry[8..].try_into().unwrap());
        assert_eq!(m.vm.read(entry, 1).unwrap(), [0xc3]);
        assert!(m.vm.write(entry, &[0]).is_err());
        m.exit = Some(23);
        m.rotate(&mut regs, false).unwrap();
        assert_eq!(m.family.pid(), 1);
        assert_eq!(m.fs.resolve("/proc/self/exe").unwrap(), main);
        assert_eq!(m.wait4([id, p + 64, 0, 0, 0, 0]), Ok(id));
        assert_eq!(m.vm.word(p + 64), Ok(23 << 8));

        let copy = m.fs.file(path).unwrap().to_vec();
        m.fs.insert("/tmp/copy", copy);
        m.fs.modes.insert("/tmp/copy".into(), 0o555);
        for denied in ["/tmp/copy", INTERPRETER] {
            m.vm.write(p, format!("{denied}\0").as_bytes()).unwrap();
            assert_eq!(m.execve(&mut regs, p, 0, 0), Err(13));
        }
        m.vm.write(p, b"/opt/hello/report\0").unwrap();
        let linker = m.fs.file(INTERPRETER).unwrap();
        m.fs.insert(INTERPRETER, linker.to_vec());
        assert_eq!(m.execve(&mut regs, p, 0, 0), Err(8));
        m.fs.files.insert(INTERPRETER.into(), linker);
        m.fs.modes.insert(path.into(), 0o444);
        assert_eq!(m.execve(&mut regs, p, 0, 0), Err(13));
        m.fs.modes.insert(path.into(), 0o555);
        crate::store::edit(m.fs.files.get_mut(path).unwrap()).unwrap()[256] ^= 1;
        assert_eq!(m.execve(&mut regs, p, 0, 0), Err(13));
        m.fs.insert(path, b"#!/bin/true\n".to_vec());
        assert_eq!(m.execve(&mut regs, p, 0, 0), Err(13));
        assert_eq!(m.fs.resolve("/proc/self/exe").unwrap(), main);
        assert!(m.exit.is_none());
    }

    #[test]
    fn a_helper_can_detach_without_changing_its_parent_or_other_groups() {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let mut r = Registers::default();
        assert_eq!(m.family.groups(112, 0, 0), Err(1));
        let child = m.fork_process(&r, [17, 0, 0, 0, 0, 0]).unwrap();
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.family.groups(111, 0, 0), Ok(1));
        assert_eq!(m.family.groups(112, 0, 0), Ok(child));
        assert_eq!(m.family.groups(124, 0, 0), Ok(child));
        assert_eq!(m.family.groups(124, 1, 0), Ok(1));
        assert_eq!(m.family.groups(112, 0, 0), Err(1));
        assert_eq!(m.family.groups(109, 0, 1), Err(1));
        m.rotate(&mut r, true).unwrap();
        assert_eq!(m.family.groups(121, child, 0), Ok(child));
        assert_eq!(m.family.groups(109, child, 1), Err(1));
        assert_eq!(m.wait4([0, 0, WNOHANG, 0, 0, 0]), Err(10));
        m.rotate(&mut r, true).unwrap();
        m.exit = Some(0);
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.wait4([child.wrapping_neg(), 0, 0, 0, 0, 0]), Ok(child));
    }

    #[test]
    fn execve_accepts_long_ninja_recipes_but_keeps_path_and_env_limits() {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let cap = crate::stack::MAX_ARG_STRING;
        let p = m.vm.allocate((cap + 8192) as u64, 4096, 3).unwrap();
        // Start unaligned. The first two bytes and the NUL live on different pages.
        let line = p + 4094;
        m.vm.put(p, line).unwrap();
        m.vm.write(line, &vec![b'x'; cap]).unwrap();
        assert_eq!(m.vm.string(line), Err(36));
        let mut total = MAX_ARG_BYTES;
        assert_eq!(m.arguments(p, &mut total), Err(7));
        m.vm.write(line + cap as u64 - 1, &[0]).unwrap();
        let mut remaining = cap;
        assert_eq!(
            m.arguments(p, &mut remaining).unwrap(),
            ["x".repeat(cap - 1)]
        );
        assert_eq!(remaining, 0);
        assert_eq!(m.arguments(p, &mut remaining), Err(7));
        let mut short = cap - 1;
        assert_eq!(m.arguments(p, &mut short), Err(7));
        assert_eq!(m.vm.argument(p + cap as u64 + 8192, 128), Err(14));
    }

    #[test]
    fn credentials_are_unprivileged_and_validated_before_output() {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        for n in [118, 120] {
            let mut r = Registers {
                rax: n,
                ..Default::default()
            };
            m.vm.put(p, 0).unwrap();
            assert_eq!(m.syscall(&mut r, [p, p + 4, 0, 0, 0, 0]), Err(14));
            assert_eq!(m.vm.word(p), Ok(0));
            assert_eq!(m.syscall(&mut r, [p, p + 4, p + 8, 0, 0, 0]), Ok(0));
            assert_eq!(m.vm.read(p, 12).unwrap(), 1000u32.to_le_bytes().repeat(3));
            r.rax = n - 1;
            assert_eq!(m.syscall(&mut r, [1000, u64::MAX, 1000, 0, 0, 0]), Ok(0));
            assert_eq!(m.syscall(&mut r, [0, u64::MAX, 1000, 0, 0, 0]), Err(1));
        }
    }
    #[test]
    fn fork_returns_in_both_branches_and_wait_preserves_parent_memory() {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.put(p, 42).unwrap();
        let mut r = Registers::default();
        let id = m.fork_process(&r, [17, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.wait4([id, 0, WNOHANG, 0, 0, 0]), Ok(0));
        r.rax = id;
        m.rotate(&mut r, false).unwrap();
        assert_eq!(
            (m.family.pid(), m.family.parent(), m.tid, r.rax),
            (id, 1, id, 0)
        );
        m.vm.put(p, 17).unwrap();
        m.rotate(&mut r, true).unwrap();
        assert_eq!((m.family.pid(), r.rax), (1, id));
        assert_eq!(m.vm.word(p), Ok(42));
        assert_eq!(m.wait4([id, p + 8, 0, p + 64, 0, 0]), Ok(0));
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.vm.word(p), Ok(17));
        m.exit = Some(33);
        m.rotate(&mut r, false).unwrap();
        assert_eq!((r.rax, m.family.count()), (id, 0));
        assert_eq!(m.vm.word(p + 8), Ok(33 << 8));
        assert_eq!(m.wait4([id, 0, 0, 0, 0, 0]), Err(10));
    }

    #[test]
    fn remapping_an_inherited_file_after_exec_shares_live_pages_and_retains_fd_access() {
        const PAGE: u64 = 4096;
        let mut store = Store::new();
        store.insert("/bin/tool", sample());
        store.insert("/home/buffer", vec![0; 12288]);
        let mut m = Machine::new(&mut store, false);
        let p = m.vm.allocate(PAGE, PAGE, 3).unwrap();
        m.vm.write(p, b"/bin/tool\0buffer\0").unwrap();
        let rw = m.files(2, [p + 10, 2, 0, 0, 0, 0]).unwrap();
        let ro = m.files(2, [p + 10, 0, 0, 0, 0, 0]).unwrap();
        let parent = m.mmap([0, PAGE, 3, 1, rw, PAGE]).unwrap();
        m.vm.put(parent + 8, 42).unwrap();
        let mut regs = Registers::default();
        let id = m.fork_process(&regs, [SIGCHLD, 0, 0, 0, 0, 0]).unwrap();
        regs.rax = id;
        m.rotate(&mut regs, false).unwrap();
        m.execve(&mut regs, p, 0, 0).unwrap();
        assert_eq!(m.mmap([0, PAGE, 3, 1, ro, PAGE]), Err(13));
        let child = m.mmap([0, 3 * PAGE, 3, 1, rw, 0]).unwrap();
        assert_ne!(parent, child + PAGE);
        assert_eq!(m.vm.word(child + PAGE + 8), Ok(42));
        assert_eq!(m.vm.word(child + 8), Ok(0));
        assert_eq!(m.vm.word(child + 2 * PAGE + 8), Ok(0));
        let private = m.mmap([0, PAGE, 3, 2, ro, PAGE]).unwrap();
        m.vm.put(private + 8, 123).unwrap();
        assert_eq!(m.vm.word(child + PAGE + 8), Ok(42));
        let read_only = m.mmap([0, PAGE, 1, 1, ro, PAGE]).unwrap();
        assert_eq!(m.vm.protect(read_only, PAGE, 3), Err(13));
        assert_eq!(m.vm.protect(child + PAGE, PAGE, 7), Err(13));
        m.files(3, [rw, 0, 0, 0, 0, 0]).unwrap();
        m.vm.put(child + PAGE + 8, 64).unwrap();
        assert_eq!(m.vm.word(read_only + 8), Ok(64));
        m.rotate(&mut regs, true).unwrap();
        assert_eq!(m.family.pid(), 1);
        assert_eq!(m.vm.word(parent + 8), Ok(64));
        m.vm.put(parent + 8, 71).unwrap();
        m.vm.release(parent, PAGE).unwrap();
        m.rotate(&mut regs, true).unwrap();
        assert_eq!(m.vm.word(child + PAGE + 8), Ok(71));
        assert_eq!(m.vm.word(private + 8), Ok(123));
    }

    #[test]
    fn inherited_proc_descriptors_keep_the_opening_image_after_child_exec() {
        let mut tree = Store::new();
        tree.insert("/bin/parent", sample());
        tree.insert("/bin/child", sample());
        tree.links.insert("/tmp/me".into(), "/proc/self".into());
        let mut m = Machine::new(&mut tree, false);
        let mut regs = m.load(&["/bin/parent".into()], &[]).unwrap();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"/tmp/me/cmdline\0").unwrap();
        m.vm.write(p + 32, b"/proc/self/auxv\0").unwrap();
        let cmd = m.files(2, [p, 0, 0, 0, 0, 0]).unwrap();
        let dup = m.files(32, [cmd, 0, 0, 0, 0, 0]).unwrap();
        let aux = m.files(2, [p + 32, 0, 0, 0, 0, 0]).unwrap();
        let original = m.fs.file("/proc/self/auxv").unwrap();
        m.vm.write(p + 64, b"/bin/child\0").unwrap();
        m.vm.write(p + 96, b"child\0").unwrap();
        m.vm.put(p + 128, p + 96).unwrap();
        let pid = m.fork_process(&regs, [17, 0, 0, 0, 0, 0]).unwrap();
        regs.rax = pid;
        m.rotate(&mut regs, false).unwrap();
        assert_eq!(m.family.pid(), pid);
        m.execve(&mut regs, p + 64, p + 128, 0).unwrap();

        let q = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(q, b"/tmp/me/cmdline\0").unwrap();
        let fresh = m.files(2, [q, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(0, [fresh, q, 32, 0, 0, 0]), Ok(6));
        assert_eq!(m.vm.read(q, 6).unwrap(), b"child\0");
        assert_eq!(m.files(0, [dup, q, 5, 0, 0, 0]), Ok(5));
        assert_eq!(m.vm.read(q, 5).unwrap(), b"/bin/");
        assert!(Rc::ptr_eq(&original, &m.file_data(aux as i32).unwrap()));
        assert!(!Rc::ptr_eq(&original, &m.fs.file("/proc/self/auxv").unwrap()));
        m.vm.write(q, b"\0").unwrap();
        m.files(5, [cmd, q + 128, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.vm.word(q + 128 + 48), Ok(12));
        m.files(262, [cmd, q, q + 128, 0x1000, 0, 0]).unwrap();
        assert_eq!(m.vm.word(q + 128 + 48), Ok(12));
        m.files(332, [cmd, q, 0x1000, 0x7ff, q + 128, 0]).unwrap();
        assert_eq!(m.vm.word(q + 128 + 40), Ok(12));
        m.vm.write(q, format!("/proc/self/fd/{cmd}\0").as_bytes()).unwrap();
        assert_eq!(m.files(89, [q, q + 128, 64, 0, 0, 0]), Ok(18));
        assert_eq!(m.vm.read(q + 128, 18).unwrap(), b"/proc/self/cmdline");
        assert_eq!(m.fs.resolve("/proc/self/exe").unwrap(), "/bin/child");

        m.rotate(&mut regs, false).unwrap();
        assert_eq!(m.family.pid(), 1);
        assert_eq!(m.fs.resolve("/proc/self/exe").unwrap(), "/bin/parent");
        assert_eq!(m.files(0, [cmd, p, 32, 0, 0, 0]), Ok(7));
        assert_eq!(m.vm.read(p, 7).unwrap(), b"parent\0");
    }

    #[test]
    fn child_can_exec_before_parent_resumes_and_cloexec_is_per_descriptor() {
        let mut s = Store::new();
        s.insert("/bin/tool", sample());
        let mut m = Machine::new(&mut s, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"/bin/tool\0user-name\0").unwrap();
        m.vm.put(p + 32, p + 10).unwrap();
        let mut regs = Registers::default();
        assert_eq!(m.files(292, [1, 25, 0x80000, 0, 0, 0]), Ok(25));
        assert_eq!(m.files(33, [25, 26, 0, 0, 0, 0]), Ok(26));
        assert_eq!(m.files(33, [26, 27, 0, 0, 0, 0]), Ok(27));
        let id = m.fork_process(&regs, [0x4111, 0, 0, 0, 0, 0]).unwrap();
        regs.rax = id;
        m.rotate(&mut regs, false).unwrap();
        assert_eq!(m.family.pid(), id);
        m.rotate(&mut regs, true).unwrap();
        assert_eq!(m.family.pid(), id);
        assert_eq!(m.files(436, [27, u64::MAX, 6, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(72, [27, 1, 0, 0, 0, 0]), Ok(1));
        m.execve(&mut regs, p, p + 32, 0).unwrap();
        assert!(!m.fds.contains_key(&27));
        assert_eq!(m.vm.read(regs.rip, 1), Ok(vec![0xcc]));
        assert!(!m.fds.contains_key(&25) && m.fds.contains_key(&26));
        assert_eq!(&**m.fs.file("/proc/self/cmdline").unwrap(), b"user-name\0");
        m.rotate(&mut regs, false).unwrap();
        assert_eq!((regs.rax, m.family.pid()), (id, 1));
        assert!(m.fds.contains_key(&25));
        assert_eq!(m.files(72, [27, 1, 0, 0, 0, 0]), Ok(0));
        assert!(!m.fs.files.contains_key("/proc/self/cmdline"));
        m.rotate(&mut regs, true).unwrap();
        m.exit = Some(0);
        m.rotate(&mut regs, false).unwrap();
        assert_eq!(m.wait4([id, 1, 0, 0, 0, 0]), Err(14));
        assert_eq!(m.wait4([id, 0, 0, 0, 0, 0]), Ok(id));
    }

    #[test]
    fn reexecuting_proc_self_exe_after_private_edits_restores_original_file_pages() {
        let mut s = Store::new();
        let mut data = sample();
        data.resize(8192, 0x45);
        for at in [96, 104] {
            data[at..at + 8].copy_from_slice(&8192u64.to_le_bytes());
        }
        s.insert("/bin/tool", data);
        let mut m = Machine::new(&mut s, false);
        let mut regs = m.load(&["/bin/tool".into()], &[]).unwrap();
        let first = regs.rip;
        for edit in [false, true] {
            if edit {
                m.vm.protect(first - 128, 4096, 3).unwrap();
                m.vm.write(first, &[0x45]).unwrap();
                m.vm.protect(first - 128, 4096, 5).unwrap();
            }
            let arg = m.vm.allocate(4096, 4096, 3).unwrap();
            m.vm.write(arg, b"/proc/self/exe\0").unwrap();
            m.vm.put(arg + 32, arg).unwrap();
            m.execve(&mut regs, arg, arg + 32, 0).unwrap();
            assert_eq!(regs.rip, first);
            assert_eq!(m.vm.read(first, 1), Ok(vec![0xcc]));
            assert!(m.vm.write(first, &[0x45]).is_err());
            assert_eq!(m.fs.resolve("/proc/self/exe").unwrap(), "/bin/tool");
        }
    }

    #[test]
    fn spawn_preserves_writes_before_exec_but_separates_the_new_image() {
        let mut s = Store::new();
        let low = 4u64 << 20;
        let mut file = sample();
        file[16] = 2;
        file[24..32].copy_from_slice(&(low + 128).to_le_bytes());
        file[80..88].copy_from_slice(&low.to_le_bytes());
        s.insert("/bin/cc1", file.clone());
        file[56] = 2;
        file[120] = 3;
        file[128..136].copy_from_slice(&240u64.to_le_bytes());
        file[152..160].copy_from_slice(&8u64.to_le_bytes());
        file[240..248].copy_from_slice(b"/no/ldx\0");
        s.insert("/bin/invalid", file);
        let mut m = Machine::new(&mut s, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"/bin/cc1\0/bin/invalid\0").unwrap();
        m.vm.map(low, 4096, 3).unwrap();
        m.vm.put(low + 128, 42).unwrap();
        let mut r = Registers::default();
        r.ymm_hi.fill(0x11);
        let pid = m
            .fork_process(&r, [VM | VFORK | SIGCHLD, p + 4096, 0, 0, 0, 0])
            .unwrap();
        r.rax = pid;
        m.rotate(&mut r, false).unwrap();
        assert_eq!((m.family.pid(), r.rsp), (pid, p + 4096));
        assert_eq!(r.ymm_hi, [0x11; 256]);
        r.ymm_hi.fill(0x22);
        m.vm.put(low + 128, 17).unwrap();
        assert_eq!(m.execve(&mut r, p + 9, 0, 0), Err(8));
        assert_eq!(r.ymm_hi, [0x22; 256]);
        assert_eq!(m.vm.word(low + 128), Ok(17));
        assert_eq!(m.execve(&mut r, p, 0, 0), Ok(0));
        assert_eq!(r.ymm_hi, [0; 256]);
        assert_eq!(r.rip, low + 128);
        assert_eq!(m.vm.read(r.rip, 1), Ok(vec![0xcc]));
        assert!(m.vm.put(r.rip, 0).is_err());
        m.rotate(&mut r, false).unwrap();
        assert_eq!((r.rax, m.family.pid()), (pid, 1));
        assert_eq!(r.ymm_hi, [0x11; 256]);
        assert_eq!(m.vm.word(low + 128), Ok(17));
        m.rotate(&mut r, true).unwrap();
        assert_eq!(m.vm.read(r.rip, 1), Ok(vec![0xcc]));
        m.exit = Some(0);
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.wait4([pid, p, 0, 0, 0, 0]), Ok(pid));
        assert_eq!(m.vm.word(low + 128), Ok(17));
    }

    #[test]
    fn rejected_exec_keeps_running_image_and_rejects_unsupported_clone_flags() {
        let mut s = Store::new();
        let mut file = sample();
        // A valid main ELF that asks for an unavailable interpreter.
        file[56] = 2;
        file[120] = 3;
        file[128..136].copy_from_slice(&240u64.to_le_bytes());
        file[152..160].copy_from_slice(&8u64.to_le_bytes());
        file[240..248].copy_from_slice(b"/no/ldx\0");
        s.insert("/bin/invalid", file);
        let mut m = Machine::new(&mut s, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"/bin/invalid\0").unwrap();
        let mut regs = Registers::default();
        assert_eq!(m.execve(&mut regs, p, 0, 0), Err(8));
        assert_eq!(m.vm.string(p).unwrap(), "/bin/invalid");
        assert_eq!(m.fork_process(&regs, [VM | 17, 0, 0, 0, 0, 0]), Err(38));
        assert_eq!(
            m.fork_process(&regs, [17 | PARENT_TID, 0, 1, 0, 0, 0]),
            Err(14)
        );
        assert_eq!(m.family.count(), 0);
    }

    #[test]
    fn dup2_and_fork_share_pipe_endpoints_and_file_positions() {
        let mut s = Store::new();
        s.insert("/home/data", b"hello".to_vec());
        let mut m = Machine::new(&mut s, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"data\0").unwrap();
        let fd = m.files(2, [p, 0, 0, 0, 0, 0]).unwrap();
        let other = m.files(32, [fd, 0, 0, 0, 0, 0]).unwrap();
        m.files(0, [fd, p, 3, 0, 0, 0]).unwrap();
        m.files(0, [other, p + 3, 2, 0, 0, 0]).unwrap();
        assert_eq!(m.vm.read(p, 5).unwrap(), b"hello");
        m.event_syscall(22, [p, 0, 0, 0, 0, 0]).unwrap();
        let pair = m.vm.word(p).unwrap();
        let (reader, writer) = (pair as u32 as u64, pair >> 32);
        assert_eq!(m.files(33, [writer, 1, 0, 0, 0, 0]), Ok(1));
        m.files(3, [writer, 0, 0, 0, 0, 0]).unwrap();
        m.vm.write(p, b"child").unwrap();
        let mut regs = Registers::default();
        let pid = m.fork_process(&regs, [17, 0, 0, 0, 0, 0]).unwrap();
        m.rotate(&mut regs, false).unwrap();
        assert_eq!(m.files(1, [1, p, 5, 0, 0, 0]), Ok(5));
        m.exit = Some(0);
        m.rotate(&mut regs, false).unwrap();
        assert_eq!(m.wait4([pid, 0, 0, 0, 0, 0]), Ok(pid));
        assert_eq!(m.files(0, [reader, p + 32, 8, 0, 0, 0]), Ok(5));
        assert_eq!(m.vm.read(p + 32, 5).unwrap(), b"child");
        assert_eq!(m.files(0, [reader, p, 8, 0, 0, 0]), Err(11));
        m.files(3, [1, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(0, [reader, p, 8, 0, 0, 0]), Ok(0));
    }
}
