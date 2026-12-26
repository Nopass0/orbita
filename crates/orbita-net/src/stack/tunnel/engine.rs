//! One WireGuard peer, one UDP endpoint. This module never touches a NIC.
use super::{Client, MAX_OUT, MAX_WIRE};
use crate::vpn::{Error, State};
use alloc::vec::Vec;
use wireguard_sans_io::{Encapsulated, EntropyError, EntropySource, Now, PollOutput, Received};
use zeroize::{Zeroize, Zeroizing};

struct OsRandom;

impl EntropySource for OsRandom {
    fn fill(&mut self, buf: &mut [u8]) -> Result<(), EntropyError> {
        #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
        {
            getrandom::getrandom(buf).map_err(|_| EntropyError)
        }
        #[cfg(all(target_os = "uefi", not(target_feature = "sse2")))]
        {
            let _ = buf;
            Err(EntropyError)
        }
    }
}

const BACKLOG: usize = 8;
const QUEUE_LIFETIME_MS: u64 = 6000;
const RETRY_MS: u64 = 30_000;

impl Client {
    fn clock(&self, ms: u64) -> Now {
        let elapsed = ms.saturating_sub(self.started);
        Now::new(
            elapsed.saturating_mul(1_000_000),
            self.utc.saturating_add(elapsed / 1000),
            ((elapsed % 1000) * 1_000_000) as u32,
        )
    }

    pub(super) fn initiate(&mut self, ms: u64) -> Result<(), Error> {
        let now = self.clock(ms);
        let bytes = self
            .wire
            .initiate_handshake(now, &mut self.scratch, &mut OsRandom)
            .map_err(|_| Error::Random)?;
        self.out.push_back(bytes.to_vec());
        self.retry = None;
        self.state = State::Connecting;
        Ok(())
    }

    pub(super) fn block(&mut self) {
        self.state = State::Blocked;
        self.out.clear();
        self.pending.clear();
        self.scratch.as_mut_slice().zeroize();
    }

    /// Queue plaintext only while in the initial handshake. Never keep
    /// stale writes across expiry, a blocked link or a new profile.
    pub(super) fn send(&mut self, ms: u64, packet: &[u8]) -> bool {
        if matches!(self.state, State::Blocked | State::Waiting)
            || packet.len() > usize::from(self.interface.ipv4_mtu)
            || self.out.len() >= MAX_OUT
        {
            return false;
        }
        if self.state != State::Connected || !self.wire.is_established() || !self.pending.is_empty()
        {
            if self.pending.len() == BACKLOG {
                return false;
            }
            self.pending
                .push_back((ms, Zeroizing::new(packet.to_vec())));
            return true;
        }
        if self.encapsulate(ms, packet) {
            return true;
        }
        if self.state == State::Connecting {
            self.pending
                .push_back((ms, Zeroizing::new(packet.to_vec())));
            return true;
        }
        false
    }

    fn encapsulate(&mut self, ms: u64, packet: &[u8]) -> bool {
        let now = self.clock(ms);
        match self
            .wire
            .encapsulate(now, packet, &mut self.scratch, &mut OsRandom)
        {
            Ok(Encapsulated::Transport(bytes)) => {
                self.out.push_back(bytes.to_vec());
                self.sent = self.sent.saturating_add(packet.len() as u64);
                true
            }
            Ok(Encapsulated::HandshakeInitiation(bytes)) => {
                self.out.push_back(bytes.to_vec());
                self.state = State::Connecting;
                false
            }
            Err(wireguard_sans_io::Error::HandshakeRateLimited) => false,
            Err(_) => {
                self.block();
                false
            }
        }
    }

