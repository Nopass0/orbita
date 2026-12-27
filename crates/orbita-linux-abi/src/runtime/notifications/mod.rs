//! Per-window D-Bus notification endpoint inside the existing private
//! AF_UNIX namespace. It never opens a host bus, path or network socket.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use super::{
    domain::{Named, Namespace},
    events::{HUP, IN},
    unix::Local,
};
use crate::store::Store;
use session::Session;

mod notice;
mod portal;
mod session;
mod wire;

#[cfg(test)]
mod tests;

type Result<T> = core::result::Result<T, ()>;

#[derive(Debug, PartialEq)]
enum Error {
    Missing,
    NoOwner,
    Unknown,
    Invalid,
    Denied,
    NotFound,
}

impl Error {
    fn name(&self) -> &'static str {
        match self {
            Self::Missing => "org.freedesktop.DBus.Error.ServiceUnknown",
            Self::NoOwner => "org.freedesktop.DBus.Error.NameHasNoOwner",
            Self::Unknown => "org.freedesktop.DBus.Error.UnknownMethod",
            Self::Invalid => "org.freedesktop.DBus.Error.InvalidArgs",
            Self::Denied => "org.freedesktop.DBus.Error.AccessDenied",
            Self::NotFound => "org.freedesktop.portal.Error.NotFound",
        }
    }
}

const PATH: &str = "/run/user/1000/orbita-notifications";
// Qt, GLib and their desktop integrations open independent connections.
// Keep the per-window bound explicit and leave host IPC inaccessible.
const CLIENTS: usize = 8;

pub(super) struct Bus {
    listener: Named,
    pub(super) client_frame: bool,
    clients: Vec<Client>,
    center: notice::Orbita,
    next: u32,
    guid: String,
}

impl Bus {
    pub(super) fn start(ns: &mut Namespace, fs: &Store, env: &mut Vec<String>) -> Option<Self> {
        if fs.links.contains_key(PATH)
            || fs.files.contains_key(PATH)
            || fs.dirs.contains(PATH)
            || env
                .iter()
                .any(|v| v.starts_with("DBUS_SESSION_BUS_ADDRESS="))
        {
            return None;
        }
        let mut id = [0; 16];
        crate::entropy(&mut id).ok()?;
        let guid = format!("{:032x}", u128::from_le_bytes(id));
        let listener = ns.service_listener(PATH, CLIENTS).ok()?;
        env.push(format!("DBUS_SESSION_BUS_ADDRESS=unix:path={PATH}"));
        Some(Self {
            listener,
            client_frame: false,
            clients: Vec::new(),
            center: notice::Orbita::default(),
            next: 1,
            guid,
        })
    }

    pub(super) fn accepted(&self) -> u32 {
        self.center.accepted
    }

    pub(super) fn pump(&mut self) {
        if self.listener.ready() & IN != 0 {
            while let Ok((_, stream)) = self.listener.accept(|_| Ok(())) {
                if self.clients.len() < CLIENTS {
                    let mut session = Session::new(self.next);
                    session.client_frame = self.client_frame;
                    self.clients.push(Client { stream, session });
                    self.next = self.next.wrapping_add(1).max(1);
                }
            }
        }
        self.clients.retain_mut(|client| {
            if client.stream.ready() & (IN | HUP) == 0 && client.session.output.is_empty() {
                return true;
            }
            client.pump(&self.guid, &mut self.center).is_ok()
        });
        self.listener
            .set_service_slots(CLIENTS - self.clients.len());
    }
}

struct Client {
    stream: Local,
    session: Session,
}

impl Client {
    fn pump(&mut self, guid: &str, center: &mut impl notice::Center) -> Result<()> {
        let mut bytes = [0; 8192];
        for _ in 0..8 {
            let (n, rights) = match self.stream.receive_service(&mut bytes) {
                Err(11) => break,
                Err(_) | Ok((0, _)) => return Err(()),
                Ok(packet) => packet,
            };
            if !rights.is_empty() {
                return Err(());
            }
            self.session.receive(&bytes[..n], guid, center)?;
        }
        let output = &mut self.session.output;
        if !output.is_empty() {
            match self.stream.enqueue(output, Vec::new(), 1) {
                Ok(n) => {
                    output.drain(..n as usize);
                }
                Err(11) => {}
                Err(_) => return Err(()),
            }
        }
        if self.stream.ready() & HUP != 0 {
            return Err(());
        }
        Ok(())
    }
}
