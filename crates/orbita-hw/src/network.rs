//! PCI Ethernet controller selection and bounded packet I/O.
//!
//! Each controller has exactly one owner. DMA storage remains pinned until
//! the corresponding device acknowledges a reset. All polling paths bound
//! work per call and pass borrowed packet bytes directly to the IP stack.

mod rtl8139;
#[cfg(feature = "experimental-rtl816x")]
mod rtl816x;
mod virtio_net;

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::mem::ManuallyDrop;

use crate::pci::{PciAddress, PciBarKind, read_config_u32, read_device, write_config_u32};
use crate::{E1000, E1000Stats};
use rtl8139::Rtl8139;
use virtio_net::VirtioNet;

/// Contiguous low memory needed by the legacy RTL8139 when the heap is above 4 GiB.
pub const DMA32_BYTES: usize = rtl8139::DMA_BYTES;

const FRAME_MAX: usize = 1518;
const BACKLOG: usize = 128;
const LINK_INTERVAL_MS: u64 = 250;

/// Supported PCI Ethernet programming interfaces.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Model {
    /// Intel 82540EM / 82545EM.
    E1000,
    /// Intel 82574L in legacy descriptor mode.
    E1000e,
    /// Virtio-net 1.x using modern PCI capabilities.
    VirtioNet,
    /// Realtek 8139 in legacy C mode.
    Rtl8139,
    /// Experimental RTL8168B PCIe controller.
    #[cfg(feature = "experimental-rtl816x")]
    Rtl8168B,
    /// Experimental RTL8169SB PCI controller.
    #[cfg(feature = "experimental-rtl816x")]
    Rtl8169Sb,
}

impl Model {
    /// Strict allowlist. The caller must additionally verify Ethernet class.
    pub const fn from_pci(vendor: u16, device: u16) -> Option<Self> {
        match (vendor, device) {
            (0x8086, 0x100e | 0x100f) => Some(Self::E1000),
            (0x8086, 0x10d3) => Some(Self::E1000e),
            (0x1af4, 0x1000 | 0x1041) => Some(Self::VirtioNet),
            (0x10ec, 0x8139) => Some(Self::Rtl8139),
            #[cfg(feature = "experimental-rtl816x")]
            (0x10ec, 0x8168) => Some(Self::Rtl8168B),
            #[cfg(feature = "experimental-rtl816x")]
            (0x10ec, 0x8169) => Some(Self::Rtl8169Sb),
            _ => None,
        }
    }

    /// Stable name used in boot diagnostics and live device inventory.
    pub const fn label(self) -> &'static str {
        match self {
            Self::E1000 => "e1000",
            Self::E1000e => "e1000e",
            Self::VirtioNet => "virtio-net",
            Self::Rtl8139 => "rtl8139",
            #[cfg(feature = "experimental-rtl816x")]
            Self::Rtl8168B => "rtl8168b",
            #[cfg(feature = "experimental-rtl816x")]
            Self::Rtl8169Sb => "rtl8169sb",
        }
    }
}

pub(crate) fn valid_mac(mac: [u8; 6]) -> bool {
    mac != [0; 6] && mac[0] & 1 == 0
}

enum Controller {
    Intel(Box<E1000>),
    Virtio(Box<VirtioNet>),
    Realtek(Box<Rtl8139>),
    #[cfg(feature = "experimental-rtl816x")]
    Gigabit(Box<rtl816x::Rtl816x>),
}

impl Controller {
    fn send(&mut self, frame: &[u8]) -> bool {
        match self {
            Self::Intel(nic) => nic.send(frame),
            Self::Virtio(nic) => nic.send(frame),
            Self::Realtek(nic) => nic.send(frame),
            #[cfg(feature = "experimental-rtl816x")]
            Self::Gigabit(nic) => nic.send(frame),
        }
    }

