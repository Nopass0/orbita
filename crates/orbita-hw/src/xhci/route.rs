//! USB 2.0 paths within one xHCI root port (xHCI 1.2 section 6.2.2). Keep
//! downstream topology separate from the root port and the controller.
use super::{HubStatus, PortAction, RootPort};
use core::fmt;

/// The default route denotes a directly connected device. A path can
/// traverse at most five hubs before the device at the seventh USB tier.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Route {
    hops: u32,
    tt: u16,
    depth: u8,
}

impl Route {
    /// True only for a device physically attached to a controller root port.
    pub const fn direct(self) -> bool {
        self.depth == 0
    }

    /// Do not accept a sixth external hub. Using it would truncate a branch.
    pub const fn can_host_hub(self) -> bool {
        self.depth < 5
    }

    /// Add one downstream port. Speeds are xHCI IDs, not USB class codes.
    /// A full-speed hub below a high-speed hub shares its upstream TT with
    /// all of its children. A high-speed hub starts its own translation.
    pub fn child(self, slot: u8, speed: u8, port: u8, child_speed: u8) -> Option<Self> {
        if !self.can_host_hub() || slot == 0 || !(1..=15).contains(&port) {
            return None;
        }
        let tt = match (speed, child_speed) {
            (1, 1 | 2) => self.tt,
            (3, 1 | 2) => u16::from(slot) | (u16::from(port) << 8),
            (3, 3) => 0,
            _ => return None,
        };
        Some(Self {
            hops: self.hops | (u32::from(port) << (4 * self.depth)),
            tt,
            depth: self.depth + 1,
        })
    }

    /// Does the candidate route traverse the specified port of this hub?
    /// Compare the complete prefix. Slot IDs can be reused on hotplug.
    /// The caller must check the root port and controller independently.
    pub fn leads_to(self, port: u8, candidate: Self) -> bool {
        if self.depth >= candidate.depth || !(1..=15).contains(&port) {
            return false;
        }
        let shift = self.depth * 4;
        candidate.hops & ((1 << (shift + 4)) - 1) == self.hops | (u32::from(port) << shift)
    }

    /// The low 20 bits of xHCI Slot Context DWORD 0.
    pub const fn bits(self) -> u32 {
        self.hops
    }

    /// TT Hub Slot ID and TT Port Number, for Slot Context DWORD 2.
    /// This does not include the hub's own Think Time field.
    pub const fn translator(self) -> u32 {
        self.tt as u32
    }
}

impl fmt::Display for Route {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for i in 0..self.depth {
            write!(f, ".{}", (self.hops >> (i * 4)) & 15)?;
        }
        Ok(())
    }
}

/// Retry budget for one downstream port. Resetting a port can trigger
/// another hub interrupt even when the device has not been replaced.
#[derive(Clone, Copy, Default)]
pub struct Downstream(RootPort);

impl Downstream {
    /// Gate recovery polling for a halted input interface. Once exhausted,
    /// the host waits for a real connection change before querying again.
    pub fn may_retry(self) -> bool {
        self.0.attempts < RootPort::MAX_ATTEMPTS
    }

    /// Normalize USB 2 hub status into the three PORTSC facts used by the
    /// root policy. C_PORT_RESET is not C_PORT_CONNECTION. An overcurrent
    /// is treated as disconnected even while the contact is still closed.
    pub fn observe(&mut self, status: HubStatus, attached: bool, input_halted: bool) -> PortAction {
        let connected = u32::from(status.connected());
        let enabled = u32::from(status.speed().is_some()) << 1;
        let changed = (status.0 & (1 << 16)) << 1;
        self.0
            .observe(connected | enabled | changed, attached, input_halted)
    }

