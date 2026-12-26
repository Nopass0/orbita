//! Intel e1000 NIC driver (8254x and 82574L legacy descriptors).
//!
//! Supports interrupt-driven receive and explicit drains: device reset, MAC
//! from EEPROM, RX/TX descriptor rings in identity-mapped DMA memory, and
//! link status. The BSP can enable receive IRQs after validating its route.
//!
//! Tested against QEMU's `-device e1000` (default 8086:100e) on the user
//! network stack (`-netdev user`).

mod gc;

use alloc::vec;
use alloc::vec::Vec;

// --- register offsets (bytes, from the 8254x datasheet) -------------------
const REG_ICR: usize = 0xc0;
const REG_IMS: usize = 0xd0;
const REG_IMC: usize = 0xd8;
/// Receive timer, minimum descriptor threshold and receive overrun.
pub const RX_IRQ: u32 = (1 << 7) | (1 << 4) | (1 << 6);
const REG_CTRL: usize = 0x0000;
const REG_STATUS: usize = 0x0008;
const REG_EERD: usize = 0x0014;
const REG_RXCTRL: usize = 0x0100;
const REG_TCTL: usize = 0x0400;
const REG_TIPG: usize = 0x0410;
const REG_RDBAL: usize = 0x2800;
const REG_RDBAH: usize = 0x2804;
const REG_RDLEN: usize = 0x2808;
const REG_RDH: usize = 0x2810;
const REG_RDT: usize = 0x2818;
const REG_TDBAL: usize = 0x3800;
const REG_TDBAH: usize = 0x3804;
const REG_TDLEN: usize = 0x3808;
const REG_TDH: usize = 0x3810;
const REG_TDT: usize = 0x3818;
const REG_RAL0: usize = 0x5400;
const REG_RAH0: usize = 0x5404;
const REG_MTA: usize = 0x5200;

const CTRL_SLU: u32 = 1 << 6; // set link up
const CTRL_ASDE: u32 = 1 << 5; // auto-speed detection
const CTRL_RST: u32 = 1 << 26; // device reset
const STATUS_LU: u32 = 1 << 1; // link up
const EERD_START: u32 = 1 << 0;
const EERD_DONE: u32 = 1 << 4;
const RXCTRL_EN: u32 = 1 << 1;
// Accept broadcast (DHCP/ARP) and multicast (IPv6 ND) frames.
const RXCTRL_BAM: u32 = 1 << 15;
const RXCTRL_MPE: u32 = 1 << 4;
// Strip the trailing CRC from received frames.
const RXCTRL_SECRC: u32 = 1 << 26;
const TCTL_EN: u32 = 1 << 1;
const TCTL_PSP: u32 = 1 << 3;

const RX_RING_LEN: usize = 128;
const TX_RING_LEN: usize = 64;
// Notify the adapter during long bursts, including before running out
// of descriptors. Never wait for a second packet before publishing.
const TX_BURST: usize = 16;
// RCTL.BSIZE = 00, BSEX = 0. The DMA slot must fit the programmed
// size even when a received frame will be rejected by the stack.
const RX_BUFFER_LEN: usize = 2048;
const MAX_FRAME: usize = 1518;

