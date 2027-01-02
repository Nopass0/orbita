//! Filesystem and abstract AF_UNIX names belong to a single ELF family.
//! Only the listener owns its pending connections. Dropping its last
//! descriptor closes the queue, while a filesystem name lives until unlink.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use super::{Memory, Result, events::IN, process::pids::Actor, unix::Local};
use crate::store::{self, Store};
use core::cell::RefCell;
use alloc::collections::{BTreeMap, VecDeque};
use alloc::rc::{Rc, Weak};

const MAX_PENDING: usize = 128;
const MAX_NAMES: usize = 4096;
const UNNAMED: &[u8] = &[1, 0];

#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
enum Key {
    File(String),
    Abstract(Vec<u8>),
}
pub(super) struct Address {
    key: Key,
    raw: Vec<u8>,
}
impl Address {
    pub(super) fn path(&self) -> Option<&str> {
        match &self.key {
            Key::File(path) => Some(path),
            Key::Abstract(_) => None,
        }
    }

    pub(super) fn read(
        vm: &Memory,
        fs: &Store,
        cwd: &str,
        at: u64,
        length: u64,
        bind: bool,
    ) -> Result<Self> {
        if !(3..=110).contains(&length) {
            return Err(22);
        }
        let mut raw = vm.read(at, length as usize)?;
        if raw[..2] != [1, 0] {
            return Err(97);
        }
        if raw[2] == 0 {
            return Ok(Self {
                key: Key::Abstract(raw[2..].to_vec()),
                raw,
            });
        }
        let end = raw
            .iter()
            .enumerate()
            .skip(2)
            .find_map(|(i, b)| (*b == 0).then_some(i))
            .unwrap_or(raw.len());
        let name = core::str::from_utf8(&raw[2..end]).map_err(|_| 22)?;
        let path = store::path(cwd, name)?;
        let resolved = if bind {
            // Binding replaces neither a symlink nor its destination.
            let parent = fs.resolve(store::parent(&path))?;
            if !fs.dirs.contains(&parent) {
                return Err(2);
            }
            let path = store::path(&parent, path.rsplit('/').next().ok_or(22)?)?;
            if fs.immutable_path(&path) {
                return Err(13);
            }
            if fs.links.contains_key(&path)
                || fs.has_file(&path)
                || fs.dirs.contains(&path)
            {
                return Err(98);
            }
            path
        } else {
            fs.resolve(&path)?
        };
        raw.truncate(end);
        raw.push(0);
        Ok(Self {
            key: Key::File(resolved),
            raw,
        })
    }
}

#[derive(Default)]
pub(super) struct Namespace(BTreeMap<Key, Weak<RefCell<Queue>>>);
impl Namespace {
    /// Reserve a socket inside this ELF family only. No host filesystem
    /// name or OS socket is ever opened by the internal service.
    pub(super) fn service_listener(
        &mut self,
        path: &'static str,
        slots: usize,
    ) -> Result<Named> {
        let mut raw = vec![1, 0];
        raw.extend_from_slice(path.as_bytes());
        raw.push(0);
        let mut socket = Named::new(1)?;
        socket.bind(self, Address { key: Key::File(path.into()), raw }, 1)?;
        socket.listen(4, 1)?;
        socket.set_service_slots(slots);
        Ok(socket)
    }

    pub(super) fn paths(&self) -> impl Iterator<Item = &String> {
        self.0.keys().filter_map(|k| match k {
            Key::File(name) => Some(name),
            _ => None,
        })
    }
    pub(super) fn contains(&self, path: &str) -> bool {
        !self.0.is_empty() && self.0.contains_key(&Key::File(path.to_owned()))
    }
    pub(super) fn unlink(&mut self, path: &str) -> bool {
        !self.0.is_empty() && self.0.remove(&Key::File(path.to_owned())).is_some()
    }
}
struct Queue {
    kind: u64,
    name: Vec<u8>,
    owner: Actor,
    limit: usize,
    available: Option<usize>,
    pending: VecDeque<(Local, Vec<u8>)>,
    arrivals: u64,
}

