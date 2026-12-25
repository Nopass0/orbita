//! Actual guest Ethernet driver and HTTP stack connected to the host
//! adapter. Port callbacks replace only privileged IN/OUT on the test CPU.
use super::Adapter;
use orbita_hw::{
    PciAddress,
    network::{NetworkDevice, VmNetworkIo},
};
use orbita_net::{
    EtherType, EthernetFrame, Ipv4Address, Ipv4Header, MacAddress, NetworkInterface, NetworkStack,
    NicDriverKind, NicInfo, NicStatus,
    ipv4::protocol,
    stack::FetchProgress,
    tcp::{TcpFlags, TcpSegment},
    udp::UdpDatagram,
};
use orbita_proto::vm::*;
use std::{
    cell::{Cell, RefCell, UnsafeCell},
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    thread,
    time::{Duration, Instant},
};

const LIMIT: Duration = Duration::from_secs(8);
const LEN: usize = 65_539;
const END: usize = NET_RX_BUFFER as usize + 4096;

#[repr(align(4096))]
struct Ram(UnsafeCell<[u8; END]>);

thread_local! {
    static LOW: Ram = const { Ram(UnsafeCell::new([0; END])) };
    static NIC: RefCell<Adapter> = RefCell::new(Adapter::new(true, true).unwrap());
    static DNS_COUNT: Cell<usize> = const { Cell::new(0) };
    static ACK_COUNT: Cell<usize> = const { Cell::new(0) };
    static DATA_COUNT: Cell<usize> = const { Cell::new(0) };
    static MAX_SEGMENT: Cell<usize> = const { Cell::new(0) };
}

fn input(port: u16) -> u32 {
    NIC.with_borrow_mut(|nic| nic.read(port))
}

fn observe(frame: &[u8], tx: bool) {
    let link = EthernetFrame::parse(frame).unwrap();
    if link.ether_type != EtherType::Ipv4 {
        return;
    }
    let ip = Ipv4Header::parse(link.payload).unwrap();
    let payload = ip.payload(link.payload);
    match ip.protocol {
        protocol::UDP if tx => {
            let udp = UdpDatagram::parse(payload, ip.source, ip.destination, true).unwrap();
            if udp.destination_port == 53 {
                DNS_COUNT.set(DNS_COUNT.get() + 1);
            }
        }
        protocol::TCP => {
            let segment = TcpSegment::parse(payload, ip.source, ip.destination).unwrap();
            if tx && segment.flags.has(TcpFlags::SYN) {
                assert_eq!(segment.data_offset, 24);
                assert_eq!(&payload[20..24], &[2, 4, 5, 180]); // Ethernet MSS 1460
            }
            if tx && segment.flags.0 == TcpFlags::ACK && segment.payload.is_empty() {
                ACK_COUNT.set(ACK_COUNT.get() + 1);
            }
            if !tx && !segment.payload.is_empty() {
                DATA_COUNT.set(DATA_COUNT.get() + 1);
                MAX_SEGMENT.set(MAX_SEGMENT.get().max(segment.payload.len()));
            }
        }
        _ => {}
    }
}

fn output(port: u16, value: u32) {
    LOW.with(|low| {
        // SAFETY: single-threaded guest, no mailbox borrow across OUT.
        let ram = unsafe { &mut *low.0.get() };
        if port == NET_TX {
            observe(&ram[NET_TX_BUFFER as usize..][..value as usize], true);
        }
        NIC.with_borrow_mut(|nic| nic.write(port, value, ram));
    });
}

fn guest() -> (NetworkDevice, NetworkStack) {
    let base = LOW.with(|low| low.0.get() as u64);
    let io = VmNetworkIo {
        mac: NET_MAC,
        status: NET_STATUS,
        tx: NET_TX,
        rx: NET_RX,
        tx_buffer: base + NET_TX_BUFFER,
        rx_buffer: base + NET_RX_BUFFER,
        input,
        output,
    };
    let pci = PciAddress {
        segment: 0,
        bus: 0,
        device: 3,
        function: 0,
    };
    // SAFETY: one guest owns LOW and the adapter for the whole test.
    let nic = unsafe { NetworkDevice::orbita_vm(true, pci, (0xfffe, 4), io) }.unwrap();
    assert!(nic.link_up());
    let mut net = NetworkStack::new();
    let (vendor, device) = nic.pci_id();
    let info = NicInfo {
        pci_address: nic.label().to_string(),
        driver: NicDriverKind::from_pci(vendor, device),
        mac: MacAddress::new(nic.mac()),
        status: NicStatus::Up {
            speed_mbps: nic.speed_mbps(),
        },
    };
    net.add_interface(NetworkInterface::from_nic(
        &info,
        Ipv4Address::ZERO,
        None,
        32,
    ));
    assert!(net.begin_boot_dhcp());
    (nic, net)
}

