//! Bounded, unprivileged Ethernet port on a private VM LAN. No TAP,
//! inbound port forwards, guest code on host, or host device assignment.
//! Port operations never block the vCPU on sockets, DNS or a slow peer.
mod adapter;
pub(super) use adapter::Adapter;
#[cfg(feature = "software")]
pub(super) use adapter::tx_range;
mod dns;
mod gateway;
#[cfg(all(test, feature = "net-test", target_arch = "x86_64"))]
mod guest;
mod tcp;
#[cfg(test)]
mod tests;
mod wire;

use std::{
    io,
    net::{Ipv4Addr, SocketAddrV4},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
};

const ROUTER: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 2);
const DNS: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 3);
const GUEST: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 15);
const MTU: usize = 1500;
const DEPTH: usize = 128;
type Packet = Vec<u8>;

/// Per-run counts only. Never retain domains, addresses, payloads or URLs
/// here. One gateway worker owns all updates until it is joined at shutdown.
#[derive(Default, Debug, PartialEq, Eq)]
struct Totals {
    dns_replies: u64,
    dns_with_address: u64,
    dns_errors: u64,
    tcp_connected: u64,
    tcp_failed: u64,
    tcp_blocked: u64,
}

impl Totals {
    fn dns(&mut self, reply: &[u8]) {
        // Only locally constructed DNS answers reach this function. Their
        // answer section is made up exclusively of A/AAAA records.
        let Some(header) = reply.get(..12) else {
            return;
        };
        self.dns_replies = self.dns_replies.saturating_add(1);
        if header[3] & 0x0f != 0 {
            self.dns_errors = self.dns_errors.saturating_add(1);
        } else if u16::from_be_bytes([header[6], header[7]]) != 0 {
            self.dns_with_address = self.dns_with_address.saturating_add(1);
        }
    }
}

impl core::fmt::Display for Totals {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "dns_replies={} dns_with_address={} dns_errors={} tcp_connected={} tcp_failed={} tcp_blocked={}",
            self.dns_replies,
            self.dns_with_address,
            self.dns_errors,
            self.tcp_connected,
            self.tcp_failed,
            self.tcp_blocked
        )
    }
}

/// Both directions have a hard frame count limit. Status is observed by a
/// single guest CPU. The worker's read index only ever releases credits.
pub(super) struct Port {
    outbound: SyncSender<Packet>,
    inbound: Receiver<Packet>,
    next: Option<Packet>,
    used: Arc<AtomicUsize>,
    stopping: Arc<AtomicBool>,
    thread: Option<JoinHandle<Totals>>,
}

impl Port {
    pub(super) fn open(host_loopback: bool) -> io::Result<Self> {
        let (tx, outbound) = mpsc::sync_channel(DEPTH);
        let (inbound, rx) = mpsc::sync_channel(DEPTH);
        let used = Arc::new(AtomicUsize::new(0));
        let stopping = Arc::new(AtomicBool::new(false));
        let mut gateway = gateway::Gateway::new(host_loopback)?;
        let stop = stopping.clone();
        let credits = used.clone();
        let worker = thread::Builder::new()
            .name("orbita-lan".into())
            .spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    let wait = gateway.tick(&inbound);
                    let packet = match outbound.recv_timeout(wait) {
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => continue,
                        Ok(packet) => packet,
                    };
                    // Give partially-written TCP connections and DNS results
                    // a turn even when the guest produces an unbroken stream.
                    for packet in std::iter::once(packet).chain(outbound.try_iter()).take(32) {
                        credits.fetch_sub(1, Ordering::Release);
                        gateway.handle(packet);
                    }
                }
                gateway.totals
            })?;
        Ok(Self {
            outbound: tx,
            inbound: rx,
            next: None,
            used,
            stopping,
            thread: Some(worker),
        })
    }

    pub(super) fn status(&mut self) -> u32 {
        if self.thread.as_ref().is_none_or(JoinHandle::is_finished) {
            return 0;
        }
        if self.next.is_none() {
            self.next = self.inbound.try_recv().ok();
        }
        1 | (u32::from(self.next.is_some()) << 1)
            | (u32::from(self.used.load(Ordering::Acquire) < DEPTH) << 2)
    }

    pub(super) fn send(&self, frame: &[u8]) -> bool {
        if !(14..=MTU + 18).contains(&frame.len()) || self.used.load(Ordering::Acquire) >= DEPTH {
            return false;
        }
        self.used.fetch_add(1, Ordering::Release);
        if self.outbound.try_send(frame.to_vec()).is_err() {
            self.used.fetch_sub(1, Ordering::Release);
            return false;
        }
        true
    }

    pub(super) fn receive(&mut self) -> Option<Packet> {
        self.next.take().or_else(|| self.inbound.try_recv().ok())
    }

    fn shutdown(&mut self) -> Option<Totals> {
        let thread = self.thread.take()?;
        self.stopping.store(true, Ordering::Release);
        self.used.fetch_add(1, Ordering::Release);
        let _ = self.outbound.try_send(Vec::new()); // wake idle recv_timeout
        thread.join().ok()
    }
}

impl Drop for Port {
    fn drop(&mut self) {
        if let Some(totals) = self.shutdown() {
            use std::io::Write;
            let _ = writeln!(io::stderr().lock(), "Orbita VM: network {totals}");
        }
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct Flow {
    guest_port: u16,
    destination: SocketAddrV4,
}

impl Flow {
    /// Per-VM policy applies to the address at connect time, even if it came
    /// from a public name resolved by the guest. The test gateway maps only
    /// the virtual router to IPv4 loopback and must be requested explicitly.
    fn remote(self, host_loopback: bool) -> Option<SocketAddrV4> {
        let dest = self.destination;
        let addr = *dest.ip();
        if dest.port() == 0 || self.guest_port == 0 {
            return None;
        }
        if addr == ROUTER && host_loopback {
            return Some(SocketAddrV4::new(Ipv4Addr::LOCALHOST, dest.port()));
        }
        let [a, b, _, _] = addr.octets();
        if a == 0
            || a >= 224
            || addr.is_private()
            || addr.is_loopback()
            || addr.is_link_local()
            || (a == 100 && (64..=127).contains(&b))
            || (a == 198 && matches!(b, 18 | 19))
        {
            return None;
        }
        Some(dest)
    }
}
