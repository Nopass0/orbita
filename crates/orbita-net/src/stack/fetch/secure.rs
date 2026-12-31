//! TLS 1.3 and 1.2 over the stack's nonblocking sockets. Rustls owns all record,
//! certificate and handshake processing. This adapter only moves bytes.
mod stream;
pub use stream::TlsStream;

use super::Decoder;
use alloc::{sync::Arc, vec::Vec};
use core::time::Duration;
use rustls::{
    CertificateError, ClientConfig, Error, RootCertStore,
    client::UnbufferedClientConnection,
    pki_types::{ServerName, UnixTime},
    time_provider::TimeProvider,
    unbuffered::ConnectionState,
};

const CONFIG: &str = "Не удалось настроить TLS";
const BAD_RECORD: &str = "Некорректное сообщение TLS";
const TOO_LARGE: &str = "Превышен размер буфера TLS";
const NO_CLOCK: &str = "Для HTTPS нужны часы с датой UTC";
const NO_RANDOM: &str = "Для HTTPS нужен источник случайных данных";
const BUFFER: usize = 128 * 1024;
const FLIGHT: usize = 18 * 1024;

#[derive(Debug)]
struct Clock(fn() -> Option<u64>);
impl TimeProvider for Clock {
    fn current_time(&self) -> Option<UnixTime> {
        (self.0)().map(|s| UnixTime::since_unix_epoch(Duration::from_secs(s)))
    }
}

fn message(error: Error) -> &'static str {
    match error {
        Error::InvalidCertificate(reason) => match reason {
            CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => {
                "Имя сервера не соответствует сертификату"
            }
            CertificateError::Expired | CertificateError::ExpiredContext { .. } => {
                "Истёк срок действия сертификата"
            }
            CertificateError::NotValidYet | CertificateError::NotValidYetContext { .. } => {
                "Срок действия сертификата ещё не наступил"
            }
            CertificateError::UnknownIssuer => "Неизвестный издатель сертификата",
            _ => "Не удалось проверить сертификат сервера",
        },
        Error::FailedToGetCurrentTime => NO_CLOCK,
        Error::FailedToGetRandomBytes => NO_RANDOM,
        Error::PeerIncompatible(_) => "Сервер не поддерживает параметры TLS 1.2 или 1.3",
        Error::AlertReceived(_) => "Сервер отклонил соединение TLS",
        _ => BAD_RECORD,
    }
}

pub(super) enum Step {
    Send,
    Receive,
    Yield,
    Complete,
}

pub(super) struct Client {
    engine: UnbufferedClientConnection,
    incoming: Vec<u8>,
    outgoing: Vec<u8>,
    sent: usize,
    ready: bool,
    requested: bool,
}

impl core::fmt::Debug for Client {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("TLS")
            .field("received", &self.incoming.len())
            .field("pending", &self.pending().len())
            .finish_non_exhaustive()
    }
}

/// Reuse only the immutable WebPKI verifier, roots and crypto provider.
/// Connections never share tickets, session keys, buffers or HTTP state.
#[derive(Default, Debug)]
pub(super) struct Policy {
    config: Option<Arc<ClientConfig>>,
}

impl Policy {
    #[cfg(all(test, not(target_os = "uefi")))]
    pub(super) fn for_socket_test(host: &str) -> (Self, rustls::ServerConnection) {
        let (peer, roots) = tests::server_for(host);
        let now = Self::checked(Some(tests::clock)).unwrap();
        let config = Some(Self::build(now, roots, &[b"http/1.1".to_vec()]).unwrap());
        (Self { config }, peer)
    }

