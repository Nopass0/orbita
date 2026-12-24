//! A private, per-document HTTP representation cache. Only static assets
//! from the document origin may opt in. No request from a
//! script, a POST, a Range, a redirected or anonymous load shares entries.
//! There are no heuristic lifetimes or stale responses.

mod date;
mod policy;
#[cfg(test)]
mod tests;

pub(super) use policy::Policy;

use super::{Address, FetchProgress, Ipv4Address, Job, NetworkStack, Ready};
use alloc::{string::String, vec::Vec};

const ENTRIES: usize = 24;
const BYTES: usize = 2 * 1024 * 1024;
const ENTRY: usize = 256 * 1024;

type Dns = Option<(Ipv4Address, u16)>;
type Clock = Option<fn() -> Option<u64>>;

fn static_type(value: &str) -> bool {
    let mime = value.split(';').next().unwrap_or("").trim();
    [
        "text/css",
        "application/javascript",
        "text/javascript",
        "application/ecmascript",
        "text/ecmascript",
        "image/png",
        "image/jpeg",
        "image/gif",
        "image/svg+xml",
        "image/webp",
        "image/bmp",
        "image/x-icon",
    ]
    .iter()
    .any(|name| mime.eq_ignore_ascii_case(name))
}

struct Entry {
    group: u64,
    identity: Option<super::client::Identity>,
    dns: Dns,
    url: Address,
    received: u64,
    utc: u64,
    life: u64,
    content_type: String,
    wire_length: Option<usize>,
    body: Vec<u8>,
}

impl Entry {
    fn matches(&self, group: u64, dns: Dns, url: &Address) -> bool {
        self.group == group && self.dns == dns && self.url == *url
    }

    fn fresh(&self, now: u64, clock: Clock) -> bool {
        // A clock adjustment may only shorten a lifetime. UTC also counts
        // time spent suspended when a monotonic hardware timer was stopped.
        let Some(wall) = clock.and_then(|read| read()) else {
            return false;
        };
        let elapsed = now.checked_sub(self.received);
        let seconds = wall.checked_sub(self.utc);
        elapsed.is_some_and(|ms| ms < self.life)
            && seconds.is_some_and(|s| s.saturating_mul(1000) < self.life)
    }

    fn copy(&self) -> FetchProgress {
        FetchProgress::Complete {
            status: 200,
            url: String::from(self.url.as_str()),
            content_type: self.content_type.clone(),
            wire_length: self.wire_length,
            content_range: None,
            body: self.body.clone(),
        }
    }
}

/// An unsafe method revokes all previous fill permits. A response arriving
/// after POST cannot reintroduce the previous representation.
#[derive(Debug, Clone, Copy)]
pub(super) struct Permit {
    epoch: u64,
    start: u64,
}

#[derive(Default)]
pub(super) struct Cache {
    epoch: u64,
    entries: Vec<Entry>,
}

impl core::fmt::Debug for Cache {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Cache")
            .field("count", &self.entries.len())
            .finish()
    }
}

impl Cache {
    fn lookup(
        &mut self,
        group: u64,
        dns: Dns,
        url: &Address,
        now: u64,
        clock: Clock,
        identity: Option<super::client::Identity>,
    ) -> Option<FetchProgress> {
        let index = self
            .entries
            .iter()
            .position(|e| e.matches(group, dns, url) && e.identity == identity)?;
        let item = self.entries.remove(index);
        if !item.fresh(now, clock) {
            return None;
        }
        let result = item.copy();
        self.entries.push(item);
        Some(result)
    }

    fn insert(&mut self, group: u64, job: &Job, now: u64, clock: Clock) {
        let Some(permit) = job.permit else {
            return;
        };
        if permit.epoch != self.epoch || job.hops != 0 || job.request.post.is_some() {
            return;
        }
        let d = &job.decoder;
        // Concurrent GETs for the same URL may finish in either order.
        // Any newer terminal response supersedes an earlier stored copy.
        self.entries
            .retain(|e| !e.matches(group, job.dns, &job.url));
        let n = d.body.len();
        if d.status != 200
            || n == 0
            || n > ENTRY
            || !d.policy.candidate()
            || !static_type(&d.content_type)
        {
            return;
        }
        let Some(utc) = clock.and_then(|read| read()) else {
            return;
        };
        let Some(life) = d.policy.fresh_ms(permit.start, now, utc) else {
            return;
        };
        self.entries
            .retain(|e| now.checked_sub(e.received).is_some_and(|age| age < e.life));
        let mut used = self.entries.iter().map(|e| e.body.len()).sum::<usize>();
        while self.entries.len() >= ENTRIES || used + n > BYTES {
            used -= self.entries.remove(0).body.len();
        }
        self.entries.push(Entry {
            group,
            identity: job.request.identity,
            dns: job.dns,
            url: job.url.clone(),
            received: now,
            utc,
            life,
            content_type: d.content_type.clone(),
            wire_length: d.total,
            body: d.body.clone(),
        });
    }
}

impl NetworkStack {
    pub(super) fn cache_permit(&self, group: Option<u64>) -> Option<Permit> {
        group?;
        if self.fetch.jobs.iter().any(|job| job.request.post.is_some()) {
            return None;
        }
        Some(Permit {
            epoch: self.fetch.cache.epoch,
            start: self.tcp_now,
        })
    }

    pub(super) fn cached_asset(
        &mut self,
        group: u64,
        dns: Dns,
        url: &Address,
        ticket: u64,
        identity: Option<super::client::Identity>,
    ) -> bool {
        let Some(result) =
            self.fetch
                .cache
                .lookup(group, dns, url, self.tcp_now, self.fetch.clock, identity)
        else {
            return false;
        };
        self.fetch.ready.push(Ready {
            ticket,
            expires: self.tcp_now.saturating_add(60_000),
            result: Ok(result),
            cached: Some(group),
        });
        true
    }

    pub(super) fn remember_asset(&mut self, job: &Job) {
        if let Some(group) = job.scope.group() {
            self.fetch
                .cache
                .insert(group, job, self.tcp_now, self.fetch.clock);
        }
    }

    pub(super) fn forget_cached(&mut self, group: u64) {
        self.fetch.cache.entries.retain(|item| item.group != group);
        self.fetch.ready.retain(|r| r.cached != Some(group));
    }

    pub(super) fn invalidate_representations(&mut self) {
        // Deliberately broader than RFC 9111 section 4.4. Also invalidate
        // other same-origin URLs that a form may have modified indirectly.
        self.fetch.cache.entries.clear();
        self.fetch.cache.epoch = self.fetch.cache.epoch.wrapping_add(1);
    }
}
