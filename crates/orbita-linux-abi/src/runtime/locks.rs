//! Advisory flock state shared by open descriptions in a private ELF tree.
//! Closing one fd leaves the lock alive through duplicates, a fork or a
//! pending SCM_RIGHTS transfer. The last reference releases it automatically.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use super::Result;
use crate::store::Store;
use core::cell::{Cell, RefCell};
use alloc::collections::BTreeMap;
use alloc::rc::{Rc, Weak};

mod records;
pub(super) use records::Record;

#[derive(Clone, Copy, Debug)]
pub(super) enum Request {
    Whole(u64),
    Bytes(Record),
}

const SHARED: u64 = 1;
const EXCLUSIVE: u64 = 2;
const NONBLOCK: u64 = 4;
const UNLOCK: u64 = 8;

#[derive(Default)]
struct State {
    native_inode: Option<orbita_fs::InodeId>,
    readers: usize,
    exclusive: bool,
    publishable: bool,
    moved: Option<String>,
    records: Vec<Record>,
}

#[derive(Default)]
pub(super) struct Registry {
    open: BTreeMap<String, Weak<RefCell<State>>>,
    // Only stat'd or unlinked objects need an explicit identity. Give a
    // newly created file a fresh inode even if it reuses a previous name.
    inodes: BTreeMap<String, u64>,
    next: u64,
    retired: Vec<String>,
}

impl Registry {
    #[cfg(all(test, not(feature = "tools")))]
    pub(super) fn is_open(&self, path: &str) -> bool {
        self.open.get(path).is_some_and(|entry| entry.strong_count() != 0)
    }

    // Another process family can unlink a native file while this machine
    // is parked. A reused spelling must never inherit the stale inode's locks.
    pub(super) fn check_desktop_inode(&mut self, path: &str, inode: orbita_fs::InodeId) {
        if self.open.get(path).and_then(Weak::upgrade)
            .is_some_and(|state| state.borrow().native_inode != Some(inode))
        {
            self.unlink(path);
        }
    }

    pub(super) fn open_desktop(&mut self, path: &str, inode: orbita_fs::InodeId) -> Rc<Lease> {
        self.check_desktop_inode(path, inode);
        let lease = self.open(path);
        lease.state.borrow_mut().native_inode = Some(inode);
        lease
    }

    pub(super) fn open(&mut self, path: &str) -> Rc<Lease> {
        let state = self
            .open
            .get(path)
            .and_then(Weak::upgrade)
            .unwrap_or_else(|| {
                if self.open.len() >= 256 {
                    self.open.retain(|_, state| state.strong_count() != 0);
                }
                let state = Rc::new(RefCell::new(State::default()));
                self.open.insert(path.to_owned(), Rc::downgrade(&state));
                state
            });
        Rc::new(Lease {
            state,
            held: Cell::new(UNLOCK),
        })
    }

    /// Allocate a fresh, unnameable key with no directory entry.
    pub(super) fn anonymous(&mut self) -> (String, Rc<Lease>) {
        self.next += 1;
        let key = format!("\0{}", self.next);
        self.inodes.insert(key.clone(), self.next);
        self.retired.push(key.clone());
        let lease = self.open(&key);
        lease.state.borrow_mut().moved = Some(key.clone());
        (key, lease)
    }

    pub(super) fn temporary(&mut self, publishable: bool) -> (String, Rc<Lease>) {
        let (key, lease) = self.anonymous();
        lease.state.borrow_mut().publishable = publishable;
        (key, lease)
    }

    // Call only after validating the destination. All duplicates and
    // inherited descriptions share this one publication opportunity.
    pub(super) fn claim_temporary(&mut self, key: &str) -> bool {
        let Some(state) = self.open.get(key).and_then(Weak::upgrade) else { return false };
        if !core::mem::take(&mut state.borrow_mut().publishable) {
            return false;
        }
        self.retired.retain(|hidden| hidden != key);
        true
    }

    // Diagnostics must never allocate an inode or affect its lifetime.
    #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
    pub(super) fn known_inode(&self, path: &str) -> Option<u64> {
        self.inodes.get(path).copied()
    }

    pub(super) fn inode(&mut self, path: &str) -> u64 {
        if let Some(&inode) = self.inodes.get(path) {
            return inode;
        }
        self.next += 1;
        self.inodes.insert(path.into(), self.next);
        self.next
    }

    /// Resolve the current overlay key for an inode held only by a mapping.
    /// A recycled descriptor or a newly created file can never supply it.
    pub(super) fn path_for_inode(&self, inode: u64) -> Option<&str> {
        self.inodes
            .iter()
            .find_map(|(name, &id)| (inode == id).then_some(name.as_str()))
    }

    pub(super) fn unlink(&mut self, path: &str) {
        self.open.remove(path);
        self.inodes.remove(path);
    }

    // Native directory moves keep inode handles intact. Update only the
    // descriptions with live paths under that directory, including peers.
    pub(super) fn rebind_below(&mut self, old: &str, new: &str) {
        let prefix = format!("{old}/");
        let keys: Vec<_> = self.open.range(prefix.clone()..)
            .take_while(|(path, _)| path.starts_with(&prefix))
            .map(|(path, _)| path.clone()).collect();
        for key in keys {
            self.rebind(&key, &format!("{new}{}", &key[old.len()..]));
        }
    }

