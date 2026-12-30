//! Owner-scoped libc resolver. No UDP endpoint, server address or raw
//! packet crosses the process boundary, including on the sendto path.
use super::{ADDRESS, MAX_REPLIES, Result, SocketAddr, add_records, question};
use crate::{
    kernel::tcp::stack::Access,
    prelude::*,
    runtime::events::{ERR, HUP, IN, OUT},
};
use alloc::{collections::VecDeque, rc::Rc};
use orbita_net::{
    resolver::FetchDns,
    stack::{DnsAnswer, DnsFamily, PrivateDns},
};

pub(in crate::runtime) struct Service {
    profile: FetchDns,
    check: fn() -> Result<()>,
    begin: fn(&str, DnsFamily, FetchDns) -> Result<Option<PrivateDns>>,
    poll: fn(&PrivateDns) -> Result<Option<DnsAnswer>>,
}

impl Service {
    pub(in crate::runtime) fn new<A: Access>(profile: FetchDns) -> Rc<Self> {
        Rc::new(Self {
            profile,
            check: || A::apply(|_| Ok(())),
            begin: |host, family, dns| {
                A::apply(|net| Ok(net.start_private_dns(host, family, dns).ok()))
            },
            poll: |key| A::apply(|net| net.poll_private_dns(key).map_err(|_| 5)),
        })
    }
}

struct Pending {
    wire: Vec<u8>,
    kind: u16,
    key: Option<PrivateDns>,
}

pub(in crate::runtime) struct Endpoint {
    owner: Rc<Service>,
    queue: VecDeque<Pending>,
    connected: bool,
}

impl Endpoint {
    pub(in crate::runtime) fn open(owner: &Rc<Service>) -> Result<Box<Self>> {
        (owner.check)()?;
        Ok(Box::new(Self {
            owner: owner.clone(),
            queue: VecDeque::new(),
            connected: false,
        }))
    }

    pub(in crate::runtime) fn connect(&mut self, remote: SocketAddr) -> Result<u64> {
        if remote != ADDRESS {
            return Err(13);
        }
        (self.owner.check)()?;
        self.connected = true;
        Ok(0)
    }

    pub(in crate::runtime) fn peer(&self) -> Result<SocketAddr> {
        self.connected.then_some(ADDRESS).ok_or(107)
    }

    pub(in crate::runtime) fn write(
        &mut self,
        packet: &[u8],
        to: Option<SocketAddr>,
    ) -> Result<u64> {
        match to {
            Some(addr) if addr != ADDRESS => return Err(13),
            None if !self.connected => return Err(89),
            _ => {}
        }
        if self.queue.len() == MAX_REPLIES {
            return Err(11);
        }
        self.queue.try_reserve(1).map_err(|_| 12)?;
        let (host, kind, mut wire) = question(packet)?;
        let key = if wire[3] & 15 != 0 {
            (self.owner.check)()?;
            None
        } else {
            let family = if kind == 1 {
                DnsFamily::V4
            } else {
                DnsFamily::V6
            };
            let request = (self.owner.begin)(&host, family, self.owner.profile)?;
            if request.is_none() {
                wire[3] |= 2;
            }
            request
        };
        self.queue.push_back(Pending { wire, kind, key });
        Ok(packet.len() as u64)
    }

    // One poll for each outstanding question at most. Queries can complete
    // out of order. A packet retained by MSG_PEEK still requires a live grant.
    fn progress(&mut self) -> Result<Option<usize>> {
        for (i, item) in self.queue.iter_mut().enumerate() {
            let Some(key) = &item.key else {
                (self.owner.check)()?;
                return Ok(Some(i));
            };
            match (self.owner.poll)(key) {
                Ok(None) => continue,
                Ok(Some(DnsAnswer::Address(ip))) => add_records(&mut item.wire, item.kind, [ip]),
                Ok(Some(DnsAnswer::Empty)) => {}
                Ok(Some(DnsAnswer::Missing)) => item.wire[3] |= 3,
                Err(5) => item.wire[3] |= 2,
                Err(code) => return Err(code),
            }
            item.key = None;
            return Ok(Some(i));
        }
        Ok(None)
    }

    pub(in crate::runtime) fn ready(&mut self) -> u32 {
        let mut mask = if self.queue.len() < MAX_REPLIES {
            OUT
        } else {
            0
        };
        match self.progress() {
            Ok(Some(_)) => mask |= IN,
            Ok(None) => {}
            Err(_) => return ERR | HUP,
        }
        mask
    }

    pub(in crate::runtime) fn read(
        &mut self,
        out: &mut [u8],
        peek: bool,
        epoch: &mut u64,
    ) -> Result<usize> {
        let index = self.progress()?.ok_or(11)?;
        let wire = &self.queue[index].wire;
        let count = out.len().min(wire.len());
        out[..count].copy_from_slice(&wire[..count]);
        if !peek {
            self.queue.remove(index);
            *epoch = epoch.wrapping_add(1);
        }
        Ok(count)
    }
}

#[cfg(test)]
mod tests;
