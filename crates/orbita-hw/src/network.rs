//! PCI Ethernet controller selection and bounded packet I/O.
//!
//! Each controller has exactly one owner. DMA storage remains pinned until
//! the corresponding device acknowledges a reset. All polling paths bound
//! work per call and pass borrowed packet bytes directly to the IP stack.

mod identity;
mod igb;
mod orbita_vm;
mod rtl8139;
#[cfg(feature = "experimental-rtl816x")]
mod rtl816x;
mod virtio_net;

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::mem::ManuallyDrop;

use crate::e1000::Profile;
use crate::pci::{PciAddress, PciBarKind, read_config_u32, read_device, write_config_u32};
use crate::{E1000, E1000Stats};
pub use identity::pci_name;
pub use orbita_vm::VmNetworkIo;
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
    /// Direct-boot virtual Ethernet, outside the hardware probe allowlist.
    OrbitaVm,
    /// Intel 82540EM / 82545EM.
    E1000,
    /// Intel 82574L in legacy descriptor mode.
    E1000e,
    /// Intel 82576 copper PF using advanced descriptors.
    Igb,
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
            (0x8086, 0x100c | 0x100e | 0x100f) => Some(Self::E1000),
            (0x8086, 0x10c9) => Some(Self::Igb),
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
            Self::OrbitaVm => "orbita-vm",
            Self::E1000 => "e1000",
            Self::Igb => "igb",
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
    OrbitaVm(Box<orbita_vm::Nic>),
    Intel(Box<E1000>),
    Igb(Box<igb::Igb>),
    Virtio(Box<VirtioNet>),
    Realtek(Box<Rtl8139>),
    #[cfg(feature = "experimental-rtl816x")]
    Gigabit(Box<rtl816x::Rtl816x>),
}

impl Controller {
    fn send(&mut self, frame: &[u8]) -> bool {
        match self {
            Self::OrbitaVm(nic) => nic.send(frame),
            Self::Intel(nic) => nic.send(frame),
            Self::Igb(nic) => nic.send(frame),
            Self::Virtio(nic) => nic.send(frame),
            Self::Realtek(nic) => nic.send(frame),
            #[cfg(feature = "experimental-rtl816x")]
            Self::Gigabit(nic) => nic.send(frame),
        }
    }

