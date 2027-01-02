//! inotify for the private in-memory tree. Watches are local to one
//! application family. dup, fork and rights transfer share one event queue.
//! A weak reference in the registry never keeps a descriptor alive.
use super::{Machine, Memory, Result, Source};
use crate::store;
use alloc::{
    collections::VecDeque,
    rc::{Rc, Weak},
    string::String,
    vec::Vec,
};
use core::cell::RefCell;

const ACCESS: u32 = 1;
const MODIFY: u32 = 2;
const ATTRIB: u32 = 4;
const CLOSE_WRITE: u32 = 8;
const CLOSE_NOWRITE: u32 = 0x10;
const OPEN: u32 = 0x20;
const MOVED_FROM: u32 = 0x40;
const MOVED_TO: u32 = 0x80;
const CREATE: u32 = 0x100;
const DELETE: u32 = 0x200;
const DELETE_SELF: u32 = 0x400;
const MOVE_SELF: u32 = 0x800;
const ALL: u32 = 0xfff;
const OVERFLOW: u32 = 0x4000;
const IGNORED: u32 = 0x8000;
const ONLYDIR: u32 = 1 << 24;
const NOFOLLOW: u32 = 1 << 25;
const EXCL_UNLINK: u32 = 1 << 26;
const MASK_CREATE: u32 = 1 << 28;
const ADD: u32 = 1 << 29;
const ISDIR: u32 = 1 << 30;
const ONESHOT: u32 = 1 << 31;
const LIMIT: usize = 256;
const CAPACITY: usize = 64 << 10;
const INSTANCES: usize = 32;

// One registry per application family. Every live instance has its own
// watch table, including after dup, fork and descriptor passing.
pub(in crate::runtime) const PROC_LIMITS: [(&str, usize); 2] = [
    ("/proc/sys/fs/inotify/max_user_instances", INSTANCES),
    ("/proc/sys/fs/inotify/max_user_watches", INSTANCES * LIMIT),
];

struct Watch {
    path: String,
    id: i32,
    mask: u32,
}

#[derive(Default)]
pub(super) struct Queue {
    descriptors: Vec<Watch>,
    next: i32,
    messages: VecDeque<Vec<u8>>,
    size: usize,
    pub(super) epoch: u64,
    overflow: bool,
}

fn record(id: i32, mask: u32, cookie: u32, name: &str) -> Vec<u8> {
    let len = if name.is_empty() {
        0
    } else {
        (name.len() + 1).next_multiple_of(16)
    };
    let mut bytes = Vec::with_capacity(16 + len);
    for value in [id as u32, mask, cookie, len as u32] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(name.as_bytes());
    bytes.resize(16 + len, 0);
    bytes
}

impl Queue {
    fn add(&mut self, path: String, mask: u32) -> Result<u64> {
        if mask & ALL == 0
            || mask & !(ALL | ONLYDIR | NOFOLLOW | EXCL_UNLINK | MASK_CREATE | ADD | ONESHOT) != 0
            || mask & (MASK_CREATE | ADD) == (MASK_CREATE | ADD)
        {
            return Err(22);
        }
        let stored = mask & (ALL | ONESHOT | EXCL_UNLINK);
        if let Some(w) = self.descriptors.iter_mut().find(|w| w.path == path) {
            if mask & MASK_CREATE != 0 {
                return Err(17);
            }
            if mask & ADD != 0 {
                w.mask |= stored;
            } else {
                w.mask = stored;
            }
            return Ok(w.id as u64);
        }
        if self.descriptors.len() >= LIMIT {
            return Err(28);
        }
        self.next = self.next.checked_add(1).ok_or(28)?;
        self.descriptors.push(Watch {
            path,
            id: self.next,
            mask: stored,
        });
        Ok(self.next as u64)
    }

    fn remove(&mut self, id: i32) -> Result<u64> {
        let i = self.descriptors.iter().position(|w| w.id == id).ok_or(22)?;
        self.descriptors.swap_remove(i);
        self.push(record(id, IGNORED, 0, ""));
        Ok(0)
    }

    fn push(&mut self, mut bytes: Vec<u8>) {
        if self.overflow || self.messages.back() == Some(&bytes) {
            return;
        }
        if self.size + bytes.len() > CAPACITY - 16 {
            self.overflow = true;
            bytes = record(-1, OVERFLOW, 0, "");
        }
        self.size += bytes.len();
        self.epoch = self.epoch.wrapping_add(1);
        self.messages.push_back(bytes);
    }

