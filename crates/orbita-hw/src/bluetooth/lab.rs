//! A single unpaired, synthetic LE mouse for a dedicated H4 test port.
//! Never attach this session to a physical transport. Hardware pairing,
//! authorization and secure key storage are outside this test profile.
use super::{
    gatt::HidMouse,
    hci::{self, AttRx, Frame, H4Rx, Peer},
};
use crate::usb_hid::mouse::Motion;
use alloc::{collections::VecDeque, vec};

const LAB: Peer = Peer {
    random: false,
    address: [0x69, 0, 0, 0, 0, 2],
};
const TIMEOUT: u64 = 5_000;
const QUEUE: usize = 32;

// HCI commands are little-endian. Keep only one command and one ATT
// transaction outstanding. No picking the first device encountered.
const INIT: &[(u16, &[u8])] = &[
    (0x0c03, &[]),                             // Reset
    (0x0c01, &[0x10, 0, 0, 0, 0, 0, 0, 0x20]), // Disconnection + LE Meta
    (0x2001, &[3, 0, 0, 0, 0, 0, 0, 0]),       // Connection Complete and Advertising Report
    (0x2002, &[]),                             // LE Read Buffer Size v1
    (0x200b, &[0, 16, 0, 16, 0, 0, 0]),        // passive scan
    (0x200c, &[1, 1]),                         // enable, filter duplicates
];
const CONNECT: [u8; 25] = [
    16, 0, 16, 0, 0, 0, // scan interval/window, use public address
    0x69, 0, 0, 0, 0, 2, 0, // peer, own address type
    24, 0, 40, 0, 0, 0, 244, 1, 0, 0, 0, 0, // 30–50 ms, no latency, timeout 5s
];

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
enum Phase {
    Init(usize),
    Scan,
    Stop,
    Connect,
    Connecting,
    Discover,
    Ready,
    Closed,
}

impl Phase {
    fn command(self) -> Option<(u16, &'static [u8])> {
        match self {
            Self::Init(n) => INIT.get(n).copied(),
            Self::Stop => Some((0x200c, &[0, 0])),
            Self::Connect => Some((0x200d, &CONNECT)),
            _ => None,
        }
    }
}

/// Status deliberately omits addresses, button states and motion data.
#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub enum Status {
    Starting,
    Scanning,
    Connecting,
    Discovering,
    Ready,
    Closed,
}

struct Session {
    phase: Phase,
    sent: bool,
    deadline: u64,
    link: Option<AttRx>,
    credit: bool,
    client: HidMouse,
    reports: VecDeque<Motion>,
    buttons: u8,
}

impl Session {
    fn advance(&mut self, now: u64, phase: Phase) {
        self.phase = phase;
        self.sent = false;
        self.deadline = now.saturating_add(if phase == Phase::Scan {
            12_000
        } else {
            TIMEOUT
        });
    }

    fn close(&mut self) {
        self.phase = Phase::Closed;
        self.link = None;
        self.reports.clear();
        self.buttons = 0;
        self.client = HidMouse::default();
    }

    fn send(&mut self, transmit: impl FnOnce(&[u8]) -> bool) {
        if self.sent {
            return;
        }
        if let Some((op, payload)) = self.phase.command() {
            let mut command = vec![1, op as u8, (op >> 8) as u8, payload.len() as u8];
            command.extend_from_slice(payload);
            self.sent = transmit(&command);
        } else if self.phase == Phase::Discover && self.credit {
            let Some(link) = &self.link else {
                self.close();
                return;
            };
            let Some(pdu) = self
                .client
                .request()
                .and_then(|a| hci::acl(link.handle(), &a).ok())
            else {
                self.close();
                return;
            };
            let mut frame = vec![2];
            frame.extend_from_slice(&pdu);
            if transmit(&frame) {
                self.sent = true;
                self.credit = false;
            }
        }
    }

    fn event(&mut self, now: u64, code: u8, parameters: &[u8]) -> Option<()> {
        use Phase::*;
        match (code, parameters) {
            (0x0e, [1..=255, lo, hi, 0, data @ ..]) if self.sent => {
                let (op, _) = self.phase.command()?;
                if op != u16::from_le_bytes([*lo, *hi]) {
                    return None;
                }
                if op == 0x2002 {
                    let [a, b, 1..=255] = *data else {
                        return None;
                    };
                    if u16::from_le_bytes([a, b]) < 27 {
                        return None;
                    }
                    self.credit = true;
                } else if !data.is_empty() {
                    return None;
                }
                let next = match self.phase {
                    Init(n) if n + 1 == INIT.len() => Scan,
                    Init(n) => Init(n + 1),
                    Stop => Connect,
                    _ => return None,
                };
                self.advance(now, next);
            }
            (0x3e, [2, ..]) if matches!(self.phase, Scan | Stop) => {
                if hci::advertises_mouse(LAB, parameters).ok()? && self.phase == Scan {
                    self.advance(now, Stop);
                }
            }
            (0x0f, [0, 1..=255, 0x0d, 0x20]) if self.phase == Connect && self.sent => {
                self.advance(now, Connecting)
            }
            (0x3e, [1, 0, lo, hi, 0, 0, body @ ..])
                if self.phase == Connecting && body.len() == 13 =>
            {
                let interval = u16::from_le_bytes([body[6], body[7]]);
                let timeout = u16::from_le_bytes([body[10], body[11]]);
                if body[..6] != LAB.address
                    || !(24..=40).contains(&interval)
                    || body[8..10] != [0, 0]
                    || timeout != 500
                    || body[12] > 7
                {
                    return None;
                }
                self.link = Some(AttRx::new(u16::from_le_bytes([*lo, *hi])).ok()?);
                self.advance(now, Discover);
            }
            (0x13, [1, lo, hi, 1, 0])
                if matches!(self.phase, Discover | Ready)
                    && self
                        .link
                        .as_ref()
                        .is_some_and(|link| u16::from_le_bytes([*lo, *hi]) == link.handle())
                    && !self.credit =>
            {
                self.credit = true
            }
            // Disconnection, link loss, authentication requests or unknown
            // controller state always revoke the entire input path.
            _ => return None,
        }
        Some(())
    }

