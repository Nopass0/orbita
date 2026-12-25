//! One-shot entropy input from a modern virtio PCI device after firmware exit.
//! The device writes only to a private pinned allocation. No DMA descriptor
//! ever references a caller's stack or the kernel random generator itself.
use crate::pci::{
    PciDevice, PciInventory, VirtioDeviceType, VirtioTransport, read_config_u32, write_config_u32,
};
use crate::virtio::{VIRTIO_F_VERSION_1, VirtioPci, Virtqueue};
use alloc::boxed::Box;
use core::sync::atomic::{Ordering, fence};

const LENGTH: usize = 32;
const DEPTH: usize = 8;
const POLLS: usize = 1_000_000;
const MMIO: u32 = 2;
const DMA: u32 = 4;
const NO_INTX: u32 = 1 << 10;

#[repr(align(64))]
struct Sample([u8; LENGTH]);

impl Sample {
    fn export(&self, seed: &mut [u8; LENGTH]) -> Result<(), &'static str> {
        // Catch stuck/untouched buffers. Entropy quality still depends on
        // a trusted VM backend. This is not an estimate of entropy.
        if self.0[..16] == self.0[16..]
            || self
                .0
                .chunks_exact(16)
                .any(|half| half.iter().all(|&v| v == half[0]))
        {
            return Err("virtio-rng: invalid sample");
        }
        seed.copy_from_slice(&self.0);
        Ok(())
    }
}

impl Drop for Sample {
    fn drop(&mut self) {
        // The device acknowledged reset before the sample was released.
        for byte in &mut self.0 {
            // SAFETY: exclusively owned, valid byte, no live DMA.
            unsafe { core::ptr::write_volatile(byte, 0) };
        }
    }
}

fn supported(dev: &PciDevice) -> bool {
    dev.address.segment == 0
        && dev.normalized_header_type() == 0
        && matches!(dev.vendor_device_id(), (0x1af4, 0x1005 | 0x1044))
        && dev.virtio_transport == Some(VirtioTransport::Modern)
        && dev.virtio_device_type == Some(VirtioDeviceType::Entropy)
}

/// Fill exactly 32 bytes from a PCI entropy device. Partial completions
/// share a finite poll budget. A failed request leaves a zeroed output.
/// Call only when firmware and CPU entropy sources are unavailable.
///
/// # Safety
/// The BSP must own the PCI inventory, configuration ports and unused
/// entropy devices exclusively after ExitBootServices. The kernel heap
/// and the devices' MMIO BARs must be identity-mapped. Heap allocations
/// must be physically contiguous and suitable for coherent DMA.
pub unsafe fn fill(inventory: &PciInventory, seed: &mut [u8; LENGTH]) -> Result<(), &'static str> {
    seed.fill(0);
    let mut error = "virtio-rng: no modern PCI entropy device";
    for device in inventory
        .devices()
        .iter()
        .filter(|dev| supported(dev))
        .take(2)
    {
        match collect(device, seed) {
            Ok(()) => return Ok(()),
            Err(reason) => error = reason,
        }
    }
    Err(error)
}

