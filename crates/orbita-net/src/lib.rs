#![no_std]
//! Orbita network stack.
//!
//! Layer-by-layer packet models with pure parse/build logic:
//!
//! * `ethernet` — MAC addresses, EtherType, frame parse/build
//! * `arp` — IPv4-over-Ethernet ARP
//! * `ipv4` — addresses, header, header checksum
//! * `icmp` — echo request/reply
//! * `udp` / `tcp` — segment parse/build with pseudo-header checksums
//! * `nic` — NIC device model + PCI id matching (e1000, virtio-net, ...)
//! * `wifi` — 802.11 station model (scan records, security, channels)
//! * `bluetooth` — BT device model (addresses, classes, pairing state)
//! * `stack` — interfaces (loopback + NICs), routing, RX dispatch
//!
//! All logic operates on byte slices, no hardware touched — drivers feed
//! frames in and get frames out.

extern crate alloc;

#[cfg(all(
    any(not(target_os = "uefi"), target_feature = "sse2"),
    not(all(target_os = "uefi", feature = "https-probe"))
))]
#[path = "../certs/policy.rs"]
mod certificates;
pub mod arp;
pub mod dhcp;
pub mod dhcpv6;
pub mod dns;
pub mod bluetooth;
pub mod ethernet;
pub mod icmp;
pub mod ipv4;
pub mod isolated_link;
pub mod nic;
pub mod resolver;
pub mod stack;
pub mod vpn;
pub mod tcp;
pub mod tcp_state;
pub mod tcp_socket;
mod tcp_flow;
mod tcp_timers;
pub mod udp;
pub mod wifi;

pub use ethernet::{EthernetFrame, EtherType, MacAddress};
pub use ipv4::{Ipv4Address, Ipv4Header};
pub use nic::{NicDriverKind, NicInfo, NicStatus};
pub use stack::{InterfaceKind, NetworkInterface, NetworkStack, SocketReadiness, StackEvent};