    fn roots() -> Result<RootCertStore, &'static str> {
        #[cfg(not(all(target_os = "uefi", feature = "https-probe")))]
        let roots = crate::certificates::roots().map_err(|_| CONFIG)?;
        #[cfg(all(target_os = "uefi", feature = "https-egress-probe", not(feature = "https-probe")))]
        let roots = {
            let mut store = roots;
            // The online probe routes every request through an allowlisted
            // CONNECT. No additional roots are read by release images.
            let der = include_bytes!(env!("ORBITA_HTTPS_PROXY_DER"));
            if !der.is_empty() {
                store
                    .add(rustls::pki_types::CertificateDer::from(der.as_slice()))
                    .map_err(|_| CONFIG)?;
            }
            store
        };
        // Only the isolated fixture (built in a private temporary target)
        // knows the one-use CA. It cannot contact any other HTTPS origin.
        #[cfg(all(target_os = "uefi", feature = "https-probe"))]
        let roots = {
            let mut store = RootCertStore::empty();
            let der = include_bytes!(env!("ORBITA_HTTPS_PROBE_DER"));
            store
                .add(rustls::pki_types::CertificateDer::from(der.as_slice()))
                .map_err(|_| CONFIG)?;
            store
        };
        Ok(roots)
    }

    fn build(
        now: Clock,
        roots: RootCertStore,
        alpn: &[Vec<u8>],
    ) -> Result<Arc<ClientConfig>, &'static str> {
        let provider = Arc::new(rustls_rustcrypto::provider());
        let builder = ClientConfig::builder_with_details(provider.clone(), Arc::new(now))
            .with_protocol_versions(&[&rustls::version::TLS13, &rustls::version::TLS12])
            .map_err(|_| CONFIG)?;
        // The one-use probe has no public roots or bundled issuer cache.
        #[cfg(all(target_os = "uefi", feature = "https-probe"))]
        let verified = builder.with_root_certificates(roots);
        #[cfg(not(all(target_os = "uefi", feature = "https-probe")))]
        let verified = builder.dangerous().with_custom_certificate_verifier(
            crate::certificates::verifier(roots, provider).map_err(|_| CONFIG)?,
        );
        let mut cfg = verified.with_no_client_auth();
        cfg.alpn_protocols = alpn.to_vec();
        cfg.resumption = rustls::client::Resumption::disabled();
        Ok(Arc::new(cfg))
    }

    fn checked(clock: Option<fn() -> Option<u64>>) -> Result<Clock, &'static str> {
        let now = Clock(clock.ok_or(NO_CLOCK)?);
        now.current_time().ok_or(NO_CLOCK)?;
        getrandom::getrandom(&mut [0u8; 1]).map_err(|_| NO_RANDOM)?;
        Ok(now)
    }

    pub(super) fn client(
        &mut self,
        host: &str,
        clock: Option<fn() -> Option<u64>>,
    ) -> Result<Client, &'static str> {
        // Always check the authority, including on a warm policy.
        #[cfg(all(target_os = "uefi", feature = "https-probe"))]
        if !matches!(host, "10.0.2.101" | "host.orbita.test") {
            return Err("Изолированный тест HTTPS");
        }
        let now = Self::checked(clock)?;
        let cfg = match &self.config {
            Some(cfg) => Arc::clone(cfg),
            None => {
                let config = Self::build(now, Self::roots()?, &[b"http/1.1".to_vec()])?;
                self.config = Some(Arc::clone(&config));
                config
            }
        };
        Client::open(host, cfg)
    }
}

