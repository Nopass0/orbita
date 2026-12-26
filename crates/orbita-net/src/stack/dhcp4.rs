//! DHCPv4 timers, network reconfiguration and Ethernet carrier changes.

use super::{ArpCache, InterfaceKind, Ipv4Address, NetworkStack};
use crate::dhcp::{CLIENT_PORT, DhcpAction, DhcpClient, DhcpState, SERVER_PORT};

#[derive(Debug, Clone, Copy)]
struct Lease {
    rebind: u64,
    expires: u64,
}

#[derive(Default, Debug)]
pub(super) struct Timers {
    pub(super) next: Option<u64>,
    lease: Option<Lease>,
    attempt: u8,
}

impl Timers {
    fn retry(&mut self, now: u64, xid: u32) {
        // RFC 2131 section 4.1. Different MACs and monotonic clock samples
        // stagger clients even when many guests start simultaneously.
        let base_ms = 4000u64 << self.attempt.min(4);
        let seed = xid
            .wrapping_add(now as u32)
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        let delay = (base_ms - 1000 + u64::from(seed % 2001)).min(64_000);
        self.next = Some(now.saturating_add(delay));
        self.attempt = self.attempt.saturating_add(1);
    }

    fn bound(now: u64, lease: Option<u32>, renewal: Option<u32>, rebind: Option<u32>) -> Self {
        let Some(seconds) = lease.filter(|s| *s != u32::MAX && *s > 0) else {
            return Self::default();
        };
        let total = u64::from(seconds) * 1000;
        let millis = |s: u32| u64::from(s) * 1000;
        let mut t1 = renewal.map(millis).unwrap_or(total / 2);
        let mut t2 = rebind.map(millis).unwrap_or(total * 7 / 8);
        if t1 == 0 || t1 >= t2 || t2 >= total {
            t1 = total / 2;
            t2 = total * 7 / 8;
        }
        Self {
            next: Some(now.saturating_add(t1)),
            lease: Some(Lease {
                rebind: now.saturating_add(t2),
                expires: now.saturating_add(total),
            }),
            attempt: 0,
        }
    }
}

impl NetworkStack {
    /// Start automatic address acquisition once, after the boot profile has
    /// had a chance to select an isolated link. Does not block startup.
    pub fn begin_boot_dhcp(&mut self) -> bool {
        self.dhcp.is_none() && !self.dhcp_bound && self.dhcp_start()
    }

    /// A first name lookup can benefit from a pending DNS server offer.
    /// Do not delay callers with a configured interface or a down link.
    pub fn awaiting_boot_dns(&self) -> bool {
        !self.isolated_link && self.dhcp.is_some() && !self.dhcp_bound
            && self.interfaces.iter().any(|i| i.kind == InterfaceKind::Ethernet
                && i.up && i.ipv4_dns.is_empty() && i.ipv6_dns.is_empty())
    }

    /// Start a new exchange from the active Ethernet interface and schedule retries.
    /// An isolated VM link keeps its static address and never transmits DHCP.
    pub fn dhcp_start(&mut self) -> bool {
        if self.isolated_link {
            return false;
        }
        let Some(mac) = self
            .interfaces
            .iter()
            .find(|i| i.kind == InterfaceKind::Ethernet && i.up)
            .map(|i| i.mac.0)
        else {
            return false;
        };
        let xid = mac
            .into_iter()
            .fold(self.tcp_now as u32 ^ 0x0b17_0001, |v, b| {
                v.rotate_left(5) ^ u32::from(b)
            })
            .wrapping_add(self.dhcp_nonce);
        self.dhcp_nonce = self.dhcp_nonce.wrapping_add(0x9e37_79b9);
        let mut client = DhcpClient::new(mac, xid);
        let action = client.start();
        self.dhcp = Some(client);
        self.dhcp4_timers = Timers::default();
        self.dhcp4_timers.retry(self.tcp_now, xid);
        self.dhcp_send(action)
    }

