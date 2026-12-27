//! A private stream between a browser worker and the WebDriver server
//! inside the same ELF context. Never bind a control port in Orbita.
use super::{
    Machine, Registers, Root, Store, environment,
    events::{HUP, IN, OUT},
};
use std::{
    cell::RefCell,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
    rc::Rc,
    time::{Duration, Instant},
};

/// Private WebDriver endpoint inside the process tree.
pub const PORT: u16 = 7000;
const MAX_INPUT: usize = 256 << 10;
const MAX_OUTPUT: usize = 8 << 20;

#[derive(Default)]
struct State {
    listening: bool,
    current: Option<Rc<RefCell<Exchange>>>,
}
#[derive(Default)]
struct Exchange {
    input: Vec<u8>,
    position: usize,
    output: Vec<u8>,
    accepted: bool,
    closed: bool,
    overflow: bool,
}

#[derive(Default, Clone)]
pub(super) struct Bridge(Rc<RefCell<State>>);
pub(super) struct Listener(Bridge);
pub(super) struct Peer {
    exchange: Rc<RefCell<Exchange>>,
    pub(super) remote: SocketAddr,
}

impl Bridge {
    pub(super) fn bind(&self, addr: SocketAddr) -> Result<Listener, i32> {
        let mut state = self.0.borrow_mut();
        if addr.port() != PORT || !(addr.ip().is_loopback() || addr.ip().is_unspecified()) {
            return Err(13);
        }
        if state.listening {
            return Err(98);
        }
        state.listening = true;
        Ok(Listener(self.clone()))
    }

    fn submit(&self, method: &str, path: &str, json: &str) -> Result<(), String> {
        if !matches!(method, "GET" | "POST" | "DELETE")
            || method != "POST" && !json.is_empty()
            || !path.starts_with('/')
            || path.starts_with("//")
            || path.len() > 8192
            || !path
                .bytes()
                .all(|c| c.is_ascii_graphic() && !matches!(c, b'\\' | b'#'))
            || json.len() > MAX_INPUT
        {
            return Err("invalid WebDriver request".into());
        }
        let mut state = self.0.borrow_mut();
        if state.current.is_some() {
            return Err("WebDriver still has a pending request".into());
        }
        let input = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{PORT}\r\nConnection: close\r\n\
             Content-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\n\r\n{json}",
            json.len()
        )
        .into_bytes();
        state.current = Some(Rc::new(RefCell::new(Exchange {
            input,
            ..Exchange::default()
        })));
        Ok(())
    }

    pub(super) fn completed(&self) -> bool {
        self.0
            .borrow()
            .current
            .as_ref()
            .is_some_and(|p| p.borrow().closed)
    }

    fn finish(&self) -> Result<(u16, Vec<u8>), String> {
        let current = self
            .0
            .borrow_mut()
            .current
            .take()
            .ok_or("missing WebDriver response")?;
        let mut data = current.borrow_mut();
        if data.overflow || !data.closed {
            return Err("oversized or unfinished WebDriver response".into());
        }
        parse(std::mem::take(&mut data.output)).ok_or("invalid WebDriver HTTP response".into())
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.0.0.borrow_mut().listening = false;
    }
}
impl Listener {
    pub(super) fn ready(&self) -> u32 {
        let state = self.0.0.borrow();
        if state.current.as_ref().is_some_and(|p| !p.borrow().accepted) {
            IN
        } else {
            0
        }
    }

    pub(super) fn accept(&self, local: SocketAddr) -> Result<Peer, i32> {
        if self.ready() == 0 {
            return Err(11);
        }
        let exchange = self.0.0.borrow().current.clone().ok_or(11)?;
        exchange.borrow_mut().accepted = true;
        let remote = if local.is_ipv4() {
            (Ipv4Addr::LOCALHOST, 49152).into()
        } else {
            (Ipv6Addr::LOCALHOST, 49152).into()
        };
        Ok(Peer { exchange, remote })
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.exchange.borrow_mut().closed = true;
    }
}
impl Peer {
    pub(super) fn ready(&self) -> u32 {
        let e = self.exchange.borrow();
        if e.closed {
            IN | HUP | 0x2000
        } else if e.position < e.input.len() {
            IN | OUT
        } else {
            OUT
        }
    }

