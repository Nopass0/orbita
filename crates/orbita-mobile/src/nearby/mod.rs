//! File exchange on a named, optionally attached VM channel.
//!
//! The link only negotiates a one-shot, read-only copy. Storage is supplied
//! by the platform, and the sender never sees an absolute path. Data is not
//! queued until the peer has explicitly accepted this particular offer.
use alloc::{collections::VecDeque, string::String, vec::Vec};

mod transfer;
mod wire;
use wire::{Packet, u32_at};
#[cfg(test)]
mod tests;

/// Hard ceiling in both directions, checked before allocating the receiver.
pub const MAX_BYTES: usize = 4 * 1024 * 1024;
/// Maximum outbound record length the platform driver must accept.
pub const MAX_FRAME: usize = wire::MAX_FRAME;
const MAX_QUEUE: usize = 12;
const HEARTBEAT_MS: u64 = 4_000;
const PEER_TIMEOUT_MS: u64 = 35_000;
const ACTIVITY_TIMEOUT_MS: u64 = 120_000;

/// These modes are simulated on one isolated VM bus. They do not represent
/// physical USB device support or a Bluetooth controller.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Mode {
    /// Requires the virtual cable to be connected.
    Usb = 1,
    /// The virtual radio is independent of the cable.
    Bluetooth = 2,
}

/// At most one offer or active transfer per peer.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum State {
    /// Ready for a new transfer once a peer is available.
    #[default]
    Idle,
    /// Waiting for approval in the other VM.
    Offered { name: String, size: usize },
    /// Metadata only, waiting for local approval.
    Incoming { name: String, size: usize },
    /// Amount confirmed by the receiving VM.
    Sending { done: usize, size: usize },
    /// Amount validated and copied locally.
    Receiving { done: usize, size: usize },
    /// All bytes are here. The platform still needs to save the file.
    Received { name: String, size: usize },
    /// The receiver confirmed creation of an independent copy.
    Sent,
    /// The offer was refused or the recipient was busy.
    Declined,
    /// A participant cancelled the transfer.
    Cancelled,
    /// The connection was lost during an operation.
    Disconnected,
    /// Protocol, timeout, memory or storage failure.
    Failed,
}

/// Snapshot for UI and notifications. The remote display name is untrusted.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Status {
    /// Broker handshake complete.
    pub online: bool,
    /// Virtual USB cable state reported by the host.
    pub cable: bool,
    /// Second VM attached to the broker.
    pub connected: bool,
    /// Transport chosen locally.
    pub mode: Option<Mode>,
    /// Remote device name, only after agreeing on the same mode.
    pub peer: Option<String>,
    /// Increments for observable changes including progress.
    pub revision: u64,
    /// Current transfer state.
    pub state: State,
}

struct Transfer {
    id: u32,
    name: String,
    size: usize,
    bytes: Vec<u8>,
    // Sender cursor is distinct from the cumulative acknowledgement.
    cursor: usize,
    taken: bool,
}

/// Non-blocking state machine shared by MMIO and PCI. All pending state is
/// owned here, with no borrowed source or target after the initial copy.
#[derive(Default)]
pub struct Link {
    status: Status,
    attached: bool,
    slot: u8,
    generation: u32,
    cable_generation: u32,
    identity: u32,
    remote: u32,
    counter: u32,
    name: String,
    receive: Vec<u8>,
    transmit: Vec<u8>,
    controls: VecDeque<Vec<u8>>,
    transfer: Option<Transfer>,
    ack: Option<(u32, u32)>,
    now: u64,
    next_hello: u64,
    last_peer: u64,
    progress: u64,
}

/// Conservative display and file-name policy. Files never contain a path.
fn safe_text(name: &str, limit: usize) -> bool {
    !name.is_empty() && name.len()<=limit && name.trim()==name &&
    !name.chars().any(|ch|ch.is_control() || matches!(ch,'/'|'\\'|'\u{00ad}'|'\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}'))
}

/// A single, visible basename eligible for transfer.
pub fn valid_filename(name: &str) -> bool {
    safe_text(name, 180) && !name.starts_with('.') && !name.ends_with('.') && !name.contains(':')
}

