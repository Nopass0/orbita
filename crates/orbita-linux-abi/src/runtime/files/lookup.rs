//! Directory lookup for syscall pathnames in the private tree.
use super::{Machine, audio, store, userns};

pub(super) const DIRECTORY: u64 = 0x1_0000;

pub(super) fn character_device(key: &str) -> bool {
    matches!(
        key,
        "/dev/null" | "/dev/zero" | "/dev/urandom" | "/dev/random" | "/dev/tty"
    )
}

// store::path removes these components. The preceding name still has
// to denote a directory, even when lstat would leave a symlink alone.
pub(super) fn directory_suffix(raw: &str) -> bool {
    raw.ends_with('/') || raw.ends_with("/.")
}

impl Machine<'_> {
    // Called only when the resolved path is not a directory. Keep the
    // normal successful lookup free of a second walk and any allocations.
    pub(super) fn directory_error(&self, path: &str) -> i32 {
        // The private task namespace exposes only canonical task leaves.
        // Never infer a task entry from a longer, unsupported name.
        if path.starts_with("/proc/self/task/") {
            return if self.task_file_tid(path).is_some() {
                20
            } else {
                2
            };
        }
        let key = path
            .match_indices('/')
            .skip(1)
            .map(|(end, _)| &path[..end])
            .find(|prefix| !self.is_directory(prefix))
            .unwrap_or(path);
        if key == audio::PATH {
            return self.audio_permission().err().unwrap_or(20);
        }
        if self.domain.contains(key) {
            return self.socket_access(key, 0).err().unwrap_or(20);
        }
        if self.desktop_path(key) {
            return self.desktop_lookup(key, 0).err().unwrap_or(20);
        }
        if self.fs.has_file(key)
            || self.fs.command(key).is_some()
            || self.task_file_tid(key).is_some()
            || self.info_fd(key).is_some()
            || key == userns::USER
            || key == super::PID
            || self.family.userns().control(key).is_some()
            || character_device(key)
        {
            20 // ENOTDIR: the first non-directory exists.
        } else {
            2 // ENOENT: that component is absent.
        }
    }

    // Resolve socket errors in the private tree only. A miss in the
    // registry must never perform a probe in a lent desktop folder.
    fn socket_parents(&self, path: &str) -> super::Result<()> {
        if self.desktop_path(path) {
            return Err(2);
        }
        for (end, _) in path.match_indices('/') {
            let prefix = &path[..end.max(1)];
            if !self.fs.dirs.contains(prefix) {
                return Err(self.directory_error(prefix));
            }
            self.check_owner(prefix, 1)?;
        }
        Ok(())
    }

    pub(in crate::runtime) fn socket_creation(&self, path: &str, directory: bool) -> super::Result<()> {
        self.socket_parents(path)?;
        if self.fs.immutable_path(path) {
            return Err(13);
        }
        if self.fs.links.contains_key(path) || self.fs.has_file(path) || self.fs.dirs.contains(path) {
            return Err(98);
        }
        if directory {
            return Err(if self.domain.contains(path) { 98 } else { 2 });
        }
        self.check_owner(store::parent(path), 2)
    }

    pub(in crate::runtime) fn socket_target(
        &self,
        path: &str,
        registered: bool,
        directory: bool,
    ) -> super::Result<()> {
        if registered {
            // A directory suffix must not enqueue work on this listener.
            self.socket_access(path, if directory { 0 } else { 2 })?;
            return if directory { Err(20) } else { Ok(()) };
        }
        self.socket_parents(path)?;
        if !self.fs.dirs.contains(path) {
            let error = self.directory_error(path);
            if directory || error != 20 {
                return Err(error);
            }
        }
        // A writable, existing non-socket is a refused connection. Check
        // permission before reporting its type, without opening the file.
        self.check_owner(path, 2)?;
        Err(111)
    }

    // Missing final names are the common case for library probes.
    pub(super) fn missing_path(&self, path: &str) -> i32 {
        let parent = store::parent(path);
        if self.is_directory(parent) {
            2
        } else {
            self.directory_error(path)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{CWD, Machine};
    use super::DIRECTORY;
    #[cfg(not(feature = "tools"))]
    use crate::prelude::*;
    use crate::store::Store;

    #[test]
    fn access_matches_stat_for_real_character_devices_without_creating_a_file() {
        let mut fs = Store::new();
        fs.links.insert("/tmp/discard".into(), "/dev/null".into());
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let before = m.fds.len();
        for name in ["/dev/null", "/dev/zero", "/dev/urandom", "/dev/random", "/dev/tty", "/tmp/discard"] {
            m.vm.write(p, format!("{name}\0").as_bytes()).unwrap();
            for mode in 0..=7 {
                let want = if mode & 1 != 0 { Err(13) } else { Ok(0) };
                assert_eq!(m.files(21, [p, mode | (1 << 32), 0, 0, 0, 0]), want);
                assert_eq!(m.files(269, [CWD as u64, p, mode, 0, 0, 0]), want);
                assert_eq!(m.files(439, [CWD as u64, p, mode, 0x200, 0, 0]), want);
            }
            assert!(!m.fs.files.contains_key(name));
        }
        assert_eq!(m.fds.len(), before);
        for (name, error) in [
            ("/dev/null/", 20),
            ("/dev/null/child", 20),
            ("/dev/dri/renderD128", 2),
            ("/dev/missing", 2),
            ("/dev/dsp", 13),
        ] {
            m.vm.write(p, format!("{name}\0").as_bytes()).unwrap();
            assert_eq!(m.files(21, [p, 0, 0, 0, 0, 0]), Err(error));
        }
    }

    #[test]
    fn library_name_in_another_directory_never_changes_lookup_or_permissions() {
        let mut fs = Store::new();
        let key = "/usr/lib/x86_64-linux-gnu/libprivate.so.1";
        fs.insert(key, vec![1]);
        fs.modes.insert(key.into(), 0o555);
        fs.links.insert("/proc/self/exe".into(), "/opt/private/private".into());
        fs.links.insert("/lib/private.so".into(), key.into());
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        for name in [key, "/lib/private.so"] {
            m.vm.write(p, format!("{name}\0").as_bytes()).unwrap();
            for mode in 0..=7 {
                let expected = if mode & 2 != 0 { Err(13) } else { Ok(0) };
                assert_eq!(m.files(21, [p, mode, 0, 0, 0, 0]), expected);
                assert_eq!(m.files(439, [CWD as u64, p, mode, 0x200, 0, 0]), expected);
            }
            assert!(m.stat_record(CWD, name, true).is_ok());
        }
        for name in ["/lib/libprivate.so.1", "/opt/private/libprivate.so.1"] {
            m.vm.write(p, format!("{name}\0").as_bytes()).unwrap();
            assert_eq!(m.files(21, [p, 0, 0, 0, 0, 0]), Err(2));
            assert_eq!(m.stat_record(CWD, name, true).unwrap_err(), 2);
            assert_eq!(m.files(2, [p, 0, 0, 0, 0, 0]), Err(2));
        }
    }

    #[test]
    fn faccessat2_checks_flags_before_lookup_and_can_inspect_a_dangling_link() {
        let mut fs = Store::new();
        fs.links.insert("/tmp/dangling".into(), "missing".into());
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"/tmp\0dangling\0").unwrap();
        let fd = m.files(2, [p, DIRECTORY, 0, 0, 0, 0]).unwrap();
        for mode in 0..=7 {
            assert_eq!(m.files(439, [fd, p + 5, mode, 0x100, 0, 0]), Ok(0));
            assert_eq!(m.files(269, [fd, p + 5, mode, 0x100, 0, 0]), Err(2));
        }
        m.vm.write(p, b"/tmp/dangling/\0").unwrap();
        assert_eq!(m.files(439, [fd, p, 0, 0x100, 0, 0]), Err(2));
        m.vm.write(p, b"missing\0").unwrap();
        assert_eq!(m.files(21, [p, 8, 0, 0, 0, 0]), Err(22));
        assert_eq!(m.files(269, [fd, p, 8, 0, 0, 0]), Err(22));
        assert_eq!(m.files(439, [fd, p, 0, 64, 0, 0]), Err(22));
        assert_eq!(m.files(439, [fd, p, 0, 1 << 32, 0, 0]), Err(2));
        assert_eq!(m.files(439, [fd, 0, 0, 0x1000, 0, 0]), Err(14));
    }

    #[test]
    fn directory_creation_errors_and_path_only_probes_do_not_modify_the_tree() {
        const CREATE: u64 = 64;
        const PATH: u64 = 0x20_0000;
        let mut fs = Store::new();
        fs.insert("/tmp/data", b"test".to_vec());
        fs.links.insert("/tmp/alias".into(), "/tmp/data".into());
        fs.links.insert("/tmp/dir".into(), "/dev/shm".into());
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let before = m.fds.len();
        for (path, flags, errno) in [
            ("/tmp/data/child/", CREATE, 20),
            ("/tmp/alias/child/", CREATE, 20),
            ("/tmp/missing/child/", CREATE, 2),
            ("/tmp/dir/child/", CREATE, 21),
            ("/tmp/new", PATH | CREATE, 2),
            ("/tmp/new/", PATH | CREATE | DIRECTORY, 2),
        ] {
            m.vm.write(p, format!("{path}\0").as_bytes()).unwrap();
            assert_eq!(m.files(2, [p, flags, 0o600, 0, 0, 0]), Err(errno), "{path}");
            assert_eq!(m.fds.len(), before);
        }
        assert!(!m.fs.files.contains_key("/tmp/new"));
        assert!(!m.fs.files.contains_key("/dev/shm/child"));
        assert!(!m.fs.dirs.contains("/tmp/missing"));
        m.vm.write(p, b"/tmp/dir/\0").unwrap();
        let dir = m
            .files(2, [p, PATH | CREATE | DIRECTORY, 0, 0, 0, 0])
            .unwrap();
        assert_eq!(m.files(72, [dir, 3, 0, 0, 0, 0]), Ok(PATH | DIRECTORY));
        assert_eq!(m.files(217, [dir, p + 128, 256, 0, 0, 0]), Err(9));
        m.vm.write(p, b".\0").unwrap();
        assert_eq!(m.files(262, [dir, p, p + 128, 0, 0, 0]), Ok(0));
        m.vm.write(p, b"/dev/null\0").unwrap();
        let dev = m.files(2, [p, PATH, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(5, [dev, p + 128, 0, 0, 0, 0]), Ok(0));
        assert!(!m.fs.files.contains_key("/dev/null"));
        m.vm.write(p, b"/tmp/data\0").unwrap();
        let fd = m.files(2, [p, PATH | 512 | 2, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(72, [fd, 3, 0, 0, 0, 0]), Ok(PATH));
        assert_eq!(m.files(0, [fd, p + 128, 1, 0, 0, 0]), Err(9));
        assert_eq!(m.files(1, [fd, p + 128, 1, 0, 0, 0]), Err(9));
        assert_eq!(m.files(5, [fd, p + 128, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(p + 128 + 48), Ok(4));
        assert_eq!(m.fs.file("/tmp/data").unwrap().as_slice(), b"test");
    }

    #[test]
    fn open_directory_does_not_invent_missing_entries_or_confuse_them_with_files() {
        let mut fs = Store::new();
        fs.links.insert("/tmp/dangling".into(), "/dev/dri".into());
        fs.links.insert("/tmp/link".into(), "/dev".into());
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"/tmp/link\0").unwrap();
        let dir = m.files(2, [p, DIRECTORY, 0, 0, 0, 0]).unwrap();
        let before = m.fds.len();
        for (name, errno) in [
            ("/dev/dri", 2),
            ("dri/", 2),
            ("dri/renderD128", 2),
            ("/tmp/dangling", 2),
            ("/tmp/link/dri", 2),
            ("/etc/hosts", 20),
            ("null", 20),
            ("/bin/sh", 20),
        ] {
            m.vm.write(p, format!("{name}\0").as_bytes()).unwrap();
            for flags in [DIRECTORY, 0x90800, DIRECTORY | 0x20_0000] {
                assert_eq!(m.files(257, [dir, p, flags, 0, 0, 0]), Err(errno), "{name}");
            }
            assert_eq!(m.fds.len(), before);
        }
        m.vm.write(p, b"dri\0").unwrap();
        assert_eq!(m.files(257, [dir, p, DIRECTORY | 64, 0o700, 0, 0]), Err(22));
        assert_eq!(m.files(257, [dir, p, 0, 0, 0, 0]), Err(2));
        assert!(!m.fs.dirs.contains("/dev/dri"));
        assert!(!m.fs.files.contains_key("/dev/dri"));
        assert!(!m.fs.files.contains_key("/dev/null"));
        m.vm.write(p, b"shm/\0").unwrap();
        assert!(m.files(257, [dir, p, DIRECTORY, 0, 0, 0]).is_ok());
    }

    #[test]
    fn probes_distinguish_missing_ancestors_from_non_directory_components() {
        let mut fs = Store::new();
        fs.links.insert("/tmp/link".into(), "/etc/hosts".into());
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let out = p + 256;
        m.vm.write(out, &[0xaa; 256]).unwrap();
        let cwd = m.cwd.clone();
        for (name, errno) in [
            ("/dev/dri/", 2),
            ("/tmp/missing/x/y", 2),
            ("/etc/hosts/", 20),
            ("/etc/hosts/.", 20),
            ("/etc/hosts/x/y", 20),
            ("/tmp/link/", 20),
            ("/tmp/link/x", 20),
            ("/dev/null/x", 20),
        ] {
            m.vm.write(p, format!("{name}\0").as_bytes()).unwrap();
            for (call, args) in [
                (2, [p, 0, 0, 0, 0, 0]),
                (4, [p, out, 0, 0, 0, 0]),
                (6, [p, out, 0, 0, 0, 0]),
                (21, [p, 0, 0, 0, 0, 0]),
                (80, [p, 0, 0, 0, 0, 0]),
                (262, [CWD as u64, p, out, 0, 0, 0]),
                (332, [CWD as u64, p, 0x100, 0x7ff, out, 0]),
            ] {
                assert_eq!(m.files(call, args), Err(errno), "{call} {name}");
            }
            assert_eq!(m.vm.read(out, 256).unwrap(), [0xaa; 256]);
            assert_eq!(m.cwd, cwd);
        }
    }

    #[test]
    fn readlink_requires_a_directory_after_a_slash_and_leaves_failed_output_untouched() {
        let mut fs = Store::new();
        fs.insert("/tmp/file", vec![0x33]);
        fs.mkdir_all("/tmp/dir");
        for (link, target) in [("folder", "dir"), ("link", "file"), ("missing", "absent")] {
            fs.links.insert(format!("/tmp/{link}"), target.into());
        }
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let out = p + 512;
        m.vm.write(p, b"/tmp\0").unwrap();
        let dir = m.files(2, [p, DIRECTORY, 0, 0, 0, 0]).unwrap();
        for (name, errno) in [
            ("file", 20),
            ("dir", 22),
            ("link", 20),
            ("folder", 22),
            ("missing", 2),
            ("absent", 2),
        ] {
            for suffix in ["/", "/.", "/.."] {
                m.vm.write(out, &[0xaa; 16]).unwrap();
                m.vm.write(p, format!("/tmp/{name}{suffix}\0").as_bytes())
                    .unwrap();
                assert_eq!(
                    m.files(89, [p, out, 16, 0, 0, 0]),
                    Err(errno),
                    "{name}{suffix}"
                );
                assert_eq!(
                    m.files(267, [dir, p + 5, out, 16, 0, 0]),
                    Err(errno),
                    "{name}{suffix}"
                );
                assert_eq!(m.vm.read(out, 16).unwrap(), &[0xaa; 16]);
            }
        }
        m.vm.write(p, b"missing\0").unwrap();
        assert_eq!(m.files(267, [dir, p, out, 3, 0, 0]), Ok(3));
        assert_eq!(m.vm.read(out, 4).unwrap(), b"abs\xaa");
        m.vm.write(p, b"/dev/null\0").unwrap();
        assert_eq!(m.files(89, [p, out, 16, 0, 0, 0]), Err(22));
        assert!(!m.fs.has_file("/dev/null"));
        m.vm.write(p, b"/tmp/file\0").unwrap();
        let path = m.files(2, [p, 0x20_0000, 0, 0, 0, 0]).unwrap();
        m.vm.write(p, b"\0").unwrap();
        assert_eq!(m.files(89, [p, out, 16, 0, 0, 0]), Err(2));
        for (fd, errno) in [(dir, 2), (path, 2), (CWD as u64, 2), (u64::MAX, 9)] {
            assert_eq!(m.files(267, [fd, p, out, 16, 0, 0]), Err(errno));
        }
    }

    #[test]
    fn slash_after_symlink_requires_and_reports_the_target_directory() {
        let mut fs = Store::new();
        fs.links.insert("/tmp/link".into(), "/dev".into());
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let dst = p + 256;
        for (path, kind) in [("/tmp/link", 0o120000), ("/tmp/link/", 0o40000)] {
            m.vm.write(p, format!("{path}\0").as_bytes()).unwrap();
            assert_eq!(m.files(6, [p, dst, 0, 0, 0, 0]), Ok(0));
            assert_eq!(m.vm.word(dst + 24).unwrap() & 0o170000, kind);
        }
    }
}