/// Errors reported by [`E1000::probe`].
#[derive(Debug)]
pub enum E1000Error {
    /// MMIO BAR0 missing on the controller.
    NoMmioBar,
    /// Device did not finish reset in time.
    ResetTimeout,
    /// EEPROM MAC read failed.
    MacUnavailable,
    /// DMA ring allocation lost 16-byte alignment (allocator regression).
    RingMisaligned,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Profile {
    Gc82544,
    Legacy,
    Pcie,
}

/// RX/TX statistics for `netcfg`.
#[derive(Debug, Default, Copy, Clone)]
pub struct E1000Stats {
    pub rx_frames: u64,
    pub rx_dropped: u64,
    pub rx_bytes: u64,
    pub tx_frames: u64,
    /// Frames rejected because every usable descriptor is still in flight.
    pub tx_backpressure: u64,
    pub tx_bytes: u64,
}

#[repr(C, align(16))]
#[derive(Debug, Copy, Clone, Default)]
struct RxDescriptor {
    buffer: u64,
    length: u16,
    checksum: u16,
    status: u8,
    errors: u8,
    special: u16,
}

#[repr(C, align(16))]
#[derive(Debug, Copy, Clone, Default)]
struct TxDescriptor {
    buffer: u64,
    length: u16,
    cso: u8,
    cmd: u8,
    status: u8,
    css: u8,
    special: u16,
}

impl TxDescriptor {
    const CMD_EOP: u8 = 1 << 0;
    const CMD_IFCS: u8 = 1 << 1;
    const CMD_RS: u8 = 1 << 3;
    const STATUS_DD: u8 = 1 << 0;
}

/// Returns the next producer index for `tail`, or `None` when advancing
/// would reach the oldest unreclaimed descriptor (`cleanup`). Both
/// indices are within the TX ring. One slot is reserved to distinguish
/// full from empty: for example, the last slot before cleanup cannot
/// be submitted.
fn tx_advance(tail: usize, cleanup: usize) -> Option<usize> {
    let next = (tail + 1) % TX_RING_LEN;
    (next != cleanup).then_some(next)
}

/// A poll-mode e1000 NIC bound to one controller.
pub struct E1000 {
    base: *mut u32,
    mac: [u8; 6],
    rx_descriptors: Vec<RxDescriptor>,
    /// Backing storage (owned); NIC-visible addresses in `*_addrs`.
    rx_buffers: Vec<Vec<u8>>,
    rx_addrs: [u64; RX_RING_LEN],
    rx_tail: usize,
    discarding: bool,
    tx_descriptors: Vec<TxDescriptor>,
    tx_buffers: Vec<Vec<u8>>,
    tx_addrs: [u64; TX_RING_LEN],
    tx_tail: usize,
    tx_next_cleanup: usize,
    stats: E1000Stats,
}

/// Allocate `len` bytes of storage plus a 16-byte pad and return
/// (storage, aligned_address). Heap Vec<u8> is only 1-aligned, so the
/// aligned view lives at an offset inside the storage.
fn aligned_buffer(len: usize) -> (Vec<u8>, u64) {
    let storage = vec![0u8; len + 16];
    let base = storage.as_ptr() as usize;
    let aligned = (base + 15) & !15;
    (storage, aligned as u64)
}

/// 16-byte-aligned address inside a padded storage buffer.
fn aligned_view(storage: &[u8]) -> u64 {
    let base = storage.as_ptr() as usize;
    ((base + 15) & !15) as u64
}

// The device is only touched through volatile accessors; the driver owns
// the rings exclusively.
unsafe impl Send for E1000 {}

impl E1000 {
    /// The MMIO register read by the BSP IRQ entry to deassert INTx.
    pub fn interrupt_cause_address(&self) -> u64 {
        self.base as u64 + REG_ICR as u64
    }

    /// Enable or mask receive interrupts, flushing posted PCI writes.
    pub fn rx_interrupts(&self, enabled: bool) {
        self.write32(if enabled { REG_IMS } else { REG_IMC }, RX_IRQ);
        self.read32(REG_STATUS);
    }

    /// Check the next descriptor once after arming the interrupt to avoid a lost wake.
    pub fn rx_pending(&self) -> bool {
        let descriptor = self.rx_descriptors.as_ptr().wrapping_add(self.rx_tail);
        // SAFETY: rx_tail always indexes the mapped receive ring owned by this NIC.
        unsafe { core::ptr::addr_of!((*descriptor).status).read_volatile() & 1 != 0 }
    }

    /// Clear prior interrupt causes before starting a new wait.
    pub fn clear_interrupts(&self) -> u32 {
        self.read32(REG_ICR)
    }

    /// Initialize the controller at its mapped register BAR.
    pub fn probe(base: u64) -> Result<Self, E1000Error> {
        Self::probe_model(base, Profile::Legacy)
    }

