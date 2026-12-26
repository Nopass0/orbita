use super::*;

fn complete(rx: &Rx, index: usize, status: u32, length: u32) {
    unsafe {
        ptr::write_bytes(rx.storage.packet(index), index as u8, ROOM);
        ptr::write_volatile(
            rx.storage.slot(index),
            Descriptor {
                address: 0xdead_beef,
                command: DD | status,
                detail: length,
            },
        );
    }
}

#[test]
fn one_buffer_rx_rebuilds_addresses_after_writeback_and_ring_wrap() {
    let mut rx = Rx::new().unwrap();
    let mut stats = E1000Stats::default();
    assert_eq!(rx.address() % 128, 0);
    assert_eq!(LENGTH, 2048);
    assert!(!rx.pending());
    assert_eq!(rx.drain(&mut stats, |_| panic!()), None);
    let mut frames = 0usize;
    for n in 0..DEPTH * 3 {
        let i = n % DEPTH;
        assert_eq!(rx.storage.slot(i) as u64, rx.address() + 16 * i as u64);
        complete(&rx, i, RX_EOP, (0xf000 << 16) | 64);
        assert!(rx.pending());
        let last = rx.drain(&mut stats, |frame| {
            assert_eq!(frame, &[i as u8; 64]);
            frames += 1;
        });
        assert_eq!(last, Some(i as u32));
        let restored = unsafe { ptr::read_volatile(rx.storage.slot(i)) };
        assert_eq!(restored.address, rx.storage.packet(i) as u64);
        assert_eq!((restored.command, restored.detail), (0, 0));
    }
    assert_eq!(frames, DEPTH * 3);
    assert_eq!(stats.rx_bytes, 64 * frames as u64);
    assert_eq!(stats.rx_dropped, 0);
}

#[test]
fn bounded_batches_drop_bad_lengths_errors_and_entire_fragmented_frames() {
    let mut rx = Rx::new().unwrap();
    let mut stats = E1000Stats::default();
    for i in 0..70 {
        let (status, len) = match i {
            0 => (RX_EOP, 0),
            1 => (RX_EOP, 13),
            2 => (RX_EOP, 1519),
            3 => (RX_EOP, u16::MAX as u32),
            4..=8 => (RX_EOP | (1 << [24, 25, 26, 28, 31][i - 4]), 64),
            63 | 64 => (0, 50),
            _ => (RX_EOP | (1 << 29), 100),
        };
        complete(&rx, i, status, len);
    }
    let mut frames = 0;
    assert_eq!(rx.drain(&mut stats, |_| frames += 1), Some(63));
    assert_eq!(frames, 54);
    assert!(rx.pending());
    assert_eq!(rx.drain(&mut stats, |_| frames += 1), Some(69));
    assert_eq!(frames, 58);
    assert_eq!(stats.rx_dropped, 10);
    assert_eq!(stats.rx_bytes, 5800);
    assert!(!rx.pending());
}

#[test]
fn advanced_transmit_zero_pads_and_never_reuses_owned_descriptors() {
    let mut tx = Tx::new().unwrap();
    let mut stats = E1000Stats::default();
    assert_eq!(tx.address() % 128, 0);
    assert!(!tx.submit(&[1; 13], &mut stats));
    assert!(!tx.submit(&[1; FRAME_MAX + 1], &mut stats));
    assert_eq!(tx.tail(), 0);
    unsafe { ptr::write_bytes(tx.storage.packet(0), 0xff, ROOM) };
    assert!(tx.submit(&[0x37; 42], &mut stats));
    let first = unsafe { ptr::read_volatile(tx.storage.slot(0)) };
    assert_eq!(first.command, 0x2b30_003c);
    assert_eq!(first.detail, 60 << 14);
    let packet = unsafe { core::slice::from_raw_parts(tx.storage.packet(0), 60) };
    assert_eq!(&packet[..42], &[0x37; 42]);
    assert_eq!(&packet[42..], &[0; 18]);
    for _ in 1..DEPTH - 1 {
        assert!(tx.submit(&[0x74; 75], &mut stats));
    }
    assert!(!tx.submit(&[0; 128], &mut stats));
    assert_eq!(tx.tail(), (DEPTH - 1) as u32);
    // Later completions cannot free an older descriptor.
    unsafe { (*tx.storage.slot(1)).detail |= DD };
    assert!(!tx.submit(&[0; 128], &mut stats));
    unsafe { (*tx.storage.slot(0)).detail |= DD };
    assert!(tx.submit(&[0; 128], &mut stats));
    assert_eq!(tx.tail(), 0);
    assert!(tx.submit(&[0; 128], &mut stats));
    assert!(!tx.submit(&[0; 128], &mut stats));
    assert_eq!(stats.tx_backpressure, 3);
    assert_eq!(unsafe { (*tx.storage.slot(0)).detail }, 128 << 14);
    assert_eq!(stats.tx_frames, DEPTH as u64 + 1);
}
