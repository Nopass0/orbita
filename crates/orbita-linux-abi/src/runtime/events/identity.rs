//! A close removes an epoll registration only when there is no remaining
//! descriptor for the same open description in this process. No extra
//! strong reference keeps a pipe, socket, pidfd or inner queue alive.
use super::{BTreeMap, Rc, Result, Source, delivery::Queue};
use core::ops::RangeInclusive;

// Keep all watches using the same live descriptor contiguous. Registration
// identity still includes the number originally passed to epoll_ctl.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Key {
    pub(super) live: i32,
    registered: i32,
}

impl Key {
    #[cfg(all(
        feature = "source-key-proof",
        feature = "source-origin",
        not(feature = "tools")
    ))]
    pub(super) fn rebound(&self) -> bool {
        self.registered != self.live
    }

    pub(super) fn bound(fd: i32) -> RangeInclusive<Self> {
        Self {
            live: fd,
            registered: i32::MIN,
        }..=Self {
            live: fd,
            registered: i32::MAX,
        }
    }
}

impl Source {
    pub(super) fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Socket(a), Self::Socket(b)) => Rc::ptr_eq(a, b),
            (Self::Queue(a), Self::Queue(b)) => Rc::ptr_eq(a, b),
            (Self::Timer(a), Self::Timer(b)) => Rc::ptr_eq(a, b),
            (Self::Changes(a), Self::Changes(b)) => Rc::ptr_eq(a, b),
            (Self::Counter { count: a, .. }, Self::Counter { count: b, .. }) => Rc::ptr_eq(a, b),
            (Self::Pipe { _end: a, .. }, Self::Pipe { _end: b, .. }) => Rc::ptr_eq(a, b),
            // Separate pidfd_open calls share process state, not open descriptions.
            (Self::Process(_, a), Self::Process(_, b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl Queue {
    pub(super) fn key(
        &self,
        sources: &BTreeMap<i32, Source>,
        fd: i32,
        source: &Source,
    ) -> Result<Key> {
        let direct = Key {
            live: fd,
            registered: fd,
        };
        // A dup2 can restore the original pair. A different object that
        // happens to use this number must be independently registerable.
        if self.rebound && !self.watches.contains_key(&direct) {
            for &key in self.watches.keys() {
                if key.registered == fd && source.same(sources.get(&key.live).ok_or(9)?) {
                    return Ok(key);
                }
            }
        }
        Ok(direct)
    }

    pub(super) fn detach(&mut self, fd: i32, mut alias: impl FnMut() -> Option<i32>) {
        while let Some((&old, _)) = self.watches.range(Key::bound(fd)).next() {
            let Some(live) = alias() else {
                self.remove(old);
                continue;
            };
            let new = Key { live, ..old };
            let watch = self.watches.remove(&old).unwrap();
            self.watches.insert(new, watch);
            self.rebound = true;
            if self.after == Some(old) {
                self.after = Some(new);
            }
            if let Some(signals) = &mut self.signals {
                signals.transfer(old, new);
            }
        }
    }
}
