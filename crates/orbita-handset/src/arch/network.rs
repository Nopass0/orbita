//! One queue pair on the reference board. Feed the same TCP, DNS and TLS
//! state machines as the desktop. No URL or HTTP goes to the host launcher.
use super::bus::{Memory, Port};
use alloc::{format, string::String};
use orbita_net::{
    InterfaceKind, Ipv4Address, MacAddress, NetworkInterface, NetworkStack, NicDriverKind, NicInfo,
    NicStatus,
};
use orbita_ui::system::{EthernetInfo, HttpProgress};
use virtio_drivers::device::{
    net::{TxBuffer, VirtIONet},
    rng::VirtIORng,
};

// rustls asks the platform for entropy through getrandom. Never fall back
// to serial numbers, RTC, timer counters or fixed seeds when unavailable.
static RNG: spin::Mutex<Option<VirtIORng<Memory, Port>>> = spin::Mutex::new(None);

pub fn init_rng(port: Port) {
    let mut slot = RNG.lock();
    if slot.is_none() {
        *slot = VirtIORng::new(port).ok();
        log!("ARM64 virtio-rng online={}", slot.is_some());
    }
}

pub fn entropy(bytes: &mut [u8]) -> Result<(), getrandom::Error> {
    let mut guard = RNG.lock();
    let rng = guard.as_mut().ok_or(getrandom::Error::UNSUPPORTED)?;
    let mut filled = 0;
    while filled < bytes.len() {
        let chunk = &mut bytes[filled..];
        let count = rng
            .request_entropy(chunk)
            .map_err(|_| getrandom::Error::UNSUPPORTED)?;
        if count == 0 || count > chunk.len() {
            return Err(getrandom::Error::UNSUPPORTED);
        }
        filled += count;
        let _ = rng.ack_interrupt();
    }
    Ok(())
}
getrandom::register_custom_getrandom!(entropy);

pub struct Link {
    device: VirtIONet<Memory, Port, 64>,
    pub stack: NetworkStack,
    started: bool,
    bound: bool,
}

impl Link {
    pub fn new(port: Port, rtc: bool) -> Option<Self> {
        let device = VirtIONet::new(port, 2048).ok()?;
        let mut stack = NetworkStack::new();
        if rtc {
            stack.set_fetch_clock(|| {
                // SAFETY: installed only when a PL031 is declared by the DTB.
                Some(
                    unsafe { core::ptr::read_volatile(orbita_handset::board::RTC as *const u32) }
                        as u64,
                )
            });
        }
        let mac = MacAddress::new(device.mac_address());
        log!("ARM64 virtio-net {}", mac.text());
        stack.add_interface(NetworkInterface::from_nic(
            &NicInfo {
                pci_address: String::from("virtio"),
                driver: NicDriverKind::VirtioNet,
                mac,
                status: NicStatus::Up { speed_mbps: 0 },
            },
            Ipv4Address::new([0; 4]),
            None,
            0,
        ));
        Some(Self {
            device,
            stack,
            started: false,
            bound: false,
        })
    }

    pub fn tick(&mut self, ms: u64) {
        if !self.started {
            self.started = self.stack.dhcp_start();
        }
        let _ = self.device.ack_interrupt();
        for _ in 0..64 {
            if !self.device.can_recv() {
                break;
            }
            let Ok(buf) = self.device.receive() else {
                break;
            };
            let _ = self.stack.receive(buf.packet());
            if self.device.recycle_rx_buffer(buf).is_err() {
                break;
            }
        }
        if self.stack.dhcp_bound && !self.bound {
            self.bound = true;
            log!("ARM64 DHCP bound");
        }
        self.stack.tcp_tick(ms);
        self.stack.service_downloads();
        for _ in 0..64 {
            if !self.device.can_send() {
                break;
            }
            let Some(frame) = self.stack.take_tx_frame() else {
                break;
            };
            let _ = self.device.send(TxBuffer::from(&frame));
        }
    }

    pub fn iface(&self) -> Option<&NetworkInterface> {
        self.stack
            .interfaces
            .iter()
            .find(|i| i.kind == InterfaceKind::Ethernet)
    }
    pub fn info(&self) -> Option<EthernetInfo> {
        let i = self.iface()?;
        Some(EthernetInfo {
            device: i.name.clone(),
            up: i.up,
            mac: i.mac.text(),
            address: (i.address.0 != [0; 4]).then(|| format!("{}/{}", i.address.text(), i.prefix)),
            gateway: i.gateway.map(|ip| ip.text()),
            dns: i.ipv4_dns.first().map(|ip| ip.text()),
            dhcp: self.stack.dhcp_bound,
            ipv6: i.link_local.map(|ip| format!("{ip}/64")),
        })
    }
    pub fn progress(&mut self, id: u64) -> Result<HttpProgress, String> {
        use orbita_net::stack::FetchProgress;
        Ok(match self.stack.fetch_poll(id)? {
            FetchProgress::Receiving { received, total } => {
                HttpProgress::Receiving { received, total }
            }
            FetchProgress::Complete {
                url,
                status,
                content_type,
                wire_length,
                content_range,
                body,
                ..
            } => {
                log!("ARM64 HTTP status={status} bytes={}", body.len());
                HttpProgress::Complete {
                    url,
                    status,
                    content_type,
                    wire_length,
                    content_range,
                    body,
                }
            }
        })
    }
}