    pub(crate) fn probe_model(base: u64, profile: Profile) -> Result<Self, E1000Error> {
        if base == 0 {
            return Err(E1000Error::NoMmioBar);
        }
        let rx_buffers: Vec<Vec<u8>> = Vec::new();
        let rx_addrs = [0u64; RX_RING_LEN];
        let tx_buffers: Vec<Vec<u8>> = Vec::new();
        let tx_addrs = [0u64; TX_RING_LEN];
        let mut device = Self {
            base: base as *mut u32,
            mac: [0; 6],
            rx_descriptors: vec![RxDescriptor::default(); RX_RING_LEN],
            rx_buffers,
            rx_addrs,
            rx_tail: 0,
            discarding: false,
            tx_descriptors: vec![TxDescriptor::default(); TX_RING_LEN],
            tx_buffers,
            tx_addrs,
            tx_tail: 0,
            tx_next_cleanup: 0,
            stats: E1000Stats::default(),
        };
        for _ in 0..RX_RING_LEN {
            let (storage, _address) = aligned_buffer(RX_BUFFER_LEN);
            device.rx_buffers.push(storage);
        }
        for index in 0..RX_RING_LEN {
            device.rx_addrs[index] = aligned_view(&device.rx_buffers[index]);
        }
        for _ in 0..TX_RING_LEN {
            let (storage, _address) = aligned_buffer(MAX_FRAME);
            device.tx_buffers.push(storage);
        }
        for index in 0..TX_RING_LEN {
            device.tx_addrs[index] = aligned_view(&device.tx_buffers[index]);
        }
        device.reset()?;
        // Read identity before publishing any DMA addresses. Failed probes
        // must never leave the hardware pointing at freed heap storage.
        if profile == Profile::Gc82544 {
            device.reload_gc()?;
        }
        device.mac = device.read_mac(profile)?;
        device.program_receive_filters();
        device.write32(REG_CTRL, device.read32(REG_CTRL) | CTRL_SLU | CTRL_ASDE);
        device.init_rings(profile)?;
        Ok(device)
    }

    pub(crate) fn reset(&self) -> Result<(), E1000Error> {
        self.write32(REG_IMC, u32::MAX);
        self.write32(REG_RXCTRL, 0);
        self.write32(REG_TCTL, TCTL_PSP);
        let ctrl = self.read32(REG_CTRL);
        self.write32(REG_CTRL, ctrl | CTRL_RST);
        // Wait for the RST bit to self-clear (bounded spin).
        for _ in 0..100_000 {
            if self.read32(REG_CTRL) & CTRL_RST == 0 {
                self.write32(REG_IMC, u32::MAX);
                self.clear_interrupts();
                return Ok(());
            }
            core::hint::spin_loop();
        }
        Err(E1000Error::ResetTimeout)
    }

    fn init_rings(&mut self, profile: Profile) -> Result<(), E1000Error> {
        // RX ring: descriptors reference identity-mapped heap buffers.
        // `dma_check` asserts the invariant that physical == virtual here.
        for (index, descriptor) in self.rx_descriptors.iter_mut().enumerate() {
            if self.rx_addrs[index] & 0xF != 0 {
                return Err(E1000Error::RingMisaligned);
            }
            descriptor.buffer = self.rx_addrs[index];
            descriptor.status = 0;
        }
        core::sync::atomic::fence(core::sync::atomic::Ordering::Release);
        let rx_phys = self.rx_descriptors.as_ptr() as u64;
        self.write32(REG_RDBAL, rx_phys as u32);
        self.write32(REG_RDBAH, (rx_phys >> 32) as u32);
        self.write32(REG_RDLEN, (RX_RING_LEN * 16) as u32);
        self.write32(REG_RDH, 0);
        self.write32(REG_RDT, (RX_RING_LEN - 1) as u32);

        let tx_phys = self.tx_descriptors.as_ptr() as u64;
        self.write32(REG_TDBAL, tx_phys as u32);
        self.write32(REG_TDBAH, (tx_phys >> 32) as u32);
        self.write32(REG_TDLEN, (TX_RING_LEN * 16) as u32);
        self.write32(REG_TDH, 0);
        self.write32(REG_TDT, 0);

        // Transmitter: enable, pad short packets.
        self.write32(REG_TCTL, TCTL_EN | TCTL_PSP | (0x10 << 4) | (0x40 << 12));
        // Standard inter-packet gap for 1000 Mb/s full duplex.
        let ipgt = if profile == Profile::Gc82544 { 8 } else { 6 };
        self.write32(REG_TIPG, ipgt | (8 << 10) | (6 << 20));
        // Receiver on.
        self.write32(
            REG_RXCTRL,
            RXCTRL_EN | RXCTRL_BAM | RXCTRL_MPE | RXCTRL_SECRC,
        );
        Ok(())
    }