    pub(super) fn read(&self, buf: &mut [u8], peek: bool) -> Result<usize, i32> {
        let mut e = self.exchange.borrow_mut();
        let n = (e.input.len() - e.position).min(buf.len());
        if n == 0 && !buf.is_empty() && !e.closed {
            return Err(11);
        }
        buf[..n].copy_from_slice(&e.input[e.position..][..n]);
        if !peek {
            e.position += n;
        }
        Ok(n)
    }

    pub(super) fn write(&self, buf: &[u8]) -> Result<u64, i32> {
        let mut e = self.exchange.borrow_mut();
        if e.closed {
            return Err(32);
        }
        if buf.len() > MAX_OUTPUT - e.output.len() {
            e.overflow = true;
            e.closed = true;
            return Err(90);
        }
        e.output.extend_from_slice(buf);
        Ok(buf.len() as u64)
    }

    pub(super) fn shutdown(&self, how: u64) -> Result<u64, i32> {
        if how > 2 {
            return Err(22);
        }
        let mut e = self.exchange.borrow_mut();
        if how != 1 {
            e.position = e.input.len();
        }
        if how != 0 {
            e.closed = true;
        }
        Ok(0)
    }
}

fn parse(mut reply: Vec<u8>) -> Option<(u16, Vec<u8>)> {
    let boundary = reply.windows(4).position(|s| s == b"\r\n\r\n")?;
    if boundary > 16384 {
        return None;
    }
    let mut lines = std::str::from_utf8(&reply[..boundary]).ok()?.split("\r\n");
    let mut status = lines.next()?.split_ascii_whitespace();
    if !matches!(status.next()?, "HTTP/1.0" | "HTTP/1.1") {
        return None;
    }
    let code = status.next()?.parse::<u16>().ok()?;
    if !(200..600).contains(&code) {
        return None;
    }
    let mut length = None;
    let mut chunks = false;
    for header in lines {
        let (name, value) = header.split_once(':')?;
        if name.eq_ignore_ascii_case("content-length") {
            if length
                .replace(value.trim().parse::<usize>().ok()?)
                .is_some()
            {
                return None;
            }
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            if chunks || !value.trim().eq_ignore_ascii_case("chunked") {
                return None;
            }
            chunks = true;
        }
    }
    let mut start = boundary + 4;
    if !chunks {
        if length.is_some_and(|n| n != reply.len() - start) {
            return None;
        }
        reply.drain(..start);
        return Some((code, reply));
    }
    if length.is_some() {
        return None;
    }
    let mut written = 0;
    loop {
        let count = reply[start..].windows(2).position(|s| s == b"\r\n")?;
        if count > 16 {
            return None;
        }
        let len =
            usize::from_str_radix(std::str::from_utf8(&reply[start..start + count]).ok()?, 16)
                .ok()?;
        start += count + 2;
        let end = start.checked_add(len)?;
        if !reply.get(end..)?.starts_with(b"\r\n") {
            return None;
        }
        if len == 0 {
            if end + 2 != reply.len() {
                return None;
            }
            reply.truncate(written);
            return Some((code, reply));
        }
        reply.copy_within(start..end, written);
        written += len;
        start = end + 2;
    }
}

fn replaces_page(method: &str, path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/session/") else {
        return false;
    };
    match (method, rest.split_once('/')) {
        ("DELETE", None) => !rest.is_empty(),
        ("POST", Some((id, "url" | "back" | "forward" | "refresh"))) => !id.is_empty(),
        _ => false,
    }
}

/// Live Servo session with a single outstanding WebDriver request.
pub struct Driver {
    vm: Machine<'static>,
    regs: Registers,
    bridge: Bridge,
    started: bool,
    // Keep this last so VM mappings go away before the next engine starts.
    _permit: super::Permit,
}

impl Driver {
    /// Run the event loop for at most the specified time between requests.
    pub fn advance(&mut self, milliseconds: u32) -> Result<(), String> {
        if milliseconds == 0 {
            return Ok(());
        }
        self.vm.expires = None;
        self.vm.slice_deadline =
            Some(Instant::now() + Duration::from_millis(u64::from(milliseconds)));
        let stopped = self.vm.resume(&mut self.regs);
        self.vm.slice_deadline = None;
        if let Some(code) = stopped? {
            return Err(format!("Servo exited with status {code} between commands"));
        }
        Ok(())
    }

