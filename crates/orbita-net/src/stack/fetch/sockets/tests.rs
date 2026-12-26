extern crate std;
use super::super::secure::Policy;
use super::*;
use alloc::vec;
use base64ct::{Base64, Encoding};
use rustls::ServerConnection;
use sha1::{Digest, Sha1};
use std::io::{Read, Write};

fn clock() -> Option<u64> {
    Some(1_800_000_000)
}
const DOC: &str = "https://localhost:8443/private?q=never-send";
const REQUEST: &str = "wss://localhost:8443/chat?group=one";

#[test]
fn rfc_handshake_requires_exact_token_and_requested_subprotocol() {
    let url = Address::parse(DOC).unwrap();
    let (handshake, req) = Upgrade::request(
        &url,
        &url,
        BrowserClient::default(),
        &[String::from("chat")],
        *b"the sample nonce",
    )
    .unwrap();
    let req = core::str::from_utf8(&req).unwrap();
    assert!(req.contains("\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n"));
    assert!(req.contains("\r\nOrigin: https://localhost:8443\r\n"));
    assert!(req.ends_with("Sec-WebSocket-Protocol: chat\r\n\r\n"));
    let ok = "HTTP/1.1 101 Switching Protocols\r\nUpgrade: WebSocket\r\nConnection: keep-alive, Upgrade\r\n\
            Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\nSec-WebSocket-Protocol: chat";
    assert_eq!(handshake.validate(ok.as_bytes()).unwrap(), "chat");
    for bad in [
        ok.replace("101", "200"),
        ok.replace("101", "1010"),
        ok.replace("s3pP", "s3pp"),
        ok.replace("Upgrade:", "Other:"),
        ok.replace(", Upgrade", ", not-upgrade"),
        ok.replace("chat", "CHAT"),
        ok.replace("\r\nSec-WebSocket-Protocol: chat", ""),
        format!("{ok}\r\nSec-WebSocket-Protocol: chat"),
        format!("{ok}\r\nSec-WebSocket-Extensions: permessage-deflate"),
        format!("{ok}\r\nTransfer-Encoding: chunked"),
        format!("{ok}\r\nContent-Length: 4"),
        format!("{ok}\r\n continuation"),
        format!("{ok}\r\nX: one\ntwo"),
    ] {
        assert!(handshake.validate(bad.as_bytes()).is_err(), "{bad}");
    }
    for name in ["", "chat/x", "a b", "x\r\nX: y", "чай", "chat,forward"] {
        assert!(
            Upgrade::request(
                &url,
                &url,
                BrowserClient::default(),
                &[String::from(name)],
                [0; 16]
            )
            .is_err()
        );
    }
}

fn unmask(frame: &[u8]) -> (u8, Vec<u8>) {
    assert!(frame.len() >= 6 && frame[1] & 0x80 != 0 && frame[0] & 0xf0 == 0x80);
    let (at, n) = match frame[1] & 127 {
        126 => (
            4,
            usize::from(u16::from_be_bytes(frame[2..4].try_into().unwrap())),
        ),
        127 => (
            10,
            u64::from_be_bytes(frame[2..10].try_into().unwrap()) as usize,
        ),
        n => (2, n as usize),
    };
    assert_eq!(frame.len(), at + 4 + n);
    let mask = &frame[at..at + 4];
    (
        frame[0] & 15,
        frame[at + 4..]
            .iter()
            .enumerate()
            .map(|(i, b)| b ^ mask[i % 4])
            .collect(),
    )
}

#[test]
fn masked_short_and_long_messages_fragment_interleaved_with_ping() {
    let mut f = Frames::new(Vec::new());
    for n in [0, 1, 125, 126, 256, 65535, 65536] {
        let bytes = vec![0xee; n];
        f.queue(Send::Binary(&bytes)).unwrap();
        assert_eq!(unmask(f.pending()), (2, bytes));
        f.sent(f.pending().len());
    }
    assert!(f.queue(Send::Binary(&vec![1; 65537])).is_err());
    for partial in [&[1][..], &[1, 1][..]] {
        assert_eq!(f.receive(partial), Ok((0, None)));
    }
    assert_eq!(f.receive(&[1, 1, 0xd0]), Ok((3, None)));
    assert_eq!(f.receive(b"\x89\x03orb"), Ok((5, None)));
    assert_eq!(unmask(f.pending()), (10, b"orb".to_vec()));
    f.sent(f.pending().len());
    assert_eq!(
        f.receive(&[0x80, 1, 0xaf]),
        Ok((3, Some(Event::Text(String::from("Я")))))
    );
    assert_eq!(f.receive(b"\x88\x04\x03\xe8ok"), Ok((6, None)));
    assert_eq!(unmask(f.pending()), (8, b"\x03\xe8ok".to_vec()));
    assert_eq!(f.end, Some(Event::Closed(1000, String::from("ok"))));
    assert!(f.queue(Send::Text("late")).is_err());
}

