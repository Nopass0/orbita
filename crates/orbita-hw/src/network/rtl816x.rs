//! Experimental Realtek RTL8169SB and RTL8168B descriptor-mode Ethernet.
//!
//! Only the two documented MAC revisions are allowed. Later chips share
//! these PCI IDs but require different PHY and firmware sequences. The
//! caller disables PCI bus mastering until both descriptor rings are ready.

use super::{FRAME_MAX, valid_mac};
use crate::E1000Stats;
use alloc::{vec, vec::Vec};
use core::ptr::{addr_of_mut, read_volatile, write_volatile};
use core::sync::atomic::{Ordering, fence};

const TNPDS: usize = 0x20;
const CMD: usize = 0x37;
const TPPOLL: usize = 0x38;
const IMR: usize = 0x3c;
const ISR: usize = 0x3e;
const TCR: usize = 0x40;
const RCR: usize = 0x44;
const CFG9346: usize = 0x50;
const PHYSTATUS: usize = 0x6c;
const RMS: usize = 0xda;
const CPLUS: usize = 0xe0;
const RDSAR: usize = 0xe4;
const SIZE_TX: usize = 0xec;
const RESET: u8 = 1 << 4;
const RX_TX: u8 = (1 << 3) | (1 << 2);
const NORMAL_QUEUE: u8 = 1 << 6;
const OWN: u32 = 1 << 31;
const EOR: u32 = 1 << 30;
const FIRST_LAST: u32 = (1 << 29) | (1 << 28);
const RX_ERRORS: u32 = (1 << 22) | (1 << 21) | (1 << 20) | (1 << 19);
const SLOT_BYTES: usize = 2048;
const DEPTH: usize = 128;

#[derive(Debug, Eq, PartialEq, Clone, Copy)]
enum Chip {
    Sb,
    B,
}

impl Chip {
    fn identify(device_id: u16, tcr: u32) -> Option<Self> {
        // XID is the read-only high version field of TxConfig. Check the
        // device family too. Do not apply these tables to later 8111 chips.
        match (device_id, (tcr >> 20) & 0xfc8) {
            (0x8169, 0x100) => Some(Self::Sb),
            (0x8168, 0x380) => Some(Self::B),
            _ => None,
        }
    }

    fn cplus(self, current: u16) -> u16 {
        // Retain reserved bits and disable checksum offload and VLAN stripping.
        let value = current & !((1 << 6) | (1 << 5));
        match self {
            Self::Sb => value | (1 << 3), // PCI multiple read/write
            Self::B => value,
        }
    }

    fn tx_threshold(self) -> u8 {
        match self {
            Self::Sb => 0x3f, // no early TX
            Self::B => 0x0c,  // 12 * 128 bytes
        }
    }
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Descriptor {
    flags: u32,
    options: u32,
    address: u64,
}

/// Sixteen 16-byte descriptors naturally form an aligned base unit.
#[repr(C, align(256))]
#[derive(Default, Clone, Copy)]
struct Group([Descriptor; 16]);

#[repr(align(64))]
#[derive(Clone)]
struct Packet([u8; SLOT_BYTES]);

struct Ring {
    desc: Vec<Group>,
    buffers: Vec<Packet>,
    current: usize,
}

impl Ring {
    fn new(receive: bool) -> Self {
        let mut ring = Self {
            desc: vec![Group::default(); DEPTH / 16],
            buffers: vec![Packet([0; SLOT_BYTES]); DEPTH],
            current: 0,
        };
        for i in 0..DEPTH {
            ring.publish(i, if receive { OWN | SLOT_BYTES as u32 } else { 0 });
        }
        ring
    }

    fn dma(&self) -> u64 {
        self.desc.as_ptr() as u64
    }

    fn descriptor(&mut self, i: usize) -> *mut Descriptor {
        debug_assert!(i < DEPTH);
        // SAFETY: groups contain exactly 16 packed, naturally aligned
        // descriptors, the backing allocation is never resized.
        unsafe { self.desc.as_mut_ptr().cast::<Descriptor>().add(i) }
    }

