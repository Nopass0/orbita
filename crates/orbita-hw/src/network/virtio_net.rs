//! Virtio 1.x network device using two split queues and no offloads.
//!
//! Version 1 always uses the 12-byte network header, even when merged
//! buffers have not been negotiated. One full frame fits in a single slot.

use alloc::vec;
use alloc::vec::Vec;

use super::{FRAME_MAX, valid_mac};
use crate::E1000Stats;
use crate::pci::PciDevice;
use crate::virtio::{VIRTIO_F_VERSION_1, VirtioPci, Virtqueue};

const F_MAC: u64 = 1 << 5;
const F_STATUS: u64 = 1 << 16;
const REQUIRED: u64 = VIRTIO_F_VERSION_1 | F_MAC;
const DEPTH: u16 = 128;
const HEADER: usize = 12;
const CAPACITY: usize = 2048;

#[derive(Clone)]
#[repr(align(64))]
struct Slot([u8; CAPACITY]);

/// A slot remains entirely owned by the device until a checked completion.
/// The allocator is untouched between initial provisioning and shutdown.
struct Ring {
    queue: Virtqueue,
    slots: Vec<Slot>,
    pending: Vec<bool>,
}

impl Ring {
    fn new(queue: Virtqueue) -> Self {
        queue.suppress_interrupts();
        let n = queue.size() as usize;
        Self {
            queue,
            slots: vec![Slot([0; CAPACITY]); n],
            pending: vec![false; n],
        }
    }

    fn post_rx(&mut self) -> bool {
        let Some(id) = self.queue.next_free() else {
            return false;
        };
        let addr = self.slots[id as usize].0.as_mut_ptr() as u64;
        if self.queue.push(&[], &[(addr, CAPACITY as u32)]).is_err() {
            return false;
        }
        self.pending[id as usize] = true;
        true
    }

    fn drain(&mut self, mut consume: impl FnMut(&[u8]), stats: &mut E1000Stats) {
        let mut reposted = false;
        for _ in 0..self.queue.size() {
            let Some((index, used)) = self.queue.pop_single(&mut self.pending) else {
                break;
            };
            let packet = &self.slots[index as usize].0;
            // Since no checksum, segmentation or merge features are enabled,
            // a partial frame or a packet requiring offloads is unusable.
            if let Some(payload) = frame(packet, used) {
                consume(payload);
                stats.rx_frames += 1;
                stats.rx_bytes += payload.len() as u64;
            } else {
                stats.rx_dropped += 1;
            }
            reposted |= self.post_rx();
        }
        if reposted {
            self.queue.kick();
        }
    }

    fn send(&mut self, frame: &[u8], stats: &mut E1000Stats) -> bool {
        if !(14..=FRAME_MAX).contains(&frame.len()) {
            return false;
        }
        while self.queue.pop_single(&mut self.pending).is_some() {}
        let Some(index) = self.queue.next_free() else {
            stats.tx_backpressure += 1;
            return false;
        };
        let packet = &mut self.slots[index as usize].0;
        let len = HEADER + frame.len();
        packet[..HEADER].fill(0);
        packet[HEADER..len].copy_from_slice(frame);
        if self
            .queue
            .push(&[(packet.as_ptr() as u64, len as u32)], &[])
            .is_err()
        {
            return false;
        }
        self.pending[index as usize] = true;
        self.queue.kick();
        stats.tx_frames += 1;
        stats.tx_bytes += frame.len() as u64;
        true
    }
}

fn frame(packet: &[u8], used: u32) -> Option<&[u8]> {
    let len = used as usize;
    if !(HEADER + 14..=HEADER + FRAME_MAX).contains(&len)
        || len > packet.len()
        || packet[0] & 1 != 0
        || packet[1] != 0
    {
        return None;
    }
    Some(&packet[HEADER..len])
}

pub(super) struct VirtioNet {
    pci: VirtioPci,
    rx: Ring,
    tx: Ring,
    status: bool,
    pub(super) mac: [u8; 6],
    pub(super) stats: E1000Stats,
}

