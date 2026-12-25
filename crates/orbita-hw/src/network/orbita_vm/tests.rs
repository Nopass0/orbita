//! Exercise the whole NetworkDevice path without privileged I/O.
extern crate std;
use super::*;
use alloc::{collections::VecDeque, vec, vec::Vec};
use core::cell::{RefCell, UnsafeCell};

const PCI: PciAddress = PciAddress {
    segment: 0,
    bus: 0,
    device: 3,
    function: 0,
};
const ID: (u16, u16) = (0xfffe, 4);
const MAC: [u8; 6] = [0x52, 0x54, 0, 0x4f, 0x52, 1];
const STATUS: u16 = 0x540;
const TX: u16 = 0x544;
const RX: u16 = 0x548;

#[repr(align(4096))]
struct Page(UnsafeCell<[u8; 4096]>);

#[derive(Default)]
struct Host {
    status: u32,
    ack: u32,
    received: Vec<Vec<u8>>,
    pending: VecDeque<(u32, u8)>,
    length: u32,
    operations: usize,
    submissions: usize,
    requests: usize,
}

std::thread_local! {
    static HOST: RefCell<Host> = RefCell::new(Host::default());
    static TX_PAGE: Page = const { Page(UnsafeCell::new([0; 4096])) };
    static RX_PAGE: Page = const { Page(UnsafeCell::new([0; 4096])) };
}

fn input(port: u16) -> u32 {
    HOST.with_borrow_mut(|host| {
        host.operations += 1;
        match port {
            STATUS => host.status | if host.pending.is_empty() { 0 } else { PENDING },
            TX => host.ack,
            RX => host.length,
            _ => panic!("unexpected virtual port"),
        }
    })
}

fn output(port: u16, value: u32) {
    HOST.with_borrow_mut(|host| {
        host.operations += 1;
        match port {
            TX => {
                assert!((14..=FRAME_MAX as u32).contains(&value));
                host.submissions += 1;
                if host.ack == 1 {
                    TX_PAGE.with(|page| {
                        // SAFETY: the test host runs after the synchronous TX copy.
                        let bytes = unsafe { &*page.0.get() };
                        host.received.push(bytes[..value as usize].to_vec());
                    });
                }
            }
            RX => {
                assert_eq!(value, 1);
                host.requests += 1;
                host.length = match host.pending.pop_front() {
                    Some((length, byte)) => {
                        RX_PAGE.with(|page| {
                            // SAFETY: no consumer holds a reference across OUT RX.
                            let bytes = unsafe { &mut *page.0.get() };
                            bytes.fill(byte);
                        });
                        length
                    }
                    None => 0,
                };
            }
            _ => panic!("unexpected virtual port"),
        }
    })
}

fn io() -> VmNetworkIo {
    VmNetworkIo {
        mac: MAC,
        status: STATUS,
        tx: TX,
        rx: RX,
        tx_buffer: TX_PAGE.with(|page| page.0.get() as u64),
        rx_buffer: RX_PAGE.with(|page| page.0.get() as u64),
        input,
        output,
    }
}

fn device() -> NetworkDevice {
    HOST.set(Host {
        status: LINK | READY,
        ack: 1,
        ..Default::default()
    });
    // SAFETY: one instance per test, exclusive thread-local pages and mock bus.
    unsafe { NetworkDevice::orbita_vm(true, PCI, ID, io()).unwrap() }
}

#[test]
fn an_efi_pci_collision_or_missing_function_never_touches_the_vm_ports() {
    HOST.set(Host::default());
    assert_eq!(Model::from_pci(ID.0, ID.1), None);
    for (active, address, id) in [
        (false, PCI, ID),
        (true, PCI, (0xffff, 0xffff)),
        (true, PCI, (0xfffe, 3)),
        (true, PciAddress { bus: 1, ..PCI }, ID),
        (true, PciAddress { device: 4, ..PCI }, ID),
        (true, PciAddress { function: 1, ..PCI }, ID),
        (true, PciAddress { segment: 1, ..PCI }, ID),
    ] {
        assert!(!NetworkDevice::matches_orbita_vm(active, address, id));
        // SAFETY: mock I/O and the test's own page pair, without physical access.
        assert!(unsafe { NetworkDevice::orbita_vm(active, address, id, io()) }.is_err());
    }
    let mut duplicate = io();
    duplicate.rx_buffer = duplicate.tx_buffer;
    assert!(unsafe { NetworkDevice::orbita_vm(true, PCI, ID, duplicate) }.is_err());
    HOST.with_borrow_mut(|host| {
        assert_eq!(host.operations, 0);
        host.status = u32::MAX;
    });
    assert!(unsafe { NetworkDevice::orbita_vm(true, PCI, ID, io()) }.is_err());
}

