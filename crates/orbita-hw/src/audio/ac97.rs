//! Intel 82801AA AC’97 (QEMU AC97), stereo 48 kHz, signed 16-bit PCM out.
//! One producer on the BSP. No IRQ, capture or reprogramming PIT channels.
//! Only the range between CIV and LVI belongs to the controller. The next
//! slot is published by moving LVI *after* all its samples are written.

use crate::{PciAddress, read_config_u32, write_config_u32};
use alloc::vec::Vec;
use core::sync::atomic::{Ordering, fence};
use orbita_arch_x86_64::io::Port;

const RING: usize = 32;
const SAMPLES: usize = 960; // 480 stereo frames per descriptor = 10 ms
const MAX_PENDING: usize = 6;
const DCH: u32 = 1 << 16; // PO_SR[0] in the packed CIV/LVI/SR word
const FIFOE: u32 = 16 << 16;

#[derive(Clone)]
#[repr(C, align(16))]
struct Block([i16; SAMPLES]);

/// Keep DMA memory stationary until the bus master has stopped.
struct Buffers {
    descriptors: Vec<u64>,
    blocks: Vec<Block>,
}

fn dma_address(start: usize, len: usize) -> Option<u32> {
    if start == 0 || start & 7 != 0 || start.checked_add(len.checked_sub(1)?)? > u32::MAX as usize {
        return None;
    }
    Some(start as u32)
}

fn ports(mixer: u32, bus: u32) -> Option<(u16, u16)> {
    let io = |bar: u32, mask| {
        let base = (bar & !3) as u16;
        (bar >> 16 == 0 && bar & 3 == 1 && base >= 0x400 && base & mask == 0).then_some(base)
    };
    let mixer = io(mixer, 255u16)?;
    let bus = io(bus, 63u16)?;
    (bus & !255 != mixer).then_some((mixer, bus))
}

impl Buffers {
    fn new() -> Option<(Self, u32)> {
        let blocks = alloc::vec![Block([0; SAMPLES]); RING];
        let mut descriptors = Vec::with_capacity(RING);
        for block in &blocks {
            let address = dma_address(block.0.as_ptr() as usize, size_of::<Block>())?;
            // IOC/BUP clear. Length counts 16-bit samples, not frames or bytes.
            descriptors.push(address as u64 | (SAMPLES as u64) << 32);
        }
        let address = dma_address(descriptors.as_ptr() as usize, size_of::<u64>() * RING)?;
        Some((
            Self {
                descriptors,
                blocks,
            },
            address,
        ))
    }
}

/// Determine how many descriptors the controller can still read. Includes
/// the current descriptor until DMA halts at the last valid one.
fn remaining(next: usize, status: u32) -> Result<usize, &'static str> {
    let current = status as usize & 31;
    let distance = (next + RING - current) % RING;
    if status & FIFOE != 0 || !(1..=MAX_PENDING).contains(&distance) {
        return Err("AC97: invalid playback cursor or FIFO error");
    }
    Ok(if status & DCH != 0 { 0 } else { distance })
}

/// The active playback engine. The caller must poll while data is queued.
pub struct Ac97 {
    bus: u16,
    buffers: Option<Buffers>,
    next: usize,
    running: bool,
}