fn fixture(site: TcpListener) {
    site.set_nonblocking(true).unwrap();
    let port = site.local_addr().unwrap().port();
    for path in ["/", "/first", "/second"] {
        let at = Instant::now();
        let mut stream = loop {
            match site.accept() {
                Ok((stream, _)) => break stream,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(at.elapsed() < LIMIT);
                    thread::yield_now();
                }
                Err(e) => panic!("{e}"),
            }
        };
        stream.set_nonblocking(false).unwrap();
        stream.set_read_timeout(Some(LIMIT)).unwrap();
        stream.set_write_timeout(Some(LIMIT)).unwrap();
        let mut input = BufReader::new(&stream);
        let mut line = String::new();
        let mut headers = String::new();
        while input.read_line(&mut line).unwrap() > 0 {
            if line == "\r\n" {
                break;
            }
            headers.push_str(&line);
            line.clear();
            assert!(headers.len() < 4096);
        }
        assert!(headers.starts_with(&format!("GET {path} HTTP/1.1\r\n")));
        assert!(headers.contains(&format!("Host: host.orbita.test:{port}\r\n")));
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {LEN}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        stream
            .write_all(&(0..LEN).map(|i| i as u8).collect::<Vec<_>>())
            .unwrap();
    }
}

#[test]
fn guest_driver_dhcp_dns_http_and_private_address_reuse() {
    let (mut nic, mut net) = guest();
    let site = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let url = format!(
        "http://host.orbita.test:{}/",
        site.local_addr().unwrap().port()
    );
    let host = thread::spawn(move || fixture(site));
    let start = Instant::now();
    for (path, questions) in [("", 1), ("first", 2), ("second", 2)] {
        let resource = format!("{url}{path}");
        // Start navigation before the DHCP ACK to exercise the cold path.
        let id = if path.is_empty() {
            net.fetch_start(&resource, None)
        } else {
            net.fetch_asset(&resource, &url, None, 1)
        }
        .unwrap();
        let at = Instant::now();
        loop {
            let now = start.elapsed().as_millis() as u64;
            net.tcp_tick(now);
            nic.drain_rx_with(|frame| {
                observe(frame, false);
                net.receive(frame);
            });
            net.dispatch_tx(|frames, recycle| nic.send_queued_recycling(frames, recycle));
            if let FetchProgress::Complete { status, body, .. } = net.fetch_poll(id).unwrap() {
                assert_eq!((status, body.len()), (200, LEN));
                assert!(body.iter().enumerate().all(|(i, b)| *b == i as u8));
                break;
            }
            assert!(
                at.elapsed() < LIMIT,
                "guest stalled {:?} {:?}",
                nic.stats(),
                net.interfaces
            );
            thread::yield_now();
        }
        assert!(net.dhcp_bound);
        let iface = &net.interfaces[1];
        assert_eq!(iface.address, Ipv4Address([10, 0, 2, 15]));
        assert_eq!(iface.prefix, 24);
        assert_eq!(iface.gateway, Some(Ipv4Address([10, 0, 2, 2])));
        assert_eq!(iface.ipv4_dns, [Ipv4Address([10, 0, 2, 3])]);
        assert_eq!(DNS_COUNT.get(), questions);
        eprintln!(
            "{resource} HTTP 200 {LEN} bytes DNS={} data={} ack={} max_payload={} rx={} tx={}",
            DNS_COUNT.get(),
            DATA_COUNT.get(),
            ACK_COUNT.get(),
            MAX_SEGMENT.get(),
            nic.stats().rx_frames,
            nic.stats().tx_frames
        );
    }
    host.join().unwrap();
    assert_eq!(nic.stats().rx_dropped, 0);
    assert!(DATA_COUNT.get() > 3 && ACK_COUNT.get() > 0);
    // A missing MSS option used to cap every response at 536 bytes. Allow
    // short host reads and control packets without requiring exact timing.
    assert!((537..=1460).contains(&MAX_SEGMENT.get()));
    assert!(ACK_COUNT.get() <= DATA_COUNT.get() + 24);
}
