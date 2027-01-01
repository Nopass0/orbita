//! Read-only, aggregate observations of the private display socket pairs.
//! Do not copy packet data or retain the endpoints on behalf of the client.
use super::{Inbox, Local, RefCell, Weak};
use crate::runtime::wayland::MAX_CLIENTS;
use core::fmt;

#[derive(Default)]
pub(in crate::runtime) struct Readers([Weak<RefCell<Inbox>>; MAX_CLIENTS]);

impl Readers {
    // Called only for a Wayland read interest found during normal pollfd
    // validation. Duplicate fds reference one inbox and take one slot.
    pub(in crate::runtime) fn add(&mut self, endpoint: &Local) {
        endpoint.inbox.borrow_mut().was_polled = true;
        let id = alloc::rc::Rc::downgrade(&endpoint.inbox);
        if self.0.iter().any(|q| q.ptr_eq(&id)) {
            return;
        }
        if let Some(slot) = self.0.iter_mut().find(|q| q.strong_count() == 0) {
            *slot = id;
        }
    }

    pub(in crate::runtime) fn contains(&self, server: &Local) -> bool {
        self.0.iter().any(|q| q.ptr_eq(&server.remote))
    }
}

#[derive(Default)]
pub(in crate::runtime) struct Queues {
    server: u8,
    client: u8,
    bytes: usize,
    packets: usize,
    rights: usize,
    primary: u8,
    closed: u8,
    monitored: u8,
    pending: u8,
}

impl Queues {
    pub(in crate::runtime) fn add(&mut self, server: &Local, readers: Option<&Readers>) {
        self.server += u8::from(server.inbox.borrow().bytes != 0);
        let Some(peer) = server.remote.upgrade() else {
            return;
        };
        let q = peer.borrow();
        let monitored = readers.is_some_and(|r| r.contains(server));
        self.monitored += u8::from(monitored);
        if q.bytes == 0 {
            return;
        }
        self.client += 1;
        self.bytes += q.bytes;
        self.packets += q.packets.len();
        self.rights += q.in_flight;
        // Original connector only. An fd can be inherited or transferred.
        self.primary += u8::from(server.creator == 1.into());
        self.closed += u8::from(q.read_closed);
        self.pending += u8::from(monitored);
    }
}

impl fmt::Display for Queues {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}/{}/{}/{}/{}/{}/{}/{}/{}",
            self.server,
            self.client,
            self.bytes,
            self.packets,
            self.rights,
            self.primary,
            self.closed,
            self.monitored,
            self.pending
        )
    }
}

/// One display socket can appear via aliases in several groups. Count a
/// connection once in each applicable category, regardless of alias count.
#[derive(Default)]
pub(in crate::runtime) struct Observed {
    pub(in crate::runtime) installed: bool,
    pub(in crate::runtime) other_poll: bool,
    pub(in crate::runtime) armed: bool,
    pub(in crate::runtime) disabled: bool,
    pub(in crate::runtime) latched: bool,
    pub(in crate::runtime) rebound: bool,
    pub(in crate::runtime) registered: bool,
    polled: bool,
    read: bool,
}

impl Local {
    pub(in crate::runtime) fn receives_from(&self, server: &Local) -> bool {
        alloc::rc::Rc::as_ptr(&self.inbox) == server.remote.as_ptr()
    }

    pub(in crate::runtime) fn note_registration(&self) {
        let mut q = self.inbox.borrow_mut();
        if q.service == 1 {
            q.was_registered = true;
        }
    }

    // The server identifies its client by weak endpoint identity. An
    // in-flight file may keep an inbox alive without an installed fd.
    pub(in crate::runtime) fn pending_observation(&self) -> Option<Observed> {
        let client = self.remote.upgrade()?;
        let q = client.borrow();
        (q.bytes != 0).then_some(Observed {
            registered: q.was_registered,
            polled: q.was_polled,
            read: q.releases != 0 || q.offset != 0,
            ..Default::default()
        })
    }
}

#[derive(Default)]
pub(in crate::runtime) struct Watchers([u8; 9]);

impl Watchers {
    pub(in crate::runtime) fn add(&mut self, row: Observed) {
        for (count, present) in self.0.iter_mut().zip([
            row.installed,
            row.other_poll,
            row.armed,
            row.disabled,
            row.latched,
            row.rebound,
            row.registered,
            row.polled,
            row.read,
        ]) {
            *count += u8::from(present);
        }
    }
}

impl fmt::Display for Watchers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [
            installed,
            other,
            armed,
            off,
            latched,
            moved,
            registered,
            polled,
            read,
        ] = self.0;
        write!(
            f,
            "{installed}/{other}/{armed}/{off}/{latched}/{moved}/{registered}/{polled}/{read}"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{runtime::Machine, store::Store};
    use alloc::{string::ToString, vec};

    #[test]
    fn independent_display_queues_do_not_claim_another_queues_read_interest() {
        let mut store = Store::new();
        let m = Machine::new(&mut store, false);
        let (a, left) = Local::connection(1, 1, 1).unwrap();
        let (mut b, right) = Local::connection(1, 2, 1).unwrap();
        let mut readers = Readers::default();
        for _ in 0..8 {
            readers.add(&a);
        }
        let sample = |readers: &Readers| {
            let mut q = Queues::default();
            q.add(&left, Some(readers));
            q.add(&right, Some(readers));
            q.to_string()
        };
        right.enqueue(b"ab", vec![], 1).unwrap();
        right
            .enqueue(b"cd", vec![m.capture(1).unwrap()], 1)
            .unwrap();
        assert_eq!(sample(&readers), "0/1/4/2/1/0/0/1/0");
        left.enqueue(b"a", vec![], 1).unwrap();
        assert_eq!(sample(&readers), "0/2/5/3/1/1/0/1/1");
        readers.add(&b);
        b.shutdown(0).unwrap();
        assert_eq!(sample(&readers), "0/2/5/3/1/1/1/2/2");
        assert_eq!(a.recv(&mut [0; 1], false), Ok(1));
        assert_eq!(sample(&readers), "0/1/4/2/1/0/1/2/1");
        drop(b);
        assert_eq!(sample(&readers), "0/0/0/0/0/0/0/1/0");
    }
}