    pub(super) fn unread(&self) -> usize {
        self.size
    }

    pub(super) fn ready(&self) -> u32 {
        u32::from(!self.messages.is_empty()) * super::IN
    }

    pub(super) fn read(&mut self, vm: &mut Memory, dst: u64, n: usize) -> Result<usize> {
        if self.messages.is_empty() {
            return Err(11);
        }
        let mut bytes = Vec::new();
        let mut consumed = 0;
        for message in &self.messages {
            if message.len() + bytes.len() > n {
                break;
            }
            bytes.extend_from_slice(message);
            consumed += 1;
        }
        if consumed == 0 {
            return Err(22);
        }
        // Check the whole result before consuming any event.
        vm.write(dst, &bytes)?;
        self.messages.drain(..consumed);
        self.size -= bytes.len();
        if self.messages.is_empty() {
            self.overflow = false;
        }
        Ok(bytes.len())
    }

    fn dispatch(&mut self, path: &str, mask: u32, dir: bool, cookie: u32, children: bool) {
        let target = if children { store::parent(path) } else { path };
        let Some(w) = self.descriptors.iter().find(|w| w.path == target) else {
            return;
        };
        let interested = w.mask & mask != 0;
        let remove = mask == DELETE_SELF || (interested && w.mask & ONESHOT != 0);
        let id = w.id;
        if interested {
            let name = if children {
                path.rsplit('/').next().unwrap()
            } else {
                ""
            };
            self.push(record(id, mask | if dir { ISDIR } else { 0 }, cookie, name));
        }
        if remove {
            let _ = self.remove(id);
        }
    }
}

#[derive(Default)]
pub(in crate::runtime) struct Registry {
    handles: Vec<Weak<RefCell<Queue>>>,
    cookie: u32,
}

impl Registry {
    fn new_queue(&mut self) -> Result<Rc<RefCell<Queue>>> {
        self.handles.retain(|p| p.strong_count() != 0);
        if self.handles.len() >= INSTANCES {
            return Err(24);
        }
        let q = Rc::new(RefCell::new(Queue::default()));
        self.handles.push(Rc::downgrade(&q));
        Ok(q)
    }

    fn each(&mut self, mut f: impl FnMut(&mut Queue)) {
        self.handles.retain(|slot| {
            if let Some(q) = slot.upgrade() {
                f(&mut q.borrow_mut());
                true
            } else {
                false
            }
        });
    }

    fn event(&mut self, path: &str, mask: u32, dir: bool) {
        if self.handles.is_empty() || !path.starts_with('/') {
            return;
        }
        self.each(|q| {
            q.dispatch(path, mask, dir, 0, false);
            if path != "/" {
                q.dispatch(path, mask, dir, 0, true);
            }
        });
    }

    pub(in crate::runtime) fn created(&mut self, path: &str, dir: bool) {
        self.each(|q| q.dispatch(path, CREATE, dir, 0, true));
    }

    pub(in crate::runtime) fn modified(&mut self, path: &str) {
        self.event(path, MODIFY, false);
    }
    pub(in crate::runtime) fn accessed<'a>(&mut self, path: impl FnOnce() -> alloc::borrow::Cow<'a, str>) {
        // A renamed or unlinked description can require an owned string.
        // Resolve it only if a local queue might observe the access.
        if !self.handles.is_empty() {
            self.event(&path(), ACCESS, false);
        }
    }
    pub(in crate::runtime) fn attributes(&mut self, path: &str, dir: bool) {
        self.event(path, ATTRIB, dir);
    }
    pub(in crate::runtime) fn opened(&mut self, path: &str, dir: bool) {
        self.event(path, OPEN, dir);
    }
    pub(in crate::runtime) fn closed(&mut self, path: &str, dir: bool, write: bool) {
        self.event(path, if write { CLOSE_WRITE } else { CLOSE_NOWRITE }, dir);
    }
    pub(in crate::runtime) fn deleted(&mut self, path: &str, dir: bool) {
        self.each(|q| {
            q.dispatch(path, DELETE, dir, 0, true);
            q.dispatch(path, DELETE_SELF, dir, 0, false);
        });
    }
    // Replacing a name destroys the old inode. Retire its watches before
    // moving the source watches there. The directory sees a single move.
    pub(in crate::runtime) fn replaced(&mut self, path: &str) {
        self.each(|q| {
            q.dispatch(path, ATTRIB, false, 0, false);
            q.dispatch(path, DELETE_SELF, false, 0, false);
        });
    }
    pub(in crate::runtime) fn detached(&mut self, name: &str, old: &str, new: &str) {
        self.each(|q| {
            q.dispatch(name, DELETE, false, 0, true);
            q.dispatch(old, ATTRIB, false, 0, false);
            if old != new {
                for watch in &mut q.descriptors {
                    if watch.path == old {
                        watch.path = new.into();
                    }
                }
            }
        });
    }
    pub(in crate::runtime) fn moved(&mut self, from: &str, to: &str, dir: bool) {
        if self.handles.is_empty() {
            return;
        }
        self.cookie = self.cookie.wrapping_add(1).max(1);
        let cookie = self.cookie;
        self.each(|q| {
            q.dispatch(from, MOVED_FROM, dir, cookie, true);
            q.dispatch(to, MOVED_TO, dir, cookie, true);
            q.dispatch(from, MOVE_SELF, dir, 0, false);
            for w in &mut q.descriptors {
                if w.path == from
                    || dir
                        && w.path
                            .strip_prefix(from)
                            .is_some_and(|s| s.starts_with('/'))
                {
                    w.path.replace_range(..from.len(), to);
                }
            }
        });
    }
}

