//! RTL8139 legacy C-mode driver with a wrapping RX byte ring and four TX slots.
//! I/O uses the memory BAR and poll mode. DMA addresses are strictly 32-bit.

use alloc::vec;
use alloc::vec::Vec;
use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{Ordering, fence};

use super::{FRAME_MAX, valid_mac};
use crate::E1000Stats;

const MAR0: usize = 0x08;
const TSD0: usize = 0x10;
const TSAD0: usize = 0x20;
const RBSTART: usize = 0x30;
const CMD: usize = 0x37;
const CAPR: usize = 0x38;
const IMR: usize = 0x3c;
const ISR: usize = 0x3e;
const TCR: usize = 0x40;
const RCR: usize = 0x44;
const MSR: usize = 0x58;

const RESET: u8 = 1 << 4;
const RX_TX: u8 = (1 << 3) | (1 << 2);
const EMPTY: u8 = 1;
const HOST_OWNS: u32 = 1 << 13;
const ABORT: u32 = 1 << 30;
const RX_OVERFLOW: u16 = (1 << 4) | (1 << 6);
const RX_LEN: usize = 32 * 1024;
const TX_LEN: usize = 1536;
const TX_COUNT: usize = 4;
pub(super) const DMA_BYTES: usize = RX_LEN + TX_LEN * TX_COUNT;
// Store-and-forward, 32 KiB, 1024-byte maximum DMA burst, wrapping at
// RX_LEN. Accept directed unicast, multicast and broadcast only.
const RX_CONFIG: u32 = (7 << 13) | (2 << 11) | (6 << 8) | 0x0e;

/// An aligned allocation fits in DMA32 only if its *last* byte fits.
fn dma32(start: usize, len: usize) -> Option<u32> {
    if start == 0 || start & 255 != 0 || start.checked_add(len.checked_sub(1)?)? > u32::MAX as usize
    {
        return None;
    }
    Some(start as u32)
}

