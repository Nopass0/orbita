//! Bounded kernel-side ownership bookkeeping for a future listener ABI.
//!
//! This module does not open ports or perform network I/O by itself. It
//! stores backend endpoints separately from opaque user-facing tokens.
//! The caller must derive the owner from the kernel's process incarnation,
//! never from user-supplied input.

use core::num::NonZeroU64;

/// Maximum slots across owners of one table.
pub const SOCKET_SLOTS: usize = 64;
/// Maximum slots granted to one process incarnation.
pub const SOCKETS_PER_PROCESS: usize = 16;

/// Runtime identity of a live process incarnation, not a recyclable PID.
pub type SocketOwner = NonZeroU64;

/// Opaque socket token. Values fit in nonnegative signed ABI results.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SocketHandle(NonZeroU64);

impl SocketHandle {
    /// Validates the shape of a raw token. Does not grant ownership.
    pub fn from_raw(raw: u64) -> Option<Self> {
        if raw > i64::MAX as u64 {
            return None;
        }
        NonZeroU64::new(raw).map(Self)
    }

    /// Returns the positive numeric representation for an ABI call.
    pub const fn raw(self) -> u64 {
        self.0.get()
    }
}

/// Type of backend endpoint represented by a token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SocketKind {
    /// Endpoint allowed to accept new TCP connections.
    Listener,
    /// A connected (or connecting) TCP endpoint.
    Stream,
}

/// Kernel-owned endpoint to hand back to the backend for cleanup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackendSocket {
    /// Opaque index used internally by the network stack.
    pub endpoint: usize,
    /// The endpoint type governs the backend cleanup operation.
    pub kind: SocketKind,
}

/// Why a handle operation did not succeed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandleError {
    /// Unknown, closed or not owned by the supplied process.
    BadHandle,
    /// Owner can see the endpoint but the operation requires another type.
    WrongKind,
    /// Global or per-process capacity reached.
    Limit,
    /// The table cannot mint more nonrepeating signed ABI tokens.
    Exhausted,
    /// Backend returned an endpoint already represented by a live token.
    DuplicateEndpoint,
}

#[derive(Clone, Copy)]
struct Entry {
    owner: SocketOwner,
    token: SocketHandle,
    backend: BackendSocket,
}

/// Fixed-capacity socket table with non-recycled tokens.
pub struct SocketHandles {
    slots: [Option<Entry>; SOCKET_SLOTS],
    next: u64,
}

impl Default for SocketHandles {
    fn default() -> Self {
        Self::new()
    }
}

impl SocketHandles {
    /// Creates a blank table. Keep a single instance for the lifetime
    /// of its token domain; clearing it via `reclaim` never resets tokens.
    ///
    /// ```
    /// use core::num::NonZeroU64;
    /// use orbita_net::socket_handles::{SocketHandles, SocketKind};
    /// let owner = NonZeroU64::new(1).unwrap();
    /// let mut handles = SocketHandles::new();
    /// let listener = handles.open(owner, SocketKind::Listener, || Some(7)).unwrap().unwrap();
    /// assert_eq!(handles.get(owner, listener, SocketKind::Listener), Ok(7));
    /// ```
    pub const fn new() -> Self {
        Self { slots: [None; SOCKET_SLOTS], next: 1 }
    }

    fn lookup(&self, owner: SocketOwner, token: SocketHandle) -> Result<usize, HandleError> {
        self.slots.iter().position(|entry| entry.is_some_and(|e| e.owner == owner && e.token == token))
            .ok_or(HandleError::BadHandle)
    }

    /// Returns the backend index only for an owned open handle of this kind.
    pub fn get(&self, owner: SocketOwner, token: SocketHandle, kind: SocketKind) -> Result<usize, HandleError> {
        let entry = self.slots[self.lookup(owner, token)?].ok_or(HandleError::BadHandle)?;
        if entry.backend.kind != kind {
            return Err(HandleError::WrongKind);
        }
        Ok(entry.backend.endpoint)
    }

    /// Reserves capacity before calling `make_endpoint`. Backend `None`
    /// leaves the table and token sequence unchanged. The backend must
    /// create a fresh endpoint or return `None` without transferring one.
    pub fn open(
        &mut self,
        owner: SocketOwner,
        kind: SocketKind,
        make_endpoint: impl FnOnce() -> Option<usize>,
    ) -> Result<Option<SocketHandle>, HandleError> {
        let token = SocketHandle::from_raw(self.next).ok_or(HandleError::Exhausted)?;
        if self.slots.iter().flatten().filter(|e| e.owner == owner).count() >= SOCKETS_PER_PROCESS {
            return Err(HandleError::Limit);
        }
        let slot = self.slots.iter().position(Option::is_none).ok_or(HandleError::Limit)?;
        let Some(endpoint) = make_endpoint() else { return Ok(None) };
        if self.slots.iter().flatten().any(|e| e.backend.endpoint == endpoint) {
            return Err(HandleError::DuplicateEndpoint);
        }
        self.slots[slot] = Some(Entry { owner, token, backend: BackendSocket { endpoint, kind } });
        // Largest permitted value is i64::MAX; increment cannot wrap u64.
        self.next += 1;
        Ok(Some(token))
    }

