//! Desktop xHCI input. Only Live can bind directly attached storage.
mod controller;
mod device;
#[cfg(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))]
pub(crate) mod readonly;

use alloc::{string::String, vec, vec::Vec};
use controller::Host;
use core::{fmt::Write, sync::atomic::{AtomicBool, Ordering}};
use device::Device;
use orbita_hw::{
    PciInventory, is_xhci_class,
    usb_hid::Transition,
    xhci::diagnostics::{PortNotes, Probe, append},
    xhci::{PortAction, RootPort, set1},
};
use orbita_std::println;
use spin::Mutex;

pub(crate) use controller::reserve_dma32;

type Result<T> = core::result::Result<T, &'static str>;

fn now() -> f64 {
    crate::gui::now_s()
}

fn delay(seconds: f64) {
    let end = now() + seconds;
    while now() < end {
        core::hint::spin_loop();
    }
}

#[derive(Default)]
pub(crate) struct Input {
    pub keys: Vec<u8>,
    // At most eight independent control presses per desktop poll.
    pub volume: [Option<orbita_hw::usb_hid::mouse::VolumeKey>; 8],
    /// Active HID pointer interfaces in this poll, including idle pens and mice.
    pub mice: usize,
    /// A fresh in-range sample only. An idle pen cannot steal the cursor.
    pub pen: Option<orbita_hw::usb_hid::mouse::PenPosition>,
    /// A single held pen tip, including polls between new reports.
    pub pen_pressure: Option<u16>,
    pub buttons: u8,
    pub dx: i32,
    pub dy: i32,
    pub wheel: i32,
}

impl Input {
    fn key(&mut self, edge: Transition) {
        if let Some((prefix, code)) = set1(edge) {
            if prefix != 0 {
                self.keys.push(prefix);
            }
            self.keys.push(code);
        }
    }
}

struct Bus {
    host: Host,
    devices: Vec<Device>,
    ports: Vec<RootPort>,
    notes: PortNotes,
}

fn retryable(error: &str) -> bool {
    matches!(
        error,
        "port reset timeout"
            | "hub port reset failed"
            | "unknown port speed"
            | "control error"
            | "xHCI completion timeout"
    )
}

impl Bus {
    fn scan(&mut self, input: &mut Input, disks: &mut usize) {
        for port in 1..=self.host.ports() {
            // Use one sample for deciding whether to retire a slot and
            // whether to attach a replacement. A late CSC remains latched
            // for the next scan or the disk's check before every transfer.
            let status = if self.host.failed {
                0
            } else {
                self.host.status(port)
            };
            let root = self
                .devices
                .iter()
                .find(|d| d.port == port && d.route.direct());
            let state = &mut self.ports[port as usize];
            let action = state.observe(
                status,
                root.is_some(),
                root.is_some_and(Device::input_halted),
            );
            if action == PortAction::Keep {
                continue;
            }
            if status & 1 == 0 || root.is_some() {
                self.notes.clear(port);
            }
            let mut retired = true;
            if root.is_some() {
                // Children are appended after their hub. Disable them first.
                for i in (0..self.devices.len()).rev() {
                    if self.devices[i].port == port {
                        let old = self.devices.remove(i);
                        println!("usb: detach port={} slot={}", old.port, old.slot);
                        retired &= old.detach(&mut self.host, input);
                    }
                }
            }
            if self.host.failed {
                continue;
            }
            if !retired {
                self.host.acknowledge(port);
                state.stop();
                continue;
            }
            if action == PortAction::Idle {
                if status & 1 == 0 && status & ((127 << 17) | 1 << 9) != 1 << 9 {
                    self.host.acknowledge(port);
                }
                continue;
            }
            self.host.acknowledge(port);
            let mut probe = Probe::default();
            let result = Device::attach(&mut self.host, port, &mut probe);
            self.notes
                .replace(port, probe, result.as_ref().err().copied());
            match result {
                Ok(mut device) => {
                    if device.storage() {
                        #[cfg(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))]
                        if *disks != 0 {
                            crate::live::session::readonly::retire();
                        }
                        device.disk = Some(*disks);
                        // Never reuse a disk ID. A reconnect must not inherit
                        // the original drive's permission to store user data.
                        *disks += 1;
                    }
                    self.devices.push(device);
                }
                Err(error) => {
                    // Retry transport failures on the next periodic scan,
                    // without spinning on unsupported interfaces or bad DMA.
                    if !retryable(error) {
                        state.stop();
                    }
                    println!("usb: port={} skipped ({})", port, error);
                }
            }
        }
        self.hubs(input);
    }