impl VirtioNet {
    pub(super) fn probe(dev: &PciDevice) -> Result<Self, &'static str> {
        let mut pci =
            VirtioPci::probe(dev).map_err(|_| "virtio-net: missing modern capabilities")?;
        let features = pci
            .negotiate(F_MAC | F_STATUS)
            .map_err(|_| "virtio-net: negotiation failed")?;
        if features & REQUIRED != REQUIRED || pci.num_queues() < 2 {
            return Err("virtio-net: requires version 1, MAC, RX and TX");
        }
        let mac = pci
            .config_prefix::<6>()
            .filter(|&mac| valid_mac(mac))
            .ok_or("virtio-net: invalid MAC")?;
        let status = features & F_STATUS != 0;
        if status && pci.config_prefix::<8>().is_none() {
            return Err("virtio-net: invalid status region");
        }
        // The device may only use buffers after DRIVER_OK. No failure
        // paths after driver_ok() may release the two live queues.
        let mut rx = Ring::new(
            pci.setup_queue(0, DEPTH)
                .map_err(|_| "virtio-net: RX unavailable")?,
        );
        let tx = Ring::new(
            pci.setup_queue(1, DEPTH)
                .map_err(|_| "virtio-net: TX unavailable")?,
        );
        for _ in 0..rx.queue.size() {
            if !rx.post_rx() {
                return Err("virtio-net: RX provisioning failed");
            }
        }
        pci.driver_ok();
        rx.queue.kick();
        Ok(Self {
            pci,
            rx,
            tx,
            status,
            mac,
            stats: E1000Stats::default(),
        })
    }

    pub(super) fn link_up(&self) -> bool {
        if !self.status {
            return true;
        }
        let _ = self.pci.ack_isr();
        self.pci
            .config_prefix::<8>()
            .is_some_and(|cfg| cfg[6] & 1 != 0)
    }

    pub(super) fn drain(&mut self, consume: impl FnMut(&[u8])) {
        self.rx.drain(consume, &mut self.stats)
    }

    pub(super) fn send(&mut self, frame: &[u8]) -> bool {
        self.tx.send(frame, &mut self.stats)
    }

    pub(super) fn stop(&mut self) -> bool {
        self.pci.reset().is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_header_is_present_without_merge_and_offloads_are_rejected() {
        let mut data = [0; CAPACITY];
        data[HEADER] = 0x42;
        assert_eq!(frame(&data, 26).unwrap()[0], 0x42);
        assert_eq!(frame(&data, 25), None);
        assert_eq!(frame(&data, (HEADER + FRAME_MAX + 1) as u32), None);
        assert_eq!(frame(&data, u32::MAX), None);
        data[0] = 1;
        assert_eq!(frame(&data, 26), None);
        data[0] = 0;
        data[1] = 3;
        assert_eq!(frame(&data, 26), None);
    }

    #[test]
    fn rx_recycles_good_and_bad_out_of_order_completions_in_place() {
        let mut ring = Ring::new(Virtqueue::test_ring(2));
        let mut stats = E1000Stats::default();
        assert!(ring.post_rx() && ring.post_rx());
        assert!(!ring.post_rx());
        ring.slots[1].0[HEADER] = 9;
        let original = ring.slots[1].0[HEADER..].as_ptr();
        ring.queue.test_complete(1, 72);
        ring.queue.test_complete(0, 2);
        ring.drain(
            |data| {
                assert_eq!(data.as_ptr(), original);
                assert_eq!((data[0], data.len()), (9, 60));
            },
            &mut stats,
        );
        assert_eq!(
            (stats.rx_frames, stats.rx_dropped, stats.rx_bytes),
            (1, 1, 60)
        );
        assert_eq!(ring.queue.in_flight(), 2);
        assert!(ring.pending.iter().all(|p| *p));
    }

    #[test]
    fn tx_waits_for_ownership_and_reuses_only_completed_buffers() {
        let mut ring = Ring::new(Virtqueue::test_ring(2));
        let mut stats = E1000Stats::default();
        assert!(ring.send(&[1; 60], &mut stats));
        assert!(ring.send(&[2; 60], &mut stats));
        assert!(!ring.send(&[3; 60], &mut stats));
        assert_eq!(ring.slots[1].0[HEADER], 2);
        ring.queue.test_complete(1, 0);
        assert!(ring.send(&[3; 60], &mut stats));
        assert_eq!(ring.slots[0].0[HEADER], 1);
        assert_eq!(&ring.slots[1].0[..HEADER], &[0; HEADER]);
        assert_eq!(ring.slots[1].0[HEADER], 3);
        assert_eq!(
            (stats.tx_frames, stats.tx_bytes, stats.tx_backpressure),
            (3, 180, 1)
        );
    }

    #[test]
    fn malformed_indices_never_narrow_to_live_slots() {
        let mut ring = Ring::new(Virtqueue::test_ring(2));
        assert!(ring.post_rx());
        ring.queue.test_complete(0x10000, 60);
        assert!(ring.queue.pop_single(&mut ring.pending).is_none());
        assert_eq!(ring.queue.free_count(), 1);
        assert!(ring.pending[0]);
        ring.queue.test_complete(1, 60);
        assert!(ring.queue.pop_single(&mut ring.pending).is_none());
    }
}