    fn dhcp_send(&mut self, action: DhcpAction) -> bool {
        let DhcpAction::Transmit(payload) = action else {
            return false;
        };
        let Some(client) = self.dhcp.as_ref() else {
            return false;
        };
        let source = if matches!(client.state, DhcpState::Renewing | DhcpState::Rebinding) {
            let Some(ip) = self
                .interfaces
                .iter()
                .find(|i| i.kind == InterfaceKind::Ethernet && i.up)
                .map(|i| i.address)
            else {
                return false;
            };
            ip
        } else {
            Ipv4Address::ZERO
        };
        if client.state == DhcpState::Renewing {
            let Some(server) = client.server() else {
                return false;
            };
            self.udp_emit(
                source,
                CLIENT_PORT,
                server,
                SERVER_PORT,
                &payload,
                64,
                false,
                true,
            )
        } else {
            self.udp_broadcast_frame(source, CLIENT_PORT, SERVER_PORT, &payload)
        }
    }

    pub(super) fn dhcp_input(&mut self, payload: &[u8]) {
        let Some(client) = self.dhcp.as_mut() else {
            return;
        };
        let action = client.on_packet(payload);
        let xid = client.transaction_id();
        match action {
            DhcpAction::Transmit(_) => {
                if client.state == DhcpState::Selecting {
                    // A rejected lease cannot be used while negotiating another.
                    self.clear_ipv4_lease();
                }
                self.dhcp4_timers = Timers::default();
                self.dhcp4_timers.retry(self.tcp_now, xid);
                self.dhcp_send(action);
            }
            DhcpAction::Bound {
                address,
                router,
                dns_servers,
                interface_mtu,
                subnet_mask,
                lease_seconds,
                renewal_seconds,
                rebind_seconds,
            } => {
                let Some(interface) = self
                    .interfaces
                    .iter_mut()
                    .find(|i| i.kind == InterfaceKind::Ethernet && i.up)
                else {
                    return;
                };
                let prefix = subnet_mask
                    .map(|m| u32::from_be_bytes(m.0).leading_ones() as u8)
                    .unwrap_or(if self.dhcp_bound {
                        interface.prefix
                    } else {
                        24
                    });
                if (interface.address, interface.gateway, interface.prefix)
                    != (address, router, prefix)
                {
                    self.arp = ArpCache::new();
                    self.pending_arp.clear();
                }
                interface.address = address;
                interface.gateway = router;
                interface.ipv4_dns = dns_servers;
                interface.ipv4_mtu = interface_mtu.unwrap_or(super::ETHERNET_MTU)
                    .min(super::ETHERNET_MTU);
                interface.prefix = prefix;
                self.dhcp_bound = true;
                self.dhcp4_timers =
                    Timers::bound(self.tcp_now, lease_seconds, renewal_seconds, rebind_seconds);
                self.network_changed = true;
            }
            DhcpAction::None => {}
        }
    }

    fn clear_ipv4_lease(&mut self) {
        if let Some(interface) = self
            .interfaces
            .iter_mut()
            .find(|i| i.kind == InterfaceKind::Ethernet)
        {
            interface.address = Ipv4Address::ZERO;
            interface.gateway = None;
            interface.ipv4_dns.clear();
            interface.ipv4_mtu = super::ETHERNET_MTU;
            interface.prefix = 32;
        }
        self.dhcp_bound = false;
        self.arp = ArpCache::new();
        self.pending_arp.clear();
        self.pending_tx
            .retain(|frame| frame.get(12..14) == Some(&[0x86, 0xdd]));
        self.dhcp4_timers = Timers::default();
        self.network_changed = true;
    }

    /// Change the physical carrier of the selected Ethernet adapter. Flush
    /// stale link-local state on disconnect and rediscover on reconnect.
    pub fn ethernet_carrier(&mut self, up: bool) {
        let Some(nic) = self
            .interfaces
            .iter_mut()
            .find(|i| i.kind == InterfaceKind::Ethernet)
        else {
            return;
        };
        if nic.up == up {
            return;
        }
        nic.up = up;
        nic.ipv6_global = None;
        nic.ipv6_router = None;
        nic.ipv6_router_lifetime = 0;
        nic.ipv6_dns.clear();
        nic.ipv6_mtu = super::ETHERNET_MTU;
        self.reset_fetch_link();
        if !up { self.suspend_tunnel(); }
        self.v6.reset_link();
        self.pending_tx.clear();
        self.pending_arp.clear();
        self.arp = ArpCache::new();
        self.network_changed = true;
        if self.isolated_link {
            return;
        }
        self.dhcp = None;
        self.dhcp6 = None;
        self.dhcp6_next_ms = 0;
        self.dhcp6_interval_ms = 0;
        self.dhcp6_bound = false;
        self.clear_ipv4_lease();
        if up {
            self.dhcp_start();
            self.dhcp6_start();
        }
    }