#[test]
fn frames_retry_after_busy_and_rejected_tx_without_duplicate_delivery() {
    let mut nic = device();
    assert_eq!(nic.address(), PCI);
    assert_eq!(nic.pci_id(), ID);
    assert_eq!(nic.label(), "orbita-vm");
    assert_eq!(nic.mac(), MAC);
    assert!(nic.link_up());
    assert_eq!(nic.speed_mbps(), 0);
    assert!(nic.interrupt_controller().is_none());
    assert!(!nic.send(&[0; 13]));
    assert!(!nic.send(&[0; FRAME_MAX + 1]));
    HOST.with_borrow_mut(|host| host.status = LINK);
    assert!(nic.send(&[42; 14]));
    HOST.with_borrow_mut(|host| {
        assert_eq!(host.submissions, 0);
        host.status |= READY;
        host.ack = 0;
    });
    let payload = (0..FRAME_MAX).map(|i| i as u8).collect::<Vec<_>>();
    assert!(nic.send(&payload));
    HOST.with_borrow_mut(|host| {
        assert_eq!(host.submissions, 1);
        assert!(host.received.is_empty());
        host.ack = 1;
    });
    nic.drain_rx_with(|_| panic!("no inbound frames"));
    HOST.with_borrow(|host| assert_eq!(host.received, [vec![42; 14], payload]));
    let stats = nic.stats();
    assert_eq!(
        (stats.tx_frames, stats.tx_bytes),
        (2, (14 + FRAME_MAX) as u64)
    );
    assert_eq!(stats.tx_backpressure, 2);
    assert!(nic.tx.0.is_empty());
}

#[test]
fn rx_borrow_is_bounded_and_invalid_host_lengths_never_reach_the_stack() {
    let mut nic = device();
    assert!(!nic.rx_pending());
    HOST.with_borrow_mut(|host| {
        host.pending
            .extend([(1, 1), (13, 2), (1519, 3), (u32::MAX, 4)]);
        host.pending
            .extend((0..BATCH + 5).map(|i| (if i == 0 { 1518 } else { 14 }, i as u8)));
    });
    assert!(nic.rx_pending());
    let mut seen = Vec::new();
    let mut receive = |frame: &[u8]| {
        let expected = seen.len() as u8;
        assert!(frame.iter().all(|&b| b == expected));
        seen.push(frame.len());
    };
    nic.drain_rx_with(&mut receive);
    HOST.with_borrow(|host| assert_eq!(host.requests, BATCH));
    assert_eq!(nic.stats().rx_frames as usize, BATCH - 4);
    assert!(nic.rx_pending());
    nic.drain_rx_with(&mut receive);
    assert!(!nic.rx_pending());
    assert_eq!(seen.len(), BATCH + 5);
    assert_eq!(seen[0], FRAME_MAX);
    assert_eq!(nic.stats().rx_dropped, 4);
    assert_eq!(nic.stats().rx_bytes as usize, FRAME_MAX + 14 * (BATCH + 4));
}

#[test]
fn transmit_budget_preserves_order_and_a_carrier_loss_discards_the_retry_queue() {
    let mut nic = device();
    let mut queue = (0..BATCH + 5)
        .map(|i| vec![i as u8; 20])
        .collect::<VecDeque<_>>();
    nic.send_queued(&mut queue);
    assert!(queue.is_empty());
    assert_eq!(nic.stats().tx_frames as usize, BATCH);
    assert_eq!(nic.tx.0.len(), 5);
    nic.drain_rx_with(|_| {});
    HOST.with_borrow_mut(|host| {
        assert_eq!(host.received.len(), BATCH + 5);
        for (i, frame) in host.received.iter().enumerate() {
            assert_eq!(frame, &[i as u8; 20]);
        }
        host.status = LINK;
    });
    assert!(nic.send(&[72; 64]));
    HOST.with_borrow_mut(|host| host.status = 0);
    assert_eq!(nic.poll_link(0), Some(false));
    assert!(!nic.send(&[30; 60]));
    HOST.with_borrow_mut(|host| host.status = LINK | READY);
    assert_eq!(nic.poll_link(249), None);
    assert_eq!(nic.poll_link(250), Some(true));
    nic.drain_rx_with(|_| {});
    assert_eq!(nic.stats().tx_frames as usize, BATCH + 5);
}