fn collect(dev: &PciDevice, seed: &mut [u8; LENGTH]) -> Result<(), &'static str> {
    let address = dev.address;
    let (vendor, device) = dev.vendor_device_id();
    if read_config_u32(address, 0) != u32::from(vendor) | (u32::from(device) << 16) {
        return Err("virtio-rng: PCI function changed");
    }
    let mut pci = VirtioPci::regions(dev).map_err(|_| "virtio-rng: missing capabilities")?;
    // Mask DMA during reset and setup, including old firmware descriptors.
    // Never write back the upper W1C status bits of the command register.
    let original = read_config_u32(address, 4) & 0xffff;
    let disabled = (original | MMIO | NO_INTX) & !DMA;
    write_config_u32(address, 4, disabled);
    if read_config_u32(address, 4) & (MMIO | DMA) != MMIO {
        write_config_u32(address, 4, original);
        return Err("virtio-rng: cannot guard DMA");
    }
    let mut queue = None;
    let mut sample = Box::new(Sample([0; LENGTH]));
    let result = (|| {
        let features = pci
            .negotiate(0)
            .map_err(|_| "virtio-rng: negotiation failed")?;
        if features & VIRTIO_F_VERSION_1 == 0 || pci.num_queues() == 0 {
            return Err("virtio-rng: version 1 and queue 0 required");
        }
        let ring = queue.insert(
            pci.setup_queue(0, DEPTH as u16)
                .map_err(|_| "virtio-rng: queue unavailable")?,
        );
        ring.suppress_interrupts();
        write_config_u32(address, 4, disabled | DMA);
        if read_config_u32(address, 4) & DMA == 0 {
            return Err("virtio-rng: DMA unavailable");
        }
        pci.driver_ok();
        if !pci.operational() {
            return Err("virtio-rng: device not ready");
        }
        read_sample(ring, sample.0.as_mut_ptr() as u64, POLLS, |ring, _, _| {
            ring.kick()
        })?;
        if !pci.operational() {
            return Err("virtio-rng: failed during read");
        }
        Ok(())
    })();
    let stopped = pci.reset().is_ok();
    write_config_u32(address, 4, disabled);
    if !stopped {
        // A late write must never target memory returned to the allocator.
        // Keep the small buffers pinned permanently if reset was not acknowledged.
        core::mem::forget(queue);
        core::mem::forget(sample);
        return Err("virtio-rng: reset not acknowledged");
    }
    fence(Ordering::Acquire);
    write_config_u32(address, 4, original);
    result?;
    sample.export(seed)
}

fn read_sample(
    ring: &mut Virtqueue,
    address: u64,
    mut polls: usize,
    mut notify: impl FnMut(&mut Virtqueue, u16, usize),
) -> Result<(), &'static str> {
    let mut pending = [false; DEPTH];
    let mut filled = 0;
    while filled < LENGTH {
        let remaining = LENGTH - filled;
        let head = ring
            .push(&[], &[(address + filled as u64, remaining as u32)])
            .map_err(|_| "virtio-rng: descriptor unavailable")?;
        pending[usize::from(head)] = true;
        notify(ring, head, remaining);
        let count = loop {
            if polls == 0 {
                return Err("virtio-rng: timeout");
            }
            polls -= 1;
            if let Some((_, len)) = ring.pop_single(&mut pending) {
                break len as usize;
            }
            core::hint::spin_loop();
        };
        if count == 0 || count > remaining {
            return Err("virtio-rng: invalid completion length");
        }
        filled += count;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complete_only_after_all_bytes_arrive() {
        let mut ring = Virtqueue::test_ring(8);
        let mut steps = [3, 1, 28].into_iter();
        let mut expected = LENGTH;
        read_sample(&mut ring, 0x2000, 3, |ring, head, remaining| {
            assert_eq!(remaining, expected);
            let len = steps.next().unwrap();
            expected -= len;
            ring.test_complete(u32::from(head), len as u32);
        })
        .unwrap();
        assert_eq!(expected, 0);
        assert_eq!(ring.in_flight(), 0);
    }

    #[test]
    fn no_credit_for_zero_oversized_corrupt_or_late_completions() {
        for (id, len) in [(0, 0), (0, 33), (65536, 32), (1, 32), (0, u32::MAX)] {
            let mut ring = Virtqueue::test_ring(8);
            assert!(
                read_sample(&mut ring, 0x2000, 4, |ring, _, _| ring
                    .test_complete(id, len))
                .is_err()
            );
        }
        let mut ring = Virtqueue::test_ring(8);
        assert!(read_sample(&mut ring, 0x2000, 4, |_, _, _| {}).is_err());
        assert_eq!(ring.in_flight(), 1);
        let mut ring = Virtqueue::test_ring(8);
        assert!(
            read_sample(&mut ring, 0x2000, 4, |ring, id, _| {
                ring.test_complete(u32::from(id), 1)
            })
            .is_err()
        );
    }

    #[test]
    fn stuck_or_partly_untouched_samples_do_not_seed_the_pool() {
        let mut seed = [0u8; LENGTH];
        for bytes in [
            [0; LENGTH],
            [0xff; LENGTH],
            core::array::from_fn(|i| (i % 16) as u8),
            core::array::from_fn(|i| if i < 16 { 0 } else { i as u8 }),
        ] {
            assert!(Sample(bytes).export(&mut seed).is_err());
            assert_eq!(seed, [0; LENGTH]);
        }
        let test = core::array::from_fn(|i| i as u8);
        Sample(test).export(&mut seed).unwrap();
        assert_eq!(seed, test);
    }
}