    fn link(&self) -> (bool, u16) {
        match self {
            Self::Intel(nic) => {
                let speed = nic.speed_mbps() as u16;
                (speed != 0, speed)
            }
            // The optional SPEED_DUPLEX feature is not negotiated.
            Self::Virtio(nic) => (nic.link_up(), 0),
            #[cfg(feature = "experimental-rtl816x")]
            Self::Gigabit(nic) => {
                let speed = nic.speed_mbps();
                (speed != 0, speed)
            }
            Self::Realtek(nic) => {
                let speed = nic.speed_mbps() as u16;
                (speed != 0, speed)
            }
        }
    }
}

#[derive(Default)]
struct TxQueue(VecDeque<Vec<u8>>);

impl TxQueue {
    fn flush(&mut self, mut send: impl FnMut(&[u8]) -> bool) {
        while let Some(frame) = self.0.front() {
            if !send(frame) {
                break;
            }
            self.0.pop_front();
        }
    }

    fn submit(&mut self, frame: &[u8], mut send: impl FnMut(&[u8]) -> bool) -> bool {
        if !(14..=FRAME_MAX).contains(&frame.len()) {
            return false;
        }
        self.flush(&mut send);
        if self.0.is_empty() && send(frame) {
            return true;
        }
        if self.0.len() == BACKLOG {
            return false;
        }
        self.0.push_back(frame.to_vec());
        true
    }
}

/// The single active Ethernet adapter used by the kernel's network stack.
pub struct NetworkDevice {
    controller: ManuallyDrop<Controller>,
    address: PciAddress,
    id: (u16, u16),
    model: Model,
    tx: TxQueue,
    link: (bool, u16),
    next_link_ms: u64,
}

impl NetworkDevice {
    /// Revalidate the PCI function, bind a supported controller and start DMA.
    ///
    /// # Safety
    /// Call only once per unclaimed PCI function while PCI config access is
    /// serialized. Its memory BARs must be identity-mapped as device memory
    /// and kernel heap addresses must be usable as coherent DMA addresses.
    /// The optional DMA32 reserve must be physically contiguous and exclusively owned.
    pub unsafe fn probe(
        address: PciAddress,
        id: (u16, u16),
        reserved: Option<&'static mut [u8]>,
    ) -> Result<Self, &'static str> {
        let model = Model::from_pci(id.0, id.1).ok_or("ethernet: unsupported hardware")?;
        if address.segment != 0 || address.device >= 32 || address.function >= 8 {
            return Err("ethernet: invalid PCI address");
        }
        let dev = read_device(address).ok_or("ethernet: missing PCI device")?;
        if dev.vendor_device_id() != id
            || dev.normalized_header_type() != 0
            || (dev.class_code.class, dev.class_code.subclass) != (2, 0)
        {
            return Err("ethernet: PCI function changed");
        }

