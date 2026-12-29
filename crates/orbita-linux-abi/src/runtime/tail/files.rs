//! Fixed classes of resolved lookups and rejected private-root requests.
//! Never fetch additional guest bytes, hold a pathname, or intermingle
//! a parent's and a child's operations.
use crate::store::Store;
use core::fmt;

#[cfg(feature = "source-outcome")]
mod outcome;
mod package;
mod stream;
pub(super) use stream::Stream;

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
    ProgramPresent,
    ProgramAlternate,
    ProgramCodec,
    ProgramGraphics,
    ProgramLibrary,
    SystemPresent,
    SystemAlternate,
    SystemCodec,
    SystemGraphics,
    SystemLibrary,
    LibraryDirectory,
    LibraryData,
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
    fn access(path: &str, fs: &Store) -> Self {
        if let Some(image) = fs.links.get("/proc/self/exe").map(|s| s.as_str()) {
            if image == path {
                return Self::Program;
            }
            if let Some((dir, _)) = image.rsplit_once('/')
                && dir.starts_with("/opt/")
                && (path == dir || path.strip_prefix(dir).is_some_and(|p| p.starts_with('/')))
            {
                return if path == dir { Self::ProgramDir } else { Self::library(fs, path, true) };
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
                Some("lib" | "lib32" | "lib64") => Self::library(fs, path, false),
                Some("usr") => match path.split('/').nth(2) {
                    Some("bin" | "sbin") => Self::Binary,
                    Some("lib" | "lib32" | "lib64") => Self::library(fs, path, false),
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

    // Only the private Store index is inspected. No resolution, opening,
    // fetching of pending bytes or implicit fallback to a different path.
    // "Alternate" means a name also exists in the v5 library directory,
    // never that this file would satisfy the request or be executable.
    fn library(fs: &Store, path: &str, local: bool) -> Self {
        const LIB: &str = "/usr/lib/x86_64-linux-gnu/";
        if fs.dirs.contains(path) {
            return Self::LibraryDirectory;
        }
        let leaf = path.rsplit('/').next().unwrap_or("");
        if leaf.ends_with(".pak") || leaf.ends_with(".dat") || leaf.ends_with(".json") || leaf.ends_with(".bin") {
            return if local { Self::ProgramData } else { Self::LibraryData };
        }
        let Some((stem, version)) = leaf.rsplit_once(".so") else {
            return if local { Self::ProgramDir } else { Self::Library };
        };
        if stem.is_empty() || !version.is_empty() && !version.starts_with('.') {
            return if local { Self::ProgramDir } else { Self::Library };
        }
        if fs.has_file(path) {
            return if local { Self::ProgramPresent } else { Self::SystemPresent };
        }
        if leaf.len() <= 255 && path.strip_prefix(LIB) != Some(leaf)
            && fs.has_file(&alloc::format!("{LIB}{leaf}"))
        {
            return if local { Self::ProgramAlternate } else { Self::SystemAlternate };
        }
        match stem {
            "libffmpeg" | "libavcodec" | "libavformat" | "libavutil" | "libwidevinecdm" =>
                if local { Self::ProgramCodec } else { Self::SystemCodec },
            "libEGL" | "libGL" | "libGLESv2" | "libvk_swiftshader" | "libvulkan" | "libgbm" | "libdrm" =>
                if local { Self::ProgramGraphics } else { Self::SystemGraphics },
            _ => if local { Self::ProgramLibrary } else { Self::SystemLibrary },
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
    #[cfg(not(feature = "source-outcome"))]
    entries: [Option<(Operation, Target)>; 8],
    #[cfg(feature = "source-outcome")]
    entries: [Option<(outcome::Tagged, Target)>; 8],
    next: u8,
    package: Option<package::Probe>,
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
        self.record(op, Target::classify(path), path);
    }

    pub(in crate::runtime) fn access(&mut self, path: &str, mask: u64, fs: &Store) {
        self.access_with_index(path, mask, fs, option_env!("ORBITA_TRACE_PACKAGE"));
    }

    fn access_with_index(&mut self, path: &str, mask: u64, fs: &Store, index: Option<&str>) {
        let op = match mask as u32 {
            0 => Operation::Access,
            1 => Operation::AccessExec,
            2 => Operation::AccessWrite,
            4 => Operation::AccessRead,
            _ => Operation::AccessMixed,
        };
        let target = Target::access(path, fs);
        self.record(op, target, path);
        if matches!(target, Target::ProgramLibrary | Target::ProgramCodec | Target::ProgramGraphics
            | Target::ProgramPresent | Target::ProgramAlternate) {
            self.package = package::Probe::classify(index, path, fs);
        }
    }

    fn record(&mut self, op: Operation, target: Target, _path: &str) {
        #[cfg(feature = "source-outcome")]
        let op = outcome::Tagged::new(op, _path);
        // Supplement only the newest entry, never a prior unrelated access.
        self.package = None;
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
        if let Some(probe) = self.package {
            write!(f, " package_library={probe}")?;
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
        let mut fs = Store::new();
        fs.links.insert("/proc/self/exe".into(), image.into());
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
            history.access(name, mask, &fs);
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
            history.access(path, 0, &fs);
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
    fn library_probes_separate_placement_and_known_classes_without_fallback() {
        let mut fs = Store::new();
        let local = "/opt/private/libprivate.so";
        let canonical = "/usr/lib/x86_64-linux-gnu/libsecret.so.1";
        fs.links.insert("/proc/self/exe".into(), "/opt/private/private".into());
        fs.insert(canonical, vec![1]);
        fs.insert(local, vec![2]);
        let mut h = History::default();
        for path in [
            local, canonical, "/opt/private/libsecret.so.1", "/lib/libsecret.so.1",
            "/opt/private/libEGL.so", "/usr/lib/libvulkan.so.1",
            "/opt/private/libffmpeg.so", "/lib64/libavcodec.so.6",
        ] {
            h.access(path, 0, &fs);
        }
        assert_eq!(
            h.to_string(),
            concat!(
                "Access/ProgramPresent,Access/SystemPresent,Access/ProgramAlternate,Access/SystemAlternate,",
                "Access/ProgramGraphics,Access/SystemGraphics,Access/ProgramCodec,Access/SystemCodec"
            )
        );
        let mut h = History::default();
        for path in [
            "/opt/private/libother.so.6", "/lib/libother.so", "/usr/lib/x86_64-linux-gnu",
            "/usr/lib/private.json", "/opt/private/libffmpeg.software", "/usr/lib/private.so/file",
        ] {
            h.access(path, 4, &fs);
        }
        assert_eq!(
            h.to_string(),
            concat!(
                "AccessRead/ProgramLibrary,AccessRead/SystemLibrary,AccessRead/LibraryDirectory,",
                "AccessRead/LibraryData,AccessRead/ProgramDir,AccessRead/Library"
            )
        );
        assert!(!fs.has_file("/opt/private/libsecret.so.1"));
        assert!(!fs.has_file("/lib/libsecret.so.1"));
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
