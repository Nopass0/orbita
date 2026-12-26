//! Nonblocking TLS 1.2 and 1.3 for native binary protocols, with an optional VLESS
//! CONNECT preface. TCP never receives a byte of the unencrypted request.
#[cfg(not(all(target_os = "uefi", feature = "https-egress-probe")))]
use super::Policy;
use super::{BUFFER, Client, FLIGHT, Step, TOO_LARGE};
use crate::{
    NetworkStack,
    tcp_state::TcpState,
    vpn::links::{Protocol, Proxy},
};
use alloc::{boxed::Box, vec::Vec};
use core::fmt;
use zeroize::{Zeroize, Zeroizing};

const CHUNK: usize = 16 * 1024;
const EOF: &str = "Соединение TCP прервано до завершения TLS";
const INVALID: &str = "Некорректный ответ VLESS";
const ENDPOINT: &str = "Недопустимый адрес назначения VLESS";
const UNSUPPORTED: &str = "Профиль не поддерживает TCP с TLS";

/// A bidirectional TLS 1.2 / 1.3 byte stream over one native TCP socket.
///
/// Call `poll` from the network loop. The caller owns the connected TCP
/// handle, its timer and cancellation. Short reads and writes are normal.
/// Only Rustls authenticates the peer and encodes application data.
pub struct TlsStream {
    client: Box<Client>,
    tx: Zeroizing<Vec<u8>>,
    rx: Zeroizing<Vec<u8>>,
    cursor: usize,
    // VLESS version and the length of response addons. Only plain TCP
    // streams (no extension negotiated) are accepted.
    response_left: u8,
    closing: bool,
    sent_close: bool,
    received_close: bool,
    failure: Option<&'static str>,
}

impl fmt::Debug for TlsStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TlsStream")
            .field("error", &self.failure)
            .field("eof", &self.eof())
            .finish_non_exhaustive()
    }
}