    fn hubs(&mut self, input: &mut Input) {
        // No control traffic on a healthy, idle hub. Re-enumerate only a
        // changed port or a halted input function with retries remaining.
        let mut i = 0;
        while i < self.devices.len() && !self.host.failed {
            let hub = &mut self.devices[i];
            i += 1;
            let Some(info) = hub.hub else { continue };
            let changes = core::mem::take(&mut hub.changes);
            let (root, speed, slot, path) = (hub.port, hub.speed, hub.slot, hub.route);
            for port in 1..=info.ports {
                let child_port = usize::from(port);
                let branch = |d: &Device| d.port == root && path.leads_to(port, d.route);
                // Appending parents first makes the first match the immediate child.
                let child = self.devices[i..].iter().find(|d| branch(d));
                let attached = child.is_some();
                let halted = child.is_some_and(Device::input_halted);
                if changes & (1 << port) == 0
                    && !(halted && self.devices[i - 1].children[child_port].may_retry())
                {
                    continue;
                }
                let status = self.devices[i - 1].hub_status(&mut self.host, port);
                let action = match status {
                    Ok(value) => {
                        self.devices[i - 1].children[child_port].observe(value, attached, halted)
                    }
                    Err(_) => PortAction::Idle,
                };
                if action == PortAction::Keep {
                    continue;
                }
                // An unsupported function may cause a reset IRQ while
                // still connected. Keep its diagnosis until removal.
                if attached || !status.is_ok_and(|s| s.connected()) {
                    self.devices[i - 1].notes.clear(port);
                }
                // Parents always precede their children. Retire the entire
                // branch in reverse order before a slot can be reused. A
                // sibling on a different hub may have the same port number.
                let mut retired = true;
                for index in (i..self.devices.len()).rev() {
                    if !branch(&self.devices[index]) {
                        continue;
                    }
                    let old = self.devices.remove(index);
                    println!(
                        "usb: detach port={} downstream={} slot={} path={}{}",
                        root, port, old.slot, root, old.route
                    );
                    retired &= old.detach(&mut self.host, input);
                }
                if !retired || self.host.failed {
                    self.devices[i - 1].children[child_port].stop();
                    continue;
                }
                if status.is_err() {
                    println!(
                        "usb: hub port={} downstream={} status unavailable",
                        root, port
                    );
                }
                if action != PortAction::Enumerate {
                    continue;
                }
                let mut probe = Probe::default();
                let child = self.devices[i - 1]
                    .hub_reset(&mut self.host, port)
                    .and_then(|s| {
                        let route = path
                            .child(slot, speed, port, s)
                            .ok_or("invalid USB route")?;
                        Device::address(&mut self.host, root, s, route, &mut probe)
                    });
                self.devices[i - 1]
                    .notes
                    .replace(port, probe, child.as_ref().err().copied());
                match child {
                    Ok(d) => {
                        println!(
                            "usb: hub port={} downstream={} slot={} path={}{} tt={:#x}",
                            root,
                            port,
                            d.slot,
                            root,
                            d.route,
                            d.route.translator()
                        );
                        self.devices.push(d);
                    }
                    Err(error) => {
                        let hub = &mut self.devices[i - 1];
                        if !retryable(error) {
                            hub.children[child_port].stop();
                        } else if hub.children[child_port].may_retry() {
                            hub.changes |= 1 << port;
                        }
                        println!(
                            "usb: hub port={} downstream={} skipped ({})",
                            root, port, error
                        );
                    }
                }
            }
        }
    }
}

struct Inventory {
    buses: Vec<Bus>,
    disks: usize,
    next_scan: f64,
}
static ACTIVE: AtomicBool = AtomicBool::new(false);
static USB: Mutex<Inventory> = Mutex::new(Inventory {
    buses: Vec::new(),
    disks: 0,
    next_scan: 0.,
});

