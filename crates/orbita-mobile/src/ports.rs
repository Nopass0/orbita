//! Shared VirtIO console discovery for the MMIO and PCI drivers.
//! Port zero is reserved. Only complete, recognized names can open a channel.

const DEVICE_READY: u16 = 0;
const PORT_ADD: u16 = 1;
const PORT_REMOVE: u16 = 2;
const PORT_READY: u16 = 3;
const PORT_OPEN: u16 = 6;
const PORT_NAME: u16 = 7;

/// An explicitly identified service. Virtual modems and physical modems
/// have separate port names so the UI can identify simulated calls.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Service {
    /// A software 3GPP AT modem used in the Orbita virtual machine.
    SimulatedModem,
    /// An explicitly attached external AT modem.
    Modem,
    /// A source of timestamped device measurements in the virtual machine.
    Sensors,
    /// Bounded one-shot feedback on a dedicated actuator channel.
    Haptics,
    /// Virtual camera input.
    Camera,
    /// A local VM-to-VM transfer link with explicit receiver consent.
    Nearby,
    /// Isolated controller fixture. No physical wireless access.
    #[cfg(feature = "bluetooth-lab")]
    BluetoothLab,
}

fn identify(bytes: &[u8]) -> Option<Service> {
    match bytes.strip_suffix(&[0]).unwrap_or(bytes) {
        b"org.orbita.modem.sim.v1" => Some(Service::SimulatedModem),
        b"org.orbita.modem.at.v1" => Some(Service::Modem),
        b"org.orbita.sensors.v1" => Some(Service::Sensors),
        b"org.orbita.haptics.v1" => Some(Service::Haptics),
        b"org.orbita.camera.v1" => Some(Service::Camera),
        b"org.orbita.nearby.v1" => Some(Service::Nearby),
        #[cfg(feature = "bluetooth-lab")]
        b"org.orbita.lab.hci.h4.mouse.v1" => Some(Service::BluetoothLab),
        _ => None,
    }
}

/// Discovery and session state for one nonzero port.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct State {
    attached: bool,
    service: Option<Service>,
    host_open: bool,
    guest_open: bool,
    generation: u64,
}

/// The fixed eight-byte control record. NAME messages carry a suffix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Message {
    port: u32,
    event: u16,
    value: u16,
}

impl Message {
    /// Initial request for port announcements.
    pub fn ready() -> Self {
        Self {
            port: u32::MAX,
            event: DEVICE_READY,
            value: 1,
        }
    }

    /// Controller-local port number from the wire.
    pub fn port(self) -> u32 {
        self.port
    }

    /// Serialize the complete fixed header.
    pub fn encode(self) -> [u8; 8] {
        let mut data = [0u8; 8];
        data[..4].copy_from_slice(&self.port.to_le_bytes());
        data[4..6].copy_from_slice(&self.event.to_le_bytes());
        data[6..].copy_from_slice(&self.value.to_le_bytes());
        data
    }
    /// Parse a complete control buffer, keeping any trailing service name.
    pub fn parse(data: &[u8]) -> Option<(Self, &[u8])> {
        let (h, rest) = data.split_at_checked(8)?;
        Some((
            Self {
                port: u32::from_le_bytes(h[..4].try_into().ok()?),
                event: u16::from_le_bytes(h[4..6].try_into().ok()?),
                value: u16::from_le_bytes(h[6..8].try_into().ok()?),
            },
            rest,
        ))
    }
}

impl State {
    /// Stable while one connection is open. A close invalidates its outstanding work.
    pub fn generation(self) -> u64 {
        self.generation
    }

    /// Discard this session when the channel becomes unavailable.
    pub fn detach(&mut self) {
        *self = Self {
            generation: self.generation.wrapping_add(1),
            ..Default::default()
        };
    }

    /// Only return a service when both the host and guest have opened the port.
    pub fn active(self) -> Option<Service> {
        (self.attached && self.host_open && self.guest_open)
            .then_some(self.service)
            .flatten()
    }
    /// Consume a discovery or hotplug event. Send any reply on the control queue.
    pub fn receive(&mut self, request: Message, data: &[u8]) -> Option<Message> {
        let respond = |event, value| {
            Some(Message {
                port: request.port,
                event,
                value,
            })
        };
        let before = self.active();
        let reply = match request.event {
            PORT_ADD => {
                *self = Self {
                    attached: true,
                    generation: self.generation.wrapping_add(1),
                    ..Default::default()
                };
                respond(PORT_READY, 1)
            }
            PORT_REMOVE => {
                self.detach();
                None
            }
            PORT_OPEN if self.attached && request.value <= 1 => {
                self.host_open = request.value != 0;
                None
            }
            PORT_NAME if self.attached => {
                let was_open = self.guest_open;
                self.service = identify(data);
                self.guest_open = self.service.is_some();
                if was_open != self.guest_open {
                    respond(PORT_OPEN, self.guest_open as u16)
                } else {
                    None
                }
            }
            _ => None,
        };
        if self.active() != before {
            self.generation = self.generation.wrapping_add(1);
        }
        reply
    }
}

