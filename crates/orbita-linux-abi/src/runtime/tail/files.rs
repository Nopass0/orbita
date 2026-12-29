//! Fixed classes of resolved lookups and rejected private-root requests.
//! Never fetch additional guest bytes, hold a pathname, or intermingle
//! a parent's and a child's operations.
use core::fmt;

#[derive(Clone, Copy, Debug)]
pub(in crate::runtime) enum Operation {
    Open,
    Metadata,
    Access,
    AccessRead,
    AccessWrite,
    AccessExec,
    AccessMixed,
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
    Program,
    ProgramDir,
    ProgramData,
    Install,
    Binary,
    Library,
    Shared,
    Release,
    Config,
    Runtime,
    Temporary,
    Persistent,
    Home,
    Profile,
    UserData,
    UserCache,
    Other,
}

impl Target {
    // Only access probes use the extra classes. Work on the existing
    // resolved name and in-tree executable link. Neither survives here.
    fn access(path: &str, program: Option<&str>) -> Self {
        if let Some(image) = program {
            if image == path {
                return Self::Program;
            }
            if let Some((dir, _)) = image.rsplit_once('/')
                && dir.starts_with("/opt/")
                && (path == dir || path.strip_prefix(dir).is_some_and(|p| p.starts_with('/')))
            {
                return match path.rsplit_once('.') {
                    Some((_, "pak" | "dat" | "bin" | "json")) => Self::ProgramData,
                    Some((_, "so")) => Self::Library,
                    _ => Self::ProgramDir,
                };
            }
        }
        match path {
            "/etc/os-release" | "/usr/lib/os-release" | "/etc/lsb-release"
            | "/etc/debian_version" => Self::Release,
            "/dev/shm" | "/var/tmp" => Self::Temporary,
            _ if path.starts_with("/dev/shm/") || path.starts_with("/var/tmp/") => Self::Temporary,
            "/var/run" => Self::Runtime,
            _ if path.starts_with("/var/run/") => Self::Runtime,
            _ if path.starts_with("/home/") => {
                let name = path.strip_prefix("/home/user/").unwrap_or(&path[6..]);
                match name.split('/').next() {
                    Some(".config") => Self::Profile,
                    Some(".local") => Self::UserData,
                    Some(".cache") => Self::UserCache,
                    _ => Self::Home,
                }
            }
            _ => match path.strip_prefix('/').and_then(|p| p.split('/').next()) {
                Some("opt") => Self::Install,
                Some("bin" | "sbin") => Self::Binary,
                Some("lib" | "lib32" | "lib64") => Self::Library,
                Some("usr") => match path.split('/').nth(2) {
                    Some("bin" | "sbin") => Self::Binary,
                    Some("lib" | "lib32" | "lib64") => Self::Library,
                    Some("share") => Self::Shared,
                    _ => Self::Install,
                },
                Some("home" | "root") => Self::Home,
                Some("tmp") => Self::Temporary,
                Some("run") => Self::Runtime,
                Some("var") => Self::Persistent,
                Some("etc") => Self::Config,
                _ => Self::classify(path),
            },
        }
    }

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

// Store only the cause of the last resource refusal and the ancillary
// categories of the two latest completed local receives in this process.
// Never store a pid, payload byte, length, pointer or descriptor number.
#[derive(Clone, Copy, Debug)]
pub(in crate::runtime) enum Pressure {
    ThreadLimit,
    ProcessLimit,
    FamilyLimit,
    PrivatePidLimit,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::runtime) enum Control {
    None,
    Rights,
    Credentials,
    Both,
    Truncated,
    Closed,
}

#[derive(Clone, Copy, Default)]
pub(in crate::runtime) struct History {
    entries: [Option<(Operation, Target)>; 8],
    next: u8,
    pub(in crate::runtime) pressure: Option<Pressure>,
    unix: [Option<Control>; 2],
    pub(in crate::runtime) capset: Option<crate::runtime::capabilities::Rejected>,
}

impl History {
    pub(in crate::runtime) fn received(&mut self, rights: bool, credentials: bool, truncated: bool, closed: bool) {
        let kind = match (rights, credentials, truncated) {
            (_, _, true) => Control::Truncated,
            (true, true, _) => Control::Both,
            (true, false, _) => Control::Rights,
            (false, true, _) => Control::Credentials,
            _ if closed => Control::Closed,
            _ => Control::None,
        };
        self.unix = [self.unix[1], Some(kind)];
    }

    pub(in crate::runtime) fn observe(&mut self, op: Operation, path: &str) {
        self.record(op, Target::classify(path));
    }

    pub(in crate::runtime) fn access(&mut self, path: &str, mask: u64, program: Option<&str>) {
        let op = match mask as u32 {
            0 => Operation::Access,
            1 => Operation::AccessExec,
            2 => Operation::AccessWrite,
            4 => Operation::AccessRead,
            _ => Operation::AccessMixed,
        };
        self.record(op, Target::access(path, program));
    }

    fn record(&mut self, op: Operation, target: Target) {
        self.entries[self.next as usize] = Some((op, target));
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
        if let Some(reason) = self.pressure {
            write!(f, " clone_eagain={reason:?}")?;
        }
        if let Some(last) = self.unix[1] {
            f.write_str(" unix_control=")?;
            if let Some(prior) = self.unix[0] {
                write!(f, "{prior:?},")?;
            }
            write!(f, "{last:?}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::*;

    #[test]
    fn access_distinguishes_modes_and_mounts_without_user_supplied_strings() {
        let mut history = History::default();
        let image = "/opt/private/private";
        for (name, mask) in [
            (image, 1),
            ("/opt/private/locales/secret.pak", 4),
            ("/opt/private/secret", 0),
            ("/opt/private-other/secret", 0),
            ("/home/user/.config/secret", 2),
            ("/home/.cache/private", 6),
            ("/etc/os-release", 0),
            ("/tmp/private", 4),
        ] {
            history.access(name, mask, Some(image));
        }
        assert_eq!(
            history.to_string(),
            concat!(
                "AccessExec/Program,AccessRead/ProgramData,Access/ProgramDir,Access/Install,",
                "AccessWrite/Profile,AccessMixed/UserCache,Access/Release,AccessRead/Temporary"
            )
        );
        let mut history = History::default();
        for path in [
            "/usr/bin/private", "/usr/lib/private", "/lib64/private", "/usr/share/private",
            "/home/.local/private", "/etc/private", "/var/run/private", "/var/private",
        ] {
            history.access(path, 0, None);
        }
        assert_eq!(
            history.to_string(),
            concat!(
                "Access/Binary,Access/Library,Access/Library,Access/Shared,",
                "Access/UserData,Access/Config,Access/Runtime,Access/Persistent"
            )
        );
    }

    #[test]
    fn resource_and_control_categories_are_bounded_and_have_no_user_data() {
        let mut history = History::default();
        history.pressure = Some(Pressure::PrivatePidLimit);
        history.received(false, false, false, false);
        history.received(true, true, false, false);
        history.received(true, false, true, false);
        assert_eq!(history.to_string(), "none clone_eagain=PrivatePidLimit unix_control=Both,Truncated");
        assert!(core::mem::size_of::<History>() <= 24);
    }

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
