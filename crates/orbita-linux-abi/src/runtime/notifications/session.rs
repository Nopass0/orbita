//! One private client and the notification service. This endpoint does not
//! forward calls to other processes, activate services or expose a system bus.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use super::{
    Error, Result,
    notice::{self, Center, Notices},
    portal,
    wire::{self, Message, Reader, Writer},
};

const BUS: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";
const OUT_LIMIT: usize = 32 << 10;
const AUTH_LIMIT: usize = 1024;

#[derive(Default, PartialEq)]
enum State {
    #[default]
    Start,
    Choose,
    Data,
    Accepted,
    Hello,
    Running,
}

#[derive(Default)]
pub(super) struct Session {
    name: String,
    state: State,
    input: Vec<u8>,
    pub(super) output: Vec<u8>,
    serial: u32,
    notices: Notices,
    pub(super) client_frame: bool,
}

impl Session {
    pub(super) fn new(id: u32) -> Self {
        Self {
            name: format!(":1.{id}"),
            ..Default::default()
        }
    }

    pub(super) fn receive(
        &mut self,
        data: &[u8],
        guid: &str,
        center: &mut impl Center,
    ) -> Result<()> {
        if self.input.len() + data.len() > wire::MAX_WIRE + 8192 {
            return Err(());
        }
        let mut input = core::mem::take(&mut self.input);
        input.extend(data);
        let mut at = 0;
        let mut frames = 0;
        while at < input.len() {
            if frames >= 128 || self.output.len() > OUT_LIMIT {
                return Err(());
            }
            frames += 1;
            let bytes = &input[at..];
            match self.state {
                State::Start if bytes[0] == 0 => {
                    self.state = State::Choose;
                    at += 1;
                }
                State::Start => return Err(()),
                State::Hello | State::Running => {
                    let Some(n) = wire::length(bytes)? else {
                        break;
                    };
                    let msg = Message::parse(&bytes[..n])?;
                    if msg.kind == 1 {
                        self.request(msg, guid, center)?;
                    } else if self.state != State::Running {
                        return Err(());
                    }
                    at += n;
                }
                _ => {
                    let end = bytes.iter().take(AUTH_LIMIT).position(|&b| b == b'\n');
                    let Some(end) = end else {
                        if bytes.len() >= AUTH_LIMIT {
                            return Err(());
                        }
                        break;
                    };
                    if end == 0 || bytes[end - 1] != b'\r' {
                        return Err(());
                    }
                    self.authenticate(&bytes[..end - 1], guid)?;
                    at += end + 1;
                }
            }
        }
        if self.output.len() > OUT_LIMIT {
            return Err(());
        }
        input.drain(..at);
        self.input = input;
        Ok(())
    }

    /// The notification service observes peers in the initial namespace (UID 1000).
    /// Permit that EXTERNAL identity or the implicit peer, and no FD passing.
    fn authenticate(&mut self, line: &[u8], guid: &str) -> Result<()> {
        use State::*;
        match (&self.state, line) {
            (Choose, b"AUTH EXTERNAL") => {
                self.state = Data;
                self.output.extend(b"DATA\r\n");
            }
            (Choose, b"AUTH EXTERNAL 31303030") | (Data, b"DATA 31303030" | b"DATA" | b"DATA ") => {
                self.state = Accepted;
                self.output.extend(format!("OK {guid}\r\n").bytes());
            }
            (Accepted, b"NEGOTIATE_UNIX_FD") => {
                self.output.extend(b"ERROR \"No descriptor passing\"\r\n")
            }
            (Accepted, b"BEGIN") => self.state = Hello,
            (_, b"CANCEL") | (Choose | Data, _) => {
                self.state = Choose;
                self.output.extend(b"REJECTED EXTERNAL\r\n");
            }
            _ => return Err(()),
        }
        Ok(())
    }

    fn request(&mut self, msg: Message<'_>, guid: &str, center: &mut impl Center) -> Result<()> {
        let mut body = Writer::default();
        let mut closed = None;
        let from_bus = msg.dest == BUS && msg.path == BUS_PATH;
        let greeting = self.state == State::Hello;
        if greeting && !(from_bus && msg.member == "Hello") {
            return Err(());
        }
        let (sender, result) = if msg.interface == "org.freedesktop.DBus.Peer" && msg.member == "Ping" {
            ping(&msg)
        } else if from_bus {
            (BUS, self.bus(&msg, guid, &mut body))
        } else if matches!(msg.dest, notice::NAME | notice::ID) && msg.path == notice::PATH {
            (
                notice::ID,
                self.notify(&msg, center, &mut body, &mut closed),
            )
        } else if matches!(msg.dest, portal::NAME | portal::ID) && msg.path == portal::PATH {
            (
                portal::ID,
                portal::request(&msg, &mut body, self.client_frame),
            )
        } else {
            (BUS, Err(Error::Missing))
        };
        // The first successful Hello assigns this connection's own name.
        // dbus-daemon returns it before NameAcquired even if the caller set
        // NO_REPLY_EXPECTED on Hello. Ordinary silent calls stay silent.
        let acquired = greeting && self.state == State::Running;
        if acquired || !msg.silent {
            let mut out = self.header(if result.is_ok() { 2 } else { 3 }, sender);
            out.reply(msg.serial);
            match result {
                Ok(sig) => self.output.extend(out.finish(sig, body)),
                Err(e) => {
                    let mut reason = Writer::default();
                    let name = e.name();
                    out.field(4, name);
                    reason.string(name);
                    self.output.extend(out.finish("s", reason));
                }
            }
        }
        if acquired {
            // This is a directed signal. It neither depends on AddMatch
            // nor publishes the connection to other private clients.
            let mut signal = self.header(4, BUS);
            signal.field(1, BUS_PATH);
            signal.field(2, BUS);
            signal.field(3, "NameAcquired");
            let mut body = Writer::default();
            body.string(&self.name);
            self.output.extend(signal.finish("s", body));
        }
        if let Some(id) = closed {
            let mut signal = self.header(4, notice::ID);
            signal.field(1, notice::PATH);
            signal.field(2, notice::NAME);
            signal.field(3, "NotificationClosed");
            let mut body = Writer::default();
            body.u32(id);
            body.u32(3);
            self.output.extend(signal.finish("uu", body));
        }
        Ok(())
    }

