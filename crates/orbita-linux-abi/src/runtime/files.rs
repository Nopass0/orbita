//! Linux x86-64 file descriptors backed by the process overlay.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use super::{
    MAX_IO, Machine, Result,
    userns::{self, Control, Namespace},
    process::pids::{PID, Scope},
    locks::{Record, Request},
};
use crate::store::{self, Bytes};
use alloc::borrow::Cow;
use core::cell::{Cell, RefCell};
use alloc::rc::Rc;

mod audio;
#[cfg(test)]
mod blocks;
mod directory;
mod desktop;
#[cfg(all(feature = "demand-libraries", not(feature = "tools")))]
mod demand;
mod fdinfo;
mod fdlinks;
mod growth;
mod hardlinks;
mod lookup;
mod memfd;
mod metadata;
#[cfg(test)]
mod path_only;
mod namespace;
mod proc_status;
mod proc_tasks;
pub(super) mod native;
mod path_links;
mod range;
mod root;
mod sync;
mod timestamps;
mod tmpfile;
mod unread;
mod write_input;
use write_input::Input;

#[derive(Clone)]
enum ProcFile {
    Snapshot(Bytes),
    Maps { pid: u64, snapshot: crate::memory::MapSnapshot },
    // An inherited directory must not enumerate a different file table.
    FdDirectory(u64),
    ProcRoot(u64),
    // A private thread-count query, never a traversable /proc directory.
    TaskCount(u64),
    FdLinks { owner: u64, confined: bool },
    Control(Control),
    Namespace(NamespaceLink),
}

#[derive(Clone)]
pub(super) enum NamespaceLink {
    User(Namespace),
    Pid(Scope),
}

impl NamespaceLink {
    fn inode(&self) -> u64 {
        match self {
            Self::User(ns) => ns.inode(),
            Self::Pid(ns) => ns.inode(),
        }
    }

    fn target(&self) -> String {
        match self {
            Self::User(ns) => ns.target(),
            Self::Pid(ns) => ns.target(),
        }
    }
}

#[derive(Clone)]
pub(super) struct Descriptor {
    pub(super) path: String,
    #[cfg(not(feature = "tools"))]
    pub(super) channel: Option<super::console::Channel>,
    #[cfg(not(feature = "tools"))]
    pub(super) input: Option<alloc::sync::Arc<Vec<u8>>>,
    // Image files pin the snapshot at open. Namespace controls pin the
    // object instead, so a second open observes a committed mapping.
    proc_data: Option<ProcFile>,
    desktop: Option<Rc<orbita_fs::DesktopDescription>>,
    offset: Rc<Cell<usize>>,
    directory: Option<directory::Cursor>,
    audio: Option<Rc<RefCell<audio::Output>>>,
    flags: Rc<Cell<u64>>,
    memfd: Option<Rc<Cell<u64>>>,
    pub(super) cloexec: bool,
    pub(super) lock: Option<Rc<super::locks::Lease>>,
}
const CLOEXEC: u64 = 0x80000;
impl Descriptor {
    pub(super) fn new(path: String, offset: usize, flags: u64) -> Self {
        Self {
            path,
            #[cfg(not(feature = "tools"))]
            channel: None,
            #[cfg(not(feature = "tools"))]
            input: None,
            proc_data: None,
            desktop: None,
            offset: Rc::new(Cell::new(offset)),
            flags: Rc::new(Cell::new(flags & !CLOEXEC)),
            cloexec: flags & CLOEXEC != 0,
            lock: None,
            memfd: None,
            directory: None,
            audio: None,
        }
    }
    pub(super) fn namespace(&self) -> Option<&NamespaceLink> {
        match &self.proc_data {
            Some(ProcFile::Namespace(namespace)) => Some(namespace),
            _ => None,
        }
    }

    pub(super) fn user_control(&self) -> Option<&Control> {
        match &self.proc_data {
            Some(ProcFile::Control(control)) => Some(control),
            _ => None,
        }
    }

    pub(super) fn status(&self) -> u64 {
        self.flags.get()
    }
    pub(super) fn audio_id(&self) -> Option<usize> {
        self.audio.as_ref().map(|output| output.borrow().id())
    }
    pub(super) fn release_pid(&self, pid: u64) {
        if let Some(lock) = &self.lock {
            lock.release_pid(pid);
        }
    }
    pub(super) fn current_path(&self) -> Cow<'_, str> {
        self.lock
            .as_ref()
            .and_then(|lease| lease.redirected())
            .map(Cow::Owned)
            .unwrap_or(Cow::Borrowed(&self.path))
    }
    pub(super) fn poll_file(&self) -> u32 {
        use super::events::{ERR, HUP, IN, NVAL, OUT, RDNORM, WRNORM};
        if self.status() & 0x20_0000 != 0 {
            return NVAL; // O_PATH
        }
        if let Some(sink) = &self.audio {
            return match sink.borrow().writable() {
                Ok(true) => OUT | WRNORM,
                Ok(false) => 0,
                Err(_) => ERR,
            };
        }
        #[cfg(not(feature = "tools"))]
        if let Some(input) = &self.input {
            return HUP | if self.offset.get() < input.len() { IN | RDNORM } else { 0 };
        }
        if self.console() {
            return if self.status() & 3 == 0 { HUP } else { OUT | WRNORM };
        }
        // Regular files can complete immediately even at EOF. Access is
        // still checked independently by the actual read and write calls.
        IN | OUT | RDNORM | WRNORM
    }
    fn console(&self) -> bool {
        self.path == "/dev/tty"
    }
}
const CWD: i32 = -100;

