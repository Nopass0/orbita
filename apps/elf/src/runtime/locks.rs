//! Advisory flock state shared by open descriptions in a private ELF tree.
//! Closing one fd leaves the lock alive through duplicates, a fork or a
//! pending SCM_RIGHTS transfer. The last reference releases it automatically.
use super::Result;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::{Rc, Weak},
};

const SHARED: u64 = 1;
const EXCLUSIVE: u64 = 2;
const NONBLOCK: u64 = 4;
const UNLOCK: u64 = 8;

#[derive(Default)]
struct State {
    readers: usize,
    exclusive: bool,
}

#[derive(Default)]
pub(super) struct Registry(BTreeMap<String, Weak<RefCell<State>>>);

impl Registry {
    pub(super) fn open(&mut self, path: &str) -> Rc<Lease> {
        let state = self.0.get(path).and_then(Weak::upgrade).unwrap_or_else(|| {
            if self.0.len() >= 256 {
                self.0.retain(|_, state| state.strong_count() != 0);
            }
            let state = Rc::new(RefCell::new(State::default()));
            self.0.insert(path.to_owned(), Rc::downgrade(&state));
            state
        });
        Rc::new(Lease {
            state,
            held: Cell::new(UNLOCK),
        })
    }

    pub(super) fn unlink(&mut self, path: &str) {
        self.0.remove(path);
    }
}

pub(super) struct Lease {
    state: Rc<RefCell<State>>,
    held: Cell<u64>,
}

impl Lease {
    fn release(&self) {
        let mut state = self.state.borrow_mut();
        match self.held.replace(UNLOCK) {
            SHARED => state.readers -= 1,
            EXCLUSIVE => state.exclusive = false,
            _ => {}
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