    fn header(&mut self, kind: u8, sender: &str) -> Writer {
        self.serial = self.serial.wrapping_add(1).max(1);
        let mut out = Writer::header(kind, self.serial);
        out.field(7, sender);
        out.field(6, &self.name);
        out
    }

    fn bus(
        &mut self,
        m: &Message<'_>,
        guid: &str,
        out: &mut Writer,
    ) -> core::result::Result<&'static str, Error> {
        if !matches!(m.interface, "" | BUS) {
            return Err(Error::Unknown);
        }
        match (m.member, m.signature) {
            ("Hello", "") if self.state == State::Hello && m.body.is_empty() => {
                self.state = State::Running;
                out.string(&self.name);
                Ok("s")
            }
            ("GetId", "") if m.body.is_empty() => {
                out.string(guid);
                Ok("s")
            }
            ("ListNames", "") if m.body.is_empty() => {
                out.strings(&[
                    BUS,
                    notice::NAME,
                    notice::ID,
                    portal::NAME,
                    portal::ID,
                    &self.name,
                ]);
                Ok("as")
            }
            ("ListActivatableNames", "") if m.body.is_empty() => {
                out.strings(&[]);
                Ok("as")
            }
            ("NameHasOwner" | "GetNameOwner", "s") => {
                let name = one_string(m.body)?;
                let owner = match name {
                    BUS => Some(BUS),
                    notice::ID | notice::NAME => Some(notice::ID),
                    portal::ID | portal::NAME => Some(portal::ID),
                    other if other == self.name => Some(other),
                    _ => None,
                };
                if m.member == "NameHasOwner" {
                    out.u32(owner.is_some() as u32);
                    Ok("b")
                } else {
                    out.string(owner.ok_or(Error::NoOwner)?);
                    Ok("s")
                }
            }
            ("AddMatch" | "RemoveMatch", "s") => {
                // No broadcast messages; targeted signals need no match rule.
                if one_string(m.body)?.len() > 1024 {
                    return Err(Error::Invalid);
                }
                Ok("")
            }
            ("StartServiceByName", "su") => {
                let mut r = Reader::new(m.body);
                let name = r.string().map_err(|_| Error::Invalid)?;
                if r.u32() != Ok(0) || !r.done() {
                    return Err(Error::Invalid);
                }
                if !matches!(name, notice::NAME | portal::NAME) {
                    return Err(Error::Missing);
                }
                out.u32(2); // Already running
                Ok("u")
            }
            _ => Err(Error::Unknown),
        }
    }

    fn notify(
        &mut self,
        m: &Message<'_>,
        center: &mut impl Center,
        out: &mut Writer,
        closed: &mut Option<u32>,
    ) -> core::result::Result<&'static str, Error> {
        if m.signature.is_empty() && !m.body.is_empty() {
            return Err(Error::Invalid);
        }
        match (m.interface, m.member, m.signature) {
            ("org.freedesktop.DBus.Introspectable", "Introspect", "") => {
                out.string(notice::INTROSPECT);
                Ok("s")
            }
            ("org.freedesktop.DBus.Properties", "GetAll", "s")
                if one_string(m.body)? == notice::NAME =>
            {
                out.u32(0);
                out.align(8);
                Ok("a{sv}")
            }
            ("" | notice::NAME, "GetCapabilities", "") => {
                out.strings(&["body"]);
                Ok("as")
            }
            ("" | notice::NAME, "GetServerInformation", "") => {
                for part in ["Orbita", "Orbita", "1", "1.2"] {
                    out.string(part);
                }
                Ok("ssss")
            }
            ("" | notice::NAME, "Notify", "susssasa{sv}i") => {
                out.u32(self.notices.post(m.body, center)?);
                Ok("u")
            }
            ("" | notice::NAME, "CloseNotification", "u") if m.body.len() == 4 => {
                let id = Reader::new(m.body).u32().map_err(|_| Error::Invalid)?;
                self.notices.close(id, center)?;
                *closed = Some(id);
                Ok("")
            }
            ("" | notice::NAME, "CloseNotification" | "Notify", _) => Err(Error::Invalid),
            _ => Err(Error::Unknown),
        }
    }
}

// Peer.Ping probes the connection, independent of the exported object's
// path. A peer is one of this bus's own services, never another client.
fn ping(m: &Message<'_>) -> (&'static str, core::result::Result<&'static str, Error>) {
    let sender = match m.dest {
        BUS => BUS,
        notice::NAME | notice::ID => notice::ID,
        portal::NAME | portal::ID => portal::ID,
        _ => return (BUS, Err(Error::Missing)),
    };
    let path = m.path == "/"
        || m.path.strip_prefix('/').is_some_and(|rest| {
            rest.split('/').all(|part| {
                !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            })
        });
    if path && m.signature.is_empty() && m.body.is_empty() {
        (sender, Ok(""))
    } else {
        (sender, Err(Error::Invalid))
    }
}

fn one_string(bytes: &[u8]) -> core::result::Result<&str, Error> {
    let mut r = Reader::new(bytes);
    let value = r.string().map_err(|_| Error::Invalid)?;
    r.done().then_some(value).ok_or(Error::Invalid)
}
