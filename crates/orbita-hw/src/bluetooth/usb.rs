//! Read-only USB HCI inspection. No radio command, device discovery,
//! connection, advertising, pairing or link keys are exposed here.
//!
//! The class request goes through EP0 and its response through an interrupt
//! endpoint. The two completions can arrive in either order. Both must
//! succeed for each step. The transport owns DMA until the slot is retired.
use super::hci;
use crate::xhci::{self, Endpoint};

/// A classic, noncomposite USB 2.0 HCI function on interface 0.
/// The ACL endpoints are validated as part of the profile. The inspector
/// never queues traffic on them or opens an SCO alternate setting.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Endpoints {
    pub events: Endpoint,
    pub acl_in: Endpoint,
    pub acl_out: Endpoint,
}

impl Endpoints {
    /// Require an explicit E0:01:01 device and one matching primary
    /// interface. The descriptor table may contain additional Bluetooth
    /// voice settings on interface 1. Ignore those and all their endpoints.
    pub fn parse(device: &[u8], config: &[u8], speed: u8) -> Option<Self> {
        if device.len() != 18
            || device[..2] != [18, 1]
            || device[4..7] != [0xe0, 1, 1]
            || device[17] != 1
            || !matches!(speed, 1 | 3)
            || !xhci::interfaces(config)?.is_empty()
            || !(1..=2).contains(&config[4])
        {
            return None;
        }
        let mut body = &config[9..];
        let (mut events, mut acl_in, mut acl_out) = (None, None, None);
        let mut primary = false;
        let mut seen = false;
        while let Some(&length) = body.first() {
            if length < 2 {
                return None;
            }
            let (d, rest) = body.split_at_checked(usize::from(length))?;
            body = rest;
            match d[1] {
                4 => {
                    if d.len() < 9 || d[5..8] != [0xe0, 1, 1] {
                        return None;
                    }
                    match d[2] {
                        0 if d[3] == 0 && d[4] == 3 && !seen => {
                            primary = true;
                            seen = true;
                        }
                        1 if seen && config[4] == 2 => primary = false,
                        _ => return None,
                    }
                }
                5 if primary => {
                    if d.len() != 7 {
                        return None;
                    }
                    let incoming = d[2] & 0x80 != 0;
                    let ep = Endpoint {
                        dci: (d[2] & 15) * 2 + u8::from(incoming),
                        packet: u16::from_le_bytes([d[4], d[5]]),
                        interval: d[6],
                    };
                    match (d[3], incoming) {
                        (3, true)
                            if events.is_none()
                                && (1..=64).contains(&ep.packet)
                                && xhci::interrupt_interval(speed, ep.interval).is_some() =>
                        {
                            events = Some(ep)
                        }
                        (2, _)
                            if speed == 3 && ep.packet == 512
                                || speed == 1 && matches!(ep.packet, 8 | 16 | 32 | 64) =>
                        {
                            let target = if incoming { &mut acl_in } else { &mut acl_out };
                            if target.replace(ep).is_some() {
                                return None;
                            }
                        }
                        _ => return None,
                    }
                }
                _ => {}
            }
        }
        Some(Self {
            events: events?,
            acl_in: acl_in?,
            acl_out: acl_out?,
        })
    }
}

/// USB HCI commands omit H4's packet indicator. Restrict all output to the
/// two parameterless local information queries defined in Core Vol. 4.
#[derive(Eq, PartialEq, Debug, Copy, Clone)]
pub enum Read {
    Version,
    Features,
}

impl Read {
    pub const fn command(self) -> [u8; 3] {
        [
            match self {
                Self::Version => 1,
                Self::Features => 3,
            },
            0x10,
            0,
        ]
    }

    pub const fn setup(self) -> [u8; 8] {
        [0x20, 0, 0, 0, 0, 0, 3, 0]
    }
}

#[derive(Eq, PartialEq, Debug, Copy, Clone)]
pub struct Version {
    pub hci: u8,
    pub revision: u16,
    pub manufacturer: u16,
    pub subversion: u16,
}

#[derive(Eq, PartialEq, Debug, Copy, Clone)]
pub enum Failure {
    Transfer,
    Timeout,
    Event,
    Controller(u8),
}

#[derive(Eq, PartialEq, Debug, Copy, Clone, Default)]
pub enum State {
    #[default]
    Idle,
    Queued,
    Reading,
    Complete {
        version: Version,
        le: bool,
    },
    Failed(Failure),
}