    fn program_receive_filters(&self) {
        // Unicast MAC into RAL0/RAH0 (with AV bit), clear multicast table:
        // QEMU's slirp only needs unicast + broadcast frames.
        let bytes = self.mac;
        let low = u32::from(bytes[0]) | u32::from(bytes[1]) << 8 | u32::from(bytes[2]) << 16
            | u32::from(bytes[3]) << 24;
        let high = (u32::from(bytes[4]) | u32::from(bytes[5]) << 8) | (1 << 31);
        self.write32(REG_RAL0, low);
        self.write32(REG_RAH0, high);
        for index in 0..0x80 {
            self.write32(REG_MTA + index * 4, 0);
        }
    }

    fn read_mac(&self, profile: Profile) -> Result<[u8; 6], E1000Error> {
        // Hardware normally auto-loads the address from NVM on reset.
        let lo = self.read32(REG_RAL0).to_le_bytes();
        let hi = self.read32(REG_RAH0).to_le_bytes();
        let mac = [lo[0], lo[1], lo[2], lo[3], hi[0], hi[1]];
        if hi[3] & 0x80 != 0 && crate::network::valid_mac(mac) {
            return Ok(mac);
        }
        // 82544GC uses the reloaded receive address only. Do not try
        // the later EERD command encoding on an uninitialised 82544.
        if profile == Profile::Gc82544 {
            return Err(E1000Error::MacUnavailable);
        }
        let pcie = profile == Profile::Pcie;
        let mut words = [0u16; 3];
        for (index, word) in words.iter_mut().enumerate() {
            *word = self.read_eeprom_word(index as u8, pcie).ok_or(E1000Error::MacUnavailable)?;
        }
        let mac = [
            words[0] as u8,
            (words[0] >> 8) as u8,
            words[1] as u8,
            (words[1] >> 8) as u8,
            words[2] as u8,
            (words[2] >> 8) as u8,
        ];
        crate::network::valid_mac(mac).then_some(mac).ok_or(E1000Error::MacUnavailable)
    }

    fn read_eeprom_word(&self, address: u8, pcie: bool) -> Option<u16> {
        let (shift, done) = if pcie { (2, 1 << 1) } else { (8, EERD_DONE) };
        self.write32(REG_EERD, EERD_START | u32::from(address) << shift);
        for _ in 0..100_000 {
            let value = self.read32(REG_EERD);
            if value & done != 0 {
                return Some((value >> 16) as u16);
            }
            core::hint::spin_loop();
        }
        None
    }

    /// Whether the physical link negotiated up.
    pub fn link_up(&self) -> bool {
        let status = self.read32(REG_STATUS);
        status != u32::MAX && status & STATUS_LU != 0
    }

    /// Current negotiated link speed. Zero means no carrier.
    pub fn speed_mbps(&self) -> u32 {
        let status = self.read32(REG_STATUS);
        if status == u32::MAX || status & STATUS_LU == 0 {
            return 0;
        }
        match (status >> 6) & 3 {
            0 => 10,
            1 => 100,
            _ => 1000,
        }
    }

    /// The burned-in MAC address.
    pub fn mac(&self) -> [u8; 6] {
        self.mac
    }

    /// Live counters for `netcfg`.
    pub fn stats(&self) -> E1000Stats {
        self.stats
    }

    /// Raw RX head register (diagnostics: whether the NIC writes
    /// descriptors at all).
    pub fn rx_head_debug(&self) -> u32 {
        self.read32(REG_RDH)
    }

    /// Copies completed frames to an owned vector for callers that retain them.
    pub fn poll_rx(&mut self) -> Vec<Vec<u8>> {
        let mut frames = Vec::new();
        self.drain_rx_with(|frame| frames.push(frame.to_vec()));
        frames
    }