impl Link {
    /// A snapshot does not consume the transfer or acknowledge its result.
    pub fn status(&self) -> Status {
        self.status.clone()
    }
    /// Stable A/B slot reported by the local broker. It identifies only a
    /// lab endpoint, never an account or a hardware serial number.
    pub fn station(&self) -> Option<char> {
        self.status.online.then_some(if self.slot == 0 { 'A' } else { 'B' })
    }

    /// Inexpensive invalidation check, suitable for an idle event loop.
    pub fn revision(&self) -> u64 {
        self.status.revision
    }

    fn changed(&mut self) {
        self.status.revision = self.status.revision.wrapping_add(1);
    }
    fn state(&mut self, state: State) {
        self.progress = self.now;
        self.status.state = state;
        self.changed();
    }
    fn end(&mut self, state: State) {
        self.transfer = None;
        self.ack = None;
        self.state(state);
    }

    /// Select a transport or turn sharing off. Switching always invalidates
    /// pending approvals and any data received in the previous session.
    pub fn configure(&mut self, mode: Option<Mode>, name: &str) -> Result<(), &'static str> {
        if mode.is_some() && !safe_text(name, 48) {
            return Err("Invalid device name");
        }
        if mode == self.status.mode && (mode.is_none() || self.name == name) {
            return Ok(());
        }
        let had_transfer = self.transfer.is_some();
        self.controls.clear();
        if self.allowed() {
            self.queue(wire::BYE, self.identity, &[]);
        }
        self.remote = 0;
        self.status.peer = None;
        self.status.mode = mode;
        self.name = if mode.is_some() {
            name.into()
        } else {
            String::new()
        };
        self.identity = self.identity.wrapping_add(1).max(1);
        self.next_hello = 0;
        self.end(if had_transfer && mode.is_some() {
            State::Cancelled
        } else {
            State::Idle
        });
        Ok(())
    }

    /// Revoke the current sharing session, including partial files.
    pub fn disable(&mut self) {
        let _ = self.configure(None, "");
    }

    /// Clear a terminal notice. A pending offer and unsaved bytes cannot be
    /// acknowledged away, they must be explicitly cancelled.
    pub fn acknowledge(&mut self) {
        if matches!(
            self.status.state,
            State::Sent | State::Declined | State::Cancelled | State::Disconnected | State::Failed
        ) {
            self.state(State::Idle);
        }
    }

    fn allowed(&self) -> bool {
        self.status.online
            && self.status.connected
            && match self.status.mode {
                Some(Mode::Bluetooth) => true,
                Some(Mode::Usb) => self.status.cable,
                None => false,
            }
    }
    fn epoch(&self) -> u32 {
        if self.status.mode == Some(Mode::Usb) {
            self.cable_generation
        } else {
            self.generation
        }
    }
    fn forget_peer(&mut self) {
        self.controls.clear();
        self.remote = 0;
        self.next_hello = 0;
        if self.status.peer.take().is_some() {
            self.changed();
        }
        if self.transfer.is_some() {
            self.end(State::Disconnected);
        }
    }

    /// Called only on attachment, detachment, or a generation change of
    /// the named VirtIO port. Stale partial frames never cross sessions.
    pub fn transport_changed(&mut self, attached: bool) {
        self.forget_peer();
        self.attached = attached;
        self.receive.clear();
        self.generation = 0;
        self.cable_generation = 0;
        self.status.online = false;
        self.status.cable = false;
        self.status.connected = false;
        self.changed();
    }

    fn queue(&mut self, kind: u8, id: u32, body: &[u8]) -> bool {
        if !self.allowed() || self.controls.len() >= MAX_QUEUE {
            return false;
        }
        let mut buf = Vec::new();
        wire::encode(
            &mut buf,
            kind,
            self.status.mode,
            self.epoch(),
            id,
            &[],
            body,
        );
        self.controls.push_back(buf);
        true
    }

    fn presence(&mut self, packet: Packet<'_>) {
        if packet.mode != 0 || packet.id != 0 || packet.epoch == 0 || packet.body.len() != 7 {
            return;
        }
        let [slot, cable, connected, ..] = packet.body else {
            return;
        };
        let usb_epoch = u32_at(packet.body, 3);
        if *slot > 1 || *cable > 1 || *connected > 1 || usb_epoch == 0 {
            return;
        }
        let new_bus = self.generation != packet.epoch
            || self.slot != *slot
            || self.status.connected != (*connected != 0);
        let new_usb = self.cable_generation != usb_epoch || self.status.cable != (*cable != 0);
        if !new_bus && !new_usb {
            return;
        }
        if new_bus || (new_usb && self.status.mode == Some(Mode::Usb)) {
            self.forget_peer();
        }
        self.generation = packet.epoch;
        self.cable_generation = usb_epoch;
        self.slot = *slot;
        self.status.online = true;
        self.status.cable = *cable != 0;
        self.status.connected = *connected != 0;
        self.changed();
    }

    fn handle(&mut self, packet: Packet<'_>) {
        if packet.kind == wire::STATUS {
            self.presence(packet);
            return;
        }
        if !self.allowed()
            || packet.mode != self.status.mode.map_or(0, |m| m as u8)
            || packet.epoch != self.epoch()
            || packet.id == 0
        {
            return;
        }
        match packet.kind {
            wire::HELLO => {
                let Ok(name) = core::str::from_utf8(packet.body) else {
                    return;
                };
                if !safe_text(name, 48) {
                    return;
                }
                if self.remote != packet.id || self.status.peer.as_deref() != Some(name) {
                    if self.remote != 0 {
                        self.forget_peer();
                    }
                    self.remote = packet.id;
                    self.status.peer = Some(name.into());
                    self.next_hello = 0;
                    self.changed();
                }
                self.last_peer = self.now;
            }
            wire::BYE if packet.id == self.remote && packet.body.is_empty() => self.forget_peer(),
            _ if self.remote != 0 => self.handle_transfer(packet),
            _ => {}
        }
    }

    /// Read one fragment from the named port. A malformed stream must be
    /// reconnected, rather than searching untrusted payload for frame starts.
    pub fn input(&mut self, mut bytes: &[u8]) {
        if !self.attached {
            return;
        }
        let mut receive = core::mem::take(&mut self.receive);
        while !bytes.is_empty() {
            match wire::take(&mut receive, &mut bytes) {
                Ok(Some(packet)) => {
                    self.handle(packet);
                    receive.clear();
                }
                Ok(None) => break,
                Err(()) => {
                    self.transport_changed(false);
                    return;
                }
            }
        }
        self.receive = receive;
    }

    fn heartbeat(&mut self) {
        if self.now < self.next_hello || self.controls.len() >= MAX_QUEUE {
            return;
        }
        let mut buf = Vec::new();
        if !self.status.online {
            wire::encode(&mut buf, wire::QUERY, None, 0, 0, &[], &[]);
        } else if self.allowed() {
            wire::encode(
                &mut buf,
                wire::HELLO,
                self.status.mode,
                self.epoch(),
                self.identity,
                &[],
                self.name.as_bytes(),
            );
        } else {
            return;
        }
        self.controls.push_back(buf);
        self.next_hello = self.now.saturating_add(HEARTBEAT_MS);
    }

    /// Drive timers and submit at most eight records. A busy transport may
    /// return false at any point; the same record will be retried next poll.
    pub fn poll(&mut self, ms: u64, mut send: impl FnMut(&[u8]) -> bool) {
        if !self.attached {
            return;
        }
        self.now = ms;
        if self.remote != 0 && ms.saturating_sub(self.last_peer) > PEER_TIMEOUT_MS {
            self.forget_peer();
        }
        if self.transfer.is_some() && ms.saturating_sub(self.progress) > ACTIVITY_TIMEOUT_MS {
            self.fail();
        }
        self.heartbeat();
        for _ in 0..8 {
            if let Some(record) = self.controls.front() {
                if !send(record) {
                    break;
                }
                self.controls.pop_front();
            } else if let Some((id, bytes)) = self.ack {
                let epoch = self.epoch();
                wire::encode(
                    &mut self.transmit,
                    wire::ACK,
                    self.status.mode,
                    epoch,
                    id,
                    &[],
                    &bytes.to_le_bytes(),
                );
                if !send(&self.transmit) {
                    break;
                }
                self.ack = None;
            } else if !self.send_data(&mut send) {
                break;
            }
        }
    }
}