enum Storage {
    Heap(Vec<u8>),
    Boot(&'static mut [u8]),
}

struct Buffer {
    storage: Storage,
    offset: usize,
    dma: u32,
}

impl Buffer {
    fn new(len: usize, reserved: Option<&'static mut [u8]>) -> Result<Self, &'static str> {
        let storage = match reserved {
            Some(bytes) => Storage::Boot(bytes),
            None => Storage::Heap(vec![0; len + 255]),
        };
        let bytes = match &storage {
            Storage::Heap(bytes) => bytes.as_slice(),
            Storage::Boot(bytes) => &bytes[..],
        };
        let start = bytes.as_ptr() as usize;
        let offset = (256 - (start & 255)) & 255;
        if offset + len > bytes.len() {
            return Err("rtl8139: short DMA reserve");
        }
        let dma = dma32(start + offset, len).ok_or("rtl8139: requires DMA buffers below 4 GiB")?;
        Ok(Self {
            storage,
            offset,
            dma,
        })
    }

    fn data(&mut self) -> &mut [u8] {
        match &mut self.storage {
            Storage::Heap(bytes) => &mut bytes[self.offset..],
            Storage::Boot(bytes) => &mut bytes[self.offset..],
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Rx {
    InProgress,
    Corrupt,
    Packet {
        len: usize,
        next: usize,
        valid: bool,
    },
}

fn rx_header(pos: usize, header: u32) -> Rx {
    let size = (header >> 16) as usize;
    if size == 0xfff0 {
        return Rx::InProgress;
    }
    if !(18..=FRAME_MAX + 4).contains(&size) {
        return Rx::Corrupt;
    }
    let next = (pos + size + 4).next_multiple_of(4) & (RX_LEN - 1);
    // The advertised size includes the 4-byte FCS, not the status header.
    Rx::Packet {
        len: size - 4,
        next,
        valid: header & 0x3f == 1,
    }
}

fn frame<'a>(ring: &'a [u8], pos: usize, len: usize, scratch: &'a mut [u8]) -> &'a [u8] {
    let start = (pos + 4) & (RX_LEN - 1);
    let first = RX_LEN - start;
    if len <= first {
        return &ring[start..start + len];
    }
    scratch[..first].copy_from_slice(&ring[start..RX_LEN]);
    scratch[first..len].copy_from_slice(&ring[..len - first]);
    &scratch[..len]
}

pub(super) struct Rtl8139 {
    base: *mut u8,
    rx: Buffer,
    tx: Buffer,
    rx_pos: usize,
    tx_slot: usize,
    scratch: [u8; FRAME_MAX],
    pub(super) mac: [u8; 6],
    pub(super) stats: E1000Stats,
}

// The owner has exclusive use of this BAR and its DMA buffers.
unsafe impl Send for Rtl8139 {}

impl Rtl8139 {
    pub(super) fn probe(
        base: u64,
        reserved: Option<&'static mut [u8]>,
    ) -> Result<Self, &'static str> {
        let (rx, tx) = if let Some(bytes) = reserved {
            if bytes.len() < DMA_BYTES {
                return Err("rtl8139: short DMA reserve");
            }
            let (rx, tx) = bytes.split_at_mut(RX_LEN);
            (Some(rx), Some(tx))
        } else {
            (None, None)
        };
        let mut nic = Self {
            base: base as *mut u8,
            rx: Buffer::new(RX_LEN, rx)?,
            tx: Buffer::new(TX_LEN * TX_COUNT, tx)?,
            rx_pos: 0,
            tx_slot: 0,
            scratch: [0; FRAME_MAX],
            mac: [0; 6],
            stats: E1000Stats::default(),
        };
        if !nic.stop() {
            return Err("rtl8139: reset timed out");
        }
        nic.mac = core::array::from_fn(|i| nic.r8(i));
        if !valid_mac(nic.mac) {
            return Err("rtl8139: invalid MAC");
        }
        nic.w16(IMR, 0);
        nic.w16(ISR, u16::MAX);
        nic.w32(RBSTART, nic.rx.dma);
        for slot in 0..TX_COUNT {
            nic.w32(TSAD0 + 4 * slot, nic.tx.dma + (slot * TX_LEN) as u32);
        }
        nic.w32(MAR0, u32::MAX);
        nic.w32(MAR0 + 4, u32::MAX);
        fence(Ordering::Release);
        nic.w8(CMD, RX_TX);
        nic.w32(TCR, (3 << 24) | (6 << 8));
        nic.w32(RCR, RX_CONFIG);
        nic.w16(CAPR, 0xfff0);
        Ok(nic)
    }

    pub(super) fn speed_mbps(&self) -> u32 {
        let status = self.r8(MSR);
        if status & 4 != 0 {
            0
        } else if status & 8 != 0 {
            10
        } else {
            100
        }
    }

    fn recover_rx(&mut self) {
        self.w8(CMD, RX_TX & !(1 << 3));
        let _ = self.r8(CMD);
        self.rx_pos = 0;
        self.w32(RBSTART, self.rx.dma);
        self.w8(CMD, RX_TX);
        self.w32(RCR, RX_CONFIG);
        self.w16(CAPR, 0xfff0);
        self.w16(ISR, RX_OVERFLOW);
    }

    pub(super) fn drain(&mut self, mut consume: impl FnMut(&[u8])) {
        let mut worked = false;
        for _ in 0..64 {
            if self.r8(CMD) & EMPTY != 0 {
                break;
            }
            // Ring positions are rounded to four bytes. The header always
            // fits contiguously even if its payload wraps back to byte zero.
            let ring = self.rx.data();
            let header = unsafe { read_volatile(ring.as_ptr().add(self.rx_pos).cast::<u32>()) };
            fence(Ordering::Acquire);
            match rx_header(self.rx_pos, header) {
                Rx::InProgress => break,
                Rx::Corrupt => {
                    self.stats.rx_dropped += 1;
                    self.recover_rx();
                    break;
                }
                Rx::Packet { len, next, valid } => {
                    if valid {
                        consume(frame(ring, self.rx_pos, len, &mut self.scratch));
                        self.stats.rx_frames += 1;
                        self.stats.rx_bytes += len as u64;
                    } else {
                        self.stats.rx_dropped += 1;
                    }
                    self.rx_pos = next;
                    fence(Ordering::Release);
                    self.w16(CAPR, (next as u16).wrapping_sub(16));
                    worked = true;
                }
            }
        }
        if worked {
            let events = self.r16(ISR);
            self.w16(ISR, events);
            if events & RX_OVERFLOW != 0 {
                self.stats.rx_dropped += 1;
            }
        }
    }

    pub(super) fn send(&mut self, packet: &[u8]) -> bool {
        if !(14..=FRAME_MAX).contains(&packet.len()) {
            return false;
        }
        let reg = TSD0 + self.tx_slot * 4;
        let status = self.r32(reg);
        if status & ABORT != 0 {
            self.w32(TCR, self.r32(TCR) | 1);
        }
        if status & HOST_OWNS == 0 {
            self.stats.tx_backpressure += 1;
            return false;
        }
        fence(Ordering::Acquire);
        let len = packet.len().max(60);
        let start = self.tx_slot * TX_LEN;
        let dest = &mut self.tx.data()[start..start + len];
        dest[..packet.len()].copy_from_slice(packet);
        dest[packet.len()..].fill(0);
        fence(Ordering::Release);
        self.w32(reg, (8 << 16) | len as u32);
        self.tx_slot = (self.tx_slot + 1) % TX_COUNT;
        self.stats.tx_frames += 1;
        self.stats.tx_bytes += packet.len() as u64;
        true
    }

    pub(super) fn stop(&mut self) -> bool {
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

    fn r8(&self, off: usize) -> u8 {
        unsafe { read_volatile(self.base.add(off)) }
    }
    fn r16(&self, off: usize) -> u16 {
        unsafe { read_volatile(self.base.add(off).cast()) }
    }
    fn r32(&self, off: usize) -> u32 {
        unsafe { read_volatile(self.base.add(off).cast()) }
    }
    fn w8(&self, off: usize, v: u8) {
        unsafe { write_volatile(self.base.add(off), v) }
    }
    fn w16(&self, off: usize, v: u16) {
        unsafe { write_volatile(self.base.add(off).cast(), v) }
    }
    fn w32(&self, off: usize, v: u32) {
        unsafe { write_volatile(self.base.add(off).cast(), v) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dma_rejects_truncation_zero_misalignment_and_overflow() {
        assert_eq!(dma32(0xffff_8000, RX_LEN), Some(0xffff_8000));
        assert_eq!(dma32(0xffff_8000, RX_LEN + 1), None);
        assert_eq!(dma32(0x1_0000_0000, RX_LEN), None);
        assert_eq!(dma32(usize::MAX - 255, RX_LEN), None);
        assert_eq!(dma32(0, RX_LEN), None);
        assert_eq!(dma32(0x1001, RX_LEN), None);
    }

    #[test]
    fn rx_rounds_next_pointer_and_strips_fcs() {
        assert_eq!(
            rx_header(RX_LEN - 4, (65 << 16) | 0x2001),
            Rx::Packet {
                len: 61,
                next: 68,
                valid: true
            }
        );
        assert_eq!(
            rx_header(0, (64 << 16) | 5),
            Rx::Packet {
                len: 60,
                next: 68,
                valid: false
            }
        );
        assert_eq!(rx_header(0, 0xfff0_0001), Rx::InProgress);
        assert_eq!(rx_header(0, 1), Rx::Corrupt);
        assert_eq!(rx_header(0, 2000 << 16), Rx::Corrupt);
    }

    #[test]
    fn only_wrapped_frames_need_a_copy() {
        let ring: Vec<u8> = (0..RX_LEN).map(|i| i as u8).collect();
        let mut scratch = [0; FRAME_MAX];
        assert_eq!(
            frame(&ring, 0, 60, &mut scratch).as_ptr(),
            ring[4..].as_ptr()
        );
        assert_eq!(frame(&ring, RX_LEN - 4, 60, &mut scratch), &ring[..60]);
        let bytes = frame(&ring, RX_LEN - 8, 60, &mut scratch);
        assert_eq!(&bytes[..4], &[252, 253, 254, 255]);
        assert_eq!(&bytes[4..], &ring[..56]);
    }
}