    fn publish(&mut self, i: usize, flags: u32) {
        let descriptor = self.descriptor(i);
        let address = self.buffers[i].0.as_mut_ptr() as u64;
        let end = if i + 1 == DEPTH { EOR } else { 0 };
        // SAFETY: the descriptor is host-owned until OWN is set last.
        unsafe {
            write_volatile(addr_of_mut!((*descriptor).options), 0);
            write_volatile(addr_of_mut!((*descriptor).address), address);
            fence(Ordering::Release);
            write_volatile(addr_of_mut!((*descriptor).flags), flags | end);
        }
    }

    fn completed(&mut self) -> Option<u32> {
        let ptr = self.descriptor(self.current);
        // SAFETY: only read the status until the device clears OWN.
        let status = unsafe { read_volatile(core::ptr::addr_of!((*ptr).flags)) };
        if status & OWN != 0 {
            return None;
        }
        fence(Ordering::Acquire);
        Some(status)
    }

    fn drain(&mut self, mut consume: impl FnMut(&[u8]), stats: &mut E1000Stats) {
        for _ in 0..DEPTH {
            let Some(status) = self.completed() else {
                break;
            };
            let index = self.current;
            let count = (status & 0x3fff) as usize;
            if status & (FIRST_LAST | RX_ERRORS) == FIRST_LAST
                && (18..=FRAME_MAX + 4).contains(&count)
            {
                let len = count - 4; // RX length includes FCS
                consume(&self.buffers[index].0[..len]);
                stats.rx_frames += 1;
                stats.rx_bytes += len as u64;
            } else {
                stats.rx_dropped += 1;
            }
            self.publish(index, OWN | SLOT_BYTES as u32);
            self.current = (index + 1) % DEPTH;
        }
    }

    fn transmit(&mut self, packet: &[u8], stats: &mut E1000Stats) -> bool {
        if !(14..=FRAME_MAX).contains(&packet.len()) {
            return false;
        }
        if self.completed().is_none() {
            stats.tx_backpressure += 1;
            return false;
        }
        let index = self.current;
        let len = packet.len().max(60);
        let dest = &mut self.buffers[index].0;
        dest[..packet.len()].copy_from_slice(packet);
        dest[packet.len()..len].fill(0);
        self.publish(index, OWN | FIRST_LAST | len as u32);
        self.current = (index + 1) % DEPTH;
        stats.tx_frames += 1;
        stats.tx_bytes += packet.len() as u64;
        true
    }
}

struct Registers(*mut u8);

impl Registers {
    fn r8(&self, off: usize) -> u8 {
        unsafe { read_volatile(self.0.add(off)) }
    }
    fn r16(&self, off: usize) -> u16 {
        unsafe { read_volatile(self.0.add(off).cast()) }
    }
    fn r32(&self, off: usize) -> u32 {
        unsafe { read_volatile(self.0.add(off).cast()) }
    }
    fn w8(&self, off: usize, v: u8) {
        unsafe { write_volatile(self.0.add(off), v) }
    }
    fn w16(&self, off: usize, v: u16) {
        unsafe { write_volatile(self.0.add(off).cast(), v) }
    }
    fn w32(&self, off: usize, v: u32) {
        unsafe { write_volatile(self.0.add(off).cast(), v) }
    }
    fn address(&self, off: usize, addr: u64) {
        self.w32(off + 4, (addr >> 32) as u32);
        self.w32(off, addr as u32);
    }
    fn reset(&self) -> bool {
        self.w16(IMR, 0);
        self.w8(CMD, RESET);
        for _ in 0..100_000 {
            if self.r8(CMD) & RESET == 0 {
                return true;
            }
            core::hint::spin_loop();
        }
        false
    }
    fn configure(&self, chip: Chip, tx: u64, rx: u64) {
        self.w8(CFG9346, 0xc0);
        self.w16(CPLUS, chip.cplus(self.r16(CPLUS)));
        // The controller's command register precedes RCR/TCR. PCI DMA is
        // still masked by the caller until valid ring bases are installed.
        self.w8(CMD, RX_TX);
        self.w16(IMR, 0);
        self.w16(ISR, u16::MAX);
        self.w8(SIZE_TX, chip.tx_threshold());
        self.w16(RMS, (FRAME_MAX + 4) as u16);
        self.address(TNPDS, tx);
        self.address(RDSAR, rx);
        self.w32(TCR, (3 << 24) | (7 << 8));
        self.w32(0x08, u32::MAX);
        self.w32(0x0c, u32::MAX);
        self.w32(RCR, (7 << 13) | (7 << 8) | 0x0e);
        self.w8(CFG9346, 0);
        self.r8(CMD); // flush posted writes
    }
}

pub(super) struct Rtl816x {
    regs: Registers,
    rx: Ring,
    tx: Ring,
    pub(super) mac: [u8; 6],
    pub(super) stats: E1000Stats,
}

// The chosen PCI function and its two rings are exclusive to this instance.
unsafe impl Send for Rtl816x {}

impl Rtl816x {
    /// Check the existing, firmware-mapped function before touching PCI
    /// command bits. The full probe checks again before issuing a reset.
    pub(super) fn check_revision(base: u64, device_id: u16) -> Result<(), &'static str> {
        let regs = Registers(base as *mut u8);
        Chip::identify(device_id, regs.r32(TCR))
            .map(|_| ())
            .ok_or("rtl816x: unsupported MAC revision")
    }

