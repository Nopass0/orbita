//! Private process and task status and maps. Each read-only description pins a
//! consistent snapshot, even if an inherited fd outlives the selected TID.
use super::{Bytes, Machine, Result, proc_tasks::TASKS};
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use crate::runtime::signals::Local;
use alloc::rc::Rc;

pub(super) const STATUS: &str = "/proc/self/status";
pub(super) const MAPS: &str = "/proc/self/maps";
pub(super) const THREAD_SELF: &str = "/proc/thread-self";

fn decimal(value: &str) -> Option<u64> {
    if value.starts_with('0') || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse::<u32>().ok().map(u64::from)
}

pub(super) fn task_file_name(path: &str) -> bool {
    matches!(path, STATUS | MAPS) || task_file(path).is_some()
}

fn task_file(path: &str) -> Option<u64> {
    let (tid, leaf) = path.strip_prefix("/proc/self/task/")?.split_once('/')?;
    matches!(leaf, "status" | "maps").then_some(())?;
    decimal(tid)
}

impl Machine<'_> {
    // Resolve ordinary in-tree symlinks first. Never put a changing
    // thread-self link or a process snapshot into the shared overlay.
    pub(super) fn resolve_proc(&self, path: &str) -> Result<String> {
        let resolved = self.resolve_file(path)?;
        let Some(tail) = resolved.strip_prefix("/proc/") else {
            return Ok(resolved);
        };
        let (base, rest) = tail.split_at(tail.find('/').unwrap_or(tail.len()));
        let path = if base == "thread-self" {
            format!("{TASKS}/{}{rest}", self.tid)
        } else if decimal(base) == Some(self.family.local_pid()) {
            // Only the current group. A child cannot read its parent's
            // live state or any file in another application's tree.
            format!("/proc/self{rest}")
        } else {
            return Ok(resolved);
        };
        if path.len() > 4096 {
            return Err(36);
        }
        Ok(path)
    }

    pub(super) fn thread_target(&self) -> String {
        format!("{}/task/{}", self.family.local_pid(), self.tid)
    }

    fn status_local(&self, tid: u64) -> Option<&Local> {
        if tid == self.tid {
            Some(&self.local)
        } else {
            self.tasks.inactive_local(tid)
        }
    }

    pub(super) fn task_file_tid(&self, path: &str) -> Option<u64> {
        let tid = if matches!(path, STATUS | MAPS) {
            self.family.local_pid()
        } else {
            task_file(path)?
        };
        self.status_local(tid).map(|_| tid)
    }

    pub(super) fn status_snapshot(&self, tid: u64) -> Result<Bytes> {
        let local = self.status_local(tid).ok_or(2)?;
        let (uid, gid) = self.family.userns().ids();
        let pid = self.family.local_pid();
        let parent = self.family.local_parent();
        let threads = self.tasks.siblings().len() + 1;
        let nnp = u8::from(local.no_new_privs);
        let caps = local.private.grants(&self.family);
        #[cfg(not(feature = "tools"))]
        let filters = local.filters.count();
        #[cfg(feature = "tools")]
        let filters = 0;
        let mode = if filters == 0 { 0 } else { 2 };
        let mut data = b"Name:\t".to_vec();
        // comm is a byte string. Preserve non-ASCII bytes without letting
        // a name introduce a second line or hide selected policy fields.
        for b in local.name {
            match b {
                0 => break,
                b'\\' => data.extend_from_slice(b"\\\\"),
                b'\n' => data.extend_from_slice(b"\\n"),
                b'\r' => data.extend_from_slice(b"\\r"),
                b'\t' => data.extend_from_slice(b"\\t"),
                _ => data.push(b),
            }
        }
        let cpus = self.affinity_mask();
        let list = crate::runtime::system::cpu::list(cpus);
        data.extend_from_slice(
            format!(
                "\nTgid:\t{pid}\nPid:\t{tid}\nPPid:\t{parent}\n\
                Uid:\t{uid}\t{uid}\t{uid}\t{uid}\nGid:\t{gid}\t{gid}\t{gid}\t{gid}\n\
                NStgid:\t{pid}\nNSpid:\t{tid}\n\
                Threads:\t{threads}\n\
                CapInh:\t{inh:016x}\nCapPrm:\t{prm:016x}\nCapEff:\t{eff:016x}\n\
                CapBnd:\t{bnd:016x}\nCapAmb:\t{amb:016x}\n\
                NoNewPrivs:\t{nnp}\n\
                Seccomp:\t{mode}\nSeccomp_filters:\t{filters}\n\
                Cpus_allowed:\t{cpus:08x}\nCpus_allowed_list:\t{list}\n",
                inh = caps.inheritable,
                prm = caps.permitted,
                eff = caps.effective,
                bnd = caps.bounding,
                amb = caps.ambient,
            )
            .as_bytes(),
        );
        Ok(Rc::new(data.into()))
    }
}

#[cfg(test)]
mod tests;