    /// Calls `consume` with each completed Ethernet frame before returning its
    /// descriptor to the NIC. The borrowed bytes are valid only during the call,
    /// so a synchronous network stack can parse them without copying.
    pub fn drain_rx_with(&mut self, mut consume: impl FnMut(&[u8])) {
        // DD is written last. Polling host RAM avoids a PCI read (and
        // often a VM exit) on every idle iteration. Bound the work per tick.
        let mut last = None;
        for _ in 0..RX_RING_LEN {
            let rx = self.rx_tail;
            let descriptor = self.rx_descriptors.as_mut_ptr().wrapping_add(rx);
            // SAFETY: rx is a ring index and the active descriptor is mapped
            // for device writeback. Volatile reads observe the NIC's status.
            let status = unsafe { core::ptr::read_volatile(core::ptr::addr_of!((*descriptor).status)) };
            if status & 1 == 0 {
                break;
            }
            core::sync::atomic::fence(core::sync::atomic::Ordering::Acquire);
            // SAFETY: after DD, the NIC has finished this descriptor. It
            // remains software-owned until the RDT write below.
            let length = unsafe {
                core::ptr::read_volatile(core::ptr::addr_of!((*descriptor).length))
            } as usize;
            // Ignore checksum-offload annotations, but discard damaged
            // frames and every fragment up to and including its EOP.
            let errors = unsafe { core::ptr::addr_of!((*descriptor).errors).read_volatile() };
            let eop = status & 2 != 0;
            if !self.discarding && eop && errors & 0x97 == 0 && (14..=MAX_FRAME).contains(&length) {
                let aligned = self.rx_addrs[rx] as *const u8;
                // SAFETY: rx_addrs holds owned DMA storage of RX_BUFFER_LEN bytes.
                // The slice does not survive the callback or descriptor return.
                consume(unsafe { core::slice::from_raw_parts(aligned, length) });
                self.stats.rx_frames += 1;
                self.stats.rx_bytes += length as u64;
            } else {
                self.stats.rx_dropped += 1;
            }
            // SAFETY: software owns this descriptor until notifying the NIC.
            unsafe { core::ptr::write_volatile(core::ptr::addr_of_mut!((*descriptor).status), 0) };
            self.discarding = !eop;
            last = Some(rx);
            self.rx_tail = (rx + 1) % RX_RING_LEN;
        }
        if let Some(rx) = last {
            core::sync::atomic::fence(core::sync::atomic::Ordering::Release);
            self.write32(REG_RDT, rx as u32);
        }
    }

    /// Tries to queue one Ethernet frame for transmission.
    ///
    /// Returns `false` for an empty or oversized `frame`, or when there
    /// is no reclaimable slot. On backpressure it does not touch the
    /// pending DMA buffers. A `true` result means queued, not delivered.
    pub fn send(&mut self, frame: &[u8]) -> bool {
        if !self.stage_tx(frame) { return false; }
        self.publish_tx();
        true
    }

    /// Submit ordered Ethernet frames without changing their bytes or
    /// boundaries. One tail write publishes up to `TX_BURST` descriptors.
    /// Returning early (including a full ring) still publishes the prefix.
    pub(crate) fn send_burst(&mut self, submit: impl FnOnce(&mut dyn FnMut(&[u8]) -> bool)) {
        let mut staged = 0;
        submit(&mut |frame| {
            if !self.stage_tx(frame) { return false; }
            staged += 1;
            if staged == TX_BURST {
                self.publish_tx();
                staged = 0;
            }
            true
        });
        if staged != 0 { self.publish_tx(); }
    }

    fn publish_tx(&self) {
        // All descriptor and buffer writes precede the MMIO tail update.
        core::sync::atomic::fence(core::sync::atomic::Ordering::Release);
        self.write32(REG_TDT, self.tx_tail as u32);
    }

