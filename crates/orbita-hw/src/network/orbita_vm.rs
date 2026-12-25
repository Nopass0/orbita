//! Single-vCPU Orbita VM Ethernet v1. Port transactions are synchronous.
//! The host owns the RX contents only while processing an RX doorbell.
use super::{
    Controller, E1000Stats, FRAME_MAX, Model, NetworkDevice, PciAddress, TxQueue, valid_mac,
};
use alloc::boxed::Box;
use core::mem::ManuallyDrop;
use core::sync::atomic::{Ordering, compiler_fence};

const LINK: u32 = 1;
const PENDING: u32 = 2;
const READY: u32 = 4;
const BATCH: usize = 32;
const PAGE: u64 = 4096;

/// Direct-boot contract supplied by the kernel. Physical probes never
/// construct this value or use these pages as DMA storage.
pub struct VmNetworkIo {
    /// Guest Ethernet address.
    pub mac: [u8; 6],
    /// Link and queue status input port.
    pub status: u16,
    /// TX length output and acknowledgement input port.
    pub tx: u16,
    /// RX request output and length input port.
    pub rx: u16,
    /// Reserved identity-mapped transmit page.
    pub tx_buffer: u64,
    /// Reserved identity-mapped receive page.
    pub rx_buffer: u64,
    /// Read one 32-bit port value.
    pub input: fn(u16) -> u32,
    /// Write one 32-bit port value.
    pub output: fn(u16, u32),
}

pub(super) struct Nic {
    io: VmNetworkIo,
    pub(super) mac: [u8; 6],
    pub(super) stats: E1000Stats,
}

impl NetworkDevice {
    /// The PCI ID is meaningful only on a direct Orbita VM boot with
    /// the optional Ethernet device at the designated address.
    pub fn matches_orbita_vm(active: bool, address: PciAddress, id: (u16, u16)) -> bool {
        active
            && id == (0xfffe, 4)
            && (
                address.segment,
                address.bus,
                address.device,
                address.function,
            ) == (0, 0, 3, 0)
    }

    /// Attach the explicitly advertised virtual Ethernet function.
    /// No bus-master enable, BAR writes, IRQ setup or host callbacks.
    ///
    /// # Safety
    /// The caller must verify direct entry and the PCI Ethernet class,
    /// have exclusive access to the device and its two reserved pages,
    /// and supply the direct boot ABI port operations for the same VM.
    /// The host must keep the RX page stable until the next RX request
    /// and finish copying TX before acknowledging a submission.
    pub unsafe fn orbita_vm(
        active: bool,
        address: PciAddress,
        id: (u16, u16),
        io: VmNetworkIo,
    ) -> Result<Self, &'static str> {
        if !Self::matches_orbita_vm(active, address, id) {
            return Err("orbita-vm: missing Ethernet function");
        }
        if !valid_mac(io.mac)
            || io.tx_buffer == io.rx_buffer
            || [io.tx_buffer, io.rx_buffer]
                .iter()
                .any(|&page| page == 0 || page % PAGE != 0 || page > usize::MAX as u64 - PAGE)
            || io.status == io.tx
            || io.status == io.rx
            || io.tx == io.rx
        {
            return Err("orbita-vm: invalid Ethernet mailbox");
        }
        let status = (io.input)(io.status);
        if status == u32::MAX {
            return Err("orbita-vm: Ethernet status unavailable");
        }
        let nic = Nic {
            mac: io.mac,
            io,
            stats: E1000Stats::default(),
        };
        Ok(Self {
            controller: ManuallyDrop::new(Controller::OrbitaVm(Box::new(nic))),
            address,
            id,
            model: Model::OrbitaVm,
            tx: TxQueue::default(),
            link: (status & LINK != 0, 0),
            next_link_ms: 0,
        })
    }
}

impl Nic {
    fn status(&self) -> u32 {
        let status = (self.io.input)(self.io.status);
        if status == u32::MAX { 0 } else { status }
    }

    pub(super) fn link_up(&self) -> bool {
        self.status() & LINK != 0
    }

    pub(super) fn rx_pending(&self) -> bool {
        self.status() & (LINK | PENDING) == LINK | PENDING
    }

    pub(super) fn send_burst<T>(
        &mut self,
        submit: impl FnOnce(&mut dyn FnMut(&[u8]) -> bool) -> T,
    ) -> T {
        let mut remaining = BATCH;
        submit(&mut |frame| {
            if remaining == 0 {
                return false;
            }
            remaining -= 1;
            self.send(frame)
        })
    }

    pub(super) fn send(&mut self, frame: &[u8]) -> bool {
        if !(14..=FRAME_MAX).contains(&frame.len()) {
            return false;
        }
        if self.status() & (LINK | READY) != LINK | READY {
            self.stats.tx_backpressure += 1;
            return false;
        }
        // SAFETY: the exclusive TX page is reserved at direct boot. The
        // frame fits the page and may originate in RX, a distinct page.
        unsafe {
            core::ptr::copy_nonoverlapping(
                frame.as_ptr(),
                self.io.tx_buffer as *mut u8,
                frame.len(),
            );
        }
        // Port I/O is marked nomem. Never let a copy cross either doorbell.
        compiler_fence(Ordering::SeqCst);
        (self.io.output)(self.io.tx, frame.len() as u32);
        let accepted = (self.io.input)(self.io.tx);
        compiler_fence(Ordering::SeqCst);
        if accepted != 1 {
            self.stats.tx_backpressure += 1;
            return false;
        }
        self.stats.tx_frames += 1;
        self.stats.tx_bytes += frame.len() as u64;
        true
    }

    pub(super) fn drain(&mut self, mut consume: impl FnMut(&[u8])) {
        if !self.rx_pending() {
            return;
        }
        for _ in 0..BATCH {
            compiler_fence(Ordering::SeqCst);
            (self.io.output)(self.io.rx, 1);
            let len = (self.io.input)(self.io.rx) as usize;
            compiler_fence(Ordering::SeqCst);
            if len == 0 {
                break;
            }
            if !(14..=FRAME_MAX).contains(&len) {
                self.stats.rx_dropped += 1;
                continue;
            }
            // SAFETY: the length was bounded *before* forming the slice.
            // The synchronous consumer cannot retain it across a doorbell.
            let frame = unsafe { core::slice::from_raw_parts(self.io.rx_buffer as *const u8, len) };
            consume(frame);
            self.stats.rx_frames += 1;
            self.stats.rx_bytes += len as u64;
        }
    }
}

#[cfg(test)]
mod tests;