pub(super) struct Named {
    pub(super) kind: u64,
    pub(super) passcred: bool,
    bound: Option<Rc<RefCell<Queue>>>,
    local: Vec<u8>,
    peer: Option<Vec<u8>>,
}
impl Named {
    pub(super) fn new(kind: u64) -> Result<Self> {
        if !matches!(kind, 1 | 5) {
            return Err(94);
        }
        Ok(Self {
            kind,
            passcred: false,
            bound: None,
            local: UNNAMED.to_vec(),
            peer: None,
        })
    }
    pub(super) fn bind(
        &mut self,
        registry: &mut Namespace,
        address: Address,
        pid: impl Into<Actor>,
    ) -> Result<u64> {
        if self.bound.is_some() || self.peer.is_some() {
            return Err(22);
        }
        if let Some(existing) = registry.0.get(&address.key)
            && (matches!(address.key, Key::File(_)) || existing.strong_count() != 0)
        {
            return Err(98);
        }
        if registry.0.len() >= MAX_NAMES {
            registry
                .0
                .retain(|key, queue| matches!(key, Key::File(_)) || queue.strong_count() != 0);
            if registry.0.len() >= MAX_NAMES {
                return Err(28);
            }
        }
        let queue = Rc::new(RefCell::new(Queue {
            kind: self.kind,
            name: address.raw.clone(),
            owner: pid.into(),
            limit: 0,
            available: None,
            pending: VecDeque::new(),
            arrivals: 0,
        }));
        registry.0.insert(address.key, Rc::downgrade(&queue));
        self.local = address.raw;
        self.bound = Some(queue);
        Ok(0)
    }
    // Internal listeners request an exact capacity. The guest syscall
    // converts its Linux backlog threshold to a slot count first.
    pub(super) fn listen(&self, slots: u32, pid: impl Into<Actor>) -> Result<u64> {
        if self.peer.is_some() {
            return Err(22);
        }
        let mut queue = self.bound.as_ref().ok_or(22)?.borrow_mut();
        queue.limit = (slots as usize).clamp(1, MAX_PENDING);
        queue.owner = pid.into();
        Ok(0)
    }
    /// Reserved listeners have a fixed number of sessions. Count queued
    /// handshakes against spare slots before telling a client it connected.
    /// User-created listeners keep their normal independent backlog.
    pub(super) fn set_service_slots(&self, slots: usize) {
        if let Some(queue) = &self.bound {
            queue.borrow_mut().available = Some(slots);
        }
    }

    pub(super) fn listening(&self) -> bool {
        self.bound.as_ref().is_some_and(|q| q.borrow().limit != 0)
    }
    pub(super) fn ready(&self) -> u32 {
        self.readiness().0
    }

    pub(super) fn readiness(&self) -> (u32, (u64, u64)) {
        if let Some(queue) = &self.bound {
            let q = queue.borrow();
            if q.limit != 0 {
                let flags = u32::from(!q.pending.is_empty()) * IN;
                return (flags, (q.arrivals, 0));
            }
        }
        // An unconnected stream is initially closed. Binding its address
        // alone does not start listening. Connected streams use Local.
        (super::events::OUT | super::events::HUP, (0, 0))
    }

    pub(super) fn connect(
        &mut self,
        registry: &Namespace,
        address: Address,
        pid: impl Into<Actor>,
    ) -> Result<Local> {
        if self.peer.is_some() {
            return Err(106);
        }
        if self.listening() {
            return Err(22);
        }
        let missing = if matches!(address.key, Key::File(_)) {
            2
        } else {
            111
        };
        let target = registry
            .0
            .get(&address.key)
            .ok_or(missing)?
            .upgrade()
            .ok_or(111)?;
        let mut q = target.borrow_mut();
        if q.kind != self.kind {
            return Err(91);
        }
        if q.limit == 0 || q.available.is_some_and(|free| q.pending.len() >= free) {
            return Err(111);
        }
        if q.pending.len() >= q.limit {
            return Err(11);
        }
        let (left, right) = Local::connection(self.kind, pid, q.owner)?;
        left.set_passcred(self.passcred);
        #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
        if q.available.is_some() {
            // Only reserved Orbita listeners can have a slot budget. Never
            // record an application-controlled local address or service name.
            left.set_service(match q.name.as_slice() {
                b"\x01\0/run/user/1000/wayland-0\0" => 1,
                b"\x01\0/run/user/1000/orbita-notifications\0" => 2,
                _ => 0,
            });
        }
        q.pending.push_back((right, self.local.clone()));
        // A second arrival wakes an edge watcher even with a nonempty
        // backlog, or after an accept on a different descriptor.
        q.arrivals = q.arrivals.wrapping_add(1);
        self.peer = Some(q.name.clone());
        Ok(left)
    }
    pub(super) fn accept(
        &self,
        address: impl FnOnce(&[u8]) -> Result<()>,
    ) -> Result<(Self, Local)> {
        if !self.listening() {
            return Err(22);
        }
        let mut q = self.bound.as_ref().ok_or(22)?.borrow_mut();
        address(&q.pending.front().ok_or(11)?.1)?;
        let (pair, remote) = q.pending.pop_front().ok_or(11)?;
        pair.set_passcred(self.passcred);
        Ok((
            Self {
                kind: self.kind,
                passcred: self.passcred,
                bound: None,
                local: self.local.clone(),
                peer: Some(remote),
            },
            pair,
        ))
    }
    pub(super) fn name(&self, peer: bool) -> Result<&[u8]> {
        if peer {
            self.peer.as_deref().ok_or(107)
        } else {
            Ok(&self.local)
        }
    }
}