    fn stage_tx(&mut self, frame: &[u8]) -> bool {
        if frame.is_empty() || frame.len() > MAX_FRAME {
            return false;
        }
        self.reclaim_tx();
        let tail = self.tx_tail;
        let Some(next) = tx_advance(tail, self.tx_next_cleanup) else {
            self.stats.tx_backpressure = self.stats.tx_backpressure.saturating_add(1);
            return false;
        };
        let aligned = self.tx_addrs[tail] as *mut u8;
        // SAFETY: `aligned` points into our owned, padded buffer.
        unsafe {
            core::ptr::copy_nonoverlapping(frame.as_ptr(), aligned, frame.len());
        }
        let descriptor = &mut self.tx_descriptors[tail];
        descriptor.buffer = self.tx_addrs[tail];
        descriptor.length = frame.len() as u16;
        descriptor.cso = 0;
        descriptor.cmd = TxDescriptor::CMD_EOP | TxDescriptor::CMD_IFCS | TxDescriptor::CMD_RS;
        descriptor.status = 0;
        descriptor.css = 0;
        descriptor.special = 0;

        self.tx_tail = next;
        self.stats.tx_frames += 1;
        self.stats.tx_bytes += frame.len() as u64;
        true
    }

    /// Returns completed TX buffers to software in submission order.
    /// Stops at the first descriptor the device has not marked done.
    fn reclaim_tx(&mut self) {
        while self.tx_next_cleanup != self.tx_tail {
            // SAFETY: cleanup is always a valid ring index. Queue memory
            // lives in self; the NIC writes back status asynchronously.
            let status = unsafe {
                let descriptor = self.tx_descriptors.as_ptr().add(self.tx_next_cleanup);
                core::ptr::read_volatile(core::ptr::addr_of!((*descriptor).status))
            };
            if status & TxDescriptor::STATUS_DD == 0 {
                break;
            }
            core::sync::atomic::fence(core::sync::atomic::Ordering::Acquire);
            self.tx_next_cleanup = (self.tx_next_cleanup + 1) % TX_RING_LEN;
        }
    }

    fn read32(&self, offset: usize) -> u32 {
        unsafe { core::ptr::read_volatile(self.base.add(offset / 4)) }
    }

    fn write32(&self, offset: usize, value: u32) {
        unsafe { core::ptr::write_volatile(self.base.add(offset / 4), value) }
    }
}


#[cfg(test)]
mod tx_tests {
    use super::*;

    #[test]
    fn rx_interrupt_mask_excludes_transmit_and_link_events() {
        assert_eq!(super::RX_IRQ, 0xd0);
        assert_eq!(super::RX_IRQ & 0x7, 0);
    }

    #[test]
    fn tx_ring_reserves_one_slot_and_wraps_after_reclaim() {
        let mut tail = 0;
        let cleanup = 0;
        for _ in 0..TX_RING_LEN - 1 {
            tail = tx_advance(tail, cleanup).unwrap();
        }
        assert_eq!(tail, TX_RING_LEN - 1);
        assert_eq!(tx_advance(tail, cleanup), None);
        let cleanup = 1;
        assert_eq!(tx_advance(tail, cleanup), Some(0));
        assert_eq!(tx_advance(0, cleanup), None);
    }
}

#[cfg(test)]
mod rx_tests {
    use super::*;

    #[test]
    fn transmit_publishes_every_prefix_on_flush_and_never_reuses_a_busy_descriptor() {
        let mut mmio = vec![0u32; REG_TDT / 4 + 1];
        let tail = mmio.as_mut_ptr().wrapping_add(REG_TDT / 4);
        let mut nic = E1000 {
            base: mmio.as_mut_ptr(), mac: [0; 6],
            rx_descriptors: Vec::new(), rx_buffers: Vec::new(),
            rx_addrs: [0; RX_RING_LEN], rx_tail: 0, discarding: false,
            tx_descriptors: vec![TxDescriptor::default(); TX_RING_LEN],
            tx_buffers: Vec::new(), tx_addrs: [0; TX_RING_LEN],
            tx_tail: 0, tx_next_cleanup: 0, stats: E1000Stats::default(),
        };
        for addr in &mut nic.tx_addrs {
            let (buffer, address) = aligned_buffer(MAX_FRAME);
            nic.tx_buffers.push(buffer);
            *addr = address;
        }
        // SAFETY: the fake MMIO vector remains live and unresized for this test.
        let published = || unsafe { tail.read_volatile() } as usize;
        nic.send_burst(|send| {
            for i in 0..TX_RING_LEN - 1 {
                assert!(send(&[i as u8; 64]));
                assert_eq!(published(), (i + 1) / TX_BURST * TX_BURST);
            }
            assert!(!send(&[0xee; 64]));
        });
        assert_eq!(published(), TX_RING_LEN - 1);
        for (index, descriptor) in nic.tx_descriptors[..TX_RING_LEN - 1].iter().enumerate() {
            assert_eq!(descriptor.length, 64);
            assert_eq!(descriptor.cmd, TxDescriptor::CMD_EOP | TxDescriptor::CMD_IFCS | TxDescriptor::CMD_RS);
            // SAFETY: each descriptor refers to an owned tx_buffers allocation.
            assert_eq!(unsafe { core::slice::from_raw_parts(descriptor.buffer as *const u8, 64) }, [index as u8; 64]);
        }
        nic.tx_descriptors[1].status = TxDescriptor::STATUS_DD;
        assert!(!nic.send(&[0xdd; 64]));
        nic.tx_descriptors[0].status = TxDescriptor::STATUS_DD;
        nic.send_burst(|send| {
            assert!(send(&[0xcc; 60]));
            assert!(send(&[0xbb; 60]));
            assert!(!send(&[0xaa; 60]));
        });
        assert_eq!(published(), 1);
        assert_eq!(nic.tx_descriptors[0].length, 60);
        assert_eq!(nic.tx_descriptors[1].length, 64);
        assert_eq!(nic.stats().tx_frames, (TX_RING_LEN + 1) as u64);
        assert_eq!(nic.stats().tx_backpressure, 3);
    }