    pub(super) fn dhcp4_tick(&mut self, now: u64) {
        if self.dhcp4_timers.next.is_none_or(|t| now < t) || self.isolated_link {
            return;
        }
        self.network_changed = true;
        if self
            .dhcp4_timers
            .lease
            .is_some_and(|lease| now >= lease.expires)
        {
            self.clear_ipv4_lease();
            self.dhcp_start();
            return;
        }
        let Some(client) = self.dhcp.as_mut() else {
            return;
        };
        let action = if let Some(lease) = self.dhcp4_timers.lease {
            let rebind = now >= lease.rebind;
            let limit = if rebind { lease.expires } else { lease.rebind };
            let delay = ((limit - now) / 2).max(60_000);
            self.dhcp4_timers.next = Some(now.saturating_add(delay).min(limit));
            client.renew(rebind)
        } else {
            let action = if client.state == DhcpState::Requesting && self.dhcp4_timers.attempt >= 4
            {
                self.dhcp4_timers = Timers::default();
                client.start()
            } else {
                client.retransmit()
            };
            self.dhcp4_timers.retry(now, client.transaction_id());
            action
        };
        self.dhcp_send(action);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dhcp::{DhcpOp, build_message};
    use crate::ethernet::{EthernetFrame, MacAddress};
    use crate::ipv4::Ipv4Header;
    use crate::isolated_link::VmLinkRole;
    use crate::stack::tests::{nic, stack_with_nic};
    use crate::udp::UdpDatagram;
    use alloc::vec::Vec;

    const IP: Ipv4Address = Ipv4Address([10, 71, 0, 15]);
    const SERVER: Ipv4Address = Ipv4Address([10, 71, 0, 2]);

    fn packet(stack: &NetworkStack, op: DhcpOp) -> Vec<u8> {
        let mut data = [0; 320];
        let xid = stack.dhcp.as_ref().unwrap().transaction_id();
        let len = build_message(op, xid, nic().mac.0, None, Some(SERVER), &mut data).unwrap();
        data[0] = 2;
        data[16..20].copy_from_slice(&IP.0);
        let mut packet = data[..len - 1].to_vec();
        packet.extend_from_slice(&[
            1, 4, 255, 255, 255, 0, 3, 4, 10, 71, 0, 2, 6, 4, 10, 71, 0, 3,
        ]);
        packet.extend_from_slice(&[
            51, 4, 0, 0, 0, 40, 58, 4, 0, 0, 0, 10, 59, 4, 0, 0, 0, 30, 255,
        ]);
        packet
    }

    fn bound() -> NetworkStack {
        let mut stack = stack_with_nic();
        assert!(stack.dhcp_start());
        for op in [DhcpOp::Offer, DhcpOp::Ack] {
            stack.dhcp_input(&packet(&stack, op));
        }
        assert!(stack.dhcp_bound);
        assert_eq!(stack.interfaces[1].address, IP);
        assert_eq!(stack.network_deadline(), Some(10_000));
        stack.pending_tx.clear();
        stack
    }

    #[test]
    fn retransmits_discover_and_lost_request_without_bursting() {
        let mut stack = stack_with_nic();
        stack.tcp_tick(50_000);
        assert!(stack.dhcp_start());
        let original = stack.take_tx_frame().unwrap();
        let due = stack.network_deadline().unwrap();
        assert!((53_000..=55_000).contains(&due));
        stack.tcp_tick(due - 1);
        assert!(stack.take_tx_frame().is_none());
        stack.tcp_tick(due);
        let repeat = stack.take_tx_frame().unwrap();
        assert_eq!(&original[42..], &repeat[42..]);
        assert!((due + 7000..=due + 9000).contains(&stack.network_deadline().unwrap()));
        stack.dhcp_input(&packet(&stack, DhcpOp::Offer));
        let request = stack.take_tx_frame().unwrap();
        for _ in 0..3 {
            stack.tcp_tick(stack.network_deadline().unwrap());
            assert_eq!(&stack.take_tx_frame().unwrap()[42..], &request[42..]);
        }
        stack.tcp_tick(stack.network_deadline().unwrap());
        assert_eq!(stack.dhcp.as_ref().unwrap().state, DhcpState::Selecting);
        assert_eq!(stack.pending_tx.len(), 1);
    }

    #[test]
    fn lease_mtu_bounds_syn_mss_and_is_reset_on_disconnect() {
        use crate::tcp::{TcpFlags, TcpSegment};

        for (option, mtu) in [(1400u16, 1400u16), (576, 576), (68, 68), (67, 1500), (9000, 1500)] {
            let mut stack = stack_with_nic();
            assert!(stack.dhcp_start());
            stack.dhcp_input(&packet(&stack, DhcpOp::Offer));
            let mut ack = packet(&stack, DhcpOp::Ack);
            ack.pop();
            ack.extend_from_slice(&[26, 2]);
            ack.extend_from_slice(&option.to_be_bytes());
            ack.push(255);
            stack.dhcp_input(&ack);
            assert_eq!(stack.interface_for(IP).unwrap().ipv4_mtu, mtu);
            assert_eq!(stack.interface_for(IP).unwrap().ipv6_mtu, 1500);
            stack.arp.insert(SERVER.0, MacAddress::new([2, 3, 4, 5, 6, 7]));
            stack.pending_tx.clear();
            stack.tcp_connect(SERVER, 443).unwrap();
            let data = stack.take_tx_frame().unwrap();
            let frame = EthernetFrame::parse(&data).unwrap();
            let ip = Ipv4Header::parse(frame.payload).unwrap();
            let raw = ip.payload(frame.payload);
            let syn = TcpSegment::parse(raw, IP, SERVER).unwrap();
            assert!(syn.flags.has(TcpFlags::SYN) && syn.payload.is_empty());
            assert_eq!(syn.data_offset, 24);
            assert_eq!(&raw[20..22], &[2, 4]);
            assert_eq!(&raw[22..24], &(mtu - 40).to_be_bytes());
            stack.ethernet_carrier(false);
            assert!(stack.interfaces.iter().all(|i| i.ipv4_mtu == 1500));
        }
    }

    #[test]
    fn rejects_foreign_client_server_address_and_truncated_reply() {
        let mut stack = stack_with_nic();
        stack.dhcp_start();
        let mut offer = packet(&stack, DhcpOp::Offer);
        offer[28] ^= 2;
        stack.dhcp_input(&offer);
        assert_eq!(stack.dhcp.as_ref().unwrap().state, DhcpState::Selecting);
        stack.dhcp_input(&packet(&stack, DhcpOp::Offer));
        for offset in [16, 245, 257] {
            let mut bad = packet(&stack, DhcpOp::Ack);
            bad[offset] ^= 1;
            stack.dhcp_input(&bad);
            assert!(!stack.dhcp_bound);
        }
        let ack = packet(&stack, DhcpOp::Ack);
        stack.dhcp_input(&ack[..ack.len() - 4]);
        assert!(!stack.dhcp_bound);
        stack.dhcp_input(&ack);
        assert!(stack.dhcp_bound);
    }

    #[test]
    fn renews_unicast_rebinds_broadcast_and_forgets_expired_configuration() {
        let mut stack = bound();
        let gateway_mac = MacAddress::new([2, 3, 4, 5, 6, 7]);
        stack.arp.insert(SERVER.0, gateway_mac);
        for (now, destination, mac) in [
            (10_000, SERVER, gateway_mac),
            (30_000, Ipv4Address::BROADCAST, MacAddress::BROADCAST),
        ] {
            stack.tcp_tick(now);
            let data = stack.take_tx_frame().unwrap();
            let frame = EthernetFrame::parse(&data).unwrap();
            assert_eq!(frame.destination, mac);
            let ip = Ipv4Header::parse(frame.payload).unwrap();
            assert_eq!((ip.source, ip.destination), (IP, destination));
            let udp =
                UdpDatagram::parse(ip.payload(frame.payload), ip.source, ip.destination, true)
                    .unwrap();
            assert_eq!(&udp.payload[12..16], &IP.0);
            assert_eq!(&udp.payload[240..249], &[53, 1, 3, 55, 4, 1, 3, 6, 26]);
        }
        stack.tcp_tick(40_000);
        assert!(!stack.dhcp_bound);
        let iface = &stack.interfaces[1];
        assert_eq!((iface.address, iface.gateway), (Ipv4Address::ZERO, None));
        assert!(iface.ipv4_dns.is_empty());
        assert!(stack.arp.lookup(SERVER.0).is_none());
        assert_eq!(stack.dhcp.as_ref().unwrap().state, DhcpState::Selecting);
    }

    #[test]
    fn renewal_ack_resets_clock_and_nak_drops_routes_immediately() {
        let mut stack = bound();
        stack.tcp_tick(10_000);
        stack.dhcp_input(&packet(&stack, DhcpOp::Ack));
        assert!(stack.dhcp_bound);
        assert_eq!(stack.network_deadline(), Some(20_000));
        stack.tcp_tick(20_000);
        stack.dhcp_input(&packet(&stack, DhcpOp::Nak));
        assert!(!stack.dhcp_bound);
        assert_eq!(stack.interfaces[1].gateway, None);
        assert_eq!(stack.dhcp.as_ref().unwrap().state, DhcpState::Selecting);
    }

    #[test]
    fn cable_restarts_only_automatic_networks_and_preserves_loopback() {
        let mut stack = bound();
        stack.ethernet_carrier(false);
        assert_eq!(stack.network_deadline(), None);
        assert!(!stack.interfaces[1].up);
        assert!(stack.interfaces[0].up);
        assert!(!stack.dhcp_bound);
        assert!(stack.pending_tx.is_empty());
        stack.ethernet_carrier(true);
        assert_eq!(stack.dhcp.as_ref().unwrap().state, DhcpState::Selecting);
        assert!(stack.dhcp6.is_some());
        let mut isolated = stack_with_nic();
        assert!(isolated.configure_vm_link(VmLinkRole::Server));
        isolated.ethernet_carrier(false);
        isolated.ethernet_carrier(true);
        assert_eq!(isolated.interfaces[1].address, VmLinkRole::Server.address());
        assert!(isolated.pending_tx.is_empty());
        assert!(isolated.dhcp.is_none() && isolated.dhcp6.is_none());
    }

    #[test]
    fn early_network_client_is_reused_until_servers_arrive() {
        let mut stack = stack_with_nic();
        assert!(stack.begin_boot_dhcp());
        assert!(!stack.begin_boot_dhcp());
        assert_eq!(stack.pending_tx.len(), 1);
        assert!(stack.awaiting_boot_dns());
        for op in [DhcpOp::Offer, DhcpOp::Ack] {
            stack.dhcp_input(&packet(&stack, op));
        }
        assert!(!stack.awaiting_boot_dns());
        assert!(!stack.begin_boot_dhcp());
        assert_eq!(stack.interfaces[1].ipv4_dns, [Ipv4Address([10,71,0,3])]);
        let mut isolated = stack_with_nic();
        assert!(isolated.configure_vm_link(VmLinkRole::Client));
        assert!(!isolated.begin_boot_dhcp());
        assert!(!isolated.awaiting_boot_dns());
        assert!(isolated.pending_tx.is_empty());
        let mut offline = stack_with_nic();
        offline.ethernet_carrier(false);
        assert!(!offline.begin_boot_dhcp());
        assert!(!offline.awaiting_boot_dns());
    }

    #[test]
    fn invalid_lease_timer_order_falls_back_to_rfc_defaults() {
        let t = Timers::bound(500, Some(120), Some(200), Some(3));
        assert_eq!(t.next, Some(60_500));
        assert_eq!(t.lease.unwrap().rebind, 105_500);
        assert!(Timers::bound(0, Some(u32::MAX), None, None).next.is_none());
    }
}