impl Machine<'_> {
    pub(super) fn duplicate_fd(
        &mut self,
        old: i32,
        target: Option<i32>,
        min: i32,
        cloexec: bool,
    ) -> Result<u64> {
        let mut desc = self.fd(old)?.clone();
        if min < 0 || min as u64 >= self.limits[7].0 {
            return Err(22);
        }
        desc.cloexec = cloexec;
        let fd = if let Some(new) = target {
            if new < 0 || new as u64 >= self.limits[7].0 {
                return Err(9);
            }
            if new == old {
                return Ok(new as u64);
            }
            self.close_fd(new);
            self.fds.insert(new, desc);
            new as u64
        } else {
            self.add(desc, min)?
        };
        self.events.duplicate(old, fd as i32);
        Ok(fd)
    }

    pub(super) fn close_fd(&mut self, fd: i32) -> bool {
        self.events.close(fd);
        let Some(desc) = self.fds.remove(&fd) else {
            return false;
        };
        if desc.lock.is_some() && Rc::strong_count(&desc.offset) == 1
            && desc.status() & 0x20_0000 == 0 && !desc.desktop_deleted()
        {
            self.changes.closed(&desc.current_path(), desc.directory.is_some(), desc.status() & 3 != 0);
        }
        desc.release_pid(self.family.pid());
        drop(desc);
        self.locks.collect(&mut self.fs, false);
        true
    }

    fn fcntl_lock(&mut self, fd: i32, cmd: u64, buf: u64) -> Result<u64> {
        let desc = self.fd(fd)?;
        let lease = desc.lock.as_ref().ok_or(9)?;
        let mut raw = [0; 32];
        self.vm.copy_out(buf, &mut raw)?;
        let size = self.descriptor_len(fd)?;
        let wanted = Record::parse(
            &raw,
            self.family.pid(),
            desc.offset.get(),
            size,
            desc.status(),
            cmd == 5,
        )?;
        if cmd == 5 {
            lease.query(wanted, &mut raw, |id| self.family.lock_owner(id));
            self.vm.write(buf, &raw)?;
            return Ok(0);
        }
        match lease.record(wanted) {
            Err(11) if cmd == 7 => {
                self.wait_lock(fd, Rc::as_ptr(lease) as usize, Request::Bytes(wanted));
                Ok(0)
            }
            result => result,
        }
    }

    pub(super) fn watch_path(&self, at: u64, nofollow: bool, only_dir: bool) -> Result<String> {
        if self.family.root_owner().is_some() {
            return Err(13);
        }
        let path = self.key(CWD, &self.vm.string(at)?)?;
        let key = if nofollow { self.unfollowed(&path)? } else { self.resolve_file(&path)? };
        if self.desktop_path(&key) {
            let m = self.desktop_lookup(&key, 4)?;
            return if only_dir && !m.is_directory() { Err(20) } else { Ok(key) };
        }
        if self.domain.contains(&key) {
            self.socket_access(&key, 4)?;
            return if only_dir { Err(20) } else { Ok(key) };
        }
        if !self.fs.dirs.contains(&key) {
            if !self.fs.has_file(&key) && !self.fs.links.contains_key(&key) { return Err(2); }
            if only_dir { return Err(20); }
        }
        self.check_owner(&key, 4)?;
        Ok(self.fs.hardlinks.get(&key).cloned().unwrap_or(key))
    }

    fn key(&self, fd: i32, name: &str) -> Result<String> {
        if name.is_empty() {
            return Ok(self.fd(fd)?.current_path().into_owned());
        }
        if let Some(owner) = self.family.root_owner() {
            return self.root_key(owner, fd, name);
        }
        if fd == CWD || name.starts_with('/') {
            return self.path_at(&self.cwd, name);
        }
        let desc = self.fd(fd)?;
        self.check_fd_directory(desc)?;
        let base = desc.current_path();
        if base.starts_with('\0') {
            return Err(2);
        }
        if !self.is_directory(&base) {
            return Err(20);
        }
        self.path_at(&base, name)
    }
    // Resolve the directory portion for readlink and lstat, leaving the
    // final component untouched even if it is a dangling relative link.
    fn unfollowed(&self, path: &str) -> Result<String> {
        if path == "/" || !path.starts_with('/') {
            return Ok(path.to_owned());
        }
        let (dir, file) = path.rsplit_once('/').ok_or(2)?;
        let base = self.resolve_proc(if dir.is_empty() { "/" } else { dir })?;
        if self.desktop_path(&base) {
            if !self.desktop_lookup(&base, 0)?.is_directory() {
                return Err(20);
            }
        } else if self.fs.has_file(&base) || self.task_file_tid(&base).is_some() || self.info_fd(&base).is_some() {
            return Err(20);
        }
        store::path(&base, file)
    }
    fn fd(&self, n: i32) -> Result<&Descriptor> {
        self.fds.get(&n).ok_or(9)
    }
    pub(super) fn shared_inode(&mut self, fd: i32, rights: u64) -> Result<(u64, bool)> {
        let desc = self.fd(fd)?;
        let flags = desc.status();
        let sealed = desc.sealed_for_writes();
        if sealed && rights & 2 != 0 {
            return Err(1);
        }
        let writable = flags & 3 == 2 && !sealed;
        if flags & 0x20_0000 != 0 || flags & 3 == 1 || rights & 2 != 0 && !writable {
            return Err(13);
        }
        let name = desc.current_path().into_owned();
        Ok((self.locks.inode(&name), writable))
    }
    pub(super) fn is_memfd(&self, fd: i32) -> bool {
        self.fds.get(&fd).is_some_and(|desc| desc.memfd.is_some())
    }

    /// Validate the access mode before flushing or replacing a fixed mapping.
    /// Seeking and file metadata can also refer to write-only descriptors.
    pub(super) fn check_mapping_access(&self, fd: i32) -> Result<()> {
        let desc = self.fd(fd)?;
        let flags = desc.status();
        if flags & 0x20_0000 != 0 {
            return Err(9);
        }
        if desc.proc_data.is_some() {
            return Err(19); // ENODEV: no shared inode or mmap for procfs.
        }
        if !matches!(flags & 3, 0 | 2) {
            return Err(13);
        }
        Ok(())
    }

    pub(super) fn mapping_data(&self, fd: i32) -> Result<Bytes> {
        self.check_mapping_access(fd)?;
        #[cfg(all(test, not(feature = "tools")))]
        super::remap::record_lookup();
        self.file_data(fd)
    }

    pub(super) fn block_file(&self, fd: i32) -> Option<Rc<store::blocks::File>> {
        if self.fs.blocks.is_empty() {
            return None;
        }
        let d = self.fds.get(&fd)?;
        if d.desktop.is_some() || d.proc_data.is_some() || d.memfd.is_some() || d.audio.is_some() {
            return None;
        }
        self.fs.blocks.get(d.current_path().as_ref()).cloned()
    }

    fn descriptor_len(&self, fd: i32) -> Result<usize> {
        if let Some(file) = self.block_file(fd) {
            return Ok(file.len());
        }
        if let Some(file) = &self.fd(fd)?.desktop {
            let stat = file.stat(self.desktop_files.as_ref().ok_or(9)?).map_err(desktop::errno)?;
            return usize::try_from(stat.size_bytes).map_err(|_| 75);
        }
        #[cfg(all(feature = "demand-libraries", not(feature = "tools")))]
        if !self.fs.pending.files.is_empty() {
            let d = self.fd(fd)?;
            if d.proc_data.is_none() && d.memfd.is_none() && d.audio.is_none()
                && let Some(file) = self.fs.pending.files.get(d.current_path().as_ref())
            {
                return Ok(file.len);
            }
        }
        Ok(self.file_data(fd)?.len())
    }

    pub(super) fn file_data(&self, fd: i32) -> Result<Bytes> {
        let desc = self.fd(fd)?;
        #[cfg(not(feature = "tools"))]
        if let Some(file) = &desc.desktop {
            let bytes = file.version(self.desktop_files.as_ref().ok_or(9)?).map_err(desktop::errno)?;
            let len = bytes.len();
            return Ok(Rc::new(store::Content::window(bytes, 0..len)));
        }
        if desc.audio.is_some() {
            return Err(9);
        }
        if let Some(file) = &desc.proc_data {
            return match file {
                ProcFile::Snapshot(data) => Ok(data.clone()),
                // vfork can share the current address space but is a
                // separate process. It must open its own maps description.
                ProcFile::Maps { pid, snapshot } if *pid == self.family.pid() => {
                    self.vm.map_data(snapshot)
                }
                ProcFile::Maps { .. } => Err(13),
                ProcFile::FdDirectory(_) | ProcFile::ProcRoot(_) | ProcFile::TaskCount(_)
                | ProcFile::FdLinks { .. } => Err(21),
                ProcFile::Control(control) => control.read(&self.family),
                ProcFile::Namespace(_) => Err(22),
            };
        }
        let key = desc.current_path();
        if let Some(data) = self.fs.files.get(key.as_ref()) {
            return Ok(data.clone());
        }
        #[cfg(all(feature = "demand-libraries", not(feature = "tools")))]
        if let Some(file) = self.fs.pending.files.get(key.as_ref()) {
            // A removed descriptor can refer to a private retired name.
            return file.full();
        }
        self.fs.file(&key)
    }
    fn free_fd(&self, min: i32) -> Result<i32> {
        let limit = self.limits[7].0 as i32;
        let mut next = min.max(0);
        if next >= limit {
            return Err(24);
        }
        let Some((&first, _)) = self.fds.first_key_value() else {
            return Ok(next);
        };
        if first > next {
            return Ok(next);
        }
        // Keys are distinct. Endpoints 0 and count - 1 prove that every
        // lower number is in use, including after a reduced soft limit.
        let count = self.fds.len();
        if first == 0
            && self
                .fds
                .last_key_value()
                .is_some_and(|(&last, _)| last as usize + 1 == count)
        {
            return (count < limit as usize)
                .then(|| next.max(count as i32))
                .ok_or(24);
        }
        // The first gap is the lowest available descriptor. Walk the
        // occupied prefix once instead of doing a tree search per number.
        for (&fd, _) in self.fds.range(next..) {
            if fd != next {
                break;
            }
            next += 1;
            if next == limit {
                return Err(24);
            }
        }
        Ok(next)
    }
    pub(super) fn add(&mut self, desc: Descriptor, min: i32) -> Result<u64> {
        let n = self.free_fd(min)?;
        self.fds.insert(n, desc);
        Ok(n as u64)
    }
    // Only canonical filesystem sockets have path permissions. Search the
    // directories before checking the requested bits on the socket itself.
    pub(super) fn socket_access(&self, key: &str, requested: u64) -> Result<()> {
        for (end, _) in key.match_indices('/') {
            self.check_owner(&key[..end.max(1)], 1)?;
        }
        self.check_owner(key, requested)
    }

    fn check_owner(&self, key: &str, requested: u64) -> Result<()> {
        if self.desktop_path(key) {
            return self.desktop_lookup(key, requested).map(|_| ());
        }
        let key = self.fs.primary(key);
        if requested & !7 != 0 {
            return Err(22);
        }
        if self.task_directory(key) {
            return if requested & 2 != 0 { Err(13) } else { Ok(()) };
        }
        if requested & 2 != 0 && self.fs.command(key).is_some() {
            return Err(13);
        }
        if self
            .fs
            .permissions(key)
            .is_some_and(|mode| (mode >> 6) & requested != requested)
        {
            return Err(13);
        }
        Ok(())
    }
    fn open(&mut self, dir: i32, name: u64, flags: u64, mode: u64) -> Result<u64> {
        let raw = self.vm.string(name)?;
        #[cfg(all(feature = "source-key-proof", feature = "source-origin",
                  not(any(feature = "tools", target_os = "orbita"))))]
        self.tail.probes.select(&raw);
        if raw.is_empty() {
            return Err(2);
        }
        let temporary = tmpfile::request(flags)?;
        if raw == "." && self.family.root_owner().is_some() && dir != CWD {
            let source = self.fd(dir)?;
            if matches!(source.proc_data, Some(ProcFile::ProcRoot(_)))
                || self.own_task_count(source)
            {
                return self.reopen_task_count(dir, flags);
            }
        }
        if flags & lookup::DIRECTORY != 0 && raw.trim_end_matches('/') == "self/fd"
            && self.family.root_owner().is_some()
            && self.fds.get(&dir).is_some_and(|d| {
                d.status() & 0x20_0003 == 0 && d.directory.is_some()
                    && matches!(d.proc_data, Some(ProcFile::ProcRoot(_)))
            })
        {
            return self.open_fd_list(flags);
        }
        let path_only = flags & 0x20_0000 != 0;
        let create = !path_only && flags & 64 != 0;
        if create && flags & lookup::DIRECTORY != 0 {
            return Err(22);
        }
        let path = self.key(dir, &raw);
        #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
        if path.is_err() {
            self.probe_rejected_lookup(super::tail::Operation::Open, dir, &raw);
        }
        let path = path?;
        // Resolve the parent before rejecting a trailing slash, without
        // following or creating the final component.
        if create && raw.ends_with('/') {
            let parent = self.resolve_proc(store::parent(&path))?;
            if !self.is_directory(&parent) {
                return Err(self.directory_error(&parent));
            }
            return Err(21);
        }
        let (key, symbolic) = match self.private_link(&path, &raw, flags)? {
            Some(leaf) => (leaf, true),
            None => (self.resolve_proc(&path)?, false),
        };
        #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
        self.family.probe_file(super::tail::Operation::Open, &key);
        #[cfg(all(feature = "source-origin", feature = "source-outcome",
                  not(any(feature = "tools", target_os = "orbita"))))]
        self.tail.origin.resolved(&key);
        #[cfg(all(feature = "source-resources", not(any(feature = "tools", target_os = "orbita"))))]
        if let Some(data) = &self.fs.resources {
            data.open(self.resource_access.as_ref(), &raw, &path, &key, flags)?;
        }
        if symbolic {
            return self.open_link(key, flags);
        }
        if self.desktop_path(&key) {
            return self.desktop_open(key, &raw, flags, mode);
        }
        if self.desktop_files.is_some() && let Some(number) = key.strip_prefix(fdlinks::PREFIX) {
            let source = fdinfo::number(number).ok_or(2)?;
            if self.fds.get(&source).ok_or(2)?.desktop.is_some() {
                // Reopen only the caller's own explicit proc link. Never
                // follow a private package alias or reuse the old spelling.
                if self.family.root_owner().is_some() || raw != key || path != key {
                    return Err(13);
                }
                return self.desktop_reopen(source, flags);
            }
        }
        if key == "/proc/meminfo" {
            super::system::refresh(&mut self.fs);
        }
        if self.trace {
            println!("elf: open {key} flags={flags:x}")
        }
        let directory = self.is_directory(&key);
        if !directory && (flags & lookup::DIRECTORY != 0 || lookup::directory_suffix(&raw)) {
            return Err(self.directory_error(&key));
        }
        if temporary {
            return self.open_temporary(&path, &key, &raw, flags, mode);
        }
        if key == userns::USER || key == PID {
            // This handle identifies and pins one namespace. It is never
            // an ordinary file in the overlay or a writable mapping.
            if flags & 192 == 192 { return Err(17); }
            if flags & 0x20000 != 0 { return Err(40); }
            if flags & (3 | 512) != 0 { return Err(13); }
            if flags & !(0x20_0000 | CLOEXEC | 0x8000 | 0x800 | 256 | 64) != 0 {
                return Err(22);
            }
            let ns = if key == PID {
                NamespaceLink::Pid(self.family.scope())
            } else {
                NamespaceLink::User(self.family.userns().clone())
            };
            let mut desc = Descriptor::new(key, 0, flags);
            desc.proc_data = Some(ProcFile::Namespace(ns));
            return self.add(desc, 0);
        }
        if let Some(control) = self.family.userns().control(&key) {
            // Only existing, typed controls. O_CREAT without O_EXCL and
            // O_TRUNC on a proc control cannot create or erase an inode.
            const ACCEPTED: u64 = 3 | 64 | 128 | 256 | 512 | 0x800 | 0x8000 | 0x20000 | CLOEXEC;
            if flags & 192 == 192 {
                return Err(17);
            }
            if flags & 0x20000 != 0 && self.fs.links.contains_key(&self.unfollowed(&path)?) {
                return Err(40);
            }
            if flags & 3 == 3 || flags & !ACCEPTED != 0 {
                return Err(22);
            }
            if control.read_only() && flags & (3 | 512) != 0 {
                return Err(13);
            }
            let mut desc = Descriptor::new(key, 0, flags);
            desc.proc_data = Some(ProcFile::Control(control));
            return self.add(desc, 0);
        }
        if path == audio::PATH || key == audio::PATH {
            return self.open_audio(flags);
        }
        if self.domain.contains(&key) {
            self.socket_access(&key, 0)?;
            return Err(if flags & 192 == 192 { 17 } else { 6 });
        }
        let task_file = self.task_file_tid(&key);
        let info = self.info_fd(&key);
        if info.is_none() && key.starts_with(fdinfo::PREFIX) {
            return Err(if create { 13 } else { self.directory_error(&key) });
        }
        if !directory && task_file.is_none() && key.starts_with("/proc/self/task/") {
            return Err(2);
        }
        if flags & 0x20000 != 0 && (task_file.is_some() || self.task_directory(&key)) {
            let leaf = self.unfollowed(&path)?;
            if leaf == proc_status::THREAD_SELF || self.fs.links.contains_key(&leaf) {
                return Err(40);
            }
        }
        let exists = directory || task_file.is_some() || info.is_some() || self.fs.has_file(&key);
        if exists && create && flags & 128 != 0 {
            return Err(17);
        }
        if directory && !path_only && flags & 3 != 0 {
            return Err(21);
        }
        // This call owns the descriptor table until it returns. Check
        // capacity before publishing a file or truncating existing data.
        let num = self.free_fd(0)?;
        if !exists {
            if !matches!(
                key.as_str(),
                "/dev/zero" | "/dev/null" | "/dev/random" | "/dev/urandom"
            ) && (!create || !self.fs.dirs.contains(store::parent(&key)))
            {
                return Err(self.missing_path(&key));
            }
            if create {
                self.check_owner(store::parent(&key), 3)?;
                self.fs.modes.insert(key.clone(), self.family.mode(mode));
            }
            if !path_only {
                self.fs.insert(&key, Vec::new());
                self.changed(&key, true);
            }
        } else if self.fs.immutable_path(&key) && flags & (3 | 512) != 0 {
            // An O_PATH combination must not bypass the access check and
            // install a writable descriptor or truncate a generated file.
            return Err(13);
        } else if !path_only {
            self.check_owner(
                &key,
                match flags & 3 {
                    0 => 4,
                    1 => 2,
                    _ => 6,
                },
            )?;
        }
        // Check read-only system paths against the original request above.
        // Only pathname flags survive on a successfully opened O_PATH fd.
        let flags = if path_only {
            flags & (0x20_0000 | lookup::DIRECTORY | 0x20000 | CLOEXEC)
        } else {
            flags
        };
        if exists && flags & 512 != 0 && flags & 3 != 0 {
            self.fs.insert(&key, Vec::new());
            self.changed(&key, false);
        }
        #[cfg(all(feature = "demand-libraries", not(feature = "tools")))]
        if flags & 3 != 0 {
            self.fs.promote(&key)?;
        }
        // Linux applies O_APPEND at each write. A fresh description starts
        // at zero, so opening it never needs a copy of the file contents.
        // O_CREAT, O_EXCL and O_TRUNC are not persistent status flags.
        let mut desc = Descriptor::new(key, 0, flags & !(64 | 128 | 512));
        if desc.path == "/proc" && directory {
            desc.proc_data = Some(ProcFile::ProcRoot(self.family.pid()));
        } else if desc.path == fdlinks::DIRECTORY && directory {
            desc.proc_data = Some(ProcFile::FdLinks { owner: self.family.pid(), confined: false });
        } else if desc.path == fdinfo::DIRECTORY {
            desc.proc_data = Some(ProcFile::FdDirectory(self.family.root_owner().unwrap_or(self.family.pid())));
        } else if let Some(source) = info {
            desc.proc_data = Some(ProcFile::Snapshot(self.fd_snapshot(source)?));
        } else if let Some(tid) = task_file {
            desc.proc_data = Some(if desc.path.ends_with("/maps") {
                ProcFile::Maps { pid: self.family.pid(), snapshot: self.vm.map_snapshot()? }
            } else {
                ProcFile::Snapshot(self.status_snapshot(tid)?)
            });
        } else if desc.path == super::system::cpu::INFO {
            desc.proc_data = Some(ProcFile::Snapshot(self.cpu_snapshot()));
        } else if store::is_kernel_tree(&desc.path) {
            desc.proc_data = self.fs.files.get(&desc.path).cloned().map(ProcFile::Snapshot);
        }
        desc.lock = Some(self.locks.open(&desc.path));
        if directory {
            desc.directory = Some(directory::Cursor::default());
        }
        self.fds.insert(num, desc);
        if !path_only {
            #[cfg(all(feature = "source-resources", feature = "source-outcome",
                      not(any(feature = "tools", target_os = "orbita"))))]
            if !directory && let Some(data) = &self.fs.resources {
                data.opened(&self.fds[&num].path);
            }
            self.changes.opened(&self.fds[&num].path, directory);
        }
        Ok(num as u64)
    }

    fn read(&mut self, n: i32, at: u64, want: u64, pos: Option<usize>) -> Result<u64> {
        if self.events.has(n) {
            if self.family.root_owner().is_some() && self.events.is_watch(n) {
                return Err(13);
            }
            return self
                .events
                .read(&mut self.vm, n, at, want.min(MAX_IO as u64) as usize);
        }
        #[cfg(not(feature = "tools"))]
        if let Some(bytes) = &self.fd(n)?.input {
            if pos.is_some() {
                return Err(29);
            }
            // Clones share a cursor, including across dup2 and fork. Do
            // not consume input if copying to the user mapping fails.
            let offset = self.fd(n)?.offset.clone();
            let start = offset.get();
            let bytes = bytes.clone();
            let rest = bytes.get(start..).unwrap_or_default();
            let count = rest.len().min(want as usize).min(MAX_IO);
            if count > 0 {
                self.vm.write(at, &rest[..count])?;
                offset.set(start + count);
            }
            return Ok(count as u64);
        }
        if self.fd(n)?.console() && self.fd(n)?.status() & 3 == 0 {
            return Ok(0);
        }
        let f = self.fd(n)?;
        if f.status() & 3 == 1 || f.status() & 0x20_0000 != 0 {
            return Err(9);
        }
        let start = pos.unwrap_or(f.offset.get());
        let limit = want.min(MAX_IO as u64) as usize;
        let size = if let Some(file) = &f.desktop {
            // Borrow native bytes only until the checked copy to user memory.
            // Failed copies leave the shared cursor untouched.
            let bytes = file.read(self.desktop_files.as_ref().ok_or(9)?, start as u64, limit)
                .map_err(desktop::errno)?;
            self.vm.write(at, bytes)?;
            bytes.len()
        } else {
            match f.path.as_str() {
                "/dev/zero" | "/dev/urandom" | "/dev/random" => {
                    let mut buf = vec![0; limit];
                    if f.path != "/dev/zero" {
                        crate::entropy(&mut buf).map_err(|_| 5)?
                    }
                    self.vm.write(at, &buf)?;
                    limit
                }
                _ => {
                    #[cfg(all(feature = "demand-libraries", not(feature = "tools")))]
                    let pending = self.demand_read(n, at, start, want)?;
                    #[cfg(not(all(feature = "demand-libraries", not(feature = "tools"))))]
                    let pending: Option<usize> = None;
                    if let Some(count) = pending {
                        count
                    } else if let Some(file) = self.block_file(n) {
                        let count = limit.min(file.len().saturating_sub(start));
                        if count != 0 {
                            self.vm.writable(at, count)?;
                        }
                        file.read(start, count, |delta, part| self.vm.write(at + delta as u64, part))?
                    } else {
                        let bytes = self.file_data(n)?;
                        let slice = bytes.get(start..).unwrap_or_default();
                        let count = limit.min(slice.len());
                        self.vm.write(at, &slice[..count])?;
                        count
                    }
                }
            }
        };
        if pos.is_none() {
            self.fd(n)?.offset.set(start.saturating_add(size))
        }
        if size != 0 && let Some(file) = self.fds.get(&n) && !file.desktop_deleted() {
            #[cfg(all(feature = "source-widget", feature = "source-child-proof",
                      not(any(feature = "tools", target_os = "orbita"))))]
            if let Some(resources) = &self.fs.resources && file.desktop_file().is_none() {
                resources.record_widget_read(&file.path, self.family.pid() == 1, pos.is_some(), start, size);
            }
            self.changes.accessed(&file.current_path());
        }
        Ok(size as u64)
    }
    fn write(&mut self, n: i32, at: u64, want: u64, pos: Option<usize>) -> Result<u64> {
        if let Some(output) = self.fds.get(&n).and_then(|d| d.audio.as_ref()) {
            if pos.is_some() {
                return Err(29);
            }
            return output.borrow_mut().write(&self.vm, at, want);
        }
        if want >= 4096 && self.fd(n)?.user_control().is_some() {
            return Err(22);
        }
        let len = want.min(MAX_IO as u64) as usize;
        // Avoid allocating a Vec for eventfd counters and short pipe writes.
        let mut buf = [0; 16];
        if let Some(data) = buf.get_mut(..len) {
            self.vm.copy_out(at, data)?;
            return self.write_bytes(n, data, pos);
        }
        self.vm.readable(at, len)?;
        self.write_input(n, Input::Process(at, len), pos)
    }
    fn write_bytes(&mut self, n: i32, data: &[u8], pos: Option<usize>) -> Result<u64> {
        self.write_input(n, Input::Ready(Cow::Borrowed(data)), pos)
    }
    fn write_input(&mut self, n: i32, input: Input<'_>, pos: Option<usize>) -> Result<u64> {
        let len = input.len();
        if self.events.has(n) {
            return self.events.write(n, &input.bytes(&self.vm)?, self.family.actor());
        }
        if self.fd(n)?.console() && self.fd(n)?.status() & 3 != 0 {
            let data = &*input.bytes(&self.vm)?;
            #[cfg(not(feature = "tools"))]
            if let Some(channel) = self.fd(n)?.channel {
                if pos.is_some() {
                    return Err(29);
                }
                return self.capture.as_mut().ok_or(9)?.write(channel, data);
            }
            #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(any(feature = "tools", target_os = "orbita"))))]
            if let Some(capture) = &mut self.capture {
                capture.observe_console(data);
            }
            // The native backend deliberately emits no application text
            // through println!. Keep the checked read above, but don't copy
            // discarded output into a second buffer or scan for line ends.
            #[cfg(feature = "tools")]
            {
                self.output.extend_from_slice(data);
                self.flush(false);
            }
        } else {
            let f = self.fd(n)?.clone();
            if f.status() & 3 == 0 {
                return Err(9);
            }
            if let Some(file) = &f.desktop {
                let data = &*input.bytes(&self.vm)?;
                let start = (f.status() & 1024 == 0).then_some(pos.unwrap_or(f.offset.get()) as u64);
                let end = file.write(self.desktop_files.as_mut().ok_or(9)?, start, data)
                    .map_err(desktop::errno)?;
                if !data.is_empty() {
                    if !file.is_deleted() {
                        self.changed(&f.current_path(), false);
                    }
                    if pos.is_none() {
                        f.offset.set(end as usize);
                    }
                }
                return Ok(data.len() as u64);
            }
            if let Some(control) = f.user_control() {
                let data = &*input.bytes(&self.vm)?;
                if f.status() & 1024 != 0 {
                    return Err(22);
                }
                let start = pos.unwrap_or(f.offset.get());
                control.write(&self.family, start, data)?;
                self.local.private.after_mapping(&self.family, self.tasks.has_siblings());
                if pos.is_none() {
                    f.offset.set(data.len());
                }
                return Ok(data.len() as u64);
            }
            if f.path != "/dev/null" && len != 0 {
                if f.sealed_for_writes() {
                    return Err(1);
                }
                let key = f.current_path();
                let old = self.fs.file_len(&key).ok_or(9)?;
                let start = pos.unwrap_or(if f.status() & 1024 != 0 {
                    old
                } else {
                    f.offset.get()
                });
                let end = start
                    .checked_add(len)
                    .filter(|n| *n <= 512 << 20)
                    .ok_or(27)?;
                if end > old && !f.resize_allowed(old, end) {
                    return Err(1);
                }
                if f.memfd.is_none() && self.fs.use_blocks(&key, end) {
                    let result = match input {
                        Input::Process(at, _) if start >= old => {
                            let vm = &self.vm;
                            self.fs.edit_blocks(&key, |file, pool| {
                                file.append(pool, start, end, |delta, part| {
                                    vm.copy_out(at + delta as u64, part)
                                })
                            })
                        }
                        _ => {
                            let data = input.bytes(&self.vm)?;
                            self.fs.edit_blocks(&key, |file, pool| file.write(pool, start, &data))
                        }
                    };
                    self.block_result(&key, end, result)?;
                } else {
                    let bytes = self.fs.files.get_mut(key.as_ref()).ok_or(9)?;
                    let input = input.prepare(&self.vm, bytes, start)?;
                    let bytes = store::edit(bytes)?;
                    if bytes.len() < end {
                        growth::reserve(bytes, end).map_err(|_| {
                            #[cfg(all(feature = "source-outcome", feature = "source-tools", not(feature = "tools")))]
                            self.family.record_tool_growth(bytes.capacity(), end);
                            12
                        })?;
                    }
                    input.commit(&self.vm, bytes, start, end)?;
                }
                self.changed(&key, false);
                if pos.is_none() {
                    self.fd(n)?.offset.set(end)
                }
            }
        }
        Ok(len as u64)
    }
    fn block_result(&mut self, _key: &str, _end: usize, result: Result<()>) -> Result<()> {
        #[cfg(all(feature = "source-outcome", feature = "source-tools", not(feature = "tools")))]
        {
            self.family.record_tool_blocks(self.fs.block_sample(result == Err(12)));
            if result == Err(12) {
                let capacity = self.fs.block(_key).map_or_else(
                    || self.fs.file_len(_key).unwrap_or(0), store::blocks::File::capacity,
                );
                // A snapshot edit can fail within the current capacity.
                if _end > capacity {
                    self.family.record_tool_growth(capacity, _end);
                }
            }
        }
        result
    }

    pub(super) fn flush(&mut self, done: bool) {
        let mut used = 0;
        while used < self.output.len() {
            let data = &self.output[used..];
            let take = match data.iter().take(1024).position(|&b| b == b'\n') {
                Some(n) => n + 1,
                None if done || data.len() >= 1024 => data.len().min(1024),
                _ => break,
            };
            let line = &data[..take];
            println!(
                "{}",
                String::from_utf8_lossy(line.strip_suffix(b"\n").unwrap_or(line))
            );
            used += take;
        }
        if used != 0 {
            self.output.drain(..used);
        }
    }
    fn vector(&mut self, n: i32, v: u64, count: u64, write: bool) -> Result<u64> {
        if count > 1024 {
            return Err(22);
        }
        self.vm.readable(v, count as usize * 16)?;
        if !write && count != 0
            && let Some(result) = self.events.counter_readv(&mut self.vm, n, v, count)
        {
            return result;
        }
        if write && count > 1 && self.fd(n)?.user_control().is_some() {
            // Never install the first valid iovec of a malformed map.
            let mut record = Vec::new();
            for i in 0..count {
                let at = self.vm.word(v + 16 * i)?;
                let len = self.vm.word(v + 16 * i + 8)? as usize;
                if len >= 4096 - record.len() {
                    return Err(22);
                }
                if len != 0 {
                    record.extend_from_slice(&self.vm.read(at, len)?);
                }
            }
            return self.write_bytes(n, &record, None);
        }
        let mut sum = 0;
        for i in 0..count {
            let at = self.vm.word(v + 16 * i)?;
            let size = self.vm.word(v + 16 * i + 8)?;
            let result = if write {
                self.write(n, at, size, None)
            } else {
                self.read(n, at, size, None)
            };
            // A later EAGAIN must not restart vectors already consumed.
            let n = match result {
                Ok(n) => n,
                Err(_) if sum != 0 => break,
                Err(e) => return Err(e),
            };
            sum += n;
            if n < size {
                break;
            }
        }
        Ok(sum)
    }
    fn stat(&mut self, dir: i32, path: &str, addr: u64, follow: bool) -> Result<u64> {
        let bytes = self.stat_record(dir, path, follow)?;
        self.vm.write(addr, &bytes)?;
        Ok(0)
    }

    fn stat_record(&mut self, dir: i32, path: &str, follow: bool) -> Result<[u8; 144]> {
        if path.is_empty() {
            let desc = self.fd(dir)?;
            if let Some(file) = &desc.desktop {
                let m = file.stat(self.desktop_files.as_ref().ok_or(9)?).map_err(desktop::errno)?;
                let mut record = self.desktop_stat(m)?;
                if file.is_deleted() {
                    record[16..24].fill(0);
                }
                return Ok(record);
            }
            if desc.may_be_link() {
                let key = desc.current_path().into_owned();
                if self.fs.links.contains_key(&key) {
                    return self.stat_resolved(dir, path, false, key);
                }
            }
        }
        if self.family.root_owner().is_some() && !path.is_empty() && !path.starts_with('/') {
            if path.trim_end_matches('/') == "self/task"
                && (self.confined_proc(dir)
                    || self.fds.get(&dir).is_some_and(|d| self.own_task_count(d)))
            {
                // Only the existing thread-count query. Do not follow a
                // pathname or provide a directory handle to this tree.
                return self.stat_resolved(dir, path, follow, proc_tasks::TASKS.to_owned());
            }
            if let Some(desc) = self.fds.get(&dir)
                && self.fd_list(desc)?
            {
                return self.fd_link_stat(path, follow);
            }
        }
        let key = self.key(dir, path);
        #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
        if key.is_err() {
            self.probe_rejected_lookup(super::tail::Operation::Metadata, dir, path);
        }
        let key = key?;
        let directory = lookup::directory_suffix(path);
        let name = if follow || directory {
            self.resolve_proc(&key)?
        } else {
            let raw = self.unfollowed(&key)?;
            if self.desktop_path(&raw) {
                raw
            } else {
                self.fs.hardlinks.get(&raw).cloned().unwrap_or(raw)
            }
        };
        if !path.is_empty() && self.family.root_owner().is_none()
            && let Some(number) = name.strip_prefix(fdlinks::PREFIX)
            && !directory
        {
            return self.fd_link_stat(number, follow);
        }
        if self.desktop_path(&name) {
            let info = self.desktop_lookup(&name, 0)?;
            if directory && !info.is_directory() {
                return Err(20);
            }
            return self.desktop_stat(info);
        }
        self.stat_resolved(dir, path, follow, name)
    }

    fn stat_resolved(&mut self, dir: i32, path: &str, follow: bool, name: String) -> Result<[u8; 144]> {
        #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
        self.family.probe_file(super::tail::Operation::Metadata, &name);
        #[cfg(all(feature = "source-origin", feature = "source-outcome",
                  not(any(feature = "tools", target_os = "orbita"))))]
        self.tail.origin.resolved(&name);
        if lookup::directory_suffix(path) && !self.is_directory(&name) {
            return Err(self.directory_error(&name));
        }
        let pinned = if path.is_empty() {
            self.fd(dir)?.proc_data.as_ref()
        } else {
            None
        };
        let control_ro = if let Some(ProcFile::Control(control)) = pinned {
            Some(control.read_only())
        } else {
            self.family.userns().control(&name).map(|c| c.read_only())
        };
        let task = self.task_directory(&name);
        let ns = if let Some(ProcFile::Namespace(ns)) = pinned {
            Some(ns.inode())
        } else if name == userns::USER && follow {
            Some(self.family.userns().inode())
        } else if name == PID && follow {
            Some(self.family.scope().inode())
        } else {
            None
        };
        let (mode, size) = if ns.is_some() {
            (0o100444, 0)
        } else if name == proc_status::THREAD_SELF {
            (0o120777, self.thread_target().len())
        } else if name == userns::USER || name == PID {
            (0o120777, 0)
        } else if fdinfo::index(&name).is_some()
            && (matches!(pinned, Some(ProcFile::Snapshot(_))) || self.info_fd(&name).is_some())
        {
            (0o100400, 0)
        } else if proc_status::task_file_name(&name)
            && (matches!(pinned, Some(ProcFile::Snapshot(_) | ProcFile::Maps { .. }))
                || self.task_file_tid(&name).is_some())
        {
            // Like procfs, status and maps report zero size. Reads run to EOF.
            (0o100444, 0)
        } else if task || name == proc_tasks::TASKS {
            (0o40555, 0)
        } else if let Some(read_only) = control_ro {
            (if read_only { 0o100444 } else { 0o100644 }, 0)
        } else if let Some(ProcFile::Snapshot(data)) = pinned {
            (0o100444, data.len())
        } else if name == audio::PATH {
            self.audio_permission()?;
            (0o20200, 0)
        } else if name == "anon_inode:[socket]" || self.domain.contains(&name) {
            if name.starts_with('/') {
                self.socket_access(&name, 0)?;
            }
            (0o140777, 0)
        } else if name == fdlinks::DIRECTORY {
            (0o40500, 0)
        } else if name == "anon_inode:[pidfd]" {
            (0o700, 0)
        } else if name == "anon_inode:[pipe]" {
            (0o10600, 0)
        } else if matches!(name.as_str(), "anon_inode:[eventfd]" | "anon_inode:[eventpoll]"
            | "anon_inode:[inotify]" | "anon_inode:[timerfd]") {
            (0o600, 0)
        } else if self.fs.dirs.contains(&name) {
            (
                if name == "/run/user/1000" {
                    0o40700
                } else {
                    0o40755
                },
                4096,
            )
        } else if let Some(link) = self.fs.links.get(&name) {
            (0o120777, link.len())
        } else if lookup::character_device(&name) {
            (0o20666, 0)
        } else if self.fs.command(&name).is_some() {
            (0o100555, 0)
        } else if let Some(size) = self.fs.file_len(&name) {
            (0o100755, size)
        } else {
            return Err(self.missing_path(&name));
        };
        let mode = if control_ro.is_some() || task || name == userns::USER || name == PID
            || name == proc_status::THREAD_SELF || name == fdlinks::DIRECTORY
        {
            mode
        } else {
            self.fs.permissions(&name).map_or(mode, |bits| mode & !0o777 | bits)
        };
        let mut b = [0; 144];
        let inode = match ns {
            Some(inode) => inode,
            None => self.locks.inode(&name),
        };
        for (off, value) in [
            (0, 1u64),
            (8, inode),
            (16, self.task_links(&name, task).unwrap_or_else(|| self.fs.names(&name))),
            (24, mode | u64::from(self.family.userns().uid()) << 32),
            (32, u64::from(self.family.userns().gid())),
            (48, size as u64),
            (56, 4096),
            (64, size.div_ceil(512) as u64),
        ] {
            b[off..off + 8].copy_from_slice(&value.to_le_bytes())
        }
        if let Some(times) = self.fs.times.get(&name) {
            for (dst, word) in b[72..120].chunks_exact_mut(8).zip(times.iter().flatten()) {
                dst.copy_from_slice(&word.to_le_bytes());
            }
        }
        Ok(b)
    }
    // The pinned package slices and private writes are already resident.
    // These are cache hints only: even DONTNEED must not discard file bytes
    // or change the shared seek position. A zero length covers the tail.
    fn advise(&self, fd: i32, len: u64, hint: u32) -> Result<u64> {
        let file = self.fd(fd)?;
        if file.status() & 0x20_0000 != 0 {
            return Err(9); // O_PATH
        }
        if self.events.is_pipe(fd) {
            return Err(29); // ESPIPE
        }
        if (len as i64) < 0 || hint > 5 {
            return Err(22);
        }
        Ok(0)
    }

    pub(super) fn files(&mut self, n: u64, [a, b, c, d, e, _]: [u64; 6]) -> Result<u64> {
        if n == 161 {
            return self.enter_fd_root(a);
        }
        if self.family.root_owner().is_some() {
            self.root_operation(n, a, b, c)?;
        }
        let fd = a as i32;
        // O_PATH only permits the descriptor-management subset of fcntl.
        // Reject before copying an iovec, acquiring a lock or changing mode.
        if (matches!(n, 16 | 19 | 20 | 73 | 77 | 91)
            || n == 72 && !matches!(b, 0..=3 | 1030))
            && self.fd(fd)?.status() & 0x20_0000 != 0
        {
            return Err(9);
        }
        #[cfg(not(feature = "tools"))]
        if n == 16 && (0x8900..=0x89ff).contains(&(b as u32))
            && let Some(m) = self.metrics.as_mut()
        {
            m.ip.interfaces += 1;
        }
        match n {
            #[cfg(not(feature = "tools"))]
            137 | 138 => self.statfs(n, a, b),
            303 => self.name_to_handle_at(fd, b, c, d, e as u32),
            332 => self.statx(fd, b, c as u32, d as u32, e),
            319 => self.memfd_create(a, b),
            436 => self.close_range(a as u32, b as u32, c as u32),
            0 => self.read(fd, b, c, None),
            1 => self.write(fd, b, c, None),
            2 => self.open(CWD, a, b, c),
            3 => {
                if self.close_fd(fd) {
                    Ok(0)
                } else {
                    Err(9)
                }
            }
            4 | 6 => self.stat(CWD, &self.at_name(CWD, a, 0)?, b, n == 4),
            5 => self.stat(fd, "", b, true),
            8 => {
                let file = self.fd(fd)?;
                // O_PATH must not reach the data or even consult its
                // length through SEEK_END. This also applies after dup.
                if file.status() & 0x20_0000 != 0 {
                    return Err(9);
                }
                if file.console() || self.events.is_pipe(fd) {
                    return Err(29);
                }
                let origin = match c as u32 {
                    0 => 0,
                    1 => file.offset.get(),
                    2 => self.descriptor_len(fd)?,
                    _ => return Err(22),
                };
                // Linux off_t is signed. Advancing past i64::MAX is an
                // error even when the host index could represent it.
                let pos = origin.checked_add_signed(b as isize)
                    .filter(|&n| n <= i64::MAX as usize).ok_or(22)?;
                file.offset.set(pos);
                Ok(pos as u64)
            }
            16 if b as u32 == 0x541b => self.fionread(fd, c),
            16 if b as u32 == 0x5421 => {
                // FIONBIO updates the open file description, like F_SETFL.
                // Linux takes a pointer to a four-byte integer here.
                let desc = self.fd(fd)?;
                let mut flag = [0; 4];
                self.vm.copy_out(c, &mut flag)?;
                let nonblocking = if i32::from_le_bytes(flag) != 0 {
                    0x800
                } else {
                    0
                };
                desc.flags.set((desc.status() & !0x800) | nonblocking);
                Ok(0)
            }
            16 if self.fds.get(&fd).is_some_and(|d| d.audio.is_some()) => {
                let output = self.fd(fd)?.audio.as_ref().ok_or(9)?.clone();
                output.borrow_mut().ioctl(&mut self.vm, b as u32, c)
            }
            16 => Err(25),
            17 => self.read(fd, b, c, Some(d as usize)),
            18 => self.write(fd, b, c, Some(d as usize)),
            19 | 20 => self.vector(fd, b, c, n == 20),
            21 | 269 | 439 => {
                let (dir, p) = if n == 21 { (CWD, a) } else { (fd, b) };
                // int mode and flags are narrowed only after the syscall filter.
                // Real and effective ids coincide in the private credentials.
                let requested = if n == 21 { b } else { c } & 0xffff_ffff;
                let flags = if n == 439 { d as u32 } else { 0 };
                const NOFOLLOW: u32 = 0x100;
                const EACCESS: u32 = 0x200;
                const EMPTY: u32 = 0x1000;
                if requested & !7 != 0 || flags & !(NOFOLLOW | EACCESS | EMPTY) != 0 {
                    return Err(22);
                }
                // faccessat2 accepts an empty string with AT_EMPTY_PATH,
                // but still requires a non-null pathname pointer.
                if p == 0 {
                    return Err(14);
                }
                let raw = self.at_name(dir, p, flags)?;
                if raw.is_empty() && self.fd(dir)?.desktop.is_some() {
                    return self.desktop_access_fd(dir, requested);
                }
                let key = self.key(dir, &raw);
                #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
                if key.is_err() {
                    self.probe_rejected_lookup(super::tail::Operation::Access, dir, &raw);
                }
                let key = key?;
                if raw.is_empty() && self.held_link(dir, &key) {
                    return self.check_owner(&key, requested).map(|()| 0);
                }
                // Resolve the final component only when requested. A trailing
                // slash still requires a directory, even on a dangling link.
                if flags & NOFOLLOW != 0 && !raw.is_empty() && !lookup::directory_suffix(&raw) {
                    let record = self.stat_record(dir, &raw, false)?;
                    let mode = u16::from_le_bytes([record[24], record[25]]);
                    if mode & 0o170000 == 0o120000 {
                        return if (u64::from(mode) >> 6) & requested == requested {
                            Ok(0)
                        } else {
                            Err(13)
                        };
                    }
                }
                let key = self.resolve_proc(&key)?;
                #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
                self.family.probe_access(&key, requested, &self.fs);
                #[cfg(all(feature = "source-origin", feature = "source-outcome",
                          not(any(feature = "tools", target_os = "orbita"))))]
                self.tail.origin.resolved(&key);
                if lookup::directory_suffix(&raw) && !self.is_directory(&key) {
                    return Err(self.directory_error(&key));
                }
                if self.desktop_path(&key) {
                    return self.desktop_lookup(&key, requested).map(|_| 0);
                }
                // Device nodes appear in stat before the process has
                // opened them. The permission probe must not create a file.
                if lookup::character_device(&key) {
                    if requested & 1 != 0 {
                        return Err(13);
                    }
                    return self.check_owner(&key, requested).map(|_| 0);
                }
                if key == audio::PATH {
                    self.audio_permission()?;
                    return if requested & !2 == 0 { Ok(0) } else { Err(13) };
                }
                if key == userns::USER || key == PID {
                    return match requested {
                        0 | 4 => Ok(0),
                        1..=7 => Err(13),
                        _ => Err(22),
                    };
                }
                if let Some(control) = self.family.userns().control(&key) {
                    return match requested {
                        0 | 4 => Ok(0),
                        2 | 6 if !control.read_only() => Ok(0),
                        1..=7 => Err(13),
                        _ => Err(22),
                    };
                }
                if self.is_directory(&key)
                    || self.task_file_tid(&key).is_some()
                    || self.info_fd(&key).is_some()
                    || self.fs.has_file(&key)
                    || self.fs.command(&key).is_some()
                {
                    self.check_owner(&key, requested)?;
                } else if self.domain.contains(&key) {
                    self.socket_access(&key, requested)?;
                } else {
                    return Err(self.missing_path(&key));
                }
                Ok(0)
            }
            32 => self.duplicate_fd(fd, None, 0, false),
            33 => self.duplicate_fd(fd, Some(b as i32), 0, false),
            292 if b as i32 == fd || c & !CLOEXEC != 0 => Err(22),
            292 => self.duplicate_fd(fd, Some(b as i32), 0, c != 0),
            72 => match b {
                1033 | 1034 => self.memfd_seals(fd, b, c),
                0 | 1030 => self.duplicate_fd(fd, None, c as i32, b == 1030),
                1 => Ok(self.fd(fd)?.cloexec as u64),
                2 => {
                    self.fds.get_mut(&fd).ok_or(9)?.cloexec = c & 1 != 0;
                    Ok(0)
                }
                3 => Ok(self.fd(fd)?.status()),
                5..=7 => self.fcntl_lock(fd, b, c),
                4 => {
                    let obj = self.fd(fd)?;
                    const MUTABLE: u64 = 0x4c00;
                    obj.flags.set((obj.status() & !MUTABLE) | (c & MUTABLE));
                    Ok(0)
                }
                _ => Err(22),
            },
            73 => {
                let lock = self.fd(fd)?.lock.as_ref().ok_or(95)?;
                match lock.request(b) {
                    Err(11) if b & 4 == 0 => {
                        self.wait_lock(fd, Rc::as_ptr(lock) as usize, Request::Whole(b));
                        Ok(0)
                    }
                    result => result,
                }
            }
            74 | 75 => self.sync_file(fd),
            // fallocate(fd, mode, offset, len). Chrome and SQLite reserve
            // large cache files before mapping them. Reserving capacity once
            // avoids glibc's fallback of one pread/pwrite pair per block.
            285 => {
                const KEEP_SIZE: u64 = 1;
                let desc = self.fd(fd)?;
                if (c as i64) < 0 || (d as i64) <= 0 {
                    return Err(22);
                }
                if b & !KEEP_SIZE != 0 {
                    return Err(95);
                }
                if desc.status() & 3 == 0 {
                    return Err(9);
                }
                if desc.user_control().is_some() {
                    return Err(95);
                }
                if let Some(file) = desc.desktop.clone() {
                    let end = c.checked_add(d).filter(|&v| v <= i64::MAX as u64).ok_or(27)?;
                    let key = desc.current_path().into_owned();
                    let grew = file.allocate(self.desktop_files.as_mut().ok_or(9)?, end, b & KEEP_SIZE != 0)
                        .map_err(desktop::errno)?;
                    if grew && !file.is_deleted() {
                        self.changed(&key, false);
                    }
                    return Ok(0);
                }
                if self.events.has(fd) {
                    return Err(29);
                }
                if desc.console() {
                    return Err(19);
                }
                let key = desc.current_path().into_owned();
                let end = c.checked_add(d).filter(|&end| end <= 512 << 20).ok_or(27)? as usize;
                let old = self.fs.file_len(&key).ok_or(19)?;
                if desc.sealed_for_writes() || (end > old && !desc.resize_allowed(old, end)) {
                    return Err(1);
                }
                if end <= old {
                    return Ok(0);
                }
                if desc.memfd.is_none() && self.fs.use_blocks(&key, end) {
                    let keep = b & KEEP_SIZE != 0;
                    let result = self.fs.edit_blocks(&key, |file, pool| file.resize(pool, end, keep));
                    self.block_result(&key, end, result)?;
                    if !keep {
                        self.changed(&key, false);
                    }
                    return Ok(0);
                }
                let bytes = store::edit(self.fs.files.get_mut(&key).ok_or(19)?)?;
                bytes.try_reserve_exact(end - bytes.len()).map_err(|_| {
                    #[cfg(all(feature = "source-outcome", feature = "source-tools", not(feature = "tools")))]
                    self.family.record_tool_growth(bytes.capacity(), end);
                    12
                })?;
                if b & KEEP_SIZE == 0 {
                    bytes.resize(end, 0);
                    self.changed(&key, false);
                }
                Ok(0)
            }
            76 | 77 => {
                let key = if n == 76 {
                    let raw = self.at_name(CWD, a, 0)?;
                    let key = self.resolve_file(&self.key(CWD, &raw)?)?;
                    if lookup::directory_suffix(&raw) && !self.is_directory(&key) {
                        return Err(self.directory_error(&key));
                    }
                    self.check_owner(&key, 2)?;
                    key
                } else {
                    let desc = self.fd(fd)?;
                    if desc.status() & 3 == 0 || desc.console() || self.events.has(fd)
                        || desc.user_control().is_some()
                    {
                        return Err(22);
                    }
                    desc.current_path().into_owned()
                };
                if (b as i64) < 0 {
                    return Err(22);
                }
                if n == 77 && let Some(file) = self.fd(fd)?.desktop.clone() {
                    file.resize(self.desktop_files.as_mut().ok_or(9)?, b).map_err(desktop::errno)?;
                    if !file.is_deleted() {
                        self.changed(&key, false);
                    }
                    return Ok(0);
                }
                if n == 76 && self.desktop_path(&key) {
                    let file = self.desktop_files.as_mut().ok_or(2)?
                        .open(&key, orbita_fs::AccessRequest::WRITE, None, false, false, false)
                        .map_err(desktop::errno)?;
                    return self.desktop_resize(file, b, &key);
                }
                if b > 512 << 20 {
                    return Err(27);
                }
                if self.fs.dirs.contains(&key) {
                    return Err(21);
                }
                let size = b as usize;
                #[cfg(all(feature = "demand-libraries", not(feature = "tools")))]
                self.fs.promote(&key)?;
                if n == 77 {
                    let old = self.fs.file_len(&key).ok_or(2)?;
                    if !self.fd(fd)?.resize_allowed(old, size) {
                        return Err(1);
                    }
                }
                if (n == 76 || !self.is_memfd(fd)) && self.fs.use_blocks(&key, size) {
                    if !self.fs.has_file(&key) {
                        return Err(2);
                    }
                    let result = self.fs.edit_blocks(&key, |file, pool| file.resize(pool, size, false));
                    self.block_result(&key, size, result)?;
                    self.changed(&key, false);
                    return Ok(0);
                }
                let bytes = store::edit(self.fs.files.get_mut(&key).ok_or(2)?)?;
                if size > bytes.len() {
                    growth::reserve(bytes, size).map_err(|_| {
                        #[cfg(all(feature = "source-outcome", feature = "source-tools", not(feature = "tools")))]
                        self.family.record_tool_growth(bytes.capacity(), size);
                        12
                    })?;
                }
                // Truncation never seeks the calling description or its aliases.
                bytes.resize(size, 0);
                self.changed(&key, false);
                Ok(0)
            }
            79 => {
                let mut name = self.cwd.as_bytes().to_vec();
                name.push(0);
                if name.len() as u64 > b {
                    return Err(34);
                }
                self.vm.write(a, &name)?;
                Ok(name.len() as u64)
            }
            80 => {
                let name = self.at_name(CWD, a, 0)?;
                let key = self.resolve_proc(&self.key(CWD, &name)?)?;
                if !self.is_directory(&key) {
                    return Err(self.directory_error(&key));
                }
                self.check_owner(&key, 1)?;
                self.commit_cwd(key);
                Ok(0)
            }
            81 => {
                let desc = self.fd(fd)?;
                self.check_fd_directory(desc)?;
                let key = desc.current_path().into_owned();
                if !self.is_directory(&key) {
                    return Err(20);
                }
                if key.starts_with('\0') {
                    return Err(2);
                }
                self.check_owner(&key, 1)?;
                self.commit_cwd(key);
                Ok(0)
            }
            82 | 264 | 316 => self.rename_at(n, a, b, c, d, e),
            83 | 258 => {
                let (dir, p, mode) = if n == 83 { (CWD, a, b) } else { (fd, b, c) };
                let key = self.unfollowed(&self.key(dir, &self.at_name(dir, p, 0)?)?)?;
                if self.desktop_path(&key) {
                    let permissions = self.family.mode(mode) as u16;
                    self.desktop_files.as_mut().ok_or(2)?.mkdir(&key, permissions).map_err(desktop::errno)?;
                    self.changes.created(&key, true);
                    return Ok(0);
                }
                #[cfg(all(feature = "source-origin", feature = "source-outcome",
                          not(any(feature = "tools", target_os = "orbita"))))]
                self.tail.origin.resolved(&key);
                if key == audio::PATH {
                    return Err(13);
                }
                if !self.fs.dirs.contains(store::parent(&key)) {
                    return Err(2);
                }
                self.check_owner(store::parent(&key), 3)?;
                if self.domain.contains(&key)
                    || self.fs.has_file(&key)
                    || self.fs.links.contains_key(&key)
                    || !self.fs.dirs.insert(key.clone())
                {
                    return Err(17);
                }
                self.changes.created(&key, true);
                self.fs.modes.insert(key, self.family.mode(mode));
                Ok(0)
            }
            84 | 263 if n == 84 || c == 0x200 => {
                let (dir, p) = if n == 84 { (CWD, a) } else { (fd, b) };
                let key = self.removal_name(dir, p, true)?;
                if self.desktop_path(&key) {
                    return self.desktop_remove(&key, true);
                }
                if key == "/" || key == self.cwd || key == "/home" && self.desktop_files.is_some() {
                    return Err(16);
                }
                self.check_owner(store::parent(&key), 3)?;
                if !self.fs.dirs.contains(&key) {
                    return Err(
                        if self.fs.has_file(&key) || self.fs.links.contains_key(&key) {
                            20
                        } else {
                            2
                        },
                    );
                }
                let prefix = format!("{key}/");
                if self
                    .fs
                    .dirs
                    .iter()
                    .chain(self.fs.file_names())
                    .chain(self.fs.links.keys())
                    .chain(self.domain.paths())
                    .any(|name| name.starts_with(&prefix))
                {
                    return Err(39);
                }
                self.unlink_entry(&key);
                Ok(0)
            }
            // creat(path, mode) = open(path, O_WRONLY | O_CREAT | O_TRUNC, mode).
            85 => self.open(CWD, a, 1 | 64 | 512, b),
            87 | 263 => {
                let (dir, p) = if n == 87 { (CWD, a) } else { (fd, b) };
                if n == 263 && c != 0 {
                    return Err(22);
                }
                let key = self.removal_name(dir, p, false)?;
                if self.desktop_path(&key) {
                    return self.desktop_remove(&key, false);
                }
                self.check_owner(store::parent(&key), 3)?;
                if self.fs.dirs.contains(&key) {
                    return Err(21);
                }
                if !self.domain.unlink(&key)
                    && !self.fs.has_file(&key)
                    && !self.fs.links.contains_key(&key)
                {
                    return Err(2);
                }
                self.unlink_entry(&key);
                Ok(0)
            }
            86 | 265 => self.link_entry(n, [a, b, c, d, e, 0]),
            88 | 266 => {
                let target = self.vm.string(a)?;
                if target.is_empty() {
                    return Err(2);
                }
                let (dir, p) = if n == 88 { (CWD, b) } else { (b as i32, c) };
                let link = self.unfollowed(&self.key(dir, &self.at_name(dir, p, 0)?)?)?;
                if self.desktop_path(&link) {
                    return Err(95);
                }
                #[cfg(all(feature = "source-origin", feature = "source-outcome",
                          not(any(feature = "tools", target_os = "orbita"))))]
                self.tail.origin.resolved(&link);
                if link == audio::PATH {
                    return Err(13);
                }
                if !self.fs.dirs.contains(store::parent(&link)) {
                    return Err(2);
                }
                if self.domain.contains(&link)
                    || self.fs.dirs.contains(&link)
                    || self.fs.has_file(&link)
                    || self.fs.links.contains_key(&link)
                {
                    return Err(17);
                }
                self.check_owner(store::parent(&link), 3)?;
                self.changes.created(&link, false);
                self.fs.links.insert(link, target);
                Ok(0)
            }
            90 | 91 | 268 => {
                let (path, mode) = match n {
                    90 => (self.at_name(CWD, a, 0)?, b),
                    91 if b & 0o111 != 0 && self.private_data_fd(fd) => return Err(1),
                    91 => (self.fd(fd)?.current_path().into_owned(), b),
                    _ => (self.at_name(fd, b, 0)?, c),
                };
                let key = if n == 91 {
                    path
                } else {
                    let key = self.resolve_file(&self.key(if n == 90 { CWD } else { fd }, &path)?)?;
                    if lookup::directory_suffix(&path) && !self.is_directory(&key) {
                        return Err(self.directory_error(&key));
                    }
                    key
                };
                if self.desktop_path(&key) {
                    return self.desktop_chmod(&key, (n == 91).then_some(fd), mode);
                }
                if self.family.userns().control(&key).is_some() {
                    return Err(1);
                }
                if !self.fs.dirs.contains(&key)
                    && !self.fs.has_file(&key)
                    && !self.domain.contains(&key)
                {
                    return Err(2);
                }
                if self.fs.immutable_path(&key) {
                    return Err(1);
                }
                self.changes.attributes(&key, self.fs.dirs.contains(&key));
                self.fs.modes.insert(key, mode & 0o777);
                Ok(0)
            }
            95 => Ok(self.family.set_umask(a)),
            89 | 267 => {
                let (dir, p, buf, len) = if n == 89 {
                    (CWD, a, b, c)
                } else {
                    (fd, b, c, d)
                };
                if len == 0 || len > i32::MAX as u64 {
                    return Err(22);
                }
                let raw = self.vm.string(p)?;
                if raw.is_empty() && (dir == CWD || self.fd(dir)?.status() & 0x20_0000 == 0) {
                    return Err(2);
                }
                // readlink leaves a final link untouched, but a trailing
                // slash requires its target to exist and be a directory.
                // Check the prefix before a final ".." can erase it.
                let parent = raw.trim_end_matches('/').strip_suffix("/..");
                let name = match parent {
                    Some("") => "/",
                    Some(path) => path,
                    None => &raw,
                };
                let k = self.key(dir, name)?;
                if parent.is_some() || lookup::directory_suffix(&raw) {
                    let key = self.resolve_proc(&k)?;
                    return Err(if self.is_directory(&key) { 22 } else { self.directory_error(&key) });
                }
                let k = self.unfollowed(&k)?;
                #[cfg(all(feature = "source-origin", feature = "source-outcome",
                          not(any(feature = "tools", target_os = "orbita"))))]
                if !raw.is_empty() { self.tail.origin.resolved(&k); }
                if self.desktop_path(&k) {
                    self.desktop_lookup(&k, 0)?;
                    return Err(if raw.is_empty() { 2 } else { 22 });
                }
                // realpath(3) probes each directory with readlink, expecting
                // EINVAL for an existing non-link and ENOENT for a missing path.
                let target = match self.fs.links.get(&k) {
                    None if k == userns::USER => Cow::Owned(self.family.userns().target()),
                    None if k == PID => Cow::Owned(self.family.scope().target()),
                    None if k == proc_status::THREAD_SELF => Cow::Owned(self.thread_target()),
                    Some(target) => Cow::Borrowed(target.as_str()),
                    None if self.fs.has_file(&k)
                        || lookup::character_device(&k)
                        || self.task_file_tid(&k).is_some()
                        || self.info_fd(&k).is_some()
                        || self.family.userns().control(&k).is_some()
                        || self.is_directory(&k)
                        || self.domain.contains(&k) =>
                    {
                        return Err(if raw.is_empty() { 2 } else { 22 });
                    }
                    None => {
                        let number = k.strip_prefix(fdlinks::PREFIX).ok_or(2)?;
                        let fd = fdinfo::number(number).ok_or(2)?;
                        let path = self.fds.get(&fd).ok_or(2)?;
                        let name = path.current_path();
                        if let Some(ns) = path.namespace() {
                            Cow::Owned(ns.target())
                        } else if let Some(file) = &path.desktop {
                            file.stat(self.desktop_files.as_ref().ok_or(9)?).map_err(desktop::errno)?;
                            if file.is_deleted() {
                                Cow::Owned(format!("{name} (deleted)"))
                            } else {
                                name
                            }
                        } else if name.starts_with('\0') {
                            Cow::Owned(format!("{} (deleted)", path.path))
                        } else {
                            name
                        }
                    }
                };
                let size = target.len().min(len as usize);
                // readlink never appends a terminating NUL, even when truncated.
                self.vm.write(buf, &target.as_bytes()[..size])?;
                Ok(size as u64)
            }
            132 | 235 | 261 | 280 => self.set_times(n, a, b, c, d),
            217 if self.fd(fd)?.status() & 0x20_0000 != 0 => Err(9),
            217 => self.dirents(fd, b, c),
            221 => self.advise(fd, c, d as u32),
            257 => self.open(fd, b, c, d),
            262 => self.stat_at(fd, b, d as u32, c),
            _ => Err(38),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    #[test]
    fn descriptor_search_respects_sparse_dup_targets_and_a_reduced_soft_limit() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        m.limits[7].0 = 128;
        for expected in 3..64 {
            assert_eq!(m.files(32, [1, 0, 0, 0, 0, 0]), Ok(expected));
        }
        assert_eq!(m.files(72, [1, 1030, 96, 0, 0, 0]), Ok(96));
        assert_eq!(m.free_fd(0), Ok(64));
        m.limits[7].0 = 64;
        assert_eq!(m.files(32, [1, 0, 0, 0, 0, 0]), Err(24));
        for fd in [0, 13, 63] {
            assert_eq!(m.files(3, [fd, 0, 0, 0, 0, 0]), Ok(0));
        }
        assert_eq!(m.files(72, [1, 0, 14, 0, 0, 0]), Ok(63));
        assert_eq!(m.files(72, [1, 1030, 3, 0, 0, 0]), Ok(13));
        assert_eq!(m.files(32, [1, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(72, [1, 0, 64, 0, 0, 0]), Err(22));
        assert_eq!(m.files(32, [1, 0, 0, 0, 0, 0]), Err(24));
        assert!(m.fds[&96].cloexec);
        m.fds.clear();
        assert_eq!(m.free_fd(-1), Ok(0));
        m.limits[7].0 = 0;
        assert_eq!(m.free_fd(0), Err(24));
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn uncaptured_window_output_checks_memory_without_a_second_buffer() {
        use crate::runtime::console::Capture;
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        Capture::watch_window(&mut m);
        let p = m.vm.allocate(8192, 4096, 3).unwrap();
        let alias = m.files(32, [1, 0, 0, 0, 0, 0]).unwrap();
        m.vm.write(p, &b"x\n".repeat(2048)).unwrap();
        m.vm.write(p + 4096, b"end").unwrap();
        assert_eq!(m.files(1, [alias, p, 4099, 0, 0, 0]), Ok(4099));
        assert_eq!(m.files(1, [1, 0, 27, 0, 0, 0]), Err(14));
        // The first vector completes even when the next pointer is invalid.
        m.vm.put(p + 4096, p).unwrap();
        m.vm.put(p + 4104, 13).unwrap();
        m.vm.put(p + 4112, 0).unwrap();
        m.vm.put(p + 4120, 32).unwrap();
        assert_eq!(m.files(20, [alias, p + 4096, 2, 0, 0, 0]), Ok(13));
        assert_eq!(m.output.capacity(), 0);
        assert!(m.capture.as_ref().unwrap().diagnostic().is_empty());
        m.vm.write(p, b"notice\n").unwrap();
        assert_eq!(m.files(1, [2, p, 7, 0, 0, 0]), Ok(7));
        assert_eq!(m.capture.unwrap().diagnostic(), ["stderr  notice"]);
    }

    #[cfg(feature = "tools")]
    #[test]
    fn tool_console_retains_only_the_partial_suffix_between_writes() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        m.write_bytes(1, b"a\nb\npart", None).unwrap();
        assert_eq!(m.output, b"part");
        m.write_bytes(2, b"ial\n\n", None).unwrap();
        assert!(m.output.is_empty());
        m.write_bytes(1, &[b'c'; 2049], None).unwrap();
        assert_eq!(m.output, b"c");
        m.flush(true);
        assert!(m.output.is_empty());
    }

    #[test]
    fn procfs_rejects_creation_through_aliases_and_directory_descriptors() {
        let mut fs = Store::new();
        fs.links.insert("/tmp/me".into(), "/proc/self".into());
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"/tmp/me\0").unwrap();
        let dir = m.files(2, [p, 65536, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(21, [p, 5, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(21, [p, 2, 0, 0, 0, 0]), Err(13));
        assert_eq!(m.files(91, [dir, 0o777, 0, 0, 0, 0]), Err(1));
        for file in ["uid_map", "gid_map", "setgroups", "fd/9"] {
            m.vm.write(p + 64, format!("{file}\0").as_bytes()).unwrap();
            let open = |flags| [dir, p + 64, flags, 0o600, 0, 0];
            let policy = file == "setgroups";
            assert_eq!(m.files(257, open(1)), Err(if policy { 13 } else { 2 }));
            assert_eq!(m.files(257, open(65)), Err(13));
            assert_eq!(m.files(258, [dir, p + 64, 0o755, 0, 0, 0]), Err(13));
            assert_eq!(m.files(266, [p, dir, p + 64, 0, 0, 0]), Err(13));
            if policy {
                let fd = m.files(257, open(0)).unwrap();
                assert_eq!(m.files(91, [fd, 0o777, 0, 0, 0, 0]), Err(1));
                m.close_fd(fd as i32);
            } else {
                assert_eq!(m.files(257, open(0)), Err(2));
            }
        }
        let socket = m.network(41, [1, 1, 0, 0, 0, 0]).unwrap();
        let address = b"\x01\0/tmp/me/uid_map\0";
        m.vm.write(p, address).unwrap();
        assert_eq!(m.network(49, [socket, p, address.len() as u64, 0, 0, 0]), Err(13));
        assert!(!m.domain.contains("/proc/self/uid_map"));
        m.vm.write(p, b"/process\0").unwrap();
        assert!(m.files(2, [p, 65, 0o600, 0, 0, 0]).is_ok());
    }

    #[test]
    fn procfs_metadata_and_contents_stay_read_only_across_file_operations() {
        let mut fs = Store::new();
        fs.insert("/proc/self/auxv", b"aux".to_vec());
        fs.links.insert("/tmp/aux".into(), "/proc/self/auxv".into());
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"/tmp/aux\0").unwrap();
        for flags in [1, 2, 512, 514, 0x20_0002, 0x20_0201] {
            assert_eq!(m.files(2, [p, flags, 0, 0, 0, 0]), Err(13));
        }
        assert_eq!(m.files(90, [p, 0o777, 0, 0, 0, 0]), Err(1));
        assert_eq!(m.files(76, [p, 0, 0, 0, 0, 0]), Err(13));
        assert_eq!(m.files(132, [p, 0, 0, 0, 0, 0]), Err(1));
        let fd = m.files(2, [p, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(1, [fd, p, 1, 0, 0, 0]), Err(9));
        assert_eq!(m.files(77, [fd, 0, 0, 0, 0, 0]), Err(22));
        assert_eq!(m.files(280, [fd, 0, 0, 0, 0, 0]), Err(1));
        assert_eq!(m.mmap([0, 4096, 1, 1, fd, 0]), Err(19));
        assert_eq!(m.files(5, [fd, p + 64, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(p + 88).unwrap() & 0o777, 0o400);
        assert_eq!(m.files(0, [fd, p + 64, 32, 0, 0, 0]), Ok(3));
        assert_eq!(m.vm.read(p + 64, 3).unwrap(), b"aux");
        m.vm.write(p, b"/proc/self/auxv\0").unwrap();
        assert_eq!(m.files(87, [p, 0, 0, 0, 0, 0]), Err(13));
        assert!(!m.fs.times.contains_key("/proc/self/auxv"));
        assert_eq!(m.fs.file("/proc/self/auxv").unwrap().as_slice(), b"aux");
    }

    #[test]
    fn seek_rejects_path_descriptions_and_preserves_the_cursor_on_signed_overflow() {
        let mut fs = Store::new();
        fs.insert("/data", b"abcdef".to_vec());
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"/data\0").unwrap();
        let path = m.files(2, [p, 0x20_0000, 0, 0, 0, 0]).unwrap();
        let duplicate = m.files(32, [path, 0, 0, 0, 0, 0]).unwrap();
        for fd in [path, duplicate] {
            for origin in [0, 1, 2, 3, 4, 256] {
                assert_eq!(m.files(8, [fd, 0, origin, 0, 0, 0]), Err(9));
            }
            assert_eq!(m.files(0, [fd, p + 128, 1, 0, 0, 0]), Err(9));
            assert_eq!(m.files(5, [fd, p + 128, 0, 0, 0, 0]), Ok(0));
            assert_eq!(m.vm.word(p + 128 + 48), Ok(6));
        }
        let fd = m.files(2, [p, 0, 0, 0, 0, 0]).unwrap();
        let dup = m.files(32, [fd, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(8, [fd, 1, 0, 0, 0, 0]), Ok(1));
        for origin in [1, 2] {
            assert_eq!(m.files(8, [fd, i64::MAX as u64, origin, 0, 0, 0]), Err(22));
            assert_eq!(m.files(8, [dup, 0, 1, 0, 0, 0]), Ok(1));
        }
        assert_eq!(m.files(8, [dup, u64::MAX, 2, 0, 0, 0]), Ok(5));
        assert_eq!(m.files(8, [fd, 0, (1 << 32) | 1, 0, 0, 0]), Ok(5));
        assert_eq!(m.files(0, [fd, p + 128, 1, 0, 0, 0]), Ok(1));
        assert_eq!(m.vm.read(p + 128, 1).unwrap(), b"f");
    }

    #[test]
    fn short_writes_check_the_whole_buffer_before_changing_file_or_offset() {
        let mut fs = Store::new();
        fs.insert("/data", b"seed".to_vec());
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(8192, 4096, 3).unwrap();
        m.vm.write(p, b"/data\0").unwrap();
        let fd = m.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
        let src = p + 4096 - 5;
        m.vm.write(src, b"abcdefghijklmnopq").unwrap();
        m.vm.protect(p + 4096, 4096, 0).unwrap();
        assert_eq!(m.files(1, [fd, u64::MAX, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(1, [fd, src, 16, 0, 0, 0]), Err(14));
        assert_eq!(m.files(18, [fd, src, 8, 2, 0, 0]), Err(14));
        assert_eq!(&**m.fs.file("/data").unwrap(), b"seed");
        assert_eq!(m.files(8, [fd, 0, 1, 0, 0, 0]), Ok(0));

        m.vm.protect(p + 4096, 4096, 1).unwrap();
        assert_eq!(m.files(1, [fd, src, 16, 0, 0, 0]), Ok(16));
        assert_eq!(m.files(18, [fd, src + 16, 1, 1, 0, 0]), Ok(1));
        assert_eq!(m.files(8, [fd, 0, 1, 0, 0, 0]), Ok(16));
        assert_eq!(m.files(1, [fd, src, 17, 0, 0, 0]), Ok(17));
        assert_eq!(
            &**m.fs.file("/data").unwrap(),
            b"aqcdefghijklmnopabcdefghijklmnopq"
        );
    }

    #[test]
    fn appends_keep_offsets_zero_sparse_bytes_and_leave_snapshots_unchanged() {
        let mut fs = Store::new();
        fs.insert("/data", b"old".to_vec());
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(3 * 4096, 4096, 3).unwrap();
        m.vm.write(p, b"/data\0").unwrap();
        let src = p + 4096 - 5;
        let block = vec![0x43; 8192];
        m.vm.write(src, &block).unwrap();
        let fd = m.files(2, [p, 2 | 1024, 0, 0, 0, 0]).unwrap();
        let cursor = m.files(8, [fd, 0, 1, 0, 0, 0]).unwrap();
        assert_eq!(cursor, 0);
        m.vm.protect(p + 4096, 4096, 0).unwrap();
        assert_eq!(m.files(1, [fd, src, 8192, 0, 0, 0]), Err(14));
        assert_eq!(m.fs.file("/data").unwrap().as_slice(), b"old");
        assert_eq!(m.files(8, [fd, 0, 1, 0, 0, 0]), Ok(cursor));
        m.vm.protect(p + 4096, 4096, 1).unwrap();
        assert_eq!(m.files(1, [fd, src, 8192, 0, 0, 0]), Ok(8192));
        assert_eq!(&m.fs.file("/data").unwrap()[3..], block.as_slice());
        let before = m.fs.file("/data").unwrap().clone();
        assert_eq!(m.files(18, [fd, src, 8192, 9000, 0, 0]), Ok(8192));
        assert_eq!(m.files(8, [fd, 0, 1, 0, 0, 0]), Ok(8195));
        assert_eq!(before.len(), 8195);
        assert_eq!(&before[3..], block.as_slice());
        let current = m.fs.file("/data").unwrap();
        assert_eq!(&current[..8195], before.as_slice());
        assert!(current[8195..9000].iter().all(|&x| x == 0));
        assert_eq!(&current[9000..], block.as_slice());
    }

    #[test]
    fn eventfd_writes_check_exact_lengths_at_the_end_of_a_page() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap() + 4096 - 8;
        let fd = m.event_syscall(290, [0; 6]).unwrap();
        m.vm.put(p, 42).unwrap();
        assert_eq!(m.files(1, [fd, u64::MAX, 0, 0, 0, 0]), Err(22));
        assert_eq!(m.files(1, [fd, p, 7, 0, 0, 0]), Err(22));
        assert_eq!(m.files(1, [fd, p, 9, 0, 0, 0]), Err(14));
        assert_eq!(m.files(0, [fd, p, 8, 0, 0, 0]), Err(11));
        assert_eq!(m.files(1, [fd, p, 8, 0, 0, 0]), Ok(8));
        assert_eq!(m.files(0, [fd, p, 8, 0, 0, 0]), Ok(8));
        assert_eq!(m.vm.word(p), Ok(42));
    }

    #[test]
    fn fadvise_preserves_resident_bytes_and_the_shared_offset() {
        let mut fs = Store::new();
        fs.insert("/data", b"unchanged".to_vec());
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"/data\0").unwrap();
        let fd = m.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
        let dup = m.files(32, [fd, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(8, [dup, 2, 0, 0, 0, 0]), Ok(2));
        for mode in 0..=5 {
            for len in [0, 4, i64::MAX as u64] {
                assert_eq!(m.files(221, [fd, 3, len, mode, 0, 0]), Ok(0));
            }
        }
        assert_eq!(m.files(8, [dup, 0, 1, 0, 0, 0]), Ok(2));
        assert_eq!(m.files(0, [dup, p, 16, 0, 0, 0]), Ok(7));
        assert_eq!(m.vm.read(p, 7).unwrap(), b"changed");
    }

    #[test]
    fn fadvise_distinguishes_pipes_bad_descriptors_and_bad_hints() {
        let mut fs = Store::new();
        fs.insert("/data", b"x".to_vec());
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"/data\0").unwrap();
        let path = m.files(2, [p, 0x20_0000, 0, 0, 0, 0]).unwrap();
        let fd = m.files(2, [p, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(221, [999, 0, 0, 2, 0, 0]), Err(9));
        assert_eq!(m.files(221, [path, 0, 0, 2, 0, 0]), Err(9));
        assert_eq!(m.files(221, [fd, 0, u64::MAX, 2, 0, 0]), Err(22));
        assert_eq!(m.files(221, [fd, 0, 0, 6, 0, 0]), Err(22));
        m.event_syscall(22, [p, 0, 0, 0, 0, 0]).unwrap();
        let ends = m.vm.word(p).unwrap();
        for end in [ends & 0xffff_ffff, ends >> 32] {
            assert_eq!(m.files(221, [end, 0, 0, 2, 0, 0]), Err(29));
        }
    }

    #[test]
    fn canonicalize_cli_bundle_distinguishes_existing_directories_and_dangling_links() {
        let mut fs = Store::new();
        fs.insert("/example.app/bin/cli", vec![]);
        fs.insert("/example.app/libexec/editor", vec![42]);
        fs.links
            .insert("/proc/self/exe".into(), "/example.app/bin/cli".into());
        fs.links.insert("/root_link".into(), "example.app".into());
        fs.links
            .insert("/example.app/dangling".into(), "missing".into());
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let dest = p + 512;
        for (key, errno) in [
            ("/", 22),
            ("/example.app", 22),
            ("/example.app/bin", 22),
            ("/example.app/bin/../libexec", 22),
            ("/example.app/bin/../libexec/editor", 22),
            ("/example.app/bin/cli/child", 20),
            ("/example.app/missing", 2),
            ("/root_link/absent", 2),
        ] {
            m.vm.write(p, format!("{key}\0").as_bytes()).unwrap();
            assert_eq!(m.files(89, [p, dest, 128, 0, 0, 0]), Err(errno), "{key}");
        }
        m.vm.write(p, b"/proc/self/exe\0").unwrap();
        let n = m.files(89, [p, dest, 128, 0, 0, 0]).unwrap();
        assert_eq!(
            m.vm.read(dest, n as usize).unwrap(),
            b"/example.app/bin/cli"
        );
        m.vm.write(p, b"/root_link/dangling\0").unwrap();
        assert_eq!(m.files(89, [p, dest, 0, 0, 0, 0]), Err(22));
        m.vm.write(dest, b"****").unwrap();
        assert_eq!(m.files(267, [CWD as u64, p, dest, 3, 0, 0]), Ok(3));
        assert_eq!(m.vm.read(dest, 4).unwrap(), b"mis*");
        assert_eq!(m.files(6, [p, dest, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(dest + 24).unwrap() as u16, 0o120777);
        assert_eq!(m.files(4, [p, dest, 0, 0, 0, 0]), Err(2));
    }

    #[test]
    fn proc_fd_links_track_a_descriptor_until_close() {
        let mut fs = Store::new();
        fs.insert("/home/main.rs", vec![42]);
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"main.rs\0").unwrap();
        let fd = m.files(2, [p, 0, 0, 0, 0, 0]).unwrap();
        m.vm.write(p, format!("/proc/self/fd/{fd}\0").as_bytes())
            .unwrap();
        assert_eq!(m.files(89, [p, p + 128, 128, 0, 0, 0]), Ok(13));
        assert_eq!(m.vm.read(p + 128, 13).unwrap(), b"/home/main.rs");
        m.files(3, [fd, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(89, [p, p + 128, 128, 0, 0, 0]), Err(2));
    }

    #[test]
    fn shared_mmap_keeps_inode_identity_after_unlink_and_fd_reuse() {
        let mut fs = Store::new();
        fs.insert("/home/clip", vec![7; 8192]);
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"clip\0").unwrap();
        let rw = m.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
        let ro = m.files(2, [p, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.mmap([0, 4096, 3, 1, ro, 0]), Err(13));
        let rx = m.mmap([0, 4096, 5, 1, ro, 4096]).unwrap();
        let private = m.mmap([0, 4096, 3, 2, ro, 4096]).unwrap();
        assert_eq!(m.files(87, [p, 0, 0, 0, 0, 0]), Ok(0));
        let mapped = m.mmap([0, 8192, 3, 1, rw, 0]).unwrap();
        for fd in [rw, ro] {
            assert_eq!(m.files(3, [fd, 0, 0, 0, 0, 0]), Ok(0));
        }
        let new_fd = m.files(2, [p, 0x42, 0o600, 0, 0, 0]).unwrap();
        assert_eq!(new_fd, rw);
        assert_eq!(m.files(77, [new_fd, 8192, 0, 0, 0, 0]), Ok(0));
        let other = m.mmap([0, 4096, 3, 1, new_fd, 4096]).unwrap();
        m.vm.write(mapped + 4096, &[42]).unwrap();
        assert_eq!(m.vm.read(rx, 1).unwrap(), [42]);
        assert_eq!(m.vm.read(private, 1).unwrap(), [7]);
        assert_eq!(m.vm.read(other, 1).unwrap(), [0]);
        assert_eq!(m.vm.protect(rx, 4096, 3), Err(13));
        m.vm.release(mapped, 8192).unwrap();
        assert_eq!(m.vm.read(rx, 1).unwrap(), [42]);
    }

    #[test]
    fn fionbio_changes_shared_flags_and_checks_a_four_byte_argument() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap() + 4092;
        let fd = m.network(41, [1, 0x80001, 0, 0, 0, 0]).unwrap();
        let alias = m.files(32, [fd, 0, 0, 0, 0, 0]).unwrap();
        m.vm.write(p, &(-1i32).to_le_bytes()).unwrap();
        assert_eq!(m.files(16, [fd, 0x5421, p + 1, 0, 0, 0]), Err(14));
        assert_eq!(m.files(16, [fd, 0x5421, p, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(72, [alias, 3, 0, 0, 0, 0]), Ok(0x802));
        assert_eq!(m.files(72, [fd, 1, 0, 0, 0, 0]), Ok(1));
        m.vm.write(p, &[0; 4]).unwrap();
        assert_eq!(m.files(16, [alias, 0x5421, p, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(72, [fd, 3, 0, 0, 0, 0]), Ok(2));
        assert_eq!(m.files(16, [999, 0x5421, p, 0, 0, 0]), Err(9));
    }

    fn creat(m: &mut Machine<'_>, path: u64, mode: u64) -> Result<u64> {
        let mut regs = crate::runtime::Registers { rax: 85, ..Default::default() };
        m.syscall(&mut regs, [path, mode, 0, 0, 0, 0])
    }

    #[test]
    fn creat_uses_cwd_umask_and_independent_write_only_offsets() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"/tmp\0draft\0").unwrap();
        m.files(80, [p, 0, 0, 0, 0, 0]).unwrap();
        m.files(95, [0o027, 0, 0, 0, 0, 0]).unwrap();
        let first = creat(&mut m, p + 5, 0o666).unwrap();
        assert_eq!(m.fs.permissions("/tmp/draft"), Some(0o640));
        assert_eq!(m.files(72, [first, 1, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(72, [first, 3, 0, 0, 0, 0]).unwrap() & (3 | 64 | 512), 1);
        assert_eq!(m.files(0, [first, p, 1, 0, 0, 0]), Err(9));
        assert_eq!(m.files(1, [first, p + 5, 5, 0, 0, 0]), Ok(5));

        let next = creat(&mut m, p + 5, 0o400).unwrap();
        assert!(m.file_data(first as i32).unwrap().is_empty());
        assert_eq!(m.fs.permissions("/tmp/draft"), Some(0o640));
        assert_eq!(m.files(8, [first, 0, 1, 0, 0, 0]), Ok(5));
        assert_eq!(m.files(8, [next, 0, 1, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(1, [next, p + 5, 1, 0, 0, 0]), Ok(1));
        assert_eq!(&**m.file_data(first as i32).unwrap(), b"d");
    }

    #[test]
    fn creat_rejects_bad_names_and_respects_write_checks_after_resolution() {
        let mut fs = Store::new();
        fs.insert("/tmp/locked", b"data".to_vec());
        fs.modes.insert("/tmp/locked".into(), 0o400);
        fs.links.insert("/tmp/link".into(), "locked".into());
        fs.links.insert("/tmp/me".into(), "/proc/self".into());
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        assert_eq!(creat(&mut m, 0, 0o600), Err(14));
        for (name, errno) in [
            ("", 2), ("/tmp", 21), ("/tmp/new/", 21), ("/tmp/missing/child", 2),
            ("/tmp/link", 13), ("/tmp/me/setgroups", 13), ("/tmp/me/new", 13),
        ] {
            m.vm.write(p, format!("{name}\0").as_bytes()).unwrap();
            assert_eq!(creat(&mut m, p, 0o600), Err(errno), "{name:?}");
        }
        assert_eq!(&**m.fs.file("/tmp/locked").unwrap(), b"data");
        assert!(!m.fs.files.contains_key("/tmp/new"));
        assert!(!m.fs.files.contains_key("/proc/self/new"));
        assert_eq!(m.fds.len(), 3);
    }

    #[test]
    fn creat_emfile_leaves_files_and_creation_metadata_untouched() {
        let mut fs = Store::new();
        fs.insert("/tmp/saved", b"keep".to_vec());
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.limits[7].0 = 3;
        for name in ["/tmp/saved", "/tmp/new"] {
            m.vm.write(p, format!("{name}\0").as_bytes()).unwrap();
            assert_eq!(creat(&mut m, p, 0o600), Err(24));
        }
        assert_eq!(&**m.fs.file("/tmp/saved").unwrap(), b"keep");
        assert!(!m.fs.files.contains_key("/tmp/new"));
        assert!(!m.fs.modes.contains_key("/tmp/new"));
        assert!(!m.fs.times.contains_key("/tmp/new"));
    }

    #[test]
    fn overlay_permissions_follow_create_mode_umask_and_explicit_chmod() {
        let mut root = Store::new();
        let mut m = Machine::new(&mut root, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"/tmp/private\0/tmp/private/status\0")
            .unwrap();
        let file = p + 13;
        let stat = p + 128;
        assert_eq!(m.files(83, [p, 0o700, 0, 0, 0, 0]), Ok(0));
        m.files(4, [p, stat, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.vm.word(stat + 24).unwrap() as u16, 0o40700);
        assert_eq!(m.files(95, [0o077, 0, 0, 0, 0, 0]), Ok(0o022));
        let fd = m.files(257, [CWD as u64, file, 0x42, 0o666, 0, 0]).unwrap();
        m.files(5, [fd, stat, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.vm.word(stat + 24).unwrap() as u16, 0o100600);
        assert_eq!(m.files(84, [p, 0, 0, 0, 0, 0]), Err(39));
        assert_eq!(m.files(91, [fd, 0o4400, 0, 0, 0, 0]), Ok(0));
        m.files(4, [file, stat, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.vm.word(stat + 24).unwrap() as u16, 0o100400);
        assert_eq!(m.files(21, [file, 2, 0, 0, 0, 0]), Err(13));
        assert_eq!(m.files(2, [file, 1, 0, 0, 0, 0]), Err(13));
        assert_eq!(m.files(87, [file, 0, 0, 0, 0, 0]), Ok(0));
        let private = m.files(2, [file, 0x42, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(2, [file, 2, 0, 0, 0, 0]), Err(13));
        // The creating descriptor remains valid even when future opens are denied.
        assert_eq!(m.files(1, [private, p, 1, 0, 0, 0]), Ok(1));
        assert_eq!(m.files(87, [file, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(263, [CWD as u64, p, 0x200, 0, 0, 0]), Ok(0));
        // Directory entries are gone, but unlinked open files keep their
        // distinct access bits and data until their final close.
        assert!(!m.fs.modes.contains_key("/tmp/private/status"));
        assert!(!m.fs.modes.contains_key("/tmp/private"));
        m.files(5, [fd, stat, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.vm.word(stat + 24).unwrap() as u16, 0o100400);
        assert!(m.file_data(fd as i32).unwrap().is_empty());
        assert_eq!(m.file_data(private as i32).unwrap().len(), 1);
        m.files(3, [fd, 0, 0, 0, 0, 0]).unwrap();
        m.files(3, [private, 0, 0, 0, 0, 0]).unwrap();
        assert!(m.fs.modes.is_empty());
    }

    #[test]
    fn fallocate_preserves_existing_bytes_and_file_position() {
        let mut fs = Store::new();
        fs.insert("/home/cache", b"cache".to_vec());
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"cache\0").unwrap();
        let fd = m.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(8, [fd, 3, 0, 0, 0, 0]), Ok(3));
        assert_eq!(m.files(285, [fd, 0, 1, 1, 0, 0]), Ok(0));
        assert_eq!(m.files(285, [fd, 1, 8, 8192, 0, 0]), Ok(0));
        assert_eq!(&**m.fs.file("/home/cache").unwrap(), b"cache");
        let reserved = m.fs.files["/home/cache"].capacity();
        assert!(reserved >= 8200);
        assert_eq!(m.files(285, [fd, 0, 8, 8192, 0, 0]), Ok(0));
        assert_eq!(m.files(8, [fd, 0, 1, 0, 0, 0]), Ok(3));
        let file = m.fs.file("/home/cache").unwrap();
        assert_eq!(file.len(), 8200);
        assert_eq!(file.capacity(), reserved);
        assert_eq!(&file[..5], b"cache");
        assert!(file[5..].iter().all(|&x| x == 0));
    }

    #[test]
    fn fallocate_rejects_unsupported_operations_without_changing_files() {
        let mut fs = Store::new();
        fs.insert("/home/data", b"data".to_vec());
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"data\0").unwrap();
        let ro = m.files(2, [p, 0, 0, 0, 0, 0]).unwrap();
        let fd = m.files(2, [p, 1, 0, 0, 0, 0]).unwrap();
        for (handle, mode, offset, len, expected) in [
            (ro, 0, 0, 8, 9),
            (u64::MAX, 0, 0, 8, 9),
            (fd, 0, 0, 0, 22),
            (fd, 0, u64::MAX, 1, 22),
            (fd, 0, 0, u64::MAX, 22),
            (fd, 3, 0, 8, 95),
            (fd, 0, 512 << 20, 1, 27),
            (fd, 1, 1, i64::MAX as u64, 27),
        ] {
            assert_eq!(
                m.files(285, [handle, mode, offset, len, 0, 0]),
                Err(expected)
            );
        }
        assert_eq!(&**m.fs.file("/home/data").unwrap(), b"data");
    }

    #[test]
    fn truncate_preserves_positions_follows_links_and_zeroes_regrowth() {
        let mut fs = Store::new();
        fs.insert("/home/data", b"orbita".to_vec());
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"data\0alias\0").unwrap();
        assert_eq!(m.files(88, [p, p + 5, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(266, [p, CWD as u64, p + 5, 0, 0, 0]), Err(17));
        assert_eq!(m.files(89, [p + 5, p + 128, 32, 0, 0, 0]), Ok(4));
        assert_eq!(m.vm.read(p + 128, 4).unwrap(), b"data");
        let fd = m.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(8, [fd, 5, 0, 0, 0, 0]), Ok(5));
        assert_eq!(m.files(76, [p + 5, 2, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(77, [fd, 4, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(8, [fd, 0, 1, 0, 0, 0]), Ok(5));
        assert_eq!(m.files(77, [fd, u64::MAX, 0, 0, 0, 0]), Err(22));
        assert_eq!(m.files(77, [fd, 513 << 20, 0, 0, 0, 0]), Err(27));
        let ro = m.files(2, [p, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(77, [ro, 0, 0, 0, 0, 0]), Err(22));
        assert_eq!(&**m.fs.file("/home/alias").unwrap(), b"or\0\0");
    }
}