#[test]
fn refuse_invalid_fragmentation_encoding_masks_lengths_and_reserved_close_codes() {
    for bad in [
        &b"\xc1\x00"[..],
        b"\x83\x00",
        b"\x8b\x00",
        b"\x80\x00",
        b"\x81\x80",
        b"\x09\x00",
        b"\x89\x7e",
        b"\x88\x01x",
        b"\x88\x02\x03\xee",
        b"\x88\x03\x03\xe8\xff",
        b"\x81\x01\xff",
        b"\x82\x7e\x00\x10",
        b"\x82\x7f\x00\x00\x00\x00\x00\x00\xff\xff",
        b"\x82\x7f\x00\x00\x00\x00\x00\x01\x00\x01",
        b"\x82\x7f\x80\x00\x00\x00\x00\x00\x00\x00",
    ] {
        assert!(Frames::new(Vec::new()).receive(bad).is_err(), "{bad:?}");
    }
    let mut f = Frames::new(Vec::new());
    f.receive(b"\x01\x02hi").unwrap();
    assert!(f.receive(b"\x81\x00").is_err());
    assert!(f.receive(b"\x80\x7e\xff\xff").is_err());
    assert!(f.queue(Send::Close(Some(1006), "")).is_err());
    assert!(f.queue(Send::Close(Some(3000), &"a".repeat(124))).is_err());
    f.queue(Send::Close(None, "")).unwrap();
    assert_eq!(unmask(f.pending()), (8, vec![]));
}

struct Peer {
    net: NetworkStack,
    ticket: u64,
    host: usize,
    server: ServerConnection,
    plain: Vec<u8>,
    events: Vec<Event>,
}
impl Peer {
    fn start(name: &str) -> Self {
        let (policy, server) = Policy::for_socket_test(name);
        let mut net = NetworkStack::new();
        net.set_fetch_clock(clock);
        net.fetch.https = policy;
        let listener = net.tcp_listen(8443);
        let ticket = net
            .wss_open(REQUEST, DOC, BrowserClient::default(), &[], None)
            .unwrap();
        net.tcp_pump();
        let host = net.tcp_accept(listener).unwrap();
        net.tcp_nodelay(host, true);
        let Endpoint::Tcp(app) = net.fetch.sockets[0].endpoint else {
            panic!()
        };
        assert!(net.tcp_set_send_limit(app, 171));
        Self {
            net,
            ticket,
            host,
            server,
            plain: vec![],
            events: vec![],
        }
    }

    fn step(&mut self) -> Result<(), &'static str> {
        self.net.service_downloads();
        if let Some(ev) = self.net.wss_poll(self.ticket)? {
            self.events.push(ev);
        }
        self.net.tcp_pump();
        let wire = self.net.tcp_take_rx(self.host);
        assert!(!wire.windows(9).any(|b| b == b"GET /chat"));
        let mut input = wire.as_slice();
        while !input.is_empty() {
            assert!(self.server.read_tls(&mut input).unwrap() > 0);
            let n = self
                .server
                .process_new_packets()
                .unwrap()
                .plaintext_bytes_to_read();
            if n > 0 {
                let pos = self.plain.len();
                self.plain.resize(pos + n, 0);
                self.server
                    .reader()
                    .read_exact(&mut self.plain[pos..])
                    .unwrap();
            }
        }
        while self.server.wants_write() {
            let mut buf = Vec::new();
            self.server.write_tls(&mut buf).unwrap();
            for part in buf.chunks(117) {
                assert!(self.net.tcp_send(self.host, part));
                self.net.tcp_pump();
            }
        }
        self.net.tcp_pump();
        Ok(())
    }
    fn until(&mut self, done: impl Fn(&Self) -> bool) -> Result<(), &'static str> {
        for _ in 0..512 {
            self.step()?;
            if done(self) {
                return Ok(());
            }
        }
        panic!("socket stalled");
    }
}

