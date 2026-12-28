//! Fixed classes of resolved lookups and rejected private-root requests.
//! Never fetch additional guest bytes, hold a pathname, or intermingle
//! a parent's and a child's operations.
use core::fmt;

#[derive(Clone, Copy, Debug)]
pub(in crate::runtime) enum Operation {
    Open,
    Metadata,
    Access,
}

#[derive(Clone, Copy, Debug)]
enum Target {
    Proc,
    TaskList,
    Task,
    Files,
    Status,
    Namespace,
    UserMap,
    ProcOther,
    Drm,
    Cpu,
    System,
    Device,
    Other,
}

impl Target {
    fn classify(path: &str) -> Self {
        match path {
            "/proc" | "/proc/self" => Self::Proc,
            "/proc/self/task" => Self::TaskList,
            "/proc/self/status" => Self::Status,
            "/proc/self/uid_map" | "/proc/self/gid_map" | "/proc/self/setgroups" => Self::UserMap,
            "/proc/self/fd" => Self::Files,
            "/proc/self/ns" => Self::Namespace,
            "/proc/cpuinfo" => Self::Cpu,
            "/dev/dri" | "/sys/class/drm" => Self::Drm,
            key if key.starts_with("/proc/self/task/") => Self::Task,
            key if key.starts_with("/proc/self/fd/") => Self::Files,
            key if key.starts_with("/proc/self/ns/") => Self::Namespace,
            key if key.starts_with("/proc/") => Self::ProcOther,
            key if key.starts_with("/sys/devices/system/cpu/") => Self::Cpu,
            key if key.starts_with("/dev/dri/") || key.starts_with("/sys/class/drm/") => Self::Drm,
            key if key.starts_with("/sys/") => Self::System,
            key if key.starts_with("/dev/") => Self::Device,
            _ => Self::Other,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(in crate::runtime) struct History {
    entries: [Option<(Operation, Target)>; 8],
    next: u8,
    pub(in crate::runtime) capset: Option<crate::runtime::capabilities::Rejected>,
}

impl History {
    pub(in crate::runtime) fn observe(&mut self, op: Operation, path: &str) {
        self.entries[self.next as usize] = Some((op, Target::classify(path)));
        self.next = (self.next + 1) % self.entries.len() as u8;
    }
}

impl fmt::Display for History {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (earlier, latest) = self.entries.split_at(self.next as usize);
        let mut empty = true;
        for (op, target) in latest.iter().chain(earlier).flatten() {
            if !empty {
                f.write_str(",")?;
            }
            write!(f, "{op:?}/{target:?}")?;
            empty = false;
        }
        if empty {
            f.write_str("none")?;
        }
        if let Some(reason) = self.capset {
            write!(f, " capset_denied={reason:?}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::*;

    #[test]
    fn ordered_fixed_labels_drop_unknown_names_and_old_entries() {
        let mut history = History::default();
        assert_eq!(history.to_string(), "none");
        for _ in 0..8 {
            history.observe(Operation::Open, "/proc/self/fd/77");
        }
        for key in [
            "/proc",
            "/proc/self/task",
            "/proc/self/task/42",
            "/proc/self/ns/user",
            "/sys/devices/system/cpu/cpu0",
            "/dev/dri/renderD128",
            "/proc/self/fd-unrelated",
            "/private/secret",
        ] {
            history.observe(Operation::Access, key);
        }
        assert_eq!(
            history.to_string(),
            "Access/Proc,Access/TaskList,Access/Task,Access/Namespace,Access/Cpu,Access/Drm,Access/ProcOther,Access/Other"
        );
        history.observe(Operation::Metadata, "/proc/self/uid_map");
        assert_eq!(
            history.to_string(),
            "Access/TaskList,Access/Task,Access/Namespace,Access/Cpu,Access/Drm,Access/ProcOther,Access/Other,Metadata/UserMap"
        );
        assert!(core::mem::size_of::<History>() <= 24);
    }
}