impl Ac97 {
    /// Bind a known Intel 82801AA multimedia audio function.
    ///
    /// # Safety
    /// Requires exclusive ownership of the PCI function, privileged port I/O
    /// and identity-mapped, coherent, physically contiguous heap allocations.
    pub unsafe fn probe(address: PciAddress) -> Result<Self, &'static str> {
        if address.segment != 0
            || read_config_u32(address, 0) != 0x2415_8086
            || read_config_u32(address, 8) >> 16 != 0x0401
        {
            return Err("AC97: unsupported PCI device");
        }
        let (mixer, bus) = ports(
            read_config_u32(address, 0x10),
            read_config_u32(address, 0x14),
        )
        .ok_or("AC97: invalid mixer or bus-master I/O BAR")?;
        let (buffers, table) = Buffers::new().ok_or("AC97: no low 32-bit DMA memory")?;
        let command = read_config_u32(address, 4) & 0xffff;
        write_config_u32(address, 4, command | 1); // decode ports
        // SAFETY: both port windows were validated above. Reset only PCM out.
        unsafe {
            Port::<u32>::new(bus + 0x2c).write(2); // release cold reset
            if !(0..4096).any(|_| Port::<u32>::new(bus + 0x30).read() & 0x100 != 0) {
                return Err("AC97: primary codec unavailable");
            }
            let mut control = Port::<u8>::new(bus + 0x1b);
            control.write(0);
            if !(0..4096).any(|_| Port::<u16>::new(bus + 0x16).read() & 1 != 0) {
                return Err("AC97: PCM engine busy");
            }
            control.write(2);
            if !(0..4096).any(|_| control.read() & 2 == 0) {
                return Err("AC97: reset timeout");
            }
            Port::<u16>::new(mixer).write(0); // codec defaults to 48 kHz
            Port::<u16>::new(mixer + 2).write(0); // master unity
            Port::<u16>::new(mixer + 0x18).write(0x0808); // PCM unity, both channels
            fence(Ordering::Release);
            Port::<u32>::new(bus + 0x10).write(table);
        }
        write_config_u32(address, 4, command | 5); // DMA and port I/O
        Ok(Self {
            bus,
            buffers: Some(buffers),
            next: 0,
            running: false,
        })
    }

    /// Includes the final draining blocks after the producer becomes idle.
    pub fn running(&self) -> bool {
        self.running
    }

    /// Refill at most 60 ms without waiting for the device. The callback
    /// supplies complete interleaved left/right blocks and returns false when
    /// idle. Poll about every 5 ms while running or on new playback requests.
    pub fn pump(&mut self, mut fill: impl FnMut(&mut [i16]) -> bool) -> Result<(), &'static str> {
        // SAFETY: the playback register block is owned from probe through drop.
        let pending = if self.running {
            let status = unsafe { Port::<u32>::new(self.bus + 0x14).read() };
            remaining(self.next, status)?
        } else {
            0
        };
        if pending == MAX_PENDING {
            return Ok(());
        }
        let buffers = self.buffers.as_mut().ok_or("AC97: disconnected")?;
        debug_assert_eq!(buffers.descriptors.len(), RING);
        fence(Ordering::Acquire);
        let mut produced = 0;
        for _ in pending..MAX_PENDING {
            if !fill(&mut buffers.blocks[self.next].0) {
                break;
            }
            self.next = (self.next + 1) % RING;
            produced += 1;
        }
        let mut control = Port::<u8>::new(self.bus + 0x1b);
        if produced > 0 {
            // SAFETY: completed samples are visible before LVI and Run are
            // written. No slot within the outstanding range was modified.
            fence(Ordering::Release);
            unsafe {
                Port::<u8>::new(self.bus + 0x15).write(((self.next + RING - 1) % RING) as u8);
                if !self.running {
                    control.write(1);
                }
            }
            self.running = true;
        } else if pending == 0 && self.running {
            // SAFETY: DCH was already set. Stop producing silence on the host.
            unsafe {
                control.write(0);
            }
            self.running = false;
        }
        Ok(())
    }
}

impl Drop for Ac97 {
    fn drop(&mut self) {
        // SAFETY: same exclusive owner. Never return live DMA memory to the
        // allocator if a faulty controller does not acknowledge the stop.
        unsafe {
            Port::<u8>::new(self.bus + 0x1b).write(0);
            if !(0..4096).any(|_| Port::<u16>::new(self.bus + 0x16).read() & 1 != 0) {
                core::mem::forget(self.buffers.take());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_protects_current_dma_and_wraps_at_slot_31() {
        for current in 0..RING {
            for depth in 1..=MAX_PENDING {
                let next = (current + depth) % RING;
                assert_eq!(remaining(next, current as u32), Ok(depth));
            }
            assert_eq!(remaining((current + 1) % RING, current as u32 | DCH), Ok(0));
        }
        assert!(remaining(1, FIFOE).is_err());
        assert!(remaining(4, 5).is_err());
        assert!(remaining(0, 0).is_err());
        assert_eq!(size_of::<Block>(), 1920);
    }

    #[test]
    fn rejects_misaligned_unmapped_overlapping_or_non_io_bars() {
        assert_eq!(ports(0xc001, 0xc101), Some((0xc000, 0xc100)));
        assert_eq!(ports(0xc001, 0xc041), None);
        assert_eq!(ports(0xc000, 0xc101), None);
        assert_eq!(ports(0xc001, 0x12001), None);
        assert_eq!(ports(0xc005, 0xc101), None);
        assert_eq!(ports(0xc001, 1), None);
    }

    #[test]
    fn dma_limit_applies_to_the_last_byte_too() {
        assert_eq!(dma_address(0xffff_f000, 4096), Some(0xffff_f000));
        assert_eq!(dma_address(0xffff_f000, 4097), None);
        assert_eq!(dma_address(0x1004, 32), None);
        assert_eq!(dma_address(usize::MAX - 7, 32), None);
    }
}
