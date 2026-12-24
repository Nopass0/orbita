//! DNS reuse for one live document's same-origin static assets only.
//! Paths, content, and names from navigation, scripts, POST, ranges,
//! cross-origin requests and shell fetches never enter this cache.
use super::{Address, FetchDns, client::Identity};
use alloc::{string::String, vec::Vec};
use core::net::IpAddr;
use orbita_web::network::{NAME_MISSING, NO_ADDRESS};

const CAPACITY: usize = 16;
const MAX_MS: u64 = 300_000;
const NEGATIVE_MAX_MS: u64 = 30_000;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Profile {
    pub group: u64,
    pub dns: FetchDns,
    pub identity: Option<Identity>,
}

impl core::fmt::Debug for Profile {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Profile")
            .field("group", &self.group)
            .finish_non_exhaustive()
    }
}

struct Entry {
    profile: Profile,
    host: String,
    secure: bool,
    port: u16,
    answer: Result<IpAddr, &'static str>,
    expires: u64,
}

impl Entry {
    fn matches(&self, profile: Profile, url: &Address) -> bool {
        self.profile == profile
            && self.secure == url.secure()
            && self.port == url.port()
            && self.host.eq_ignore_ascii_case(url.host())
    }
}

#[derive(Default)]
pub(super) struct Cache(Vec<Entry>);

impl core::fmt::Debug for Cache {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DnsCache")
            .field("entries", &self.0.len())
            .finish()
    }
}

impl Cache {
    pub(super) fn forget(&mut self, group: u64) {
        self.0.retain(|entry| entry.profile.group != group);
    }

    pub(super) fn get(
        &mut self,
        profile: Profile,
        url: &Address,
        now: u64,
    ) -> Option<Result<IpAddr, &'static str>> {
        self.0.retain(|entry| entry.expires > now);
        let index = self
            .0
            .iter()
            .position(|entry| entry.matches(profile, url))?;
        let entry = self.0.remove(index);
        let answer = entry.answer;
        self.0.push(entry);
        Some(answer)
    }

    pub(super) fn remember(
        &mut self,
        profile: Profile,
        url: &Address,
        result: Result<Option<IpAddr>, &'static str>,
        valid_until: u64,
        now: u64,
    ) {
        let (answer, limit) = match result {
            Ok(Some(address))
                if !address.is_multicast()
                    && !address.is_unspecified()
                    && address != IpAddr::V4(core::net::Ipv4Addr::BROADCAST) =>
            {
                (Ok(address), MAX_MS)
            }
            Err(error @ (NAME_MISSING | NO_ADDRESS)) => (Err(error), NEGATIVE_MAX_MS),
            _ => return, // Still pending, transport or format error.
        };
        self.0
            .retain(|entry| entry.expires > now && !entry.matches(profile, url));
        if valid_until <= now {
            return;
        }
        if self.0.len() == CAPACITY {
            self.0.remove(0);
        }
        self.0.push(Entry {
            profile,
            host: String::from(url.host()),
            secure: url.secure(),
            port: url.port(),
            answer,
            expires: valid_until.min(now.saturating_add(limit)),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eviction_is_bounded_and_a_hit_never_renews_the_expiry() {
        let mut cache = Cache::default();
        let ip = IpAddr::V4(core::net::Ipv4Addr::LOCALHOST);
        let url = Address::parse("http://start.test/service?q=private").unwrap();
        let key = |group| Profile {
            group,
            dns: FetchDns::default(),
            identity: None,
        };
        for group in 1..=CAPACITY as u64 {
            cache.remember(key(group), &url, Ok(Some(ip)), u64::MAX, 0);
        }
        assert_eq!(cache.get(key(1), &url, MAX_MS - 1), Some(Ok(ip)));
        cache.remember(key(101), &url, Ok(Some(ip)), u64::MAX, MAX_MS - 1);
        assert_eq!(cache.0.len(), CAPACITY);
        assert_eq!(cache.get(key(2), &url, MAX_MS - 1), None);
        assert_eq!(cache.get(key(1), &url, MAX_MS - 1), Some(Ok(ip)));
        assert_eq!(cache.get(key(1), &url, MAX_MS), None);
        assert_eq!(cache.0.len(), 1);
        assert!(!alloc::format!("{cache:?}").contains("start.test"));
    }
}