    /// Stop resetting an unsupported device until it is physically replaced.
    pub fn stop(&mut self) {
        self.0.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;

    #[test]
    fn unsupported_devices_ignore_reset_irqs_until_connection_change() {
        let mut port = Downstream::default();
        let connect = HubStatus(1 | (1 << 16));
        let reset = HubStatus(3 | (1 << 20));
        assert_eq!(port.observe(connect, false, false), PortAction::Enumerate);
        port.stop();
        for _ in 0..64 {
            assert!(!port.may_retry());
            assert_eq!(port.observe(reset, false, false), PortAction::Idle);
            assert_eq!(port.observe(HubStatus(3), false, false), PortAction::Idle);
        }
        assert_eq!(port.observe(connect, false, false), PortAction::Enumerate);
        assert_eq!(port.observe(reset, true, false), PortAction::Keep);
        // Both unplug and replug may occur between scans.
        assert_eq!(
            port.observe(HubStatus(0x10003), true, false),
            PortAction::Enumerate
        );
        assert_eq!(
            port.observe(HubStatus(3 | 8), true, false),
            PortAction::Idle
        );
    }

    #[test]
    fn inactive_hid_retries_are_bounded_and_independent_per_downstream_port() {
        let mut broken = Downstream::default();
        let mut peer = Downstream::default();
        let stable = HubStatus(3);
        assert_eq!(broken.observe(stable, false, false), PortAction::Enumerate);
        for _ in 0..2 {
            assert!(broken.may_retry());
            assert_eq!(broken.observe(stable, true, true), PortAction::Enumerate);
        }
        assert!(!broken.may_retry());
        assert_eq!(broken.observe(stable, true, true), PortAction::Keep);
        assert_eq!(peer.observe(stable, false, false), PortAction::Enumerate);
        peer.stop();
        assert_eq!(peer.observe(HubStatus(0), false, false), PortAction::Idle);
        assert!(peer.may_retry());
        assert!(!broken.may_retry());
    }

    #[test]
    fn paths_are_little_endian_and_never_carry_into_speed_or_mtt() {
        let mut path = Route::default();
        assert!(path.direct());
        assert_eq!(format!("6{path}"), "6");
        for port in [2, 3, 8, 10, 15] {
            assert!(path.can_host_hub());
            path = path.child(1, 3, port, 3).unwrap();
            assert!(!path.direct());
            assert_eq!(path.translator(), 0);
        }
        assert_eq!(path.bits(), 0xfa832);
        assert_eq!(format!("6{path}"), "6.2.3.8.10.15");
        assert!(!path.can_host_hub());
        assert!(path.child(1, 3, 1, 1).is_none());
        assert!(!path.leads_to(2, path));
    }

    #[test]
    fn translation_uses_the_first_full_speed_branch_on_the_nearest_high_speed_hub() {
        let root = Route::default();
        let high = root.child(1, 3, 8, 3).unwrap();
        let full = high.child(4, 3, 6, 1).unwrap();
        let nested = full.child(5, 1, 1, 1).unwrap();
        let mouse = nested.child(6, 1, 9, 2).unwrap();
        assert_eq!(high.translator(), 0);
        assert_eq!(full.translator(), 0x604);
        assert_eq!(mouse.translator(), 0x604);
        assert_eq!(mouse.bits(), 0x9168);
        assert_eq!(root.child(1, 1, 8, 2).unwrap().translator(), 0);
        assert_eq!(high.child(4, 3, 3, 2).unwrap().translator(), 0x304);
    }

    #[test]
    fn detaching_a_branch_matches_descendants_but_never_peers_or_ancestors() {
        let root = Route::default();
        let a = root.child(1, 1, 2, 1).unwrap();
        let b = root.child(1, 1, 3, 1).unwrap();
        let child = a.child(2, 1, 1, 1).unwrap();
        let peer = b.child(3, 1, 1, 1).unwrap();
        let mouse = child.child(4, 1, 7, 2).unwrap();
        assert!(root.leads_to(2, a));
        assert!(root.leads_to(2, mouse));
        assert!(a.leads_to(1, child));
        assert!(a.leads_to(1, mouse));
        assert!(!a.leads_to(1, peer));
        assert!(!a.leads_to(1, root));
        assert!(!root.leads_to(3, mouse));
        assert!(!child.leads_to(7, a));
    }

    #[test]
    fn invalid_upstream_and_port_combinations_are_rejected() {
        let root = Route::default();
        for (slot, parent, port, child) in [
            (0, 3, 1, 2),
            (1, 3, 0, 1),
            (2, 3, 16, 1),
            (3, 2, 1, 2),
            (4, 1, 2, 3),
            (5, 3, 1, 4),
            (6, 4, 1, 1),
            (7, 3, 8, 0),
        ] {
            assert!(root.child(slot, parent, port, child).is_none());
        }
    }
}
