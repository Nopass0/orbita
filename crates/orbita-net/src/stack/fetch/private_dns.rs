//! One nonblocking, owner-bound address question. Clients supply a hostname
//! and a record type. Orbita builds each query and owns all UDP/TCP sockets.
use super::{DNS_MS, DNS_TIMEOUT, FetchDns, NetworkStack, resolve::Lookup};
use crate::dns::{MAX_HOST, QTYPE_A, QTYPE_AAAA};
use alloc::{
    boxed::Box,
    sync::{Arc, Weak},
};
use core::net::IpAddr;
use orbita_web::network::{NAME_MISSING, NO_ADDRESS, NO_REQUEST};

const SLOTS: usize = 8;

/// A single requested family. An empty answer never switches families.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DnsFamily {
    /// An A question.
    V4,
    /// An AAAA question.
    V6,
}

/// A terminal DNS outcome, separate from transport errors and timeouts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DnsAnswer {
    /// First address returned in the requested family.
    Address(IpAddr),
    /// NOERROR, but no address of this family.
    Empty,
    /// NXDOMAIN.
    Missing,
}

/// An unforgeable handle for one question on the creating stack. Dropping
/// it cancels the query on the next network tick or admission.
#[derive(Debug)]
pub struct PrivateDns(Arc<()>);

#[derive(Debug)]
pub(super) struct Slot {
    lease: Weak<()>,
    lookup: Box<Lookup>,
    expires: u64,
}

impl Slot {
    pub(super) fn owns_stream(&self, id: usize) -> bool {
        self.lookup.owns_stream(id)
    }
}

impl NetworkStack {
    /// Start a cooperative lookup using the system DNS profile, including
    /// the active tunnel override. The owner checks its own name policy before
    /// admission and its destination policy before opening any connection.
    pub fn start_private_dns(
        &mut self,
        host: &str,
        family: DnsFamily,
        dns: FetchDns,
    ) -> Result<PrivateDns, &'static str> {
        if host.len() > MAX_HOST
            || !host.split('.').all(|label| {
                (1..=63).contains(&label.len())
                    && label
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            })
        {
            return Err(NO_REQUEST);
        }
        self.reap_private_dns(false);
        if self.fetch.queries.len() == SLOTS {
            return Err(NO_REQUEST);
        }
        self.fetch.queries.try_reserve(1).map_err(|_| NO_REQUEST)?;
        let qtype = match family {
            DnsFamily::V4 => QTYPE_A,
            DnsFamily::V6 => QTYPE_AAAA,
        };
        let lookup = self.start_lookup(host, self.effective_dns(dns), qtype, false)?;
        let key = Arc::new(());
        self.fetch.queries.push(Slot {
            lease: Arc::downgrade(&key),
            lookup,
            expires: self.tcp_now.saturating_add(DNS_MS),
        });
        Ok(PrivateDns(key))
    }

    /// Progress one question by at most one response. None means pending.
    /// A terminal answer or error consumes this stack's matching slot.
    pub fn poll_private_dns(
        &mut self,
        request: &PrivateDns,
    ) -> Result<Option<DnsAnswer>, &'static str> {
        let key = Arc::downgrade(&request.0);
        let index = self
            .fetch
            .queries
            .iter()
            .position(|slot| slot.lease.ptr_eq(&key))
            .ok_or(NO_REQUEST)?;
        let mut slot = self.fetch.queries.swap_remove(index);
        let answer = if self.tcp_now >= slot.expires {
            Err(DNS_TIMEOUT)
        } else {
            match slot.lookup.advance(self) {
                Ok(None) => {
                    self.fetch.queries.push(slot);
                    return Ok(None);
                }
                Ok(Some(ip)) => Ok(Some(DnsAnswer::Address(ip))),
                Err(NO_ADDRESS) => Ok(Some(DnsAnswer::Empty)),
                Err(NAME_MISSING) => Ok(Some(DnsAnswer::Missing)),
                Err(error) => Err(error),
            }
        };
        slot.lookup.close(self);
        answer
    }

    pub(super) fn reap_private_dns(&mut self, reset: bool) {
        for i in (0..self.fetch.queries.len()).rev() {
            let slot = &self.fetch.queries[i];
            if reset || slot.expires <= self.tcp_now || slot.lease.strong_count() == 0 {
                let mut slot = self.fetch.queries.swap_remove(i);
                slot.lookup.close(self);
            }
        }
    }
}

#[cfg(test)]
mod tests;