    #[test]
    fn callback_borrows_completed_frame_before_returning_the_slot() {
        let mut mmio = vec![0u32; (REG_RDT.max(REG_RDH) / 4) + 1];
        mmio[REG_RDH / 4] = 1;
        let (mut buffer, _) = aligned_buffer(MAX_FRAME);
        let address = aligned_view(&buffer);
        let offset = address as usize - buffer.as_ptr() as usize;
        let payload = [0x5au8; 64];
        buffer[offset..offset + payload.len()].copy_from_slice(&payload);
        let mut nic = E1000 {
            base: mmio.as_mut_ptr(),
            mac: [0; 6],
            rx_descriptors: vec![RxDescriptor::default(); RX_RING_LEN],
            rx_buffers: vec![buffer],
            rx_addrs: [0; RX_RING_LEN],
            rx_tail: 0,
            discarding: false,
            tx_descriptors: Vec::new(),
            tx_buffers: Vec::new(),
            tx_addrs: [0; TX_RING_LEN],
            tx_tail: 0,
            tx_next_cleanup: 0,
            stats: E1000Stats::default(),
        };
        nic.rx_addrs[0] = address;
        nic.rx_descriptors[0].length = payload.len() as u16;
        nic.rx_descriptors[0].status = 3;
        let mut observed = 0;
        nic.drain_rx_with(|frame| {
            assert_eq!(frame.as_ptr() as u64, address);
            assert_eq!(frame, &payload);
            observed += 1;
        });
        assert_eq!(observed, 1);
        assert_eq!(nic.rx_tail, 1);
        assert_eq!(nic.rx_descriptors[0].status, 0);
        assert_eq!(nic.stats().rx_frames, 1);
        nic.drain_rx_with(|_| panic!("empty ring must not invoke receiver"));

        // Simulate a split packet, a corrupt one and an oversized one.
        for (i, (status, errors, length)) in [(1, 0, 64), (3, 0, 64), (3, 1, 64), (3, 0, 2048)]
            .into_iter().enumerate()
        {
            nic.rx_descriptors[1 + i] = RxDescriptor {
                status, errors, length, ..RxDescriptor::default()
            };
        }
        nic.drain_rx_with(|_| panic!("invalid frames must be dropped"));
        assert_eq!(nic.stats().rx_dropped, 4);
        assert_eq!(mmio[REG_RDT / 4], 4);
        assert_eq!(nic.rx_tail, 5);
        assert!(!nic.discarding);
    }

    #[test]
    fn receive_slots_match_programmed_size_and_multicast_filter() {
        let (buf, start) = aligned_buffer(RX_BUFFER_LEN);
        assert!(start + 2048 <= buf.as_ptr() as u64 + buf.len() as u64);
        assert_eq!(RXCTRL_MPE, 1 << 4);
        assert_eq!(RXCTRL_MPE & (7 << 17), 0);
    }
}
