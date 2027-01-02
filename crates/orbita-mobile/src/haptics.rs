//! An optional, session-scoped motor on a dedicated named VirtIO port.
//! 12-byte requests and replies are little-endian, fixed size, and allocation
//! free. A port alone is not proof of hardware. Only solicited replies count.

const MAGIC: &[u8; 4] = b"OHR1";
const PROBE_MS: u64 = 1000;
const TIMEOUT_MS: u64 = 3000;

/// Device token. A caller holding an old token cannot drive a replacement.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Device {
    generation: u32,
    /// The actuator can reproduce specific amplitudes.
    pub variable: bool,
}

/// A one-shot has a hardware deadline. There is no indefinite "on" action.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    /// One to 250 milliseconds. None uses the device default.
    Pulse {
        /// Duration in milliseconds.
        ms: u16,
        /// Specific amplitude in 1..=255 or the driver default.
        amplitude: Option<u8>,
    },
    /// Immediately stop the current one-shot.
    Cancel,
}

/// Bounded protocol state shared by PCI and MMIO transports.
#[derive(Default)]
pub struct Hub {
    serial: u32,
    pending: Option<(u64, Option<Action>)>,
    device: Option<Device>,
    last_reply: u64,
    probe_at: u64,
    pulse_at: u64,
    frame: [u8; 12],
    used: usize,
}

impl Hub {
    /// Invalidate all unsatisfied requests and all issued tokens.
    pub fn detach(&mut self) {
        *self = Self {
            serial: self.serial,
            ..Self::default()
        };
    }

    /// Latest confirmed actuator, if still fresh.
    pub fn device(&self, now: u64) -> Option<Device> {
        self.device
            .filter(|_| now.saturating_sub(self.last_reply) < TIMEOUT_MS)
    }

    /// Accept arbitrarily segmented replies. Ignore unrelated, replayed or
    /// malformed records, including unexpected values in reserved fields.
    pub fn input(&mut self, now: u64, bytes: &[u8]) {
        for &byte in bytes {
            if self.used < MAGIC.len() && byte != MAGIC[self.used] {
                self.used = usize::from(byte == MAGIC[0]);
                continue;
            }
            self.frame[self.used] = byte;
            self.used += 1;
            if self.used == self.frame.len() {
                self.used = 0;
                self.reply(now);
            }
        }
    }

    fn reply(&mut self, now: u64) {
        let Some((sent, _)) = self.pending else {
            return;
        };
        let [_, _, _, _, a, b, c, d, ok @ 0..=1, cap @ 0..=2, 0, 0] = self.frame else {
            return;
        };
        if u32::from_le_bytes([a, b, c, d]) != self.serial || now.saturating_sub(sent) >= TIMEOUT_MS
        {
            return;
        }
        self.pending = None;
        let variable = cap == 2;
        self.device = match (ok, cap) {
            (1, 1 | 2) => Some(
                self.device(now)
                    .filter(|v| v.variable == variable)
                    .unwrap_or(Device {
                        generation: self.serial,
                        variable,
                    }),
            ),
            _ => None,
        };
        self.last_reply = now;
        self.probe_at = now.saturating_add(PROBE_MS);
    }

    /// Pump presence queries only. A refused or dropped pulse is never replayed.
    pub fn poll(&mut self, now: u64, send: impl FnMut(&[u8]) -> bool) {
        if self
            .pending
            .is_some_and(|(sent, _)| now.saturating_sub(sent) >= TIMEOUT_MS)
        {
            self.detach();
        }
        if self.pending.is_none() && now >= self.probe_at && !self.send(now, None, send) {
            self.probe_at = now.saturating_add(50);
        }
    }

    /// True means the transport took the request, not that a physical motor
    /// ran. A cancellation may supersede both a query and an in-flight pulse.
    /// Pulses may replace a presence query but cannot form a backlog.
    pub fn submit(
        &mut self,
        now: u64,
        device: Device,
        action: Action,
        send: impl FnMut(&[u8]) -> bool,
    ) -> bool {
        if self.device(now) != Some(device) {
            return false;
        }
        if let Action::Pulse { ms, amplitude } = action {
            if !(1..=250).contains(&ms)
                || amplitude == Some(0)
                || (!device.variable && amplitude.is_some())
                || now < self.pulse_at
                || matches!(self.pending, Some((_, Some(_))))
            {
                return false;
            }
            if !self.send(now, Some(action), send) {
                return false;
            }
            // Include a quiet interval even for maximum-duration pulses.
            self.pulse_at = now.saturating_add((u64::from(ms) + 30).max(100));
            true
        } else {
            self.send(now, Some(action), send)
        }
    }