    pub(super) fn probe(base: u64, device_id: u16) -> Result<Self, &'static str> {
        let regs = Registers(base as *mut u8);
        let chip =
            Chip::identify(device_id, regs.r32(TCR)).ok_or("rtl816x: unsupported MAC revision")?;
        if !regs.reset() {
            return Err("rtl816x: reset timed out");
        }
        let mac = core::array::from_fn(|i| regs.r8(i));
        if !valid_mac(mac) {
            return Err("rtl816x: invalid MAC");
        }
        let rx = Ring::new(true);
        let tx = Ring::new(false);
        fence(Ordering::Release);
        regs.configure(chip, tx.dma(), rx.dma());
        if regs.r8(CMD) & (RESET | RX_TX) != RX_TX {
            if !regs.reset() {
                core::mem::forget(rx);
                core::mem::forget(tx);
            }
            return Err("rtl816x: RX/TX disabled");
        }
        Ok(Self {
            regs,
            rx,
            tx,
            mac,
            stats: E1000Stats::default(),
        })
    }

    pub(super) fn speed_mbps(&self) -> u16 {
        let status = self.regs.r8(PHYSTATUS);
        if status == 0xff || status & 2 == 0 {
            return 0;
        }
        match status & 0x1c {
            0x10 => 1000,
            8 => 100,
            4 => 10,
            _ => 0,
        }
    }

    pub(super) fn send(&mut self, frame: &[u8]) -> bool {
        if !self.tx.transmit(frame, &mut self.stats) {
            return false;
        }
        fence(Ordering::Release);
        self.regs.w8(TPPOLL, NORMAL_QUEUE);
        true
    }

    pub(super) fn drain(&mut self, consume: impl FnMut(&[u8])) {
        let start = self.stats.rx_frames + self.stats.rx_dropped;
        self.rx.drain(consume, &mut self.stats);
        if self.stats.rx_frames + self.stats.rx_dropped != start {
            self.regs.w16(ISR, self.regs.r16(ISR));
        }
    }

    pub(super) fn stop(&mut self) -> bool {
        self.regs.reset()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_pci_id_alone_never_authorizes_a_mac_revision() {
        assert_eq!(Chip::identify(0x8168, 0x3800_0000), Some(Chip::B));
        assert_eq!(Chip::identify(0x8169, 0x1000_0000), Some(Chip::Sb));
        for (device, tcr) in [
            (0x8169, 0x3800_0000),
            (0x8168, 0x1000_0000),
            (0x8168, 0x5400_0000),
            (0x8169, 0x1800_0000),
            (0x8168, 0x3000_0000),
            (0x8169, u32::MAX),
        ] {
            assert_eq!(Chip::identify(device, tcr), None);
        }
        let mut mmio = [0u32; 64];
        mmio[TCR / 4] = 0x5400_0000;
        let before = mmio;
        assert!(Rtl816x::check_revision(mmio.as_mut_ptr() as u64, 0x8168).is_err());
        assert_eq!(mmio, before);
        assert!(Rtl816x::probe(mmio.as_mut_ptr() as u64, 0x8168).is_err());
        assert_eq!(mmio, before);
    }

    #[test]
    fn register_layout_keeps_both_halves_of_dma_addresses() {
        for chip in [Chip::Sb, Chip::B] {
            let mut mmio = [0u32; 64];
            let regs = Registers(mmio.as_mut_ptr().cast());
            regs.configure(chip, 0x5_1234_5600, 0x2_feed_aa00);
            assert_eq!((regs.r32(TNPDS + 4), regs.r32(TNPDS)), (5, 0x1234_5600));
            assert_eq!((regs.r32(RDSAR + 4), regs.r32(RDSAR)), (2, 0xfeed_aa00));
            assert_eq!(regs.r16(IMR), 0);
            assert_eq!(regs.r8(CMD), RX_TX);
            assert_eq!(regs.r8(CFG9346), 0);
            assert_eq!(regs.r8(SIZE_TX), chip.tx_threshold());
            assert_eq!(regs.r16(CPLUS) & 0x60, 0);
            assert_eq!(regs.r16(RMS) as usize, FRAME_MAX + 4);
        }
    }

    #[test]
    fn receive_drops_fragments_and_errors_then_recycles_aligned_slots() {
        assert_eq!(core::mem::size_of::<Descriptor>(), 16);
        assert_eq!(core::mem::size_of::<Group>(), 256);
        let mut ring = Ring::new(true);
        assert_eq!(ring.dma() & 255, 0);
        let mut stats = E1000Stats::default();
        ring.current = DEPTH - 1;
        ring.publish(DEPTH - 1, EOR | FIRST_LAST | 64);
        ring.buffers[DEPTH - 1].0[2] = 42;
        for (i, bad) in [
            (1 << 29) | 64,
            FIRST_LAST | (1 << 21) | 128,
            FIRST_LAST | 0x3fff,
        ]
        .into_iter()
        .enumerate()
        {
            ring.publish(i, bad);
        }
        ring.drain(
            |packet| assert_eq!((packet.len(), packet[2]), (60, 42)),
            &mut stats,
        );
        assert_eq!(
            (stats.rx_frames, stats.rx_dropped, stats.rx_bytes),
            (1, 3, 60)
        );
        assert_eq!(ring.current, 3);
        assert_eq!(ring.desc.last().unwrap().0[15].flags, OWN | EOR | 2048);
        assert_eq!(ring.desc[0].0[0].flags, OWN | 2048);
    }

    #[test]
    fn tx_padding_ring_wrap_and_backpressure_do_not_corrupt_inflight_bytes() {
        let mut ring = Ring::new(false);
        let mut stats = E1000Stats::default();
        for i in 0..DEPTH {
            assert!(ring.transmit(&[i as u8; 64], &mut stats));
        }
        assert!(!ring.transmit(&[255; 64], &mut stats));
        assert_eq!(ring.buffers[0].0[..64], [0; 64]);
        assert_eq!(
            ring.desc.last().unwrap().0[15].flags,
            OWN | EOR | FIRST_LAST | 64
        );
        ring.publish(0, 0);
        assert!(ring.transmit(&[7; 42], &mut stats));
        assert_eq!(ring.buffers[0].0[42..60], [0; 18]);
        assert_eq!(ring.desc[0].0[0].flags, OWN | FIRST_LAST | 60);
        assert_eq!(stats.tx_backpressure, 1);
    }
}
