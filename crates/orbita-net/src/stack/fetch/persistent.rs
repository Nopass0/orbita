//! Sequential HTTP/1.1 on an established connection. The native renderer
//! supplies a fresh group per document, so a different tab or user cannot
//! inherit a socket. Neither response bodies nor URL paths enter this pool.
//! A connection has at most one request in flight, including during a retry.

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
use super::secure;
use super::{
    Address, Endpoint, FetchDns, IDLE_MS, Job, NetworkStack, Profile, Scope, TcpState, parse,
};

const KEEP_MS: u64 = 5_000;
const CONNECTIONS: usize = 4;
const MAX_REQUESTS: u8 = 16;

// Preserve the original active limit, including idle keep-alive, DNS and
// WebSocket owners. Reserve a bounded tail for short, single-use transfers
// whose final data was acknowledged but whose TCP tuple must remain live.
const LIVE_TCP: usize = 32;
const TCP_SLOTS: usize = LIVE_TCP + 128;

#[derive(Debug)]
pub(super) struct Idle {
    pub(super) id: usize,
    profile: Profile,
    origin: Address,
    expires: u64,
    pub(super) count: u8,
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    pub(super) tls: Option<alloc::boxed::Box<secure::Client>>,
}

impl NetworkStack {
    /// Load a stylesheet, font, script, picture or media asset. The document
    /// identity is allocated by the browser, never derived from a web header.
    /// A zero identity falls back to a single-use same-origin request.
    pub fn fetch_asset(
        &mut self,
        url: &str,
        document: &str,
        dns: impl Into<FetchDns>,
        group: u64,
    ) -> Result<u64, &'static str> {
        self.fetch_typed(
            url,
            dns,
            orbita_web::BrowserRequest::Asset(document, group),
            None,
        )
    }

    /// Release the document's idle transports, cached bodies and pending
    /// cache hits. Active network tickets keep their owner and redirect
    /// policy but cannot re-enter the cache or connection pool later.
    pub fn fetch_close_assets(&mut self, group: u64) {
        if group == 0 {
            return;
        }
        self.forget_cached(group);
        self.fetch.addresses.forget(group);
        self.fetch.grants.forget(group);
        self.fetch.hsts.close(group);
        for job in &mut self.fetch.jobs {
            if let Some(identity) = &mut job.request.identity
                && (identity.client.document == group
                    || identity.client.transport_partition == group)
            {
                identity.client.document = 0;
                identity.client.allow_hints = false;
            }
            if job.scope.group() == Some(group) {
                job.scope = Scope::SameOrigin;
                job.reused = 0;
            }
        }
        for index in (0..self.fetch.idle.len()).rev() {
            if self.fetch.idle[index].profile.group == group {
                self.drop_idle(index);
            }
        }
    }

    pub(in crate::stack) fn idle_fetch_deadline(&self) -> Option<u64> {
        self.fetch.idle.iter().map(|conn| conn.expires).min()
    }

    fn clean_stream(&self, id: usize) -> bool {
        self.tcp.get(id).is_some_and(|socket| {
            self.tcp_state(id) == TcpState::Established
                && !socket.read_shutdown
                && socket.rx.is_empty()
                && !socket.flow.closing
                && !socket.flow.reset
                && socket.flow.pending.is_empty()
                && match socket.addresses6 {
                    Some((local, remote)) => {
                        super::resolve::source6(self, remote).ok() == Some(local)
                    }
                    None => {
                        let route = if socket.direct_origin {
                            self.route_physical(socket.remote_ip)
                        } else {
                            self.route(socket.remote_ip)
                        };
                        route.is_some_and(|(iface, _)| iface.up && iface.address == socket.local_ip)
                    }
                }
        })
    }

    fn fetch_owner(&self, id: usize) -> bool {
        // A reset can close a DNS fallback before its next cooperative
        // poll. Keep the slot reserved until the lookup has released it.
        if self.fetch.queries.iter().any(|query| query.owns_stream(id)) {
            return true;
        }
        #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
        if self.fetch.sockets.iter().any(|socket| socket.owns(id)) {
            return true;
        }
        self.fetch.jobs.iter().any(|job| match &job.endpoint {
            Endpoint::Tcp(sock) => *sock == id,
            Endpoint::Dns(lookup) => lookup.owns_stream(id),
            Endpoint::DnsPeer(_) | Endpoint::Decoding(_) => false,
        }) || self.fetch.idle.iter().any(|conn| conn.id == id)
    }

    pub(super) fn fetch_tcp_slot(&mut self) -> Result<Option<usize>, &'static str> {
        // A final ACK can precede the next timer tick. Remove only finished
        // close records before considering a Closed slot for reuse, otherwise
        // its old expiry could abort the new connection.
        if self.fetch.tcp.len() >= LIVE_TCP {
            self.fetch.closing.retain(|(id, _)| {
                !matches!(self.tcp[*id].cb.state, TcpState::Closed | TcpState::TimeWait)
            });
        }
        let mut free = None;
        let mut live = 0;
        for &id in &self.fetch.tcp {
            let socket = &self.tcp[id];
            match socket.cb.state {
                TcpState::Closed if !self.fetch_owner(id)
                    && !self.fetch.closing.iter().any(|(pending, _)| *pending == id) =>
                {
                    free.get_or_insert(id);
                }
                // Only a released endpoint with no reader, queued data or
                // outstanding user can leave the live allowance. Leave its
                // tuple, ACK handling, FIN deadline and TIME_WAIT intact.
                TcpState::FinWait2 | TcpState::TimeWait
                    if socket.read_shutdown && socket.rx.is_empty()
                        && socket.flow.pending.is_empty() && !self.fetch_owner(id) => {}
                _ => live += 1,
            }
        }
        if live >= LIVE_TCP || free.is_none() && self.fetch.tcp.len() >= TCP_SLOTS {
            return Err("Ожидание закрытия соединений HTTP");
        }
        Ok(free)
    }

    pub(super) fn release_fetch_socket(&mut self, id: usize) {
        self.tcp_release(id);
        if !matches!(self.tcp_state(id), TcpState::Closed | TcpState::TimeWait) {
            self.fetch
                .closing
                .push((id, self.tcp_now.saturating_add(IDLE_MS)));
        }
    }

    fn drop_idle(&mut self, index: usize) {
        let old = self.fetch.idle.swap_remove(index);
        self.release_fetch_socket(old.id);
    }

    pub(super) fn reap_idle(&mut self) {
        for index in (0..self.fetch.idle.len()).rev() {
            let conn = &self.fetch.idle[index];
            if self.tcp_now >= conn.expires || !self.clean_stream(conn.id) {
                self.drop_idle(index);
            }
        }
    }

    pub(super) fn take_idle(&mut self, url: &Address, profile: Profile) -> Option<Idle> {
        self.reap_idle();
        if url.secure() && self.fetch.clock.and_then(|read| read()).is_none() {
            return None;
        }
        let index = self
            .fetch
            .idle
            .iter()
            .rposition(|conn| conn.profile == profile && conn.origin.same_origin(url))?;
        Some(self.fetch.idle.swap_remove(index))
    }

    pub(super) fn park(&mut self, id: usize, job: &mut Job) -> bool {
        let Some(group) = job.scope.group() else {
            return false;
        };
        if job.hops != 0
            || job.request.post.is_some()
            || !job.decoder.reusable
            || job.reused + 1 >= MAX_REQUESTS
            || !self.clean_stream(id)
        {
            return false;
        }
        let Some(origin) = job.url.resolve("/") else {
            return false;
        };
        #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
        if job.tls.as_mut().is_some_and(|tls| !tls.restart()) {
            return false;
        }
        if self.fetch.idle.len() >= CONNECTIONS {
            let Some((index, _)) = self
                .fetch
                .idle
                .iter()
                .enumerate()
                .min_by_key(|(_, c)| c.expires)
            else {
                return false;
            };
            self.drop_idle(index);
        }
        self.fetch.idle.push(Idle {
            id,
            profile: Profile {
                group,
                dns: job.dns,
                identity: job.request.identity,
            },
            origin,
            count: job.reused + 1,
            expires: self.tcp_now.saturating_add(KEEP_MS),
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            tls: job.tls.take(),
        });
        true
    }

    // A FIN can race the next GET. Retry once on a completely fresh
    // connection, before observing any response byte. Never replay a
    // POST, partial response, redirect, CORS request or TLS error.
    pub(super) fn renew_idle(&mut self, job: &mut Job, id: usize) -> Result<bool, &'static str> {
        if job.reused == 0
            || job.hops != 0
            || job.request.post.is_some()
            || job.scope.group().is_none()
            || !job.decoder.untouched()
        {
            return Ok(false);
        }
        #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
        if job.tls.as_ref().is_some_and(|tls| !tls.input_empty()) {
            return Ok(false);
        }
        let stale = if job.sent == 0 {
            !self.clean_stream(id)
        } else {
            self.tcp_eof(id) == Some(true)
        };
        if !stale {
            return Ok(false);
        }
        self.tcp_abort(id);
        job.reused = 0;
        job.sent = 0;
        let target = parse(job.url.as_str())?;
        #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
        if job.url.secure() {
            job.tls = Some(alloc::boxed::Box::new(self.fetch.https.client(
                job.url.host(),
                self.fetch.clock,
            )?));
        }
        #[cfg(all(target_os = "uefi", feature = "https-egress-probe"))]
        let proxied = {
            let (stream, tunnel) = super::proxy::Tunnel::begin(self, &target.url)?;
            job.tunnel = Some(tunnel);
            Some(stream)
        };
        #[cfg(not(all(target_os = "uefi", feature = "https-egress-probe")))]
        let proxied = None;
        job.endpoint = if let Some(socket) = proxied {
            socket
        } else if let Some(address) = target.address {
            job.scope.destination(self, address)?;
            self.fetch_connect(address, job.port)?
        } else {
            self.fetch_resolve(job.url.host(), job.dns)?
        };
        let timeout = if matches!(job.endpoint, Endpoint::Dns(_)) {
            super::DNS_MS
        } else {
            IDLE_MS
        };
        job.expires = self.tcp_now.saturating_add(timeout);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::super::FetchProgress;
    use super::*;
    use alloc::{format, string::String, vec::Vec};

    const PAGE: &str = "http://localhost:8080/index";
    const ASSET: &str = "http://localhost:8080/theme.css";
    const FIXED: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nred";
    const CHUNKED:&[u8]=b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: keep-alive\r\n\r\n2\r\nbl\r\n2\r\nue\r\n0\r\nTrace: 2\r\n\r\n";
    fn read_request(
        net: &mut NetworkStack,
        ticket: u64,
        peer: usize,
        path: &str,
        persistent: bool,
    ) {
        assert!(matches!(
            net.fetch_poll(ticket),
            Ok(FetchProgress::Receiving { .. })
        ));
        net.tcp_pump();
        let request = String::from_utf8(net.tcp_take_rx(peer)).unwrap();
        assert!(
            request.starts_with(&format!("GET {path} HTTP/1.1\r\nHost: localhost:8080\r\n")),
            "{request}"
        );
        let end = if persistent { "keep-alive" } else { "close" };
        assert!(
            request.ends_with(&format!("Connection: {end}\r\n\r\n")),
            "{request}"
        );
    }
    fn accept(net: &mut NetworkStack, listener: usize, ticket: u64, persistent: bool) -> usize {
        net.tcp_pump();
        let peer = net.tcp_accept(listener).unwrap();
        read_request(net, ticket, peer, "/theme.css", persistent);
        peer
    }
    fn respond(net: &mut NetworkStack, peer: usize, ticket: u64, response: &[u8]) -> Vec<u8> {
        assert!(net.tcp_send(peer, response));
        net.tcp_pump();
        let result = net.fetch_poll(ticket).unwrap();
        let FetchProgress::Complete { status, body, .. } = result else {
            panic!("incomplete response")
        };
        assert_eq!(status, 200);
        assert!(net.fetch_poll(ticket).is_err());
        net.tcp_pump();
        body
    }
    fn first(net: &mut NetworkStack, listener: usize, group: u64) -> usize {
        let id = net.fetch_asset(ASSET, PAGE, None, group).unwrap();
        let peer = accept(net, listener, id, true);
        assert_eq!(respond(net, peer, id, FIXED), b"red");
        assert!(
            net.fetch
                .idle
                .iter()
                .any(|item| item.profile.group == group)
        );
        peer
    }
    #[test]
    fn sixteen_sequential_assets_use_one_socket_and_new_response_framing_each_time() {
        let mut net = NetworkStack::new();
        let listener = net.tcp_listen(8080);
        let peer = first(&mut net, listener, 1);
        for i in 1..MAX_REQUESTS {
            let path = format!("/images/{i}.svg");
            let url = format!("http://localhost:8080{path}");
            let ticket = net.fetch_asset(&url, PAGE, None, 1).unwrap();
            assert!(net.fetch.idle.is_empty());
            net.tcp_pump();
            assert_eq!(net.tcp_accept(listener), None);
            read_request(&mut net, ticket, peer, &path, true);
            if i % 2 == 1 {
                assert_eq!(respond(&mut net, peer, ticket, CHUNKED), b"blue");
            } else {
                assert_eq!(respond(&mut net, peer, ticket, FIXED), b"red");
            }
        }
        assert_eq!(net.fetch.tcp.len(), 1);
        assert!(net.fetch.idle.is_empty());
        assert!(net.tcp_eof(peer).unwrap());
    }
    #[test]
    fn same_origin_and_native_owner_are_both_required_even_for_identical_urls() {
        let mut net = NetworkStack::new();
        let listener = net.tcp_listen(8080);
        let a = first(&mut net, listener, 11);
        let b = first(&mut net, listener, 12);
        assert_ne!(a, b);
        assert_eq!(net.fetch.idle.len(), 2);
        for other in [
            "http://127.0.0.1:8080/k",
            "http://localhost:8081/k",
            "https://localhost:8080/k",
        ] {
            assert!(net.fetch_asset(other, PAGE, None, 11).is_err());
        }
        for ticket in [
            net.fetch_resource(ASSET, PAGE, None).unwrap(),
            net.fetch_start(ASSET, None).unwrap(),
            net.fetch_asset(ASSET, PAGE, None, 0).unwrap(),
        ] {
            let peer = accept(&mut net, listener, ticket, false);
            assert_ne!(peer, a);
            assert_ne!(peer, b);
            assert_eq!(respond(&mut net, peer, ticket, FIXED), b"red");
        }
        assert_eq!(net.fetch.idle.len(), 2);
        net.fetch_close_assets(11);
        net.tcp_pump();
        assert!(net.tcp_eof(a).unwrap());
        assert!(!net.tcp_eof(b).unwrap());
        let expiry = net.idle_fetch_deadline().unwrap();
        assert_eq!(expiry, KEEP_MS);
        assert!(net.network_deadline().is_some_and(|time| time <= expiry));
        net.tcp_tick(expiry);
        assert!(net.fetch.idle.is_empty());
        net.tcp_pump();
        assert!(net.tcp_eof(b).unwrap());
    }
    #[test]
    fn idle_connections_cannot_cross_resolver_and_browser_profile_boundaries() {
        use orbita_web::{BrowserClient, BrowserRequest};
        let mut net = NetworkStack::new();
        net.interfaces[0]
            .ipv4_dns
            .push(super::super::Ipv4Address::LOCALHOST);
        let listener = net.tcp_listen(8080);
        let initial = first(&mut net, listener, 7);
        // Manual and automatic profiles stay separate even for one resolver.
        let profile = FetchDns::from_resolv_conf(b"nameserver 127.0.0.1");
        let ticket = net.fetch_asset(ASSET, PAGE, profile, 7).unwrap();
        let manual = accept(&mut net, listener, ticket, true);
        assert_ne!(initial, manual);
        respond(&mut net, manual, ticket, FIXED);
        let mut client = BrowserClient::default();
        client.document = 7;
        for mobile in [false, true] {
            client.mobile = mobile;
            let ticket = net
                .fetch_browser(ASSET, client, BrowserRequest::Asset(PAGE, 7), profile)
                .unwrap();
            let peer = accept(&mut net, listener, ticket, true);
            assert_ne!(manual, peer);
            respond(&mut net, peer, ticket, FIXED);
        }
        let same = net.fetch_asset(ASSET, PAGE, None, 7).unwrap();
        read_request(&mut net, same, initial, "/theme.css", true);
        respond(&mut net, initial, same, FIXED);
        net.interfaces[0]
            .ipv6_dns
            .push(core::net::Ipv6Addr::LOCALHOST);
        let renewed = first(&mut net, listener, 7);
        assert_ne!(initial, renewed);
    }

    #[test]
    fn idle_fin_race_reconnects_once_but_a_partial_response_is_never_replayed() {
        let mut net = NetworkStack::new();
        let listener = net.tcp_listen(8080);
        let a = first(&mut net, listener, 2);
        let id = net.fetch_asset(ASSET, PAGE, None, 2).unwrap();
        assert!(net.tcp_close(a));
        net.tcp_pump();
        assert!(matches!(
            net.fetch_poll(id),
            Ok(FetchProgress::Receiving { .. })
        ));
        let b = accept(&mut net, listener, id, true);
        assert_eq!(respond(&mut net, b, id, FIXED), b"red");
        let next = net.fetch_asset(ASSET, PAGE, None, 2).unwrap();
        read_request(&mut net, next, b, "/theme.css", true);
        assert!(net.tcp_send(b, b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\n\r\nred"));
        assert!(net.tcp_close(b));
        net.tcp_pump();
        assert!(net.fetch_poll(next).is_err());
        net.tcp_pump();
        assert!(net.tcp_accept(listener).is_none());
        assert!(net.fetch.idle.is_empty());
    }
    #[test]
    fn explicit_close_unsolicited_bytes_and_cancellation_invalidate_the_transport() {
        let mut net = NetworkStack::new();
        let listener = net.tcp_listen(8080);
        let a = first(&mut net, listener, 3);
        assert!(net.tcp_send(a, b"data after the declared body"));
        net.tcp_pump();
        let id = net.fetch_asset(ASSET, PAGE, None, 3).unwrap();
        let b = accept(&mut net, listener, id, true);
        let reply =
            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: keep-alive, Close\r\n\r\n";
        assert!(respond(&mut net, b, id, reply).is_empty());
        assert!(net.fetch.idle.is_empty());
        let c = first(&mut net, listener, 3);
        let id = net.fetch_asset(ASSET, PAGE, None, 3).unwrap();
        read_request(&mut net, id, c, "/theme.css", true);
        net.fetch_close_assets(3);
        assert_eq!(respond(&mut net, c, id, FIXED), b"red");
        assert!(net.fetch.idle.is_empty());
        first(&mut net, listener, 4);
        let id = net.fetch_asset(ASSET, PAGE, None, 4).unwrap();
        net.fetch_cancel(id);
        assert!(net.fetch_poll(id).is_err());
        assert!(net.fetch.idle.is_empty());
    }
}