impl TlsStream {
    /// Start a generic TLS connection. The provided name is verified against
    /// WebPKI using the system's UTC time. No early data or user roots.
    pub fn new(host: &str, clock: fn() -> Option<u64>) -> Result<Self, &'static str> {
        Self::create(host, Some(clock), &[], None)
    }

    /// Use the configured VLESS endpoint's certificate name. Connect the TCP
    /// handle to the provider, not to `host`. The destination is sent only
    /// inside TLS after full certificate and handshake validation.
    pub fn vless(
        profile: &Proxy,
        host: &str,
        port: u16,
        clock: fn() -> Option<u64>,
    ) -> Result<Self, &'static str> {
        if profile.description().protocol != Protocol::VlessTls {
            return Err(UNSUPPORTED);
        }
        let preface = profile.tcp_request(host, port).map_err(|_| ENDPOINT)?;
        Self::create(
            &profile.description().certificate,
            Some(clock),
            profile.protocols(),
            Some(preface),
        )
    }

    fn create(
        host: &str,
        clock: Option<fn() -> Option<u64>>,
        alpn: &[Vec<u8>],
        preface: Option<Zeroizing<Vec<u8>>>,
    ) -> Result<Self, &'static str> {
        #[cfg(all(target_os = "uefi", feature = "https-probe"))]
        if !matches!(host, "10.0.2.101" | "host.orbita.test") {
            return Err("Изолированный тест HTTPS");
        }
        #[cfg(all(target_os = "uefi", feature = "https-egress-probe"))]
        {
            let _ = (host, clock, alpn, preface);
            Err("Для TCP с TLS нужен обычный образ")
        }
        #[cfg(not(all(target_os = "uefi", feature = "https-egress-probe")))]
        {
            let now = Policy::checked(clock)?;
            let cfg = Policy::build(now, Policy::roots()?, alpn)?;
            let client = Client::open(host, cfg)?;
            Ok(Self::new_client(client, preface))
        }
    }

    // An authenticated WSS upgrade uses the same ALPN, trust, clocks and
    // constrained diagnostic profiles as an ordinary HTTP/1.1 connection.
    pub(in crate::stack::fetch) fn from_http(client: Client) -> Self {
        Self::new_client(client, None)
    }

    fn new_client(client: Client, preface: Option<Zeroizing<Vec<u8>>>) -> Self {
        let mut tx = Zeroizing::new(Vec::with_capacity(CHUNK));
        let response_left = if let Some(bytes) = preface {
            tx.extend_from_slice(&bytes);
            2
        } else {
            0
        };
        Self {
            client: Box::new(client),
            tx,
            rx: Zeroizing::new(Vec::new()),
            cursor: 0,
            response_left,
            closing: false,
            sent_close: false,
            received_close: false,
            failure: None,
        }
    }

    /// Queue application bytes, returning exactly the accepted prefix.
    /// On backpressure the caller retries the rest after advancing TCP.
    pub fn write(&mut self, input: &[u8]) -> usize {
        let n = input.len().min(self.write_space());
        self.tx.extend_from_slice(&input[..n]);
        n
    }

    /// Available queue capacity for the next call to `write`.
    pub fn write_space(&self) -> usize {
        if self.failure.is_some() || self.closing || self.received_close {
            return 0;
        }
        CHUNK.saturating_sub(self.tx.len())
    }

    /// Read verified application bytes. No protocol preface is returned.
    pub fn read(&mut self, output: &mut [u8]) -> usize {
        let n = self.available().min(output.len());
        let end = self.cursor + n;
        output[..n].copy_from_slice(&self.rx[self.cursor..end]);
        self.rx[self.cursor..end].zeroize();
        self.cursor = end;
        if self.cursor == self.rx.len() {
            self.rx.clear();
            self.cursor = 0;
        }
        n
    }

    /// Number of readable plaintext bytes.
    pub fn available(&self) -> usize {
        self.rx.len() - self.cursor
    }

    /// True only after an authenticated TLS close and all data has been read.
    pub fn eof(&self) -> bool {
        self.received_close && self.available() == 0
    }

    /// Request an authenticated end of writes after the buffered data.
    pub fn finish(&mut self) {
        self.closing = true;
    }

    /// True once TCP has accepted this side's close_notify.
    pub fn finished(&self) -> bool {
        self.sent_close && self.client.pending().is_empty() && self.failure.is_none()
    }

    fn advance(&mut self) -> Result<Step, &'static str> {
        let close = self.closing && !self.sent_close && self.tx.is_empty();
        let mut write = if !self.tx.is_empty() {
            Some(self.tx.as_slice())
        } else if close {
            Some(&[][..])
        } else {
            None
        };
        let pending = write.is_some();
        let need = &mut self.response_left;
        let buffer = &mut self.rx;
        let allow_greeting = *need == 0;
        let step = self
            .client
            .exchange(&mut write, allow_greeting, |mut bytes, eof| {
                while *need != 0 && !bytes.is_empty() {
                    if bytes[0] != 0 {
                        return Err(INVALID);
                    }
                    *need -= 1;
                    bytes = &bytes[1..];
                }
                if eof && *need != 0 {
                    return Err(INVALID);
                }
                if bytes.len() > BUFFER.saturating_sub(buffer.len()) {
                    return Err(TOO_LARGE);
                }
                buffer.extend_from_slice(bytes);
                Ok(eof)
            })?;
        if pending && write.is_none() {
            if close {
                self.sent_close = true;
            }
            self.tx.zeroize();
        }
        if matches!(step, Step::Complete) {
            self.received_close = true;
        }
        Ok(step)
    }

    /// Drive at most one bounded TCP read and one write batch. Returns
    /// `true` for progress, `false` if waiting for the application or TCP.
    /// Errors are terminal, stop the underlying socket and never downgrade.
    pub fn poll(&mut self, net: &mut NetworkStack, id: usize) -> Result<bool, &'static str> {
        if let Some(message) = self.failure {
            return Err(message);
        }
        if self.received_close {
            return Ok(false);
        }
        let result = self.drive(net, id);
        if let Err(message) = result {
            self.failure = Some(message);
            self.tx.zeroize();
            self.rx.zeroize();
            self.cursor = 0;
            net.tcp_abort(id);
        }
        result
    }

    fn drive(&mut self, net: &mut NetworkStack, id: usize) -> Result<bool, &'static str> {
        match net.tcp_state(id) {
            TcpState::SynSent | TcpState::SynReceived => return Ok(false),
            TcpState::Established | TcpState::CloseWait => (),
            _ => return Err(EOF),
        }
        // An unread batch is retained in place. Never drain a second batch
        // into an unbounded plaintext queue when the receiver is paused.
        if self.available() > 0 {
            return Ok(false);
        }
        let mut step = self.advance()?;
        let mut progress = self.available() != 0;
        if matches!(step, Step::Receive) && !progress {
            let mut receive = Ok(());
            let bytes = net.consume_tcp(id, FLIGHT, |batch| receive = self.client.receive(batch));
            receive?;
            if bytes > 0 {
                progress = true;
                step = self.advance()?;
            } else if net.tcp_eof(id) == Some(true) {
                return Err(EOF);
            }
        }
        match step {
            Step::Send => Ok(self.client.queue(net, id) > 0 || progress),
            Step::Yield | Step::Complete => Ok(true),
            Step::Receive => Ok(progress),
        }
    }
}

#[cfg(all(test, not(target_os = "uefi")))]
mod tests;