        let mmio = |n: usize, len: u64| {
            dev.bars[n]
                .filter(|bar| {
                    bar.kind != PciBarKind::IoPort
                        && bar.base != 0
                        && bar.base % 4 == 0
                        && bar.base.checked_add(len).is_some()
                        && (bar.size == 0 || bar.size >= len)
                })
                .map(|bar| bar.base)
                .ok_or("ethernet: invalid MMIO BAR")
        };
        // Enable memory decode and DMA. Restrict interrupts to the device
        // family whose route the BSP knows how to test. Never write ones to
        // the PCI Status half of the command/status word.
        let old = read_config_u32(address, 4) & 0xffff;
        let command = if id == (0x8086, 0x100e) {
            old | 6
        } else {
            old | 6 | (1 << 10)
        };
        // The experimental Realtek path must verify the exact MAC revision
        // with DMA masked until valid ring addresses are in place.
        let defer_dma =
            cfg!(feature = "experimental-rtl816x") && matches!(id, (0x10ec, 0x8168 | 0x8169));
        write_config_u32(address, 4, if defer_dma { command & !4 } else { command });
        if defer_dma && read_config_u32(address, 4) & 6 != 2 {
            write_config_u32(address, 4, old);
            return Err("rtl816x: failed to mask PCI DMA");
        }
        let controller = (|| match model {
            Model::E1000 | Model::E1000e => {
                E1000::probe_model(mmio(0, 0x5500)?, model == Model::E1000e)
                    .map(|nic| Controller::Intel(Box::new(nic)))
                    .map_err(|_| "e1000: reset or MAC read failed")
            }
            Model::VirtioNet => VirtioNet::probe(&dev).map(|nic| Controller::Virtio(Box::new(nic))),
            #[cfg(feature = "experimental-rtl816x")]
            Model::Rtl8168B | Model::Rtl8169Sb => {
                let bar = if model == Model::Rtl8168B { 2 } else { 1 };
                rtl816x::Rtl816x::probe(mmio(bar, 0x100)?, id.1)
                    .map(|nic| Controller::Gigabit(Box::new(nic)))
            }
            Model::Rtl8139 => Rtl8139::probe(mmio(1, 0x100)?, reserved)
                .map(|nic| Controller::Realtek(Box::new(nic))),
        })();
        let controller = controller.inspect_err(|_| write_config_u32(address, 4, old))?;
        if defer_dma {
            core::sync::atomic::fence(core::sync::atomic::Ordering::Release);
            write_config_u32(address, 4, command);
        }
        let link = controller.link();
        Ok(Self {
            controller: ManuallyDrop::new(controller),
            address,
            id,
            model,
            tx: TxQueue::default(),
            link,
            next_link_ms: 0,
        })
    }

    /// PCI bus, slot and function used by the active adapter.
    pub fn address(&self) -> PciAddress {
        self.address
    }

    /// Exact vendor and device IDs of the active adapter.
    pub fn pci_id(&self) -> (u16, u16) {
        self.id
    }

    /// Short model name for human and serial diagnostics.
    pub fn label(&self) -> &'static str {
        self.model.label()
    }

    /// MAC address configured on the active controller.
    pub fn mac(&self) -> [u8; 6] {
        match &*self.controller {
            Controller::Intel(nic) => nic.mac(),
            Controller::Virtio(nic) => nic.mac,
            Controller::Realtek(nic) => nic.mac,
            #[cfg(feature = "experimental-rtl816x")]
            Controller::Gigabit(nic) => nic.mac,
        }
    }

    /// Cached carrier state, refreshed by [Self::poll_link].
    pub fn link_up(&self) -> bool {
        self.link.0
    }

    /// Negotiated speed, or zero when unavailable.
    pub fn speed_mbps(&self) -> u16 {
        self.link.1
    }

    /// Report carrier transitions, limiting configuration-space traffic on idle polls.
    pub fn poll_link(&mut self, now_ms: u64) -> Option<bool> {
        if now_ms < self.next_link_ms {
            return None;
        }
        self.next_link_ms = now_ms.saturating_add(LINK_INTERVAL_MS);
        let old = self.link.0;
        self.link = self.controller.link();
        if old && !self.link.0 {
            self.tx.0.clear();
        }
        (old != self.link.0).then_some(self.link.0)
    }

    /// The Intel interrupt path is available only on the validated 82540EM.
    pub fn interrupt_controller(&mut self) -> Option<&mut E1000> {
        if self.id == (0x8086, 0x100e) {
            if let Controller::Intel(nic) = &mut *self.controller {
                return Some(nic.as_mut());
            }
        }
        None
    }

    /// Final descriptor check before sleeping on a verified Intel RX IRQ.
    pub fn rx_pending(&self) -> bool {
        matches!(&*self.controller, Controller::Intel(nic) if nic.rx_pending())
    }

    /// Dispatch a bounded receive batch and retry previously blocked transmissions.
    pub fn drain_rx_with(&mut self, consume: impl FnMut(&[u8])) {
        self.tx.flush(|frame| self.controller.send(frame));
        match &mut *self.controller {
            Controller::Intel(nic) => nic.drain_rx_with(consume),
            Controller::Virtio(nic) => nic.drain(consume),
            Controller::Realtek(nic) => nic.drain(consume),
            #[cfg(feature = "experimental-rtl816x")]
            Controller::Gigabit(nic) => nic.drain(consume),
        }
    }

    /// Queue a frame without spinning. A small FIFO absorbs short DMA stalls.
    pub fn send(&mut self, packet: &[u8]) -> bool {
        self.link_up() && self.tx.submit(packet, |frame| self.controller.send(frame))
    }

    /// Hardware packet, byte, drop and backpressure counters.
    pub fn stats(&self) -> E1000Stats {
        match &*self.controller {
            Controller::Intel(nic) => nic.stats(),
            Controller::Virtio(nic) => nic.stats,
            Controller::Realtek(nic) => nic.stats,
            #[cfg(feature = "experimental-rtl816x")]
            Controller::Gigabit(nic) => nic.stats,
        }
    }
}

