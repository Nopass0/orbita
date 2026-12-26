//! One advanced descriptor per Ethernet packet. The 82576 overwrites the
//! receive address with metadata, so re-arming always rewrites all 16 bytes.
use super::super::FRAME_MAX;
use crate::E1000Stats;
use alloc::vec::Vec;
use core::{
    cell::UnsafeCell,
    ptr,
    sync::atomic::{Ordering, fence},
};

const DEPTH: usize = 128;
const ROOM: usize = 2048;
const DD: u32 = 1;
const RX_EOP: u32 = 2;
const FRAME_ERRORS: u32 = 0x9700_0000;
const TX_DATA: u32 = 0x0030_0000;
const TX_EOP_IFCS_RS_DEXT: u32 = 0x2b00_0000;

#[repr(C, align(16))]
#[derive(Copy, Clone, Default)]
struct Descriptor {
    address: u64,
    command: u32, // RX status/error or TX type/length
    detail: u32,  // RX length/VLAN or TX payload/status
}

#[repr(C, align(128))]
struct Block([UnsafeCell<Descriptor>; 8]);
#[repr(C, align(64))]
struct Packet(UnsafeCell<[u8; ROOM]>);

pub(super) const LENGTH: u32 = (DEPTH * size_of::<Descriptor>()) as u32;
pub(super) const RX_TAIL: u32 = (DEPTH - 1) as u32;
const _: () = {
    assert!(DEPTH.is_power_of_two() && DEPTH >= 8 && DEPTH.is_multiple_of(8));
    assert!(size_of::<Descriptor>() == 16 && size_of::<Block>() == 128);
    assert!(FRAME_MAX <= ROOM);
};

/// Buffers never move after construction. The sole software owner must
/// quiesce DMA before dropping these allocations.
struct Storage {
    descriptors: Vec<Block>,
    packets: Vec<Packet>,
}

impl Storage {
    fn new() -> Result<Self, &'static str> {
        let mut descriptors = Vec::new();
        let mut packets = Vec::new();
        descriptors
            .try_reserve_exact(DEPTH / 8)
            .map_err(|_| "igb: ring allocation failed")?;
        packets
            .try_reserve_exact(DEPTH)
            .map_err(|_| "igb: buffer allocation failed")?;
        descriptors.resize_with(DEPTH / 8, || {
            Block(core::array::from_fn(|_| UnsafeCell::default()))
        });
        packets.resize_with(DEPTH, || Packet(UnsafeCell::new([0; ROOM])));
        Ok(Self {
            descriptors,
            packets,
        })
    }

    fn slot(&self, index: usize) -> *mut Descriptor {
        self.descriptors[index / 8].0[index % 8].get()
    }

    fn packet(&self, index: usize) -> *mut u8 {
        self.packets[index].0.get().cast()
    }
}

fn next(index: usize) -> usize {
    (index + 1) & (DEPTH - 1)
}

pub(super) struct Rx {
    storage: Storage,
    head: usize,
    split: bool,
}

impl Rx {
    pub(super) fn new() -> Result<Self, &'static str> {
        let ring = Self {
            storage: Storage::new()?,
            head: 0,
            split: false,
        };
        for index in 0..DEPTH {
            ring.arm(index);
        }
        Ok(ring)
    }

    pub(super) fn address(&self) -> u64 {
        self.storage.slot(0) as u64
    }

    fn arm(&self, index: usize) {
        let descriptor = Descriptor {
            address: self.storage.packet(index) as u64,
            command: 0,
            detail: 0,
        };
        // Initial setup or a completed descriptor; RDT has not advanced yet.
        unsafe { ptr::write_volatile(self.storage.slot(index), descriptor) }
    }

    fn status(&self) -> u32 {
        unsafe { ptr::read_volatile(&raw const (*self.storage.slot(self.head)).command) }
    }

    pub(super) fn pending(&self) -> bool {
        self.status() & DD != 0
    }

    pub(super) fn drain(
        &mut self,
        stats: &mut E1000Stats,
        mut consume: impl FnMut(&[u8]),
    ) -> Option<u32> {
        let mut last = None;
        for _ in 0..64 {
            let status = self.status();
            if status & DD == 0 {
                break;
            }
            fence(Ordering::Acquire);
            let i = self.head;
            let len = unsafe {
                ptr::read_volatile(&raw const (*self.storage.slot(i)).detail) as u16 as usize
            };
            let end = status & RX_EOP != 0;
            if !self.split && end && status & FRAME_ERRORS == 0 && (14..=FRAME_MAX).contains(&len) {
                // DD transfers ownership to the CPU. The borrow ends before
                // re-arming and publication of the new tail.
                consume(unsafe { core::slice::from_raw_parts(self.storage.packet(i), len) });
                stats.rx_frames += 1;
                stats.rx_bytes += len as u64;
            } else if !self.split {
                stats.rx_dropped += 1;
            }
            self.split = !end;
            self.arm(i);
            self.head = next(i);
            last = Some(i as u32);
        }
        last
    }
}

pub(super) struct Tx {
    storage: Storage,
    head: usize,
    tail: usize,
}

impl Tx {
    pub(super) fn new() -> Result<Self, &'static str> {
        Ok(Self {
            storage: Storage::new()?,
            head: 0,
            tail: 0,
        })
    }

    pub(super) fn address(&self) -> u64 {
        self.storage.slot(0) as u64
    }

    pub(super) fn tail(&self) -> u32 {
        self.tail as u32
    }

    fn reclaim(&mut self) {
        while self.head != self.tail {
            let slot = self.storage.slot(self.head);
            if unsafe { ptr::read_volatile(&raw const (*slot).detail) } & DD == 0 {
                break;
            }
            fence(Ordering::Acquire);
            self.head = next(self.head);
        }
    }

    pub(super) fn submit(&mut self, frame: &[u8], stats: &mut E1000Stats) -> bool {
        if !(14..=FRAME_MAX).contains(&frame.len()) {
            return false;
        }
        let after = next(self.tail);
        if after == self.head {
            self.reclaim();
            if after == self.head {
                stats.tx_backpressure += 1;
                return false;
            }
        }
        let packet = self.storage.packet(self.tail);
        let len = frame.len().max(60);
        let descriptor = Descriptor {
            address: packet as u64,
            command: TX_DATA | TX_EOP_IFCS_RS_DEXT | len as u32,
            detail: (len as u32) << 14,
        };
        // This slot is software-owned and remains private until TDT.
        unsafe {
            ptr::copy_nonoverlapping(frame.as_ptr(), packet, frame.len());
            ptr::write_bytes(packet.add(frame.len()), 0, len - frame.len());
            ptr::write_volatile(self.storage.slot(self.tail), descriptor);
        }
        self.tail = after;
        stats.tx_frames += 1;
        stats.tx_bytes += frame.len() as u64;
        true
    }
}

#[cfg(test)]
mod tests;