impl Machine<'_> {
    pub(super) fn inotify(&mut self, n: u64, a: u64, b: u64, c: u64) -> Result<u64> {
        if n == 253 || n == 294 {
            let flags = if n == 253 { 0 } else { a as u32 as u64 };
            if flags & !0x80800 != 0 {
                return Err(22);
            }
            let queue = self.changes.new_queue()?;
            return self.event(Source::Changes(queue), flags);
        }
        let fd = a as i32;
        self.fds.get(&fd).ok_or(9)?;
        let Some(Source::Changes(handle)) = self.events.0.get(&fd) else {
            return Err(22);
        };
        if n == 255 {
            return handle.borrow_mut().remove(b as i32);
        }
        let mask = c as u32;
        let path = self.watch_path(b, mask & NOFOLLOW != 0, mask & ONLYDIR != 0)?;
        handle.borrow_mut().add(path, mask)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    fn word(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }

    fn read_limit(m: &mut Machine<'_>, p: u64, name: &str) -> usize {
        let path = alloc::format!("/proc/sys/fs/inotify/{name}\0");
        m.vm.write(p, path.as_bytes()).unwrap();
        assert_eq!(m.files(2, [p, 1, 0, 0, 0, 0]), Err(13));
        let fd = m.files(2, [p, 0x80000, 0, 0, 0, 0]).unwrap();
        let len = m.files(0, [fd, p + 256, 32, 0, 0, 0]).unwrap();
        let bytes = m.vm.read(p + 256, len as usize).unwrap();
        assert_eq!(m.files(0, [fd, p + 256, 32, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(3, [fd, 0, 0, 0, 0, 0]), Ok(0));
        let text = core::str::from_utf8(&bytes).unwrap();
        text.strip_suffix('\n').unwrap().parse().unwrap()
    }

    #[test]
    fn proc_reports_the_actual_private_inotify_capacity() {
        let mut fs = Store::new();
        crate::runtime::system::install(&mut fs);
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let instances = read_limit(&mut m, p, "max_user_instances");
        let watches = read_limit(&mut m, p, "max_user_watches");
        let mut queues = Vec::new();
        for _ in 0..instances {
            queues.push(m.changes.new_queue().unwrap());
        }
        assert_eq!(m.changes.new_queue().err(), Some(24));
        let mut queue = queues[0].borrow_mut();
        for n in 0..watches / instances {
            queue.add(alloc::format!("/watched/{n}"), ATTRIB).unwrap();
        }
        assert_eq!(queue.descriptors.len() * instances, watches);
        assert_eq!(queue.add("/full".into(), ATTRIB), Err(28));
        assert_eq!(queue.add("/watched/0".into(), MODIFY), Ok(1));
        queue.remove(1).unwrap();
        assert!(queue.add("/new".into(), ATTRIB).is_ok());
    }

    #[test]
    fn inotify_changes_are_real_pollable_records_shared_across_duplicates() {
        let mut fs = Store::new();
        fs.mkdir_all("/watch");
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"/watch\0").unwrap();
        m.vm.write(p + 32, b"/watch/note\0").unwrap();
        let dst = p + 256;
        let fd = m.event_syscall(294, [0x80800, 0, 0, 0, 0, 0]).unwrap();
        let flags = CREATE | MODIFY | CLOSE_WRITE | DELETE | ONLYDIR;
        let id = m
            .event_syscall(254, [fd, p, flags as u64, 0, 0, 0])
            .unwrap();
        assert_eq!(
            m.event_syscall(254, [fd, p, (flags | MASK_CREATE) as u64, 0, 0, 0]),
            Err(17)
        );
        let copy = m.duplicate_fd(fd as i32, None, 0, false).unwrap();
        m.close_fd(fd as i32);
        let endpoint = m.events.local_endpoint(copy as i32).unwrap();
        assert_eq!(m.events.local_ready(copy as i32, endpoint), Some(0));
        let file = m.files(2, [p + 32, 0xc1, 0o600, 0, 0, 0]).unwrap();
        assert_eq!(m.files(1, [file, p, 6, 0, 0, 0]), Ok(6));
        assert_eq!(m.files(3, [file, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.events.local_ready(copy as i32, endpoint), Some(1));
        assert_eq!(m.files(0, [copy, dst, 31, 0, 0, 0]), Err(22));
        assert_eq!(m.files(0, [copy, p + 4090, 96, 0, 0, 0]), Err(14));
        assert_eq!(m.files(0, [copy, dst, 1000, 0, 0, 0]), Ok(96));
        let bytes = m.vm.read(dst, 96).unwrap();
        for (i, mask) in [CREATE, MODIFY, CLOSE_WRITE].into_iter().enumerate() {
            let at = i * 32;
            assert_eq!(word(&bytes, at), id as u32);
            assert_eq!(word(&bytes, at + 4), mask);
            assert_eq!(word(&bytes, at + 12), 16);
            assert_eq!(&bytes[at + 16..at + 21], b"note\0");
        }
        assert_eq!(m.files(87, [p + 32, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.event_syscall(255, [copy, id, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(0, [copy, dst, 48, 0, 0, 0]), Ok(48));
        assert_eq!(word(&m.vm.read(dst, 48).unwrap(), 36), IGNORED);
        assert_eq!(m.files(0, [copy, dst, 64, 0, 0, 0]), Err(11));
    }

    #[test]
    fn rename_cookie_follows_the_original_node_and_oneshot_is_removed() {
        let mut reg = Registry::default();
        let handle = reg.new_queue().unwrap();
        let mut q = handle.borrow_mut();
        q.add("/a".into(), MOVED_FROM | MOVED_TO).unwrap();
        q.add("/a/original".into(), MOVE_SELF | ONESHOT).unwrap();
        q.add("/a/original/note".into(), MODIFY).unwrap();
        drop(q);
        reg.moved("/a/original", "/a/new", true);
        reg.modified("/a/new/note");
        reg.modified("/a/new/note");
        let q = handle.borrow();
        assert_eq!(q.messages.len(), 5);
        let cookie = word(&q.messages[0], 8);
        assert_ne!(cookie, 0);
        assert_eq!(cookie, word(&q.messages[1], 8));
        assert_eq!(word(&q.messages[0], 4), MOVED_FROM | ISDIR);
        assert_eq!(word(&q.messages[1], 4), MOVED_TO | ISDIR);
        assert_eq!(word(&q.messages[2], 4), MOVE_SELF | ISDIR);
        assert_eq!(word(&q.messages[3], 4), IGNORED);
        assert_eq!(word(&q.messages[4], 4), MODIFY);
    }

    #[test]
    fn overflow_is_bounded_and_new_events_resume_after_draining() {
        let mut q = Queue::default();
        for i in 1..8192 {
            q.push(record(i, CREATE, 0, "event"));
        }
        assert!(q.size <= CAPACITY);
        assert!(q.overflow);
        assert_eq!(q.messages.back(), Some(&record(-1, OVERFLOW, 0, "")));
        let mut vm = Memory::default();
        let at = vm.allocate(CAPACITY as u64, 4096, 3).unwrap();
        let n = q.size;
        assert_eq!(q.read(&mut vm, at, CAPACITY), Ok(n));
        assert!(!q.overflow);
        q.push(record(1, MODIFY, 0, "event"));
        assert_eq!(q.ready(), 1);
    }
}