    /// The caller has already pinned the sole peer's address and port.
    /// Limit both handshake work and invalid-cookie work per source.
    pub(super) fn receive(&mut self, ms: u64, input: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
        if self.state == State::Blocked || input.len() > MAX_WIRE || input.len() < 32 {
            return None;
        }
        if ms.saturating_sub(self.limit_start) >= 1000 {
            self.limit_start = ms;
            self.handshakes = 0;
        }
        if input.first() != Some(&4) {
            if self.handshakes >= 16 {
                return None;
            }
            self.handshakes += 1;
        }
        let now = self.clock(ms);
        let mut remote = [0; 6];
        remote[..4].copy_from_slice(&self.plan.endpoint.0.0);
        remote[4..].copy_from_slice(&self.plan.endpoint.1.to_be_bytes());
        let established = self.wire.is_established();
        let mut inner = None;
        // An existing keypair may still be usable after carrier loss.
        // Only authenticated evidence of peer liveness can restore the
        // green indicator and allow the queued IP traffic to leave.
        let mut authenticated = false;
        match self.wire.decapsulate(
            now,
            &remote,
            self.handshakes > 4,
            input,
            &mut self.scratch,
            &mut OsRandom,
        ) {
            Ok(Received::Data(bytes)) => {
                authenticated = true;
                // WireGuard authenticates the whole padded payload. Deliver
                // only the length from the enclosed IP header to L3.
                if let Some(len) = wireguard_sans_io::ip_packet_len(bytes)
                    && len <= usize::from(self.interface.ipv4_mtu)
                    && len <= bytes.len()
                    && bytes.len() - len < 16
                {
                    inner = Some(Zeroizing::new(bytes[..len].to_vec()));
                }
            }
            Ok(Received::Keepalive) => authenticated = true,
            Ok(Received::CookieStored) => (),
            Ok(Received::Reply(bytes)) => {
                if self.out.len() < MAX_OUT {
                    self.out.push_back(bytes.to_vec());
                }
            }
            Ok(Received::HandshakeComplete) => {
                self.handshake = Some(ms);
                authenticated = true;
            }
            Err(wireguard_sans_io::Error::EntropyFailure) => self.block(),
            Err(_) => (),
        }
        self.scratch.as_mut_slice().zeroize();
        if authenticated && self.wire.is_established() {
            if !established {
                self.handshake = Some(ms);
            }
            self.state = State::Connected;
            self.retry = None;
        }
        self.tick(ms);
        inner
    }

    pub(super) fn tick(&mut self, ms: u64) {
        if self.state == State::Blocked {
            return;
        }
        while self
            .pending
            .front()
            .is_some_and(|(since, _)| ms.saturating_sub(*since) >= QUEUE_LIFETIME_MS)
        {
            self.pending.pop_front();
        }
        if self.retry.is_some_and(|next| ms >= next)
            && self.out.len() < MAX_OUT
            && self.initiate(ms).is_err()
        {
            self.block();
            return;
        }
        if self.state == State::Connected && self.wire.is_established() {
            while self.out.len() < MAX_OUT {
                let Some((when, packet)) = self.pending.pop_front() else {
                    break;
                };
                if !self.encapsulate(ms, &packet) {
                    if self.state != State::Blocked {
                        self.pending.push_front((when, packet));
                    }
                    break;
                }
            }
        }
        let now = self.clock(ms);
        if self.state == State::Blocked
            || self
                .wire
                .next_wake()
                .is_none_or(|at| at.nanos() > now.ticks.nanos())
        {
            return;
        }
        // Drive all due timer events. Yield to the next TCP tick on
        // backpressure or on an excessive batch, never spin in the GUI.
        for _ in 0..8 {
            if self.out.len() >= MAX_OUT {
                break;
            }
            match self.wire.poll(now, &mut self.scratch, &mut OsRandom) {
                Ok(PollOutput::Send(bytes, _)) => self.out.push_back(bytes.to_vec()),
                Ok(PollOutput::HandshakeExpired | PollOutput::SessionsExpired) => {
                    self.pending.clear();
                    if !self.wire.is_established() {
                        self.state = State::Waiting;
                        self.retry = Some(ms.saturating_add(RETRY_MS));
                    }
                }
                Ok(PollOutput::Idle) => break,
                Err(_) => {
                    self.block();
                    break;
                }
            }
        }
        if self.state == State::Connected && !self.wire.is_established() {
            self.state = State::Waiting;
            self.retry = Some(ms.saturating_add(RETRY_MS));
        }
    }
}