    pub(super) fn rebind(&mut self, old: &str, new: &str) {
        if let Some(id) = self.inodes.remove(old) {
            self.inodes.insert(new.into(), id);
        }
        if let Some(live) = self.open.remove(old)
            && let Some(s) = live.upgrade()
        {
            s.borrow_mut().moved = Some(new.into());
            self.open.insert(new.into(), live);
        }
    }

    // No guest pathname can refer to these private keys. An fd in another
    // process or in an SCM_RIGHTS queue must keep the original file alive.
    pub(super) fn retire(&mut self, path: &str) -> Option<String> {
        if !self.open.get(path).is_some_and(|s| s.strong_count() > 0) {
            self.unlink(path);
            return None;
        }
        let hidden = format!("\0{}", self.inode(path));
        self.retired.push(hidden.clone());
        Some(hidden)
    }

    pub(super) fn collect(&mut self, fs: &mut Store, finish: bool) {
        self.retired.retain(|key| {
            if !finish && self.open.get(key).is_some_and(|s| s.strong_count() > 0) {
                return true;
            }
            #[cfg(all(feature = "demand-libraries", not(feature = "tools")))]
            fs.pending.files.remove(key);
            fs.blocks.remove(key);
            fs.files.remove(key);
            fs.dirs.remove(key);
            fs.links.remove(key);
            fs.modes.remove(key);
            fs.times.remove(key);
            self.open.remove(key);
            self.inodes.remove(key);
            false
        });
    }
}

pub(super) struct Lease {
    state: Rc<RefCell<State>>,
    held: Cell<u64>,
}

impl Lease {
    // Opening /proc/self/fd/N creates a separate open description. Its
    // flock ownership is independent, but the inode and record locks match.
    pub(super) fn reopen(&self) -> Rc<Self> {
        Rc::new(Self { state: self.state.clone(), held: Cell::new(UNLOCK) })
    }

    pub(super) fn redirected(&self) -> Option<String> {
        self.state.borrow().moved.clone()
    }

    fn release(&self) {
        let mut state = self.state.borrow_mut();
        match self.held.replace(UNLOCK) {
            SHARED => state.readers -= 1,
            EXCLUSIVE => state.exclusive = false,
            _ => {}
        }
    }

    pub(super) fn retry(&self, request: Request) -> Result<u64> {
        match request {
            Request::Whole(flags) => self.request(flags),
            Request::Bytes(record) => self.record(record),
        }
    }

    pub(super) fn request(&self, flags: u64) -> Result<u64> {
        let mode = flags & !NONBLOCK;
        if !matches!(mode, SHARED | EXCLUSIVE | UNLOCK) {
            return Err(22);
        }
        if self.held.get() == mode {
            return Ok(0);
        }
        self.release();
        let mut state = self.state.borrow_mut();
        match mode {
            SHARED if !state.exclusive => state.readers += 1,
            EXCLUSIVE if state.readers == 0 && !state.exclusive => state.exclusive = true,
            UNLOCK => {}
            _ => return Err(11),
        }
        self.held.set(mode);
        Ok(0)
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locks_follow_open_descriptions_but_not_an_unlinked_path() {
        let mut registry = Registry::default();
        let a = registry.open("/tmp/f");
        let duplicate = a.clone();
        let b = registry.open("/tmp/f");
        assert_eq!(a.request(SHARED), Ok(0));
        assert_eq!(b.request(SHARED), Ok(0));
        assert_eq!(a.request(EXCLUSIVE | NONBLOCK), Err(11));
        assert_eq!(b.request(EXCLUSIVE), Ok(0));
        assert_eq!(a.request(SHARED), Err(11));
        assert_eq!(b.request(UNLOCK), Ok(0));
        assert_eq!(a.request(EXCLUSIVE), Ok(0));
        assert_eq!(a.request(SHARED | EXCLUSIVE), Err(22));
        drop(a);
        assert_eq!(b.request(EXCLUSIVE), Err(11));
        registry.unlink("/tmp/f");
        let replacement = registry.open("/tmp/f");
        assert_eq!(replacement.request(EXCLUSIVE), Ok(0));
        drop(duplicate);
        assert_eq!(b.request(EXCLUSIVE), Ok(0));
    }

    #[test]
    fn blocking_flock_resumes_after_peer_unlock_without_parking_the_process() {
        use crate::runtime::{Machine, Registers, Store};
        let mut tree = Store::new();
        let mut m = Machine::new(&mut tree, false);
        let p = m.vm.allocate(8192, 4096, 3).unwrap();
        m.vm.write(p, b"/tmp/file\0").unwrap();
        // The second independent O_RDWR open requires owner permissions.
        let a = m.files(2, [p, 66, 0o600, 0, 0, 0]).unwrap();
        let b = m.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
        let mut regs = Registers::default();
        let child = m.thread(&regs, [0x10100, p + 8192, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(73, [a, EXCLUSIVE, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(73, [b, EXCLUSIVE | NONBLOCK, 0, 0, 0, 0]), Err(11));
        assert_eq!(m.files(73, [b, SHARED, 0, 0, 0, 0]), Ok(0));
        m.rotate(&mut regs, false).unwrap();
        assert_eq!(m.tid, child);
        assert_eq!(m.files(73, [a, UNLOCK, 0, 0, 0, 0]), Ok(0));
        m.rotate(&mut regs, true).unwrap();
        assert_eq!((m.tid, regs.rax), (1, 0));
        assert_eq!(m.files(73, [a, EXCLUSIVE | NONBLOCK, 0, 0, 0, 0]), Err(11));
    }
}