impl Client {
    #[cfg(all(test, not(target_os = "uefi")))]
    fn start(
        host: &str,
        clock: Option<fn() -> Option<u64>>,
    ) -> Result<Self, &'static str> {
        Policy::default().client(host, clock)
    }

    #[cfg(all(test, not(target_os = "uefi")))]
    fn connect(
        host: &str,
        clock: Option<fn() -> Option<u64>>,
        roots: RootCertStore,
    ) -> Result<Self, &'static str> {
        let now = Policy::checked(clock)?;
        Self::open(host, Policy::build(now, roots, &[b"http/1.1".to_vec()])?)
    }

    fn open(host: &str, cfg: Arc<ClientConfig>) -> Result<Self, &'static str> {
        let name = ServerName::try_from(host)
            .map_err(|_| "Недопустимое имя сервера HTTPS")?
            .to_owned();
        let engine = UnbufferedClientConnection::new(cfg, name).map_err(message)?;
        Ok(Self {
            engine,
            incoming: Vec::new(),
            outgoing: Vec::new(),
            sent: 0,
            ready: false,
            requested: false,
        })
    }

    pub(super) fn receive(&mut self, bytes: &[u8]) -> Result<(), &'static str> {
        if bytes.len() > BUFFER.saturating_sub(self.incoming.len()) {
            return Err(TOO_LARGE);
        }
        self.incoming.extend_from_slice(bytes);
        Ok(())
    }

    pub(super) fn pending(&self) -> &[u8] {
        &self.outgoing[self.sent..]
    }

    pub(super) fn sent(&mut self, n: usize) {
        self.sent += n;
        if self.sent == self.outgoing.len() {
            self.ready = false;
            self.outgoing.clear();
            self.sent = 0;
        }
    }

    /// Offer a bounded prefix of the current TLS flight. The socket
    /// accounts for congestion, peer window and queued bytes after each
    /// segment. Never mark unsent ciphertext as accepted by TCP.
    pub(super) fn queue(&mut self, net: &mut super::NetworkStack, socket: usize) -> usize {
        const SEGMENTS_PER_POLL: usize = 8;
        let bytes = self.pending();
        let mut queued = 0;
        for _ in 0..SEGMENTS_PER_POLL {
            let n = (bytes.len() - queued)
                .min(crate::tcp_flow::MSS)
                .min(net.tcp_send_space(socket));
            if n == 0 || !net.tcp_send(socket, &bytes[queued..queued + n]) {
                break;
            }
            queued += n;
            if queued == bytes.len() {
                break;
            }
        }
        if queued != 0 {
            self.sent(queued);
        }
        queued
    }

    /// Only at a complete HTTP boundary and with neither ciphertext nor
    /// an outbound flight pending. The same verified Rustls session stays
    /// attached to its original TCP socket until the next request.
    pub(super) fn restart(&mut self) -> bool {
        if !self.requested || self.ready || !self.incoming.is_empty() || !self.outgoing.is_empty() {
            return false;
        }
        self.requested = false;
        true
    }

    pub(super) fn input_empty(&self) -> bool {
        self.incoming.is_empty()
    }

    /// At most eight transitions per invocation. A partially transmitted
    /// flight blocks further processing until the socket has accepted it.
    pub(super) fn advance(
        &mut self,
        request: &[u8],
        decoder: &mut Decoder,
    ) -> Result<Step, &'static str> {
        let mut write = (!self.requested).then_some(request);
        self.exchange(&mut write, false, |bytes, eof| decoder.feed(bytes, eof))
    }

    // A write can be consumed only in authenticated WriteTraffic. A
    // partial TCP send leaves the encrypted flight pending. Empty data
    // explicitly requests close_notify, never a zero-byte application record.
    fn exchange(
        &mut self,
        write: &mut Option<&[u8]>,
        allow_greeting: bool,
        mut accept: impl FnMut(&[u8], bool) -> Result<bool, &'static str>,
    ) -> Result<Step, &'static str> {
        if self.ready {
            return Ok(Step::Send);
        }
        for _ in 0..8 {
            let status = self.engine.process_tls_records(&mut self.incoming);
            let mut discard = status.discard;
            let mut step = None;
            match status.state.map_err(message)? {
                ConnectionState::EncodeTlsData(mut record) => {
                    let at = self.outgoing.len();
                    if at > BUFFER - FLIGHT {
                        return Err(TOO_LARGE);
                    }
                    self.outgoing.resize(at + FLIGHT, 0);
                    let n = record
                        .encode(&mut self.outgoing[at..])
                        .map_err(|_| TOO_LARGE)?;
                    self.outgoing.truncate(at + n);
                }
                ConnectionState::TransmitTlsData(tx) => {
                    // Transmit before acknowledging, including ClientFinished.
                    if self.outgoing.is_empty() {
                        tx.done();
                    } else {
                        self.ready = true;
                        step = Some(Step::Send);
                    }
                }
                ConnectionState::BlockedHandshake => step = Some(Step::Receive),
                ConnectionState::WriteTraffic(mut tx) => {
                    if let Some(request) = write.take() {
                        self.outgoing.resize(FLIGHT, 0);
                        let n = if request.is_empty() {
                            tx.queue_close_notify(&mut self.outgoing)
                        } else {
                            tx.encrypt(request, &mut self.outgoing)
                        }.map_err(|_| TOO_LARGE)?;
                        self.outgoing.truncate(n);
                        self.requested = true;
                        self.ready = true;
                        step = Some(Step::Send);
                    } else {
                        step = Some(Step::Receive);
                    }
                }
                ConnectionState::ReadTraffic(mut rx) => {
                    if !self.requested && !allow_greeting {
                        return Err(BAD_RECORD);
                    }
                    while let Some(result) = rx.next_record() {
                        let record = result.map_err(message)?;
                        discard += record.discard;
                        if accept(record.payload, false)? {
                            // Consume all bytes of the authenticated record
                            // before considering this connection reusable.
                            step = Some(Step::Complete);
                        }
                    }
                }
                ConnectionState::PeerClosed | ConnectionState::Closed => {
                    // Only authenticated close_notify can delimit a response
                    // that lacks Content-Length or chunked framing.
                    if (self.requested || allow_greeting) && accept(&[], true)? {
                        return Ok(Step::Complete);
                    }
                    return Err("Сервер завершил сеанс TLS до получения ответа");
                }
                _ => return Err(BAD_RECORD),
            }
            if discard > self.incoming.len() {
                return Err(BAD_RECORD);
            }
            if discard > 0 {
                self.incoming.drain(..discard);
            }
            if let Some(action) = step {
                return Ok(action);
            }
        }
        Ok(Step::Yield)
    }
}