/// Claim compatible controllers exactly once after firmware services stop and
/// the monotonic clock, MMIO and identity-mapped DMA heap are available.
pub(crate) fn init(pci: &PciInventory) {
    let mut inventory = USB.lock();
    #[cfg(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))]
    if ACTIVE.load(Ordering::Acquire) {
        return;
    }
    if !inventory.buses.is_empty() {
        return;
    }
    if now() <= 0. {
        println!("usb: xHCI skipped (monotonic clock unavailable)");
        return;
    }
    let mut candidates = 0;
    for device in pci.devices().iter().filter(|d| is_xhci_class(d.class_code)) {
        candidates += 1;
        match Host::start(device) {
            Ok(host) => {
                println!(
                    "usb: xHCI {} ports={} context={} dma64={} dma32_pool={}",
                    device.address_string(),
                    host.ports(),
                    host.stride * 4,
                    host.wide,
                    host.uses_dma32()
                );
                let ports = vec![RootPort::default(); usize::from(host.ports()) + 1];
                for port in 1..=host.ports() {
                    host.acknowledge(port);
                }
                inventory.buses.push(Bus {
                    host,
                    devices: Vec::new(),
                    ports,
                    notes: PortNotes::default(),
                });
            }
            Err(error) => println!("usb: xHCI {} skipped ({})", device.address_string(), error),
        }
    }
    println!("usb: xHCI candidates={} active={}", candidates, inventory.buses.len());
    if inventory.buses.is_empty() {
        return;
    }
    delay(0.1);
    let state = &mut *inventory;
    for bus in &mut state.buses {
        bus.scan(&mut Input::default(), &mut state.disks);
    }
    state.next_scan = now() + 0.25;
    ACTIVE.store(true, Ordering::Release);
    println!("usb: enumeration complete disks={}", state.disks);
}

/// Service a bounded batch without waiting for an interrupt report.
/// Rearm endpoints only after consuming the batch to preserve click edges.
pub(crate) fn poll(time: f64) -> Input {
    if !ACTIVE.load(Ordering::Acquire) {
        return Input::default();
    }
    let mut inventory = USB.lock();
    let state = &mut *inventory;
    let mut input = Input::default();
    #[cfg(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))]
    if state.buses.is_empty() {
        return input; // Buses temporarily belong to the synchronous BSP reader.
    }
    for bus in &mut state.buses {
        if time >= state.next_scan {
            bus.scan(&mut input, &mut state.disks);
        }
        #[cfg(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))]
        readonly::observe(bus);
        if bus.host.failed {
            continue;
        }
        for _ in 0..64 {
            let Some(e) = bus.host.next() else { break };
            if let Some(device) = bus.devices.iter_mut().find(|d| d.slot == e.slot) {
                device.poll(e, &mut input);
            }
        }
        for device in &mut bus.devices {
            device.rearm(&bus.host, &mut input, time);
        }
        #[cfg(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))]
        readonly::observe(bus);
    }
    if time >= state.next_scan {
        state.next_scan = time + 0.25;
    }
    input
}

/// The GUI only observes the most recent driver state, without MMIO.
#[cfg(feature = "test-kit")]
pub(crate) fn bluetooth() -> Option<(u16,orbita_hw::bluetooth::usb::State)> {
    let state=USB.try_lock()?;
    let mut adapters=state.buses.iter().filter(|b|!b.host.failed)
        .flat_map(|b|b.devices.iter().filter_map(Device::bluetooth_status));
    let first=adapters.next()?;
    let count=adapters.fold(1u16,|n,_|n.saturating_add(1));
    Some((count,first))
}

/// Queue a read-only HCI inspection for one still-attached USB generation.
/// Never issue USB traffic from this foreground UI call.
#[cfg(feature = "test-kit")]
pub(crate) fn inspect_hci(generation: u64) -> bool {
    let Some(mut state) = USB.try_lock() else { return false; };
    for bus in &mut state.buses {
        if bus.devices.iter_mut().any(|device| device.inspect_hci(&bus.host, generation)) {
            return true;
        }
    }
    false
}