    /// Accepts only on an owned listener and only when a stream slot can
    /// be allocated. An empty backend queue is reported as `Ok(None)`.
    /// The backend is not called on a wrong handle or a full table.
    pub fn accept(
        &mut self,
        owner: SocketOwner,
        listener: SocketHandle,
        take_pending: impl FnOnce(usize) -> Option<usize>,
    ) -> Result<Option<SocketHandle>, HandleError> {
        let listener = self.get(owner, listener, SocketKind::Listener)?;
        self.open(owner, SocketKind::Stream, || take_pending(listener))
    }

    /// Invalidates `token` and returns its endpoint for backend cleanup.
    pub fn close(&mut self, owner: SocketOwner, token: SocketHandle) -> Result<BackendSocket, HandleError> {
        let slot = self.lookup(owner, token)?;
        self.slots[slot].take().map(|entry| entry.backend).ok_or(HandleError::BadHandle)
    }

    /// Invalidates and releases all endpoints owned by the exiting
    /// process. Other owners and the token sequence are unchanged.
    pub fn reclaim(&mut self, owner: SocketOwner, mut release: impl FnMut(BackendSocket)) {
        for slot in &mut self.slots {
            if slot.is_some_and(|e| e.owner == owner) {
                if let Some(entry) = slot.take() {
                    release(entry.backend);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SocketKind::{Listener, Stream};

    fn owner(n: u64) -> SocketOwner {
        NonZeroU64::new(n).unwrap()
    }

    #[test]
    fn owner_and_kind_are_checked_before_backend_accept() {
        let mut table = SocketHandles::new();
        let a = owner(1);
        let b = owner(2);
        let listener = table.open(a, Listener, || Some(7)).unwrap().unwrap();
        assert_eq!(table.close(b, listener), Err(HandleError::BadHandle));
        assert_eq!(table.accept(b, listener, |_| panic!("foreign")), Err(HandleError::BadHandle));
        assert_eq!(table.accept(a, listener, |i| { assert_eq!(i, 7); None }), Ok(None));
        let accepted = table.accept(a, listener, |_| Some(8)).unwrap().unwrap();
        assert_eq!(accepted.raw(), listener.raw() + 1);
        assert_eq!(table.get(a, accepted, Stream), Ok(8));
        assert_eq!(table.get(b, accepted, Stream), Err(HandleError::BadHandle));
        assert_eq!(table.accept(a, accepted, |_| panic!("wrong kind")), Err(HandleError::WrongKind));
    }

    #[test]
    fn capacity_keeps_pending_endpoint_for_a_later_accept() {
        let mut table = SocketHandles::new();
        let a = owner(1);
        let listener = table.open(a, Listener, || Some(99)).unwrap().unwrap();
        let mut first = None;
        for i in 0..SOCKETS_PER_PROCESS - 1 {
            let t = table.open(a, Stream, || Some(i)).unwrap();
            first = first.or(t);
        }
        assert_eq!(table.accept(a, listener, |_| panic!("pending would be lost")), Err(HandleError::Limit));
        table.close(a, first.unwrap()).unwrap();
        assert!(table.accept(a, listener, |_| Some(100)).unwrap().is_some());

        for i in SOCKETS_PER_PROCESS..SOCKET_SLOTS {
            let other = owner((i / SOCKETS_PER_PROCESS + 2) as u64);
            table.open(other, Stream, || Some(1000 + i)).unwrap().unwrap();
        }
        assert_eq!(table.open(owner(100), Listener, || panic!("full")), Err(HandleError::Limit));
    }

    #[test]
    fn cleanup_preserves_other_processes_and_old_tokens_do_not_alias() {
        let mut table = SocketHandles::new();
        let a = owner(1);
        let b = owner(2);
        let listener = table.open(a, Listener, || Some(3)).unwrap().unwrap();
        let accepted = table.accept(a, listener, |_| Some(4)).unwrap().unwrap();
        let other = table.open(b, Stream, || Some(9)).unwrap().unwrap();
        let mut reclaimed = [None; 2];
        let mut n = 0;
        table.reclaim(a, |e| { reclaimed[n] = Some(e); n += 1; });
        assert_eq!(reclaimed, [Some(BackendSocket { endpoint: 3, kind: Listener }), Some(BackendSocket { endpoint: 4, kind: Stream })]);
        table.reclaim(a, |_| panic!("already reclaimed"));
        assert_eq!(table.get(b, other, Stream), Ok(9));
        let now = table.open(owner(3), Listener, || Some(3)).unwrap().unwrap();
        assert_ne!(listener, now);
        assert_eq!(table.get(owner(3), listener, Listener), Err(HandleError::BadHandle));
        assert_eq!(table.close(a, accepted), Err(HandleError::BadHandle));
    }

    #[test]
    fn invalid_values_aliases_and_token_exhaustion_are_rejected() {
        assert_eq!(SocketHandle::from_raw(0), None);
        assert_eq!(SocketHandle::from_raw(i64::MAX as u64 + 1), None);
        let mut table = SocketHandles::new();
        let a = owner(1);
        table.open(a, Listener, || Some(9)).unwrap();
        assert_eq!(table.open(owner(4), Stream, || Some(9)), Err(HandleError::DuplicateEndpoint));
        table.next = i64::MAX as u64;
        let last = table.open(a, Stream, || Some(10)).unwrap().unwrap();
        assert_eq!(last.raw(), i64::MAX as u64);
        assert_eq!(table.open(a, Stream, || panic!("exhausted")), Err(HandleError::Exhausted));
    }
}