    fn link(&self) -> (bool, u16) {
        match self {
            Self::OrbitaVm(nic) => (nic.link_up(), 0),
            Self::Intel(nic) => {
                let speed = nic.speed_mbps() as u16;
                (speed != 0, speed)
            }
            Self::Igb(nic) => {
                let speed = nic.speed_mbps();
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
    // Move a blocked frame directly into the retry FIFO. If both the NIC
    // and the FIFO are full, leave the rest in the caller's queue in order.
    fn drain(&mut self, frames: &mut VecDeque<Vec<u8>>, mut send: impl FnMut(&[u8]) -> bool,
             mut recycle: impl FnMut(Vec<u8>)) {
        self.flush_recycling(&mut send, &mut recycle);
        while let Some(frame) = frames.front() {
            if !(14..=FRAME_MAX).contains(&frame.len()) {
                frames.pop_front();
            } else if self.0.is_empty() && send(frame) {
                recycle(frames.pop_front().unwrap());
            } else if self.0.len() < BACKLOG {
                self.0.push_back(frames.pop_front().unwrap());
            } else {
                break;
            }
        }
    }

    fn flush(&mut self, send: impl FnMut(&[u8]) -> bool) {
        self.flush_recycling(send, drop);
    }

    fn flush_recycling(&mut self, mut send: impl FnMut(&[u8]) -> bool, mut recycle: impl FnMut(Vec<u8>)) {
        while let Some(frame) = self.0.front() {
            if !send(frame) {
                break;
            }
            recycle(self.0.pop_front().unwrap());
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
        // Validate the aperture and identify restricted devices before
        // issuing any PCI writes. Unknown MAC revisions keep their firmware
        // command bits, reset state, rings and interrupt configuration.
        let old = read_config_u32(address, 4) & 0xffff;
        if old == 0xffff {
            return Err("ethernet: missing PCI command");
        }
        let gc = id == (0x8086, 0x100c);
        let mut igb = None;
        match model {
            Model::OrbitaVm => return Err("orbita-vm: direct boot required"),
            Model::Igb => {
                igb = Some(unsafe { igb::Registers::check(&dev, mmio(0, 0x2_0000)?, old)? });
            }
            Model::E1000 if gc => {
                let base = mmio(0, 0x2_0000)?;
                // SAFETY: BAR0 belongs to the checked PCI function. The
                // status read additionally requires firmware MMIO decode.
                unsafe {
                    E1000::check_gc(base, dev.revision, dev.class_code.programming_interface, old)?;
                }
            }
            Model::E1000 | Model::E1000e => { mmio(0, 0x5500)?; }
            Model::Rtl8139 => { mmio(1, 0x100)?; }
            #[cfg(feature = "experimental-rtl816x")]
            Model::Rtl8168B | Model::Rtl8169Sb => {
                if old & 2 == 0 {
                    return Err("rtl816x: firmware MMIO unavailable");
                }
                let bar = if model == Model::Rtl8168B { 2 } else { 1 };
                rtl816x::Rtl816x::check_revision(mmio(bar, 0x100)?, id.1)?;
            }
            Model::VirtioNet => {}
        }
        // Restrict interrupts to the device whose route the BSP can test.
        // Never write ones to the PCI Status half of this dword.
        let command = if id == (0x8086, 0x100e) {
            old | 6
        } else {
            old | 6 | (1 << 10)
        };
        // Keep bus mastering off through reset and NVM reload, until
        // RX and TX addresses have been published to the controller.
        let defer_dma = gc || igb.is_some() || (cfg!(feature = "experimental-rtl816x")
            && matches!(id, (0x10ec, 0x8168 | 0x8169)));
        write_config_u32(address, 4, if defer_dma { command & !4 } else { command });
        if defer_dma && read_config_u32(address, 4) & 6 != 2 {
            write_config_u32(address, 4, old);
            return Err("ethernet: failed to mask PCI DMA");
        }
        let controller = (|| match model {
            Model::OrbitaVm => Err("orbita-vm: direct boot required"),
            Model::Igb => igb::Igb::probe(igb.ok_or("igb: missing preflight")?)
                .map(|nic| Controller::Igb(Box::new(nic))),
            Model::E1000 | Model::E1000e => {
                let profile = match (gc, model) {
                    (true, _) => Profile::Gc82544,
                    (_, Model::E1000e) => Profile::Pcie,
                    _ => Profile::Legacy,
                };
                E1000::probe_model(mmio(0, 0x5500)?, profile)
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
        // After an unsuccessful igb reset, the old DMA addresses cannot
        // be trusted. Keep the function masked even if firmware had BME on.
        let rollback = if model == Model::Igb { old & !4 } else { old };
        let controller = controller.inspect_err(|_| write_config_u32(address, 4, rollback))?;
        if defer_dma {
            core::sync::atomic::fence(core::sync::atomic::Ordering::Release);
            write_config_u32(address, 4, command);
            let enabled = read_config_u32(address, 4) & 0xffff;
            if enabled == 0xffff || enabled & 6 != 6 {
                // Lost PCI access after publishing ring addresses. Do not
                // reclaim any storage still reachable by the device.
                core::mem::forget(controller);
                return Err("ethernet: PCI DMA enable was not acknowledged");
            }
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
            Controller::OrbitaVm(nic) => nic.mac,
            Controller::Intel(nic) => nic.mac(),
            Controller::Igb(nic) => nic.mac(),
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

    /// Final descriptor or virtual queue check before an idle wait.
    pub fn rx_pending(&self) -> bool {
        match &*self.controller {
            Controller::OrbitaVm(nic) => nic.rx_pending(),
            Controller::Intel(nic) => nic.rx_pending(),
            Controller::Igb(nic) => nic.rx_pending(),
            _ => false,
        }
    }

    /// Dispatch a bounded receive batch and retry previously blocked transmissions.
    pub fn drain_rx_with(&mut self, consume: impl FnMut(&[u8])) {
        if !self.tx.0.is_empty() {
            match &mut *self.controller {
                Controller::OrbitaVm(nic) => nic.send_burst(|send| self.tx.flush(send)),
                Controller::Intel(nic) => nic.send_burst(|send| self.tx.flush(send)),
                Controller::Igb(nic) => nic.send_burst(|send| self.tx.flush(send)),
                nic => self.tx.flush(|frame| nic.send(frame)),
            }
        }
        match &mut *self.controller {
            Controller::OrbitaVm(nic) => nic.drain(consume),
            Controller::Intel(nic) => nic.drain_rx_with(consume),
            Controller::Igb(nic) => nic.drain(consume),
            Controller::Virtio(nic) => nic.drain(consume),
            Controller::Realtek(nic) => nic.drain(consume),
            #[cfg(feature = "experimental-rtl816x")]
            Controller::Gigabit(nic) => nic.drain(consume),
        }
    }

    /// Queue a frame without spinning. A small FIFO absorbs short DMA stalls.
    pub fn send(&mut self, packet: &[u8]) -> bool {
        if !self.link_up() {
            return false;
        }
        match &mut *self.controller {
            Controller::OrbitaVm(nic) => nic.send_burst(|send| self.tx.submit(packet, send)),
            nic => self.tx.submit(packet, |frame| nic.send(frame)),
        }
    }

    /// Drain a FIFO of complete Ethernet frames while the link is up.
    /// On Intel controllers a single tail write can publish several frames.
    /// A full ring and full retry FIFO leave the remaining frames in `frames`.
    /// Invalid frame lengths and traffic for a lost link are discarded.
    pub fn send_queued(&mut self, frames: &mut VecDeque<Vec<u8>>) {
        self.send_queued_recycling(frames, drop);
    }

    /// Like [Self::send_queued], returning each buffer to the caller
    /// after a successful copy to NIC-owned storage. A failed submission
    /// stays in the retry FIFO or at the head of the original queue.
    pub fn send_queued_recycling(&mut self, frames: &mut VecDeque<Vec<u8>>, recycle: impl FnMut(Vec<u8>)) {
        if frames.is_empty() { return; }
        if !self.link_up() {
            frames.clear();
            return;
        }
        match &mut *self.controller {
            Controller::OrbitaVm(nic) => nic.send_burst(|send| self.tx.drain(frames, send, recycle)),
            Controller::Intel(nic) => nic.send_burst(|send| self.tx.drain(frames, send, recycle)),
            Controller::Igb(nic) => nic.send_burst(|send| self.tx.drain(frames, send, recycle)),
            nic => self.tx.drain(frames, |frame| nic.send(frame), recycle),
        }
    }

    /// Hardware packet, byte, drop and backpressure counters.
    pub fn stats(&self) -> E1000Stats {
        match &*self.controller {
            Controller::OrbitaVm(nic) => nic.stats,
            Controller::Intel(nic) => nic.stats(),
            Controller::Igb(nic) => nic.stats,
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
            Controller::OrbitaVm(_) => true, // No DMA and no outstanding host references.
            Controller::Intel(nic) => nic.reset().is_ok(),
            Controller::Igb(nic) => nic.stop(),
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

    #[test]
    fn a_full_transmit_fifo_returns_the_unsent_suffix_without_reordering_control_frames() {
        let mut queue = TxQueue::default();
        let mut frames = VecDeque::new();
        frames.push_back(vec![0; 8]);
        frames.push_back(vec![0; FRAME_MAX + 1]);
        for i in 0..BACKLOG + 6 {
            let mut frame = vec![0u8; 60];
            frame[13] = i as u8;
            frame[47] = [0x10, 0x50, 0x18, 0x11][i % 4];
            frame[48] = i.wrapping_mul(41) as u8;
            frames.push_back(frame);
        }
        let expected: Vec<_> = frames.iter().skip(2).cloned().collect();
        let mut wire = Vec::new();
        let mut returned = Vec::new();
        queue.drain(&mut frames, |packet| {
            if wire.len() == 3 { return false; }
            wire.push(packet.to_vec());
            true
        }, |v| returned.push(v));
        assert_eq!(returned, wire);
        assert_eq!(queue.0.len(), BACKLOG);
        assert_eq!(frames.len(), 3);
        assert_eq!(frames.front(), Some(&expected[BACKLOG + 3]));
        queue.drain(&mut frames, |_| false, |_| panic!("still blocked"));
        assert_eq!(frames.len(), 3);
        queue.drain(&mut frames, |packet| { wire.push(packet.to_vec()); true }, |v| returned.push(v));
        assert_eq!(returned, expected);
        assert_eq!(wire, expected);
        assert!(frames.is_empty() && queue.0.is_empty());
    }
    use alloc::vec;

    #[test]
    fn only_supported_ethernet_ids_match() {
        for (vid, did, label) in [
            (0x8086, 0x100c, "e1000"),
            (0x8086, 0x100e, "e1000"),
            (0x8086, 0x100f, "e1000"),
            (0x8086, 0x10d3, "e1000e"),
            (0x8086, 0x10c9, "igb"),
            (0x1af4, 0x1041, "virtio-net"),
            (0x1af4, 0x1000, "virtio-net"),
            (0x10ec, 0x8139, "rtl8139"),
        ] {
            assert_eq!(Model::from_pci(vid, did).unwrap().label(), label);
        }
        assert_eq!(Model::from_pci(0x1af4, 0x1042), None);
        assert_eq!(Model::from_pci(0x8086, 0x8139), None);
        assert_eq!(Model::from_pci(0x8086, 0x100d), None);
        assert_eq!(Model::from_pci(0x8086, 0x1009), None);
        assert_eq!(Model::from_pci(0x8086, 0x10ca), None); // 82576 VF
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