/// Count issued IDs, including any subsequently detached storage.
#[cfg(feature = "live-usb")]
pub(crate) fn disks() -> usize {
    USB.lock().disks
}

/// Snapshot of attached functions without accessing device control endpoints.
/// A concurrent transfer or hotplug scan must not block a shell invocation.
pub(crate) fn devices() -> String {
    let Some(state) = USB.try_lock() else {
        return String::from("USB bus busy, retry");
    };
    if state.buses.is_empty() {
        return String::from("No active xHCI controllers");
    }
    let mut out = String::new();
    for bus in &state.buses {
        let pci = bus.host.pci;
        if !append(&mut out, |out| {
            let _ = writeln!(
                out,
                "xHCI {:02x}:{:02x}.{} ports={}{}",
                pci.bus,
                pci.device,
                pci.function,
                bus.host.ports(),
                if bus.host.failed { " offline" } else { "" }
            );
        }) {
            return out;
        }
        for device in &bus.devices {
            if !append(&mut out, |out| device.describe(out)) {
                return out;
            }
        }
        if !bus.notes.describe(&mut out, None) {
            return out;
        }
        for hub in &bus.devices {
            if hub.hub.is_some() && !hub.notes.describe(&mut out, Some((hub.port, hub.route))) {
                return out;
            }
        }
    }
    out
}

#[cfg(feature = "live-usb")]
fn with_disk<T>(id: usize, f: impl FnOnce(&mut Device, &mut Host) -> T) -> Option<T> {
    // The protected profile exclusively owns the only storage transport.
    if cfg!(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files")) {
        return None;
    }
    let mut usb = USB.lock();
    for bus in &mut usb.buses {
        if let Some(device) = bus.devices.iter_mut().find(|d| d.disk == Some(id)) {
            return Some(f(device, &mut bus.host));
        }
    }
    None
}

/// Full PCI endpoint, one-based xHCI root port and BOT interface number.
#[cfg(feature = "live-usb")]
pub(crate) fn location(disk: usize) -> Option<(orbita_hw::PciAddress, u8, u8)> {
    with_disk(disk, |device, host| {
        if !device.route.direct() || host.failed {
            return None;
        }
        Some((host.pci, device.port, device.storage_interface?))
    })?
}

/// One BOT bulk OUT transfer of at most 64 KiB.
#[cfg(feature = "live-usb")]
pub(crate) fn bulk_out(disk: usize, data: &[u8]) -> Result<usize> {
    with_disk(disk, |d, host| d.bulk(host, Some(data), None, None)).ok_or("no USB disk")?
}

/// One BOT bulk IN transfer of at most 64 KiB.
#[cfg(feature = "live-usb")]
pub(crate) fn bulk_in(
    disk: usize,
    data: &mut [u8],
    work: Option<&mut dyn FnMut()>,
) -> Result<usize> {
    with_disk(disk, |d, host| d.bulk(host, None, Some(data), work)).ok_or("no USB disk")?
}

/// Keep the disk locked through data, status and synchronous validation.
#[cfg(feature = "live-telegram")]
pub(crate) fn bulk_read<T>(
    disk: usize,
    size: usize,
    work: &mut dyn FnMut(),
    finish: impl FnOnce(&[u8], &[u8]) -> T,
) -> Result<T> {
    with_disk(disk, |d, host| d.bulk_read(host, size, work, finish)).ok_or("no USB disk")?
}

/// Copy a complete outgoing command and its payload before returning.
/// Only the command wrapper is submitted here. The data stage and reply
/// follow their matching completion events.
#[cfg(feature = "live-usb")]
pub(crate) fn start_out(disk: usize, cbw: &[u8; 31], data: &[u8]) -> Result<()> {
    with_disk(disk, |d, host| d.start_out(host, cbw, data)).ok_or("no USB disk")?
}

/// Advance one BOT command, data or status stage. Unrelated transfers remain
/// queued. Only a complete 13-byte reply modifies `data`.
#[cfg(feature = "live-usb")]
pub(crate) fn poll_status(disk: usize, data: &mut [u8; 13]) -> Result<bool> {
    with_disk(disk, |d, host| d.poll_status(host, data)).ok_or("no USB disk")?
}