#[test]
fn native_tcp_tls_and_browser_websocket_exchange_bytes_and_close() {
    let mut p = Peer::start("localhost");
    assert!(p.net.wss_send(p.ticket, Send::Text("early")).is_err());
    p.until(|p| p.plain.ends_with(b"\r\n\r\n")).unwrap();
    let request = core::str::from_utf8(&p.plain).unwrap();
    assert!(request.starts_with("GET /chat?group=one HTTP/1.1\r\nHost: localhost:8443\r\n"));
    assert!(!request.contains("never-send"));
    let key = request
        .lines()
        .find_map(|line| line.strip_prefix("Sec-WebSocket-Key: "))
        .unwrap();
    let digest = Sha1::digest(format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes());
    let mut out = [0; 28];
    let accept = Base64::encode(&digest, &mut out).unwrap();
    p.plain.clear();
    let headers = format!(
        "HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: WebSocket\r\nSec-WebSocket-Accept: {accept}\r\n"
    );
    p.server.writer().write_all(headers.as_bytes()).unwrap();
    for _ in 0..4 {
        p.step().unwrap();
    }
    assert!(p.events.is_empty());
    p.server
        .writer()
        .write_all(b"\r\n\x01\x01H\x89\x01!\x80\x01i\x82\x03\x00\x80\xff")
        .unwrap();
    p.until(|p| p.events.len() == 3 && p.plain.len() == 7)
        .unwrap();
    assert_eq!(
        p.events,
        [
            Event::Open(String::new()),
            Event::Text(String::from("Hi")),
            Event::Binary(vec![0, 128, 255])
        ]
    );
    assert_eq!(unmask(&p.plain), (10, vec![b'!']));
    p.plain.clear();
    p.net.wss_send(p.ticket, Send::Text("Привет")).unwrap();
    p.until(|p| p.plain.len() == 18).unwrap();
    assert_eq!(unmask(&p.plain), (1, "Привет".as_bytes().to_vec()));
    p.plain.clear();
    p.server.writer().write_all(b"\x88\x04\x03\xe8OK").unwrap();
    p.until(|p| p.events.len() == 4).unwrap();
    assert_eq!(
        p.events.last(),
        Some(&Event::Closed(1000, String::from("OK")))
    );
    assert_eq!(unmask(&p.plain), (8, b"\x03\xe8OK".to_vec()));
    assert!(p.net.fetch.sockets.is_empty());
    assert!(p.net.fetch.idle.is_empty());
    assert_eq!(p.net.wss_poll(p.ticket), Err(ABSENT));
}

#[test]
fn wrong_tls_origin_never_sees_an_upgrade_and_cancel_reclaims_slots() {
    let mut p = Peer::start("not-localhost.test");
    assert!(p.until(|_| false).is_err());
    assert!(p.plain.is_empty());
    assert!(p.net.fetch.sockets.is_empty());
    let mut net = NetworkStack::new();
    for (url, doc) in [
        ("ws://localhost:8443/", DOC),
        (REQUEST, "http://localhost:8443/"),
        (REQUEST, "https://example.org/"),
        ("wss://user@localhost:8443/", DOC),
        ("wss://localhost:8443/#fragment", DOC),
        ("wss://localhost:8443/path\r\nX:header", DOC),
    ] {
        assert!(
            net.wss_open(url, doc, BrowserClient::default(), &[], None)
                .is_err()
        );
    }
    assert!(net.fetch.sockets.is_empty());
    let mut p = Peer::start("localhost");
    p.net.wss_cancel(p.ticket);
    assert!(p.net.fetch.sockets.is_empty());
    assert_eq!(p.net.wss_poll(p.ticket), Err(ABSENT));
    let mut p = Peer::start("localhost");
    p.net.tcp_now = IDLE_MS;
    assert_eq!(p.net.wss_poll(p.ticket), Err(TIMEOUT));
    assert!(p.net.fetch.sockets.is_empty());
    let mut p = Peer::start("localhost");
    p.net.reset_fetch_link();
    assert!(p.net.fetch.sockets.is_empty());
}