impl Drop for NetworkDevice {
    fn drop(&mut self) {
        let stopped = match &mut *self.controller {
            Controller::Intel(nic) => nic.reset().is_ok(),
            Controller::Virtio(nic) => nic.stop(),
            Controller::Realtek(nic) => nic.stop(),
            #[cfg(feature = "experimental-rtl816x")]
            Controller::Gigabit(nic) => nic.stop(),
        };
        // A wedged device may still hold DMA addresses. Retain its buffers
        // permanently rather than handing them back to the kernel allocator.
        if stopped {
            unsafe { ManuallyDrop::drop(&mut self.controller) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn only_supported_ethernet_ids_match() {
        for (vid, did, label) in [
            (0x8086, 0x100e, "e1000"),
            (0x8086, 0x100f, "e1000"),
            (0x8086, 0x10d3, "e1000e"),
            (0x1af4, 0x1041, "virtio-net"),
            (0x1af4, 0x1000, "virtio-net"),
            (0x10ec, 0x8139, "rtl8139"),
        ] {
            assert_eq!(Model::from_pci(vid, did).unwrap().label(), label);
        }
        assert_eq!(Model::from_pci(0x1af4, 0x1042), None);
        assert_eq!(Model::from_pci(0x8086, 0x8139), None);
        assert_eq!(
            Model::from_pci(0x10ec, 0x8168).is_some(),
            cfg!(feature = "experimental-rtl816x")
        );
        assert_eq!(
            Model::from_pci(0x10ec, 0x8169).is_some(),
            cfg!(feature = "experimental-rtl816x")
        );
    }

    #[test]
    fn hardware_address_must_be_unicast_and_nonzero() {
        assert!(!valid_mac([0; 6]));
        assert!(!valid_mac([0xff; 6]));
        assert!(!valid_mac([1, 2, 3, 4, 5, 6]));
        assert!(valid_mac([2, 2, 3, 4, 5, 6]));
    }

    #[test]
    fn backpressure_is_bounded_and_never_reorders_packets() {
        let mut queue = TxQueue::default();
        assert!(!queue.submit(&[0; 4], |_| panic!()));
        assert!(!queue.submit(&[0; FRAME_MAX + 1], |_| panic!()));
        for id in 0..BACKLOG {
            assert!(queue.submit(&[id as u8; 60], |_| false));
        }
        assert!(!queue.submit(&[0; 60], |_| false));
        let mut order = vec![];
        assert!(queue.submit(&[0xee; 60], |data| {
            order.push(data[0]);
            true
        }));
        assert!(queue.0.is_empty());
        assert!(order.iter().copied().take(BACKLOG).eq(0..BACKLOG as u8));
        assert_eq!(order.last(), Some(&0xee));
    }
}
