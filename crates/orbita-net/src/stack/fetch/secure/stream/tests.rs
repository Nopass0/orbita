extern crate std;
use super::super::tests::{clock, server_for};
use super::*;
use crate::ipv4::Ipv4Address;
use alloc::{format, vec};
use rustls::ServerConnection;
use std::io::{Read, Write};

const LINK: &str = "vless://00112233-4455-4677-aabb-ccddeeff0123@192.0.2.20:8443?security=tls&type=tcp&sni=gate.example";
const LOGIN: [u8; 16] = [
    0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x46, 0x77, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff, 1, 0x23,
];

struct Pair {
    net: NetworkStack,
    app: usize,
    handle: usize,
    client: TlsStream,
    server: ServerConnection,
    request: Vec<u8>, // decoded only by an independent TLS server
}

impl Pair {
    fn new(host: &str, preface: Option<Zeroizing<Vec<u8>>>) -> Self {
        let (server, roots) = server_for("gate.example");
        let cfg = Policy::build(Policy::checked(Some(clock)).unwrap(), roots, &[]).unwrap();
        let client = TlsStream::new_client(Client::open(host, cfg).unwrap(), preface);
        let mut net = NetworkStack::new();
        let listener = net.tcp_listen(8443);
        let app = net.tcp_connect(Ipv4Address::LOCALHOST, 8443).unwrap();
        assert!(net.tcp_set_send_limit(app, 177));
        net.tcp_pump();
        let handle = net.tcp_accept(listener).unwrap();
        net.tcp_nodelay(app, true);
        net.tcp_nodelay(handle, true);
        Self {
            net,
            app,
            client,
            server,
            handle,
            request: Vec::new(),
        }
    }
    fn tunnel() -> Self {
        let settings = Proxy::parse(LINK).unwrap();
        let preface = settings.tcp_request("www.example.org", 443).unwrap();
        Self::new(&settings.description().certificate, Some(preface))
    }
    fn pump(&mut self) -> Result<(), &'static str> {
        self.client.poll(&mut self.net, self.app)?;
        self.net.tcp_pump();
        let wire = self.net.tcp_take_rx(self.handle);
        assert!(!wire.windows(LOGIN.len()).any(|w| w == LOGIN));
        let mut slice = wire.as_slice();
        while !slice.is_empty() {
            assert!(self.server.read_tls(&mut slice).unwrap() > 0);
            let progress = self.server.process_new_packets().unwrap();
            let new = progress.plaintext_bytes_to_read();
            if new > 0 {
                let start = self.request.len();
                self.request.resize(start + new, 0);
                self.server
                    .reader()
                    .read_exact(&mut self.request[start..])
                    .unwrap();
            }
        }
        while self.server.wants_write() {
            let mut records = Vec::new();
            self.server.write_tls(&mut records).unwrap();
            for bytes in records.chunks(117) {
                assert!(self.net.tcp_send(self.handle, bytes));
                self.net.tcp_pump();
            }
        }
        self.net.tcp_pump();
        Ok(())
    }
    fn until(&mut self, done: impl Fn(&Self) -> bool) -> Result<(), &'static str> {
        for _ in 0..512 {
            self.pump()?;
            if done(self) {
                return Ok(());
            }
        }
        panic!("no progress");
    }
}