#[cfg(test)]
mod bind_tests;
#[cfg(test)]
mod path_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{Machine, events::OUT};

    #[test]
    fn local_filesystem_connection_works_without_ip_or_network_listeners() {
        let mut fs = Store::new();
        let mut vm = Machine::new(&mut fs, false);
        vm.ip = crate::runtime::ip::Policy::Offline;
        let p = vm.vm.allocate(4096, 4096, 3).unwrap();
        let addr = b"\x01\0/tmp/orbita.sock\0";
        let len = addr.len() as u64;
        vm.vm.write(p, addr).unwrap();
        let server = vm.network(41, [1, 1, 0, 0, 0, 0]).unwrap();
        let client = vm.network(41, [1, 0x80801, 0, 0, 0, 0]).unwrap();
        assert_eq!(vm.network(42, [client, p, len, 0, 0, 0]), Err(2));
        assert_eq!(vm.network(49, [server, p, len, 0, 0, 0]), Ok(0));
        assert_eq!(vm.network(49, [client, p, len, 0, 0, 0]), Err(98));
        assert_eq!(vm.network(42, [client, p, len, 0, 0, 0]), Err(111));
        assert_eq!(vm.files(4, [p + 2, p + 256, 0, 0, 0, 0]), Ok(0));
        assert_eq!(vm.vm.word(p + 256 + 24).unwrap() & 0o170000, 0o140000);
        assert_eq!(vm.files(2, [p + 2, 0, 0, 0, 0, 0]), Err(6));
        assert_eq!(vm.network(50, [server, 1, 0, 0, 0, 0]), Ok(0));
        assert_eq!(vm.network(43, [server, 0, 0, 0, 0, 0]), Err(11));
        assert_eq!(vm.network(42, [client, p, len, 0, 0, 0]), Ok(0));
        assert_eq!(
            vm.events
                .socket(server as i32)
                .unwrap()
                .borrow_mut()
                .ready(),
            IN
        );
        assert_eq!(vm.network(288, [server, p + 64, 0, 0, 0, 0]), Err(14));
        vm.vm.put(p + 128, 128).unwrap();
        let accepted = vm
            .network(288, [server, p + 64, p + 128, 0x80800, 0, 0])
            .unwrap();
        assert_eq!(vm.vm.word(p + 128), Ok(2));
        assert_eq!(&vm.vm.read(p + 64, 2).unwrap(), UNNAMED);
        vm.vm.put(p + 128, 128).unwrap();
        assert_eq!(vm.network(52, [client, p + 64, p + 128, 0, 0, 0]), Ok(0));
        assert_eq!(vm.vm.read(p + 64, addr.len()).unwrap(), addr);
        assert_eq!(vm.vm.word(p + 128), Ok(len));
        assert_eq!(
            vm.events
                .socket(accepted as i32)
                .unwrap()
                .borrow_mut()
                .ready(),
            OUT
        );
        vm.files(87, [p + 2, 0, 0, 0, 0, 0]).unwrap();
        vm.files(3, [server, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(vm.files(4, [p + 2, p + 256, 0, 0, 0, 0]), Err(2));
        vm.vm.write(p + 128, b"42").unwrap();
        assert_eq!(vm.files(1, [client, p + 128, 2, 0, 0, 0]), Ok(2));
        assert_eq!(vm.files(0, [accepted, p + 160, 2, 0, 0, 0]), Ok(2));
        assert_eq!(vm.vm.read(p + 160, 2).unwrap(), b"42");
    }

    #[test]
    fn abstract_names_are_private_bounded_and_reusable_after_close() {
        let mut ns = Namespace::default();
        let abstract_address = || Address {
            key: Key::Abstract(vec![0, 1, 0, 2]),
            raw: vec![1, 0, 0, 1, 0, 2],
        };
        let mut server = Named::new(5).unwrap();
        let mut replacement = Named::new(5).unwrap();
        let mut a = Named::new(5).unwrap();
        let mut b = Named::new(5).unwrap();
        server.bind(&mut ns, abstract_address(), 11).unwrap();
        assert_eq!(replacement.bind(&mut ns, abstract_address(), 22), Err(98));
        server.listen(1, 11).unwrap();
        assert!(matches!(
            b.connect(&Namespace::default(), abstract_address(), 22),
            Err(111)
        ));
        let peer = a.connect(&ns, abstract_address(), 33).unwrap();
        assert!(matches!(b.connect(&ns, abstract_address(), 22), Err(11)));
        let (_, incoming) = server.accept(|_| Ok(())).unwrap();
        assert_eq!(peer.peer_credentials(crate::runtime::process::pids::Scope::ROOT, (1000, 1000))[..4], 11u32.to_le_bytes());
        assert_eq!(incoming.peer_credentials(crate::runtime::process::pids::Scope::ROOT, (1000, 1000))[..4], 33u32.to_le_bytes());
        assert!(b.connect(&ns, abstract_address(), 22).is_ok());
        drop(server);
        replacement.bind(&mut ns, abstract_address(), 22).unwrap();
        assert_eq!(ns.paths().count(), 0);
    }
}
