//! Ownership of an SDK document's private worker. A generation belongs to
//! one application root, never to a user-provided address or process ID.

/// Current peer of a browser process. Opening a new document drops the old
/// peer before a new handle can be used. Generation zero is never valid.
pub struct Client<T> {
    generation: u32,
    peer: Option<T>,
    pid: Option<u32>,
    phase: Phase,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Idle,
    Sent,
    Waiting,
}

impl<T> Default for Client<T> {
    fn default() -> Self {
        Self {
            generation: 0,
            peer: None,
            pid: None,
            phase: Phase::Idle,
        }
    }
}

impl<T> Client<T> {
    /// Replace the current document. Fail closed instead of wrapping a handle.
    pub fn open(&mut self, peer: T) -> Option<u64> {
        let next = self.generation.checked_add(1)?;
        self.peer = Some(peer);
        self.generation = next;
        self.pid = None;
        self.phase = Phase::Idle;
        Some(next.into())
    }

    /// Check the entire supplied handle, including all unused upper bits.
    pub fn owns(&self, id: u64) -> bool {
        self.peer.is_some() && id == u64::from(self.generation)
    }

    /// Drop only the named generation. A late close cannot cancel navigation.
    pub fn close(&mut self, id: u64) -> bool {
        if !self.owns(id) {
            return false;
        }
        self.peer = None;
        self.pid = None;
        self.phase = Phase::Idle;
        true
    }

    /// Commit exactly one complete request. Do not retain client pointers.
    pub fn send(&mut self, id: u64, commit: impl FnOnce(&T) -> bool) -> bool {
        if !self.owns(id) || self.phase != Phase::Idle {
            return false;
        }
        if !self.peer.as_ref().is_some_and(commit) {
            return false;
        }
        self.phase = Phase::Sent;
        true
    }

    /// Only the scheduler may start a peer. A user syscall merely enqueues
    /// data. Giving the worker its own address space requires leaving ring 3.
    pub fn pending(&self) -> Option<&T> {
        if self.pid.is_none() && self.phase != Phase::Idle {
            self.peer.as_ref()
        } else {
            None
        }
    }

    /// Register the actual worker PID, at most once for this generation.
    pub fn started(&mut self, pid: u32) -> bool {
        if self.pending().is_none() || pid == 0 {
            return false;
        }
        self.pid = Some(pid);
        true
    }

    /// Identify the peer when a foreground SDK program is being driven locally.
    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// Return the current peer only while one request is outstanding.
    pub fn outstanding(&self) -> Option<&T> {
        if self.phase != Phase::Idle {
            self.peer.as_ref()
        } else {
            None
        }
    }

    /// Mark a receive as parked. The next wake retries the copy with a new buffer.
    pub fn park(&mut self) -> bool {
        if self.phase != Phase::Sent {
            return false;
        }
        self.phase = Phase::Waiting;
        true
    }

    /// Is the client blocked specifically on its worker, rather than UI input?
    pub fn waiting(&self) -> bool {
        self.phase == Phase::Waiting
    }

    /// Only a parked client can be woken by its worker.
    pub fn wake(&mut self) -> bool {
        if !self.waiting() {
            return false;
        }
        self.phase = Phase::Sent;
        true
    }

    /// Release the send slot only after the application has consumed the reply.
    pub fn received(&mut self) -> bool {
        if self.phase != Phase::Sent {
            return false;
        }
        self.phase = Phase::Idle;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::Cell;

    struct Count<'a>(&'a Cell<u8>);

    impl Drop for Count<'_> {
        fn drop(&mut self) {
            self.0.set(self.0.get() + 1);
        }
    }

    #[test]
    fn only_a_current_generation_can_cancel_or_submit() {
        let count = Cell::new(0);
        let mut c = Client::default();
        assert!(!c.owns(0));
        let a = c.open(Count(&count)).unwrap();
        assert!(c.send(a, |_| true));
        assert!(c.started(37));
        let b = c.open(Count(&count)).unwrap();
        assert_eq!(count.get(), 1);
        assert!(c.pid().is_none() && !c.waiting());
        for id in [a, b | (1 << 32), 0, u64::MAX] {
            assert!(!c.send(id, |_| panic!()));
            assert!(!c.close(id));
        }
        assert!(c.close(b));
        assert_eq!(count.get(), 2);
        assert!(!c.owns(b));
    }

    #[test]
    fn one_worker_services_many_turns_without_replay_or_overlapping_replies() {
        let mut c = Client::default();
        let id = c.open(42).unwrap();
        assert!(c.pending().is_none() && !c.started(1) && !c.park());
        assert!(!c.send(id, |_| false));
        assert!(!c.wake() && !c.received());
        for turn in 0..3 {
            assert!(c.send(id, |n| *n == 42));
            assert!(!c.send(id, |_| panic!()));
            assert_eq!(c.pending().is_some(), turn == 0);
            if turn == 0 {
                assert!(!c.started(0));
                assert!(c.started(99));
            }
            assert!(!c.started(100));
            assert!(c.park() && !c.park() && !c.received());
            assert!(c.outstanding().is_some() && c.waiting());
            assert!(c.wake() && !c.wake());
            assert!(c.received() && !c.received());
            assert!(c.outstanding().is_none());
            assert_eq!(c.pid(), Some(99));
        }
    }

    #[test]
    fn generation_exhaustion_cannot_revive_a_stale_handle() {
        let mut c = Client {
            generation: u32::MAX - 1,
            ..Client::default()
        };
        let last = c.open(41).unwrap();
        assert_eq!(c.open(42), None);
        assert!(c.owns(last) && !c.owns(1) && !c.owns(0));
    }
}