#[test]
fn vless_signed_server_receives_exact_command_and_two_application_writes() {
    let mut pair = Pair::tunnel();
    let mut expected = vec![0];
    expected.extend_from_slice(&LOGIN);
    expected.extend_from_slice(&[0, 1, 1, 187, 2, 15]);
    expected.extend_from_slice(b"www.example.org");
    expected.extend_from_slice(b"first");
    assert_eq!(pair.client.write(b"first"), 5);
    pair.until(|p| p.request.len() >= expected.len()).unwrap();
    assert_eq!(pair.server.server_name(), Some("gate.example"));
    assert_eq!(pair.request, expected);
    pair.server.writer().write_all(&[0]).unwrap();
    for _ in 0..6 {
        pair.pump().unwrap();
    }
    assert_eq!(pair.client.available(), 0);
    pair.server.writer().write_all(b"\x00tunnel").unwrap();
    pair.until(|p| p.client.available() == 6).unwrap();
    let mut rx = [0; 3];
    assert_eq!(pair.client.read(&mut rx), 3);
    assert_eq!(&rx, b"tun");
    for _ in 0..3 {
        pair.pump().unwrap();
    }
    assert_eq!(pair.client.read(&mut rx), 3);
    assert_eq!(&rx, b"nel");
    let block = vec![0xd6; CHUNK + 301];
    assert_eq!(pair.client.write(&block), CHUNK);
    assert_eq!(pair.client.write(b"more"), 0);
    expected.extend_from_slice(&block[..CHUNK]);
    pair.until(|p| p.request.len() >= expected.len()).unwrap();
    assert_eq!(pair.request, expected);
    pair.client.finish();
    assert_eq!(pair.client.write(b"forbidden"), 0);
    pair.until(|p| p.client.finished()).unwrap();
    pair.server.send_close_notify();
    pair.until(|p| p.client.eof()).unwrap();
}

#[test]
fn binary_tls_accepts_server_greeting_and_rejects_truncated_tcp() {
    let mut pair = Pair::new("gate.example", None);
    pair.until(|p| !p.server.is_handshaking()).unwrap();
    pair.server.writer().write_all(b"\x00\xffhello").unwrap();
    pair.until(|p| p.client.available() == 7).unwrap();
    let mut data = [0; 8];
    assert_eq!(pair.client.read(&mut data), 7);
    assert_eq!(&data[..7], b"\x00\xffhello");
    assert!(pair.net.tcp_close(pair.handle));
    pair.net.tcp_pump();
    assert_eq!(pair.until(|_| false), Err(EOF));
    assert!(!pair.client.eof());
    assert_eq!(pair.client.write(b"x"), 0);
}

#[test]
fn proxy_name_error_or_invalid_response_never_returns_application_bytes() {
    let preface = Proxy::parse(LINK)
        .unwrap()
        .tcp_request("192.0.2.3", 80)
        .unwrap();
    let mut pair = Pair::new("wrong.example", Some(preface));
    assert!(pair.until(|_| false).is_err());
    assert_eq!(pair.request.len(), 0);
    assert_eq!(pair.client.write_space(), 0);
    assert!(!format!("{:?}", pair.client).contains("00112233"));
    for reply in [b"\x01\x00text", b"\x00\x01text"] {
        let mut pair = Pair::tunnel();
        pair.until(|p| !p.request.is_empty()).unwrap();
        pair.server.writer().write_all(reply).unwrap();
        assert_eq!(pair.until(|_| false), Err(INVALID));
        assert_eq!(pair.client.available(), 0);
        assert_eq!(pair.client.write(b"no fallback"), 0);
    }
}

#[test]
fn vless_address_types_and_tls_only_profiles_are_unambiguous() {
    let profile = Proxy::parse(LINK).unwrap();
    let v4 = profile.tcp_request("203.0.113.6", 80).unwrap();
    assert_eq!(&v4[17..], &[0, 1, 0, 80, 1, 203, 0, 113, 6]);
    let v6 = profile.tcp_request("2001:db8::4", 443).unwrap();
    assert_eq!(v6.len(), 38);
    assert_eq!(&v6[17..24], &[0, 1, 1, 187, 3, 0x20, 1]);
    assert!(profile.tcp_request("site.example", 0).is_err());
    assert!(profile.tcp_request("bad/name", 443).is_err());
    assert!(TlsStream::vless(&profile, "site.example", 443, || None).is_err());
    assert!(TlsStream::new("site.example", || None).is_err());
    let quic = Proxy::parse("hy2://dummy@other.example/").unwrap();
    assert_eq!(
        TlsStream::vless(&quic, "www.example.org", 443, clock).unwrap_err(),
        UNSUPPORTED
    );
}
