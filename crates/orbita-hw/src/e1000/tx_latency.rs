//! Host-only completion tests. The register file and DD writebacks are
//! ordinary allocations. No host network or PCI access is involved.
extern crate std;
use super::*;
use core::hint::black_box;
use std::time::Instant;

pub(super) fn fixture() -> (Vec<u32>, E1000) {
    let mut mmio = vec![0u32; REG_TDT / 4 + 1];
    let mut nic = E1000 {
        base: mmio.as_mut_ptr(),
        mac: [0; 6],
        rx_descriptors: Vec::new(),
        rx_buffers: Vec::new(),
        rx_addrs: [0; RX_RING_LEN],
        rx_tail: 0,
        discarding: false,
        tx_descriptors: vec![TxDescriptor::default(); TX_RING_LEN],
        tx_buffers: Vec::new(),
        tx_addrs: [0; TX_RING_LEN],
        tx_tail: 0,
        tx_next_cleanup: 0,
        stats: E1000Stats::default(),
    };
    for addr in &mut nic.tx_addrs {
        let (buffer, address) = aligned_buffer(MAX_FRAME);
        nic.tx_buffers.push(buffer);
        *addr = address;
    }
    (mmio, nic)
}

#[test]
fn tx_reclaims_the_completed_prefix_only_under_pressure() {
    let (_registers, mut nic) = fixture();
    for index in 0..TX_RING_LEN - 1 {
        assert!(nic.send(&[index as u8; 64]));
        nic.tx_descriptors[index].status = TxDescriptor::STATUS_DD;
        // Space remains, even though the descriptor is already complete.
        assert_eq!(nic.tx_next_cleanup, 0);
    }
    assert!(nic.send(&[2; 64]));
    assert_eq!(nic.tx_next_cleanup, TX_RING_LEN - 1);
    assert_eq!(nic.tx_tail, 0);
    for index in 0..TX_RING_LEN - 2 {
        assert!(nic.send(&[index as u8; 64]));
        assert_eq!(nic.tx_descriptors[index].status, 0);
    }
    // A later DD cannot release the outstanding descriptor at the wrap.
    nic.tx_descriptors[0].status = TxDescriptor::STATUS_DD;
    assert!(!nic.send(&[9; 64]));
    nic.tx_descriptors[TX_RING_LEN - 1].status = TxDescriptor::STATUS_DD;
    assert!(nic.send(&[9; 64]));
    assert!(nic.send(&[9; 64]));
    assert!(!nic.send(&[9; 64]));
    assert_eq!(nic.stats.tx_backpressure, 2);
}

fn measure<const EARLY: bool>(nic: &mut E1000, packet: &[u8], groups: usize) -> u128 {
    let start = Instant::now();
    for _ in 0..groups {
        let index = nic.tx_tail;
        for _ in 0..TX_BURST {
            // The control run checks for completed packets before every
            // submission, even with unused descriptors. Never skip a DD.
            if EARLY {
                nic.reclaim_tx();
            }
            assert!(nic.stage_tx(black_box(packet)));
        }
        nic.publish_tx();
        for offset in 0..TX_BURST {
            let entry = &mut nic.tx_descriptors[(index + offset) % TX_RING_LEN];
            // The simulated device completes only the published batch.
            unsafe { (&raw mut entry.status).write_volatile(TxDescriptor::STATUS_DD) };
        }
    }
    black_box(&nic.tx_buffers);
    start.elapsed().as_nanos() * 1000 / (groups * TX_BURST) as u128
}

#[test]
fn compare_tx_completion_policies() {
    let (_registers, mut nic) = fixture();
    let benchmark = std::env::var_os("ORBITA_TX_BENCH").is_some();
    let groups = if benchmark { 2500 } else { 8 };
    for bytes in [60, 1514] {
        let packet = vec![0x5a; bytes];
        let mut early = Vec::new();
        let mut deferred = Vec::new();
        let pairs = if benchmark { 61 } else { 2 };
        for i in 0..pairs {
            if i % 2 == 0 {
                early.push(measure::<true>(&mut nic, &packet, groups));
                deferred.push(measure::<false>(&mut nic, &packet, groups));
            } else {
                deferred.push(measure::<false>(&mut nic, &packet, groups));
                early.push(measure::<true>(&mut nic, &packet, groups));
            }
        }
        assert_eq!(nic.stats.tx_backpressure, 0);
        assert_eq!(nic.stats.tx_frames, (pairs * groups * TX_BURST * 2) as u64);
        assert_eq!(nic.stats.tx_bytes, nic.stats.tx_frames * bytes as u64);
        nic.stats = E1000Stats::default();
        if benchmark {
            let wins = early.iter().zip(&deferred).filter(|(a, b)| a > b).count();
            early.sort_unstable();
            deferred.sort_unstable();
            std::println!(
                "bytes={bytes} batch={TX_BURST} early_ps={} deferred_ps={} faster={wins}/{pairs}",
                early[pairs / 2],
                deferred[pairs / 2]
            );
        }
    }
}
