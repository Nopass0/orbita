//! One in-flight lookup for a burst of static assets from one document.
//! Each ticket retains its own deadline, permissions and HTTP/TLS state.
//! A peer owns no socket and receives an answer only through the ordinary
//! address cache, including all of its positive and negative TTL checks.

use super::{Address, Endpoint, Job, NetworkStack, Profile};
use crate::resolver::NameServer;
use core::net::IpAddr;
use orbita_web::network::BAD_ANSWER;

impl Endpoint {
    pub(super) fn resolving(&self) -> bool {
        matches!(self, Self::Dns(_) | Self::DnsPeer(_))
    }
}

impl Job {
    fn profile(&self) -> Option<Profile> {
        if self.hops != 0 || self.request.post.is_some() {
            return None;
        }
        Some(Profile {
            group: self.scope.group()?,
            dns: self.dns,
            identity: self.request.identity,
        })
    }

    fn same_lookup(&self, profile: Profile, url: &Address) -> bool {
        self.profile() == Some(profile) && self.url.same_origin(url)
    }

    pub(super) fn peer_uses_link(&self) -> bool {
        self.dns.servers().any(|server| match server {
            NameServer::V4(addr, _) => !addr.is_loopback(),
            NameServer::V6(addr, _) => !addr.is_loopback(),
        })
    }
}

impl NetworkStack {
    pub(super) fn pending_lookup(&self, key: Profile, url: &Address) -> Option<u64> {
        self.fetch.jobs.iter().find_map(|job| {
            (matches!(job.endpoint, Endpoint::Dns(_))
                && job.expires > self.tcp_now
                && job.same_lookup(key, url))
            .then_some(job.ticket)
        })
    }

    // fetch_poll temporarily removes the selected job from this bounded
    // list. A single swap lets any ticket make progress, even if the user
    // never polls the original requester again. No recursive polling.
    fn pass_lookup(&mut self, job: &mut Job, pos: usize, from: u64, to: u64) {
        core::mem::swap(&mut job.endpoint, &mut self.fetch.jobs[pos].endpoint);
        for peer in &mut self.fetch.jobs {
            if let Endpoint::DnsPeer(owner) = &mut peer.endpoint
                && *owner == from
            {
                *owner = to;
            }
        }
    }

    /// Cancelling the owner must not restart a request in progress.
    pub(super) fn preserve_lookup(&mut self, job: &mut Job) {
        if !matches!(job.endpoint, Endpoint::Dns(_)) || job.expires <= self.tcp_now {
            return;
        }
        let Some(key) = job.profile() else { return };
        if let Some(pos) = self.fetch.jobs.iter().position(|peer| {
            matches!(peer.endpoint, Endpoint::DnsPeer(owner) if owner == job.ticket)
                && peer.expires > self.tcp_now
                && peer.same_lookup(key, &job.url)
        }) {
            self.pass_lookup(job, pos, job.ticket, self.fetch.jobs[pos].ticket);
        }
    }

    pub(super) fn advance_lookup(&mut self, job: &mut Job) -> Result<Option<IpAddr>, &'static str> {
        let key = job.profile();
        if let Endpoint::DnsPeer(owner) = job.endpoint {
            if let Some(key) = key {
                if let Some(cached) = self.fetch.addresses.get(key, &job.url, self.tcp_now) {
                    return cached.map(Some);
                }
                if let Some(pos) = self.fetch.jobs.iter().position(|candidate| {
                    candidate.ticket == owner
                        && matches!(candidate.endpoint, Endpoint::Dns(_))
                        && candidate.expires > self.tcp_now
                        && candidate.same_lookup(key, &job.url)
                }) {
                    self.pass_lookup(job, pos, owner, job.ticket);
                }
            }
            // Zero TTL, non-cacheable result, revoked document, stale owner
            // or transport failure. Start independently, with this ticket's
            // own server profile and remaining deadline.
            if matches!(job.endpoint, Endpoint::DnsPeer(_)) {
                job.endpoint = self.fetch_resolve(job.url.host(), job.dns)?;
                return Ok(None);
            }
        }
        let Endpoint::Dns(lookup) = &mut job.endpoint else {
            return Err(BAD_ANSWER);
        };
        let result = lookup.advance(self);
        if let Some(key) = key {
            self.fetch
                .addresses
                .remember(key, &job.url, result, lookup.valid_until, self.tcp_now);
        }
        result
    }
}