/// Queue numbers 0/1 are reserved for port 0 even on a controller
/// whose only connected device is the modem on port 1.
pub fn queues(port: u8) -> (u16, u16) {
    let base = if port == 0 {
        0
    } else {
        2 + u16::from(port) * 2
    };
    (base, base + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(event: u16, value: u16) -> Message {
        Message {
            port: 1,
            event,
            value,
        }
    }

    #[test]
    fn an_unrelated_console_and_trailing_garbage_never_receive_modem_commands() {
        let mut p = State::default();
        p.receive(event(PORT_NAME, 0), b"org.orbita.modem.sim.v1");
        p.receive(event(PORT_OPEN, 1), &[]);
        assert_eq!(p.active(), None);
        assert_eq!(
            p.receive(event(PORT_ADD, 1), &[]),
            Some(event(PORT_READY, 1))
        );
        p.receive(event(PORT_OPEN, 1), &[]);
        for name in [
            b"org.qemu.guest_agent.0" as &[u8],
            b"org.orbita.modem.sim.v1\0evil",
            b"org.orbita.modem",
            b"",
        ] {
            assert_eq!(p.receive(event(PORT_NAME, 0), name), None);
            assert_eq!(p.active(), None);
        }
        assert_eq!(
            p.receive(event(PORT_NAME, 0), b"org.orbita.modem.sim.v1\0"),
            Some(event(PORT_OPEN, 1))
        );
        assert_eq!(p.active(), Some(Service::SimulatedModem));
        assert_eq!(
            p.receive(event(PORT_NAME, 0), b"org.example"),
            Some(event(PORT_OPEN, 0))
        );
        assert_eq!(p.active(), None);
    }

    #[test]
    fn announcement_order_and_port_reuse_have_distinct_generations() {
        let mut p = State::default();
        p.receive(event(PORT_ADD, 1), &[]);
        p.receive(event(PORT_NAME, 0), b"org.orbita.modem.at.v1");
        assert_eq!(p.active(), None);
        p.receive(event(PORT_OPEN, 1), &[]);
        let first = p.generation;
        assert_eq!(p.active(), Some(Service::Modem));
        p.receive(event(PORT_OPEN, 0), &[]);
        assert_eq!(p.active(), None);
        p.receive(event(PORT_OPEN, 1), &[]);
        assert_ne!(p.generation, first);
        p.receive(event(PORT_REMOVE, 0), &[]);
        assert_eq!(p.active(), None);
        p.receive(event(PORT_ADD, 1), &[]);
        p.receive(event(PORT_OPEN, 1), &[]);
        assert_eq!(p.active(), None);
        p.receive(event(PORT_NAME, 0), b"org.orbita.sensors.v1");
        assert_eq!(p.active(), Some(Service::Sensors));
    }

    #[test]
    fn camera_never_opens_before_peer_and_reconnect_discards_the_old_name() {
        assert_eq!(Message::ready().encode(), [255, 255, 255, 255, 0, 0, 1, 0]);
        let mut state = State::default();
        state.receive(event(PORT_ADD, 1), &[]);
        state.receive(event(PORT_NAME, 0), b"org.orbita.camera.v1");
        assert!(state.active().is_none());
        state.receive(event(PORT_OPEN, 1), &[]);
        assert_eq!(state.active(), Some(Service::Camera));
        let generation = state.generation();
        state.detach();
        assert_ne!(state.generation(), generation);
        state.receive(event(PORT_OPEN, 1), &[]);
        assert!(state.active().is_none());
    }

    #[test]
    fn hci_has_a_dedicated_name_only_in_the_test_profile() {
        for name in [
            b"org.orbita.hci.h4.mouse.v1" as &[u8],
            b"org.orbita.lab.hci.h4.mouse.v1.extra",
            b"org.orbita.lab.hci.h4.mouse.v1\0alias",
            b"org.orbita.lab.hci.h4.mouse.v2",
        ] {
            assert_eq!(identify(name), None);
        }
        let s = identify(b"org.orbita.lab.hci.h4.mouse.v1");
        #[cfg(feature = "bluetooth-lab")]
        assert_eq!(s, Some(Service::BluetoothLab));
        #[cfg(not(feature = "bluetooth-lab"))]
        assert_eq!(s, None);
    }

    #[test]
    fn haptics_requires_its_own_complete_channel_name() {
        assert_eq!(identify(b"org.orbita.haptics.v1\0"), Some(Service::Haptics));
        assert_eq!(identify(b"org.orbita.haptics.v1.test"), None);
        assert_eq!(identify(b"org.orbita.haptics.v1\0alias"), None);
    }

    #[test]
    fn console_framing_has_reserved_queue_numbers_and_a_little_endian_header() {
        assert_eq!(queues(0), (0, 1));
        assert_eq!(queues(1), (4, 5));
        assert_eq!(queues(3), (8, 9));
        assert_eq!(queues(4), (10, 11));
        assert_eq!(identify(b"org.orbita.nearby.v1"), Some(Service::Nearby));
        assert_eq!(identify(b"org.orbita.nearby.v1.test"), None);
        let event = Message {
            port: 258,
            event: PORT_READY,
            value: 1,
        };
        let packet = event.encode();
        assert_eq!(packet, [2, 1, 0, 0, 3, 0, 1, 0]);
        for n in 0..8 {
            assert!(Message::parse(&packet[..n]).is_none())
        }
        assert_eq!(Message::parse(&packet), Some((event, &[][..])));
    }
}
