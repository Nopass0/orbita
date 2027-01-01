//! Event-owned reader and writer views. The provider event serializes
//! changes to the hold counts. Conflicts fail closed and never block
//! the guest compositor or impersonate a different lock owner.
use super::*;
use core::num::NonZeroU64;
use core::sync::atomic::AtomicU64;

#[derive(Default)]
pub(super) struct State {
    writer: AtomicU64,
    depth: usize,
    count: AtomicUsize,
    reads: BTreeMap<NonZeroU64, usize>,
    views: [Option<Value>; 2],
}
impl State {
    pub(super) fn unlocked(&self) -> bool {
        self.writer.load(Ordering::Acquire) == 0
            && self.depth == 0
            && self.count.load(Ordering::Acquire) == 0
            && self.reads.is_empty()
    }
    fn owns(&self, thread: NonZeroU64, write: bool) -> bool {
        if write {
            self.writer.load(Ordering::Acquire) == thread.get() && self.depth > 0
        } else {
            self.reads.get(&thread).is_some_and(|x| *x > 0)
        }
    }
    fn acquire(&mut self, thread: NonZeroU64, write: bool) -> Result<()> {
        let owner = self.writer.load(Ordering::Acquire);
        if owner != 0 && owner != thread.get() {
            return Err(Bad);
        }
        if write {
            let depth = self.depth.checked_add(1).ok_or(Error::Limit)?;
            if owner == 0 {
                if self.count.load(Ordering::Acquire) != 0 {
                    return Err(Bad);
                }
                self.writer
                    .compare_exchange(0, thread.get(), Ordering::AcqRel, Ordering::Acquire)
                    .map_err(|_| Bad)?;
            }
            self.depth = depth;
        } else {
            let count = self
                .count
                .load(Ordering::Acquire)
                .checked_add(1)
                .ok_or(Error::Limit)?;
            *self.reads.entry(thread).or_insert(0) += 1;
            self.count.store(count, Ordering::Release);
        }
        Ok(())
    }
    fn release(&mut self, thread: NonZeroU64, write: bool) -> Result<()> {
        if !self.owns(thread, write) {
            return Err(Bad);
        }
        if write {
            self.depth -= 1;
            if self.depth == 0 {
                self.writer.store(0, Ordering::Release);
            }
        } else {
            let holds = self.reads.get_mut(&thread).ok_or(Bad)?;
            *holds -= 1;
            if *holds == 0 {
                self.reads.remove(&thread);
            }
            self.count.fetch_sub(1, Ordering::AcqRel);
        }
        Ok(())
    }
}

impl Heap {
    pub(in super::super) fn lock_view(&mut self, object: Value, write: bool) -> Result<Value> {
        let index = usize::from(write);
        let Body::ReadWrite(state) = &self.get(object)?.body else {
            return Err(Bad);
        };
        if let Some(value) = state.views[index] {
            return Ok(value);
        }
        let value = self.allocate(0)?;
        self.get_mut(value)?.body = Body::View { object, write };
        let Body::ReadWrite(state) = &mut self.get_mut(object)?.body else {
            return Err(Bad);
        };
        state.views[index] = Some(value);
        Ok(value)
    }
    pub(in super::super) fn access(
        &mut self,
        object: Value,
        view: Value,
        thread: NonZeroU64,
        write: bool,
        acquire: bool,
    ) -> Result<()> {
        if !matches!(self.get(view)?.body,Body::View{object:id,write:mode} if id==object&&mode==write)
        {
            return Err(Bad);
        }
        let Body::ReadWrite(state) = &mut self.get_mut(object)?.body else {
            return Err(Bad);
        };
        if state.views[usize::from(write)] != Some(view) {
            return Err(Bad);
        }
        if acquire {
            state.acquire(thread, write)
        } else {
            state.release(thread, write)
        }
    }
    pub(in super::super) fn held(
        &self,
        object: Value,
        thread: NonZeroU64,
        write: bool,
    ) -> Result<()> {
        let Body::ReadWrite(state) = &self.get(object)?.body else {
            return Err(Bad);
        };
        state.owns(thread, write).then_some(()).ok_or(Bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_read_write_views_bind_their_event_owner_and_hold_depth() {
        let mut h = Heap::for_configuration();
        let mut make = || {
            let v = h.allocate(7).unwrap();
            h.platform(
                7,
                "Ljava/util/concurrent/locks/ReentrantReadWriteLock;",
                &[v],
            )
            .unwrap();
            v
        };
        let first = make();
        let other = make();
        let read = h.lock_view(first, false).unwrap();
        let write = h.lock_view(first, true).unwrap();
        assert_ne!(read, write);
        assert_eq!(h.lock_view(first, true), Ok(write));
        let a = NonZeroU64::new(11).unwrap();
        let b = NonZeroU64::new(12).unwrap();
        assert!(h.access(other, read, a, false, true).is_err());
        assert!(h.access(first, read, a, true, true).is_err());
        h.access(first, write, a, true, true).unwrap();
        h.access(first, write, a, true, true).unwrap();
        h.access(first, write, a, true, false).unwrap();
        h.held(first, a, true).unwrap();
        assert!(h.access(first, write, b, true, false).is_err());
        assert!(h.access(first, read, b, false, true).is_err());
        h.access(first, read, a, false, true).unwrap();
        h.access(first, write, a, true, false).unwrap();
        h.access(first, read, b, false, true).unwrap();
        assert!(h.access(first, write, a, true, true).is_err());
        h.access(first, read, a, false, false).unwrap();
        assert!(h.unlocked(first).is_err());
        h.access(first, read, b, false, false).unwrap();
        h.unlocked(first).unwrap();
        assert!(h.access(first, read, b, false, false).is_err());
    }
}