#[derive(Default)]
pub struct Inspection {
    state: State,
    control_done: bool,
    // Both allowed Command Complete events have a 12-byte parameter
    // block preceded by an event code and a length byte.
    event: [u8; 14],
    len: usize,
    pending: Option<Read>,
    deadline: u64,
    version: Option<Version>,
}

impl Inspection {
    pub fn state(&self) -> State {
        self.state
    }

    /// Invoke only after explicit consent for this exact USB generation.
    /// A changed port or failed query requires a fresh attachment.
    pub fn authorize(&mut self) -> bool {
        if self.state != State::Idle {
            return false;
        }
        self.state = State::Queued;
        true
    }

    /// Reject stale input even if its DMA completion is delivered after a pause.
    pub fn expire(&mut self, ms: u64) {
        if self.state == State::Reading && ms >= self.deadline {
            self.fail(Failure::Timeout);
        }
    }

    /// Check timeout and issue the next allowlisted request once.
    pub fn next_command(&mut self, ms: u64) -> Option<Read> {
        self.expire(ms);
        if self.state != State::Queued {
            return None;
        }
        let cmd = if self.version.is_none() {
            Read::Version
        } else {
            Read::Features
        };
        self.pending = Some(cmd);
        self.deadline = ms.saturating_add(2500);
        self.state = State::Reading;
        self.control_done = false;
        self.len = 0;
        self.event = [0; 14];
        Some(cmd)
    }

    fn fail(&mut self, error: Failure) {
        self.state = State::Failed(error);
        self.pending = None;
    }

    /// Transport error. The driver will retain all potentially live buffers.
    pub fn transfer_error(&mut self) {
        if self.pending.is_some() {
            self.fail(Failure::Transfer);
        }
    }

    pub fn control_complete(&mut self) {
        if self.pending.is_none() {
            return;
        }
        if self.control_done {
            self.fail(Failure::Transfer);
            return;
        }
        self.control_done = true;
        self.finish();
    }

    /// A short USB packet ends the event, a full fragment may continue.
    /// Never parse a partial success or trailing data as another event.
    pub fn interrupt(&mut self, fragment: &[u8], max_packet: u16) {
        let Some(cmd) = self.pending else {
            return;
        };
        let max = usize::from(max_packet);
        if max == 0
            || fragment.is_empty()
            || fragment.len() > max
            || fragment.len() > self.event.len() - self.len
        {
            self.fail(Failure::Event);
            return;
        }
        self.event[self.len..self.len + fragment.len()].copy_from_slice(fragment);
        self.len += fragment.len();
        let size = usize::from(self.event[1]) + 2;
        if self.event[0] != 14 || (self.len >= 2 && (self.len > size || size > self.event.len())) {
            self.fail(Failure::Event);
            return;
        }
        if self.len < size {
            if fragment.len() < max {
                self.fail(Failure::Event);
            }
            return;
        }
        let Ok((14, [1..=255, lo, hi, status, reply @ ..])) = hci::event(&self.event[..self.len])
        else {
            self.fail(Failure::Event);
            return;
        };
        if [*lo, *hi] != cmd.command()[..2] {
            self.fail(Failure::Event);
        } else if *status != 0 {
            self.fail(Failure::Controller(*status));
        } else if reply.len() != 8 {
            self.fail(Failure::Event);
        } else {
            self.finish();
        }
    }

    pub fn needs_interrupt(&self) -> bool {
        self.pending.is_some() && self.len < self.event.len()
    }

    fn finish(&mut self) {
        if !self.control_done || self.len != self.event.len() {
            return;
        }
        let data = &self.event[6..];
        match self.pending.take() {
            Some(Read::Version) => {
                self.version = Some(Version {
                    hci: data[0],
                    revision: u16::from_le_bytes([data[1], data[2]]),
                    manufacturer: u16::from_le_bytes([data[4], data[5]]),
                    subversion: u16::from_le_bytes([data[6], data[7]]),
                });
                self.state = State::Queued;
            }
            Some(Read::Features) => {
                if let Some(version) = self.version {
                    self.state = State::Complete {
                        version,
                        le: data[4] & 0x40 != 0,
                    };
                } else {
                    self.fail(Failure::Event);
                }
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests;