    fn send(
        &mut self,
        now: u64,
        action: Option<Action>,
        mut send: impl FnMut(&[u8]) -> bool,
    ) -> bool {
        let Some(id) = self.serial.checked_add(1) else {
            return false;
        };
        let mut bytes = [0; 12];
        bytes[..4].copy_from_slice(b"OHV1");
        bytes[4..8].copy_from_slice(&id.to_le_bytes());
        match action {
            Some(Action::Pulse { ms, amplitude }) => {
                bytes[8..10].copy_from_slice(&ms.to_le_bytes());
                bytes[10] = amplitude.unwrap_or(0);
                bytes[11] = 1;
            }
            Some(Action::Cancel) => bytes[11] = 2,
            None => (),
        }
        if !send(&bytes) {
            return false;
        }
        self.serial = id;
        self.pending = Some((now, action));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PULSE: Action = Action::Pulse {
        ms: 80,
        amplitude: Some(150),
    };

    fn attach(hub: &mut Hub, now: u64, cap: u8) -> Device {
        let seq = hub.serial + 1;
        hub.poll(now, |request| {
            assert_eq!(&request[..4], b"OHV1");
            assert_eq!(request[4..8], seq.to_le_bytes());
            assert_eq!(request[8..], [0; 4]);
            true
        });
        let mut ack = *b"OHR1\0\0\0\0\x01\0\0\0";
        ack[4..8].copy_from_slice(&seq.to_le_bytes());
        ack[9] = cap;
        for part in ack.chunks(3) {
            hub.input(now, part);
        }
        hub.device(now).unwrap()
    }

    #[test]
    fn only_solicited_valid_fresh_replies_expose_a_motor() {
        let mut h = Hub::default();
        h.input(0, b"OHR1\0\0\0\0\x01\x02\0\0");
        h.poll(0, |_| true);
        h.input(0, b"xOOHR1\x02\0\0\0\x01\x02\0\0");
        h.input(0, b"OHR1\x01\0\0\0\x01\x02\0\x01");
        h.input(0, b"OHR1\x01\0\0\0\x01\x03\0\0");
        assert_eq!(h.device(0), None);
        h.input(1, b"OHR1\x01\0\0\0\x01\0\0\0");
        h.input(2, b"OHR1\x01\0\0\0\x01\x02\0\0");
        assert_eq!(h.device(2), None);
        let old = attach(&mut h, 1001, 2);
        h.poll(2001, |_| true);
        h.input(5001, b"OHR1\x03\0\0\0\x01\x02\0\0");
        assert_eq!(h.device(5001), None);
        let current = attach(&mut h, 5002, 2);
        assert_ne!(old, current);
        h.detach();
        let next = attach(&mut h, 5003, 2);
        assert_ne!(current, next);
        assert!(!h.submit(5004, current, PULSE, |_| panic!()));
    }

    #[test]
    fn one_shot_is_not_replayed_and_cancel_preempts_delayed_ack() {
        let mut h = Hub::default();
        let motor = attach(&mut h, 0, 2);
        assert!(motor.variable);
        assert!(!h.submit(1, motor, PULSE, |_| false));
        h.poll(2, |_| panic!());
        assert!(h.submit(3, motor, PULSE, |b| b == b"OHV1\x02\0\0\0\x50\0\x96\x01"));
        assert!(!h.submit(4, motor, PULSE, |_| panic!()));
        assert!(h.submit(5, motor, Action::Cancel, |b| b
            == b"OHV1\x03\0\0\0\0\0\0\x02"));
        h.input(6, b"OHR1\x02\0\0\0\0\0\0\0OHR1\x03\0\0\0\x01\x02\0\0");
        assert_eq!(h.device(7), Some(motor));
        assert!(!h.submit(112, motor, PULSE, |_| panic!()));
        assert!(h.submit(113, motor, PULSE, |_| true));
        h.input(114, b"OHR1\x04\0\0\0\0\x02\0\0");
        assert_eq!(h.device(114), None);
        h.poll(115, |_| panic!());
        assert!(!h.submit(115, motor, PULSE, |_| panic!()));
    }

    #[test]
    fn fixed_motor_rejects_invalid_parameters_and_pulse_overrides_probe() {
        let mut h = Hub::default();
        let motor = attach(&mut h, 0, 1);
        assert!(!motor.variable);
        for (ms, amplitude) in [(0, None), (251, None), (1, Some(0)), (250, Some(1))] {
            assert!(!h.submit(1, motor, Action::Pulse { ms, amplitude }, |_| panic!()));
        }
        h.poll(1000, |_| true);
        assert!(h.submit(
            1001,
            motor,
            Action::Pulse {
                ms: 250,
                amplitude: None
            },
            |b| b == b"OHV1\x03\0\0\0\xfa\0\0\x01"
        ));
        // No retry while awaiting an ack, even once the hardware timer elapses.
        assert!(!h.submit(1500, motor, PULSE, |_| panic!()));
        h.poll(4001, |b| b[11] == 0);
        assert_eq!(h.device(4001), None);
    }
}