    /// Start the engine with its own file tree and communication bridge.
    pub fn new(mut fs: Store, args: &[String], trace: bool) -> Result<Self, String> {
        let permit = super::Permit::enter()?;
        let env = environment(&mut fs);
        let mut vm = Machine::with_root(Root::Owned(Box::new(fs)), trace);
        let bridge = Bridge::default();
        vm.driver = Some(bridge.clone());
        let regs = vm.load(args, &env)?;
        Ok(Self {
            vm,
            regs,
            bridge,
            started: false,
            _permit: permit,
        })
    }

    /// Submit one WebDriver command and return the status and response body.
    pub fn request(
        &mut self,
        method: &str,
        path: &str,
        json: &str,
    ) -> Result<(u16, Vec<u8>), String> {
        self.bridge.submit(method, path, json)?;
        // Navigation can block on network I/O before the previous document
        // closes its sink. Do not leave an old PCM tail running then.
        if cfg!(target_os = "orbita")
            && replaces_page(method, path)
            && self.vm.fds.values().any(|d| d.audio_id().is_some())
        {
            orbita_sdk::view::media::audio_clear();
        }
        let seconds = if !self.started {
            120
        } else if path.ends_with("/url") {
            75
        } else {
            35
        };
        self.vm.expires = Some(Instant::now() + Duration::from_secs(seconds));
        if let Some(code) = self.vm.resume(&mut self.regs)? {
            return Err(format!(
                "Servo exited with status {code} during WebDriver request"
            ));
        }
        self.started = true;
        self.bridge.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::events::IN;

    #[test]
    fn navigation_flushes_pcm_but_queries_and_pointer_actions_keep_it() {
        for action in ["url", "back", "forward", "refresh"] {
            assert!(replaces_page("POST", &format!("/session/ab/{action}")));
        }
        assert!(replaces_page("DELETE", "/session/ab"));
        assert!(!replaces_page("DELETE", "/session/ab/actions"));
        assert!(!replaces_page("GET", "/session/ab/url"));
        for action in ["actions", "execute/sync", "element/foo/url", "url/extra"] {
            assert!(!replaces_page("POST", &format!("/session/ab/{action}")));
        }
    }

    fn address() -> SocketAddr {
        (Ipv4Addr::LOCALHOST, PORT).into()
    }

    #[test]
    fn driver_only_accepts_one_private_local_client_per_command() {
        let bridge = Bridge::default();
        assert!(matches!(
            bridge.bind(([192, 0, 2, 1], PORT).into()),
            Err(13)
        ));
        assert!(matches!(
            bridge.bind((Ipv4Addr::LOCALHOST, 81).into()),
            Err(13)
        ));
        let listener = bridge.bind(address()).unwrap();
        assert!(matches!(bridge.bind(address()), Err(98)));
        assert_eq!(listener.ready(), 0);
        assert!(matches!(listener.accept(address()), Err(11)));
        for body in ["{}", "{\"text\":\"Привет\"}"] {
            bridge.submit("POST", "/session", body).unwrap();
            assert!(bridge.submit("GET", "/status", "").is_err());
            assert_eq!(listener.ready(), IN);
            let peer = listener.accept(address()).unwrap();
            assert_eq!(listener.ready(), 0);
            assert!(peer.remote.ip().is_loopback());
            assert_eq!(peer.ready(), IN | OUT);
            let mut buf = [0; 3];
            assert_eq!(peer.read(&mut buf, true), Ok(3));
            assert_eq!(&buf, b"POS");
            let mut wire = vec![];
            while let Ok(n) = peer.read(&mut buf, false) {
                assert_ne!(n, 0);
                wire.extend_from_slice(&buf[..n]);
            }
            let text = String::from_utf8(wire).unwrap();
            assert!(text.starts_with("POST /session HTTP/1.1\r\nHost: 127.0.0.1:7000\r\n"));
            assert!(text.ends_with(&format!("Content-Length: {}\r\n\r\n{body}", body.len())));
            assert_eq!(peer.ready(), OUT);
            assert!(!bridge.completed());
            peer.write(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n")
                .unwrap();
            peer.write(b"{}").unwrap();
            drop(peer);
            assert!(bridge.completed());
            assert_eq!(bridge.finish(), Ok((200, b"{}".to_vec())));
            assert!(!bridge.completed());
        }
        drop(listener);
        assert!(bridge.bind(address()).is_ok());
    }

    #[test]
    fn driver_rejects_unsafe_http_framing() {
        let bridge = Bridge::default();
        for (method, path, body) in [
            ("CONNECT", "/a", ""),
            ("GET", "//a/", ""),
            ("GET", "/status\r\nX: a", ""),
            ("POST", "/x y", ""),
            ("DELETE", "/session", "{}"),
            ("POST", "https://site/", ""),
        ] {
            assert!(bridge.submit(method, path, body).is_err());
        }
        assert!(
            bridge
                .submit("POST", "/session", &"x".repeat(MAX_INPUT + 1))
                .is_err()
        );
        for data in [
            "HTTP/1.1 500 Err\r\nContent-Length: 3\r\n\r\n{}",
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Length: 2\r\n\r\n{}",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nFF\r\nx\r\n",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nffffffffffffffff\r\n",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\njunk",
            "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
            "HTTP/1.1 200",
        ] {
            assert!(parse(data.as_bytes().to_vec()).is_none(), "{data:?}");
        }
        let chunks = b"HTTP/1.1 404 Error\r\nTransfer-Encoding: chunked\r\n\r\n1\r\n{\r\n1\r\n}\r\n0\r\n\r\n";
        assert_eq!(parse(chunks.to_vec()), Some((404, b"{}".to_vec())));
    }

    #[test]
    fn virtual_bind_accept_and_shutdown_never_open_a_network_socket() {
        let mut fs = Store::new();
        let mut vm = Machine::new(&mut fs, false);
        let bridge = Bridge::default();
        vm.driver = Some(bridge.clone());
        let p = vm.vm.allocate(4096, 4096, 3).unwrap();
        let fd = vm.network(41, [2, 1, 0, 0, 0, 0]).unwrap();
        assert_eq!(vm.network(50, [fd, 8, 0, 0, 0, 0]), Err(13));
        let mut addr = [0; 16];
        addr[0] = 2;
        addr[2..4].copy_from_slice(&PORT.to_be_bytes());
        addr[4..8].copy_from_slice(&Ipv4Addr::LOCALHOST.octets());
        vm.vm.write(p, &addr).unwrap();
        vm.network(49, [fd, p, 16, 0, 0, 0]).unwrap();
        vm.network(50, [fd, 8, 0, 0, 0, 0]).unwrap();
        assert_eq!(vm.network(288, [fd, 0, 0, 0, 0, 0]), Err(11));
        assert!(vm.defer_local_io(288, [fd, 0, 0, 0, 0, 0]));
        bridge.submit("GET", "/status", "").unwrap();
        let conn = vm.network(288, [fd, 0, 0, 0x80800, 0, 0]).unwrap();
        let bytes = vm.network(45, [conn, p, 512, 0, 0, 0]).unwrap();
        assert!(
            vm.vm
                .read(p, bytes as usize)
                .unwrap()
                .starts_with(b"GET /status ")
        );
        assert_eq!(vm.network(45, [conn, p, 512, 0, 0, 0]), Err(11));
        assert!(!vm.defer_local_io(45, [conn, p, 512, 0, 0, 0]));
        let data = b"HTTP/1.1 200 OK\r\n\r\n{}";
        vm.vm.write(p, data).unwrap();
        vm.network(44, [conn, p, data.len() as u64, 0, 0, 0])
            .unwrap();
        vm.network(48, [conn, 1, 0, 0, 0, 0]).unwrap();
        assert!(bridge.completed());
        // Stop at the syscall boundary before entering the native guest.
        assert_eq!(vm.resume(&mut Registers::default()), Ok(None));
        assert_eq!(bridge.finish(), Ok((200, b"{}".to_vec())));
    }
}