    fn frame(&mut self, now: u64, packet: Frame<'_>) -> Option<()> {
        match packet {
            Frame::Event(bytes) => {
                let (code, data) = hci::event(bytes).ok()?;
                self.event(now, code, data)
            }
            Frame::Acl(bytes)
                if self.phase == Phase::Ready
                    || self.phase == Phase::Discover
                        && (self.sent || self.client.partial_subscriptions() != 0) =>
            {
                let Some(pdu) = self.link.as_mut()?.push(bytes).ok()? else {
                    return Some(());
                };
                if self.phase == Phase::Discover {
                    if self.client.early_notification(pdu) {
                        return Some(());
                    }
                    if !self.sent {
                        return None;
                    }
                }
                if let Some(motion) = self.client.receive(pdu).ok()? {
                    // Coalesce only moves with identical button states. Button
                    // edges are delivered to separate GUI frames in order.
                    if let Some(last) = self
                        .reports
                        .back_mut()
                        .filter(|m| m.buttons == motion.buttons)
                        && let (Some(dx), Some(dy), Some(wheel)) = (
                            last.dx.checked_add(motion.dx),
                            last.dy.checked_add(motion.dy),
                            last.wheel.checked_add(motion.wheel),
                        )
                    {
                        *last = Motion {
                            buttons: motion.buttons,
                            dx,
                            dy,
                            wheel,
                        };
                    } else if self.reports.len() < QUEUE {
                        self.reports.push_back(motion);
                    } else {
                        return None;
                    }
                }
                if self.phase == Phase::Discover {
                    let next = if self.client.ready() {
                        Phase::Ready
                    } else {
                        Phase::Discover
                    };
                    self.advance(now, next);
                }
                Some(())
            }
            _ => None,
        }
    }
}

/// One generation of the named virtual mouse port. A new generation
/// requires a new session and a complete new discovery and subscription.
pub struct VirtualMouse {
    rx: H4Rx,
    partial: Option<u64>,
    session: Session,
}

impl VirtualMouse {
    pub fn new(ms: u64) -> Self {
        Self {
            rx: H4Rx::default(),
            partial: None,
            session: Session {
                phase: Phase::Init(0),
                sent: false,
                deadline: ms.saturating_add(TIMEOUT),
                link: None,
                credit: false,
                client: HidMouse::default(),
                reports: VecDeque::new(),
                buttons: 0,
            },
        }
    }

    pub fn status(&self) -> Status {
        match self.session.phase {
            Phase::Init(_) => Status::Starting,
            Phase::Scan | Phase::Stop => Status::Scanning,
            Phase::Connect | Phase::Connecting => Status::Connecting,
            Phase::Discover => Status::Discovering,
            Phase::Ready => Status::Ready,
            Phase::Closed => Status::Closed,
        }
    }

    fn live(&mut self, ms: u64) -> bool {
        if self.session.phase == Phase::Closed {
            return false;
        }
        if self.session.phase != Phase::Ready && ms >= self.session.deadline
            || self.partial.is_some_and(|deadline| ms >= deadline)
        {
            self.session.close();
            return false;
        }
        true
    }

    /// Consume H4 fragments. Malformed or out-of-order replies cannot
    /// trigger an automatic retry, even on a still-connected port.
    pub fn receive(&mut self, ms: u64, fragment: &[u8]) {
        if !self.live(ms) {
            return;
        }
        for &byte in fragment {
            match self.rx.push(byte) {
                Ok(Some(packet)) => {
                    if self.session.frame(ms, packet).is_none() {
                        self.session.close();
                        break;
                    }
                    // One deadline from the first H4 byte to the complete
                    // ATT message. Neither continuations nor HCI events
                    // (e.g. controller credits) may extend this deadline.
                    if !self.session.link.as_ref().is_some_and(AttRx::pending) {
                        self.partial = None;
                    }
                }
                Ok(None) => {
                    self.partial.get_or_insert(ms.saturating_add(TIMEOUT));
                }
                Err(_) => {
                    self.session.close();
                    break;
                }
            }
        }
    }

    /// Make at most one nonblocking attempt to send pending work.
    pub fn poll(&mut self, ms: u64, transmit: impl FnOnce(&[u8]) -> bool) {
        // Finish a possible early notification before starting the next
        // write. An unsolicited fragment must never become its reply.
        if self.live(ms)
            && (self.partial.is_none() || self.session.client.partial_subscriptions() == 0)
        {
            self.session.send(transmit);
        }
    }

    /// Consume one input transition, retaining held buttons on idle frames.
    pub fn sample(&mut self) -> Option<Motion> {
        if self.session.phase != Phase::Ready {
            return None;
        }
        let motion = self.session.reports.pop_front().unwrap_or(Motion {
            buttons: self.session.buttons,
            ..Motion::default()
        });
        self.session.buttons = motion.buttons;
        Some(motion)
    }
}

#[cfg(test)]
mod tests;