#[cfg(all(test, not(target_os = "uefi")))]
mod tests {
    extern crate std;
    use super::*;
    use rustls::{ServerConfig, ServerConnection, pki_types::PrivatePkcs8KeyDer};
    use std::io::{Read, Write};

    const REQUEST: &[u8] = b"GET /notes HTTP/1.1\r\nHost: notes.example\r\n\r\n";
    pub(super) fn clock() -> Option<u64> {
        Some(1_800_000_000)
    }

    fn server() -> (ServerConnection, RootCertStore) {
        server_for("notes.example")
    }

    pub(super) fn server_for(host: &str) -> (ServerConnection, RootCertStore) {
        server_version(host, &rustls::version::TLS13)
    }

    fn server_version(host: &str, version: &'static rustls::SupportedProtocolVersion)
        -> (ServerConnection, RootCertStore) {
        let pair = rcgen::generate_simple_self_signed(alloc::vec![host.into()]).unwrap();
        let key = PrivatePkcs8KeyDer::from(pair.signing_key.serialize_der());
        let mut roots = RootCertStore::empty();
        roots.add(pair.cert.der().clone()).unwrap();
        // ring is independent of the no_std client and used only for
        // this in-process test peer with an ephemeral ECDSA certificate.
        #[expect(
            deprecated,
            reason = "TLS 1.3 interoperability with a pre-quantum test server"
        )]
        let server = rustls::crypto::ring::default_provider();
        let config = ServerConfig::builder_with_provider(Arc::new(server))
            .with_protocol_versions(&[version])
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(alloc::vec![pair.cert.der().clone()], key.into())
            .unwrap();
        (ServerConnection::new(Arc::new(config)).unwrap(), roots)
    }

    fn exchange(client:Client,peer:ServerConnection,reply:&[u8])->Result<Vec<u8>,&'static str>{
        exchange_request(client,peer,reply,REQUEST)
    }

    fn exchange_request(
        client: Client,
        peer: ServerConnection,
        reply: &[u8],
        request: &[u8],
    ) -> Result<Vec<u8>, &'static str> {
        exchange_scoped(client, peer, reply, request, "notes.example", None)
    }

    fn exchange_scoped(
        client: Client,
        peer: ServerConnection,
        reply: &[u8],
        request: &[u8],
        server_name: &str,
        origin: Option<orbita_web::CorsOrigin>,
    ) -> Result<Vec<u8>, &'static str> {
        let mut decoder = Decoder::with_origin(origin);
        exchange_decoded(client, peer, reply, request, server_name, &mut decoder)?;
        Ok(decoder.body)
    }

    fn exchange_decoded(
        mut client: Client,
        mut peer: ServerConnection,
        reply: &[u8],
        request: &[u8],
        server_name: &str,
        decoder: &mut Decoder,
    ) -> Result<(), &'static str> {
        let mut wire = Vec::new();
        let mut got = Vec::new();
        let mut replied = false;
        for _ in 0..16_384 {
            match client.advance(request, decoder)? {
                Step::Send => {
                    let bytes = client.pending();
                    assert!(!bytes.windows(request.len()).any(|data| data == request));
                    let n = bytes.len().min(17);
                    assert!(n > 0);
                    let written = peer.read_tls(&mut &bytes[..n]).unwrap();
                    client.sent(written);
                    let ready = peer.process_new_packets().unwrap();
                    if ready.plaintext_bytes_to_read() > 0 {
                        let mut data = [0u8; 128];
                        let mut left=ready.plaintext_bytes_to_read();
                        while left>0{
                            let n=peer.reader().read(&mut data).unwrap();
                            assert!(n>0);
                            got.extend_from_slice(&data[..n]);
                            left-=n;
                        }
                    }
                    if got == request && !replied {
                        assert_eq!(peer.server_name(), Some(server_name));
                        peer.writer().write_all(reply).unwrap();
                        peer.send_close_notify();
                        replied = true;
                    }
                }
                Step::Receive => {
                    while peer.wants_write() {
                        peer.write_tls(&mut wire).unwrap();
                    }
                    assert!(!wire.is_empty(), "stalled TLS stream");
                    client.receive(&wire[..1])?;
                    wire.remove(0);
                }
                Step::Complete => {
                    assert!(replied);
                    assert_eq!(got, request);
                    return Ok(());
                }
                Step::Yield => {}
            }
        }
        panic!("handshake did not complete")
    }

    // Return the number of fetch polls, polls with client data, largest
    // per-poll batch and total ciphertext received by the local peer.
    fn native_transfer(post: bool, window: usize) -> (usize, usize, usize, usize) {
        transfer_profile(post, window, false, false)
    }

    fn transfer_profile(post: bool, window: usize, hsts: bool, measure: bool) -> (usize, usize, usize, usize) {
        use orbita_web::{BrowserClient, BrowserRequest};
        let mut profile = BrowserClient::default();
        profile.document = 13;
        use super::super::{Endpoint, FetchProgress, NetworkStack};

        let mut net = NetworkStack::new();
        net.set_fetch_clock(clock);
        let listener = net.tcp_listen(8443);
        let url = "https://localhost:8443/download";
        let ticket = if measure {
            net.fetch_measure(url, None).unwrap()
        } else if post {
            let payload = "X".repeat(orbita_web::POST_LIMIT);
            let form = orbita_web::Post::new("text/plain", payload).unwrap();
            net.fetch_post(url, url, None, form).unwrap()
        } else if hsts {
            net.fetch_browser(url, profile, BrowserRequest::Navigate, None)
                .unwrap()
        } else {
            net.fetch_start(url, None).unwrap()
        };
        // Give this test client only the fresh test server's certificate.
        // The request, peer address and socket come from the native fetch API.
        let (mut peer, roots) = server_for("localhost");
        let job = net
            .fetch
            .jobs
            .iter_mut()
            .find(|j| j.ticket == ticket)
            .unwrap();
        assert_eq!(job.url.port(), 8443);
        assert_eq!(job.url.host(), "localhost");
        job.tls = Some(alloc::boxed::Box::new(
            Client::connect(job.url.host(), Some(clock), roots).unwrap(),
        ));

        let expected = job.request.to_vec();
        let Endpoint::Tcp(client) = job.endpoint else {
            panic!("expected local TCP endpoint");
        };
        assert!(net.tcp_set_send_limit(client, window));
        net.tcp_pump();
        let id = net.tcp_accept(listener).expect("TCP on the requested port");
        net.tcp_nodelay(id, true);
        let mut request = Vec::new();
        let mut sent = false;
        let mut batches = 0;
        let mut largest = 0;
        let mut total = 0;
        for poll in 1..=256 {
            if measure {
                net.tcp_tick(poll as u64);
            }
            if let FetchProgress::Complete {
                status,
                body,
                measurement,
                url: final_url,
                ..
            } = net.fetch_poll(ticket).unwrap()
            {
                assert!(sent);
                assert_eq!(status, 200);
                if measure {
                    let sample = measurement.unwrap();
                    assert_eq!(sample.bytes, 4);
                    assert_eq!(sample.elapsed_ms, poll as u64);
                    assert_eq!(body.capacity(), 0);
                } else {
                    assert!(measurement.is_none());
                    assert_eq!(body, b"file");
                }
                assert_eq!(final_url, url);
                assert_eq!(request, expected);
                if hsts {
                    let next = net
                        .fetch_browser(
                            "http://localhost:8443/next",
                            profile,
                            BrowserRequest::Navigate,
                            None,
                        )
                        .unwrap();
                    let next = net.fetch.jobs.iter().find(|j| j.ticket == next).unwrap();
                    assert_eq!(next.url.as_str(), "https://localhost:8443/next");
                    assert!(next.tls.is_some());
                    assert_eq!(next.port, 8443);
                }
                return (poll, batches, largest, total);
            }
            net.tcp_pump();
            let incoming = net.tcp_take_rx(id);
            if !incoming.is_empty() {
                batches += 1;
                largest = largest.max(incoming.len());
                total += incoming.len();
            }
            let mut input = &incoming[..];
            while !input.is_empty() {
                assert!(peer.read_tls(&mut input).unwrap() > 0);
                let state = peer.process_new_packets().unwrap();
                let n = state.plaintext_bytes_to_read();
                if n > 0 {
                    let pos = request.len();
                    request.resize(pos + n, 0);
                    peer.reader().read_exact(&mut request[pos..]).unwrap();
                }
            }
            assert!(expected.starts_with(&request));
            if !sent && request == expected {
                if post {
                    assert!(
                        request.starts_with(b"POST /download HTTP/1.1\r\nHost: localhost:8443\r\n")
                    );
                    assert!(request.ends_with(&[b'X'; orbita_web::POST_LIMIT]));
                } else {
                    assert!(
                        request.starts_with(b"GET /download HTTP/1.1\r\nHost: localhost:8443\r\n")
                    );
                }
                assert_eq!(peer.server_name(), Some("localhost"));
                let response: &[u8] = if hsts {
                    b"HTTP/1.1 200 OK\r\nStrict-Transport-Security: max-age=600\r\nContent-Length: 4\r\n\r\nfile"
                } else {
                    b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nfile"
                };
                peer.writer().write_all(response).unwrap();
                peer.send_close_notify();
                sent = true;
            }
            while peer.wants_write() {
                let mut wire = Vec::new();
                peer.write_tls(&mut wire).unwrap();
                for part in wire.chunks(512) {
                    assert!(net.tcp_send(id, part));
                    net.tcp_pump();
                }
            }
            net.tcp_pump();
        }
        panic!("native HTTPS exchange did not finish")
    }

    #[test]
    fn native_https_measures_plain_payload_without_tls_or_http_headers() {
        transfer_profile(false, 65535, false, true);
    }

    #[test]
    fn verified_tls_response_activates_hsts_before_the_next_socket() {
        transfer_profile(false, 65535, true, false);
    }

    #[test]
    fn native_https_keeps_nondefault_port_in_tcp_and_host_but_not_in_sni() {
        native_transfer(false, 65535);
    }

    #[test]
    fn cached_policy_is_not_a_shared_session_and_rechecks_time() {
        let mut net = super::super::NetworkStack::new();
        net.set_fetch_clock(clock);
        let mut same = None;
        for host in ["example.com", "other.example", "example.com"] {
            let mut stream = net.fetch.https.client(host, net.fetch.clock).unwrap();
            let config = net.fetch.https.config.as_ref().unwrap();
            if let Some(old) = &same {
                assert!(Arc::ptr_eq(old, config));
            }
            same = Some(Arc::clone(config));
            assert!(stream.pending().is_empty());
            assert!(!stream.requested);
            assert!(matches!(stream.advance(REQUEST, &mut Decoder::default()), Ok(Step::Send)));
            assert_ne!(stream.pending().len(), 0);
        }
        assert_eq!(net.fetch.https.client("example.com", Some(|| None)).unwrap_err(), NO_CLOCK);
        net.set_fetch_clock(|| None);
        assert!(net.fetch.https.config.is_none());
        assert_eq!(net.fetch_start("https://example.com/", None).unwrap_err(), NO_CLOCK);
    }

    #[test]
    fn native_tls_poll_cost() {
        let (polls, batches, largest, total) = native_transfer(true, 65535);
        std::println!(
            "post={} polls={polls} batches={batches} largest={largest} ciphertext={total}",
            orbita_web::POST_LIMIT
        );
        assert!(largest > 4 * crate::tcp_flow::MSS && largest <= 8 * crate::tcp_flow::MSS);
        assert!(batches < 10);
        assert!(polls < 14);
    }

    #[test]
    fn partial_tcp_window_stops_a_tls_batch_without_losing_plaintext() {
        for limit in [177, 2 * crate::tcp_flow::MSS + 41] {
            let (_, _, largest, total) = native_transfer(true, limit);
            assert_eq!(largest, limit);
            assert!(total > orbita_web::POST_LIMIT);
        }
    }

    #[test]
    fn three_ordinary_gets_share_a_single_authenticated_tls_session() {
        let (mut peer, roots) = server();
        let mut client = Client::connect("notes.example", Some(clock), roots).unwrap();
        for number in 0..3 {
            let path = alloc::format!("/notes/{number}");
            let request = alloc::format!(
                "GET {path} HTTP/1.1\r\nHost: notes.example\r\nConnection: keep-alive\r\n\r\n"
            );
            let body = alloc::format!("notes {number}");
            let response = alloc::format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let mut decoder = Decoder::default();
            let mut plaintext = Vec::new();
            let mut complete = false;
            let mut responded = false;
            for _ in 0..1024 {
                match client.advance(request.as_bytes(), &mut decoder).unwrap() {
                    Step::Send => {
                        let src = client.pending();
                        assert!(!src.windows(request.len()).any(|w| w == request.as_bytes()));
                        let n = peer.read_tls(&mut &src[..src.len().min(43)]).unwrap();
                        assert!(n > 0);
                        client.sent(n);
                        let pending = peer
                            .process_new_packets()
                            .unwrap()
                            .plaintext_bytes_to_read();
                        if pending > 0 {
                            let at = plaintext.len();
                            plaintext.resize(at + pending, 0);
                            peer.reader().read_exact(&mut plaintext[at..]).unwrap();
                        }
                        if !responded && plaintext == request.as_bytes() {
                            assert_eq!(peer.server_name(), Some("notes.example"));
                            peer.writer().write_all(response.as_bytes()).unwrap();
                            responded = true;
                        }
                    }
                    Step::Receive => {
                        let mut wire = Vec::new();
                        while peer.wants_write() {
                            peer.write_tls(&mut wire).unwrap();
                        }
                        assert!(!wire.is_empty());
                        client.receive(&wire).unwrap();
                    }
                    Step::Yield => {}
                    Step::Complete => {
                        assert_eq!(decoder.body, body.as_bytes());
                        assert!(decoder.reusable);
                        assert!(client.input_empty());
                        assert!(client.restart());
                        complete = true;
                        break;
                    }
                }
            }
            assert!(complete);
        }
    }

    #[test]
    fn cors_authenticated_tls_delivery_requires_explicit_access_on_every_response() {
        use orbita_web::{Address, CorsOrigin};
        let owner = Address::parse("https://read.example.org/view?name=local").unwrap();
        let resource = Address::parse("https://static.example.net/site.css").unwrap();
        let origin = CorsOrigin::between(&owner, &resource).unwrap();
        let wire = super::super::request::Wire::anonymous(&resource, &origin);
        for (header, allowed) in [
            ("Access-Control-Allow-Origin: https://read.example.org\r\n", true),
            ("Access-Control-Allow-Origin: *\r\n", true),
            ("Access-Control-Allow-Origin: https://else.example.org\r\n", false),
            ("", false),
        ] {
            let (peer, roots) = server_for(resource.host());
            let client = Client::connect(resource.host(), Some(clock), roots).unwrap();
            let response = alloc::format!(
                "HTTP/1.1 200 OK\r\n{header}Content-Type: text/css\r\nContent-Length: 3\r\n\r\ncss"
            );
            let result = exchange_scoped(
                client, peer, response.as_bytes(), &wire, resource.host(), Some(origin.clone()),
            );
            if allowed {
                assert_eq!(result.unwrap(), b"css");
            } else {
                let expected = if header.is_empty() {
                    orbita_web::network::CORS_MISSING
                } else {
                    orbita_web::network::CORS_MISMATCH
                };
                assert_eq!(result.unwrap_err(), expected);
            }
        }
    }

    mod fetch_headers;

    #[test]
    fn post_maximal_utf8_body_and_long_target_fit_verified_tls_flight(){
        let (peer,roots)=server();
        let client=Client::connect("notes.example",Some(clock),roots).unwrap();
        let url=orbita_web::Address::parse(&alloc::format!("https://notes.example/{}","p".repeat(2000))).unwrap();
        let body=orbita_web::Post::new("text/plain","Я".repeat(orbita_web::POST_LIMIT/2)).unwrap();
        let wire=super::super::request::Wire::new(&url,Some(body));
        let result=exchange_request(client,peer,b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",&wire).unwrap();
        assert_eq!(result,b"ok");
    }

    #[test]
    fn verified_http_works_with_tls12_only_and_rejects_wrong_host() {
        let reply = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi";
        let (peer, roots) = server_version("notes.example", &rustls::version::TLS12);
        let client = Client::connect("notes.example", Some(clock), roots).unwrap();
        assert_eq!(exchange(client, peer, reply).unwrap(), b"hi");
        let (peer, roots) = server_version("notes.example", &rustls::version::TLS12);
        let client = Client::connect("other.example", Some(clock), roots).unwrap();
        assert!(exchange(client, peer, b"").unwrap_err().contains("Имя сервера"));
    }

    #[test]
    fn verified_one_byte_fragments_support_chunking_and_authenticated_end() {
        for reply in [
            &b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nhi\r\n0\r\n\r\n"[..],
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi",
            b"HTTP/1.1 200 OK\r\n\r\nhi",
        ] {
            let (peer, roots) = server();
            let client = Client::connect("notes.example", Some(clock), roots).unwrap();
            assert_eq!(exchange(client, peer, reply).unwrap(), b"hi");
        }
    }

    #[test]
    fn reject_untrusted_wrong_name_expired_and_invalid_clock_before_get() {
        let (peer, roots) = server();
        let client = Client::connect("wrong.example", Some(clock), roots).unwrap();
        assert!(
            exchange(client, peer, b"")
                .unwrap_err()
                .contains("Имя сервера")
        );
        let (peer, _) = server();
        let client = Client::start("notes.example", Some(clock)).unwrap();
        assert!(
            exchange(client, peer, b"")
                .unwrap_err()
                .contains("издатель")
        );
        let (peer, roots) = server();
        let client =
            Client::connect("notes.example", Some(|| Some(100_000_000_000)), roots).unwrap();
        assert!(exchange(client, peer, b"").unwrap_err().contains("Истёк"));
        assert_eq!(
            Client::start("notes.example", Some(|| None)).unwrap_err(),
            NO_CLOCK
        );
    }

    #[test]
    fn no_plain_http_fallback_and_queue_budget() {
        let mut client = Client::start("notes.example", Some(clock)).unwrap();
        let mut decoder = Decoder::default();
        assert!(matches!(
            client.advance(REQUEST, &mut decoder).unwrap(),
            Step::Send
        ));
        client.sent(client.pending().len());
        client
            .receive(b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\nx")
            .unwrap();
        assert!(client.advance(REQUEST, &mut decoder).is_err());
        assert!(decoder.body.is_empty());
        assert_eq!(client.receive(&alloc::vec![0;BUFFER+1]), Err(TOO_LARGE));
    }
}
