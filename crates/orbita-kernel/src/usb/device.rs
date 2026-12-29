//! Root devices and HID children of USB 2.0 hubs. EP0 uses control transfers, HID uses one
//! outstanding interrupt transfer per interface. Bulk staging buffers are
//! 64 KiB aligned so no Normal TRB crosses a 64 KiB DMA boundary.
#[cfg(feature = "test-kit")]
mod bluetooth;

use super::{
    Input, Result,
    controller::{Dma, Event, Host, Ring},
    now,
};
use alloc::{vec, vec::Vec};
#[cfg(feature = "live-usb")]
use orbita_hw::xhci::bulk::{Stage, Step};
use orbita_hw::{
    usb_control::{ConfigurationRead, DataStage, SetupPacket},
    usb_hid::{
        Transition,
        mouse::{Bitmap, Motion, MouseReports, VolumeKeys},
        receiver::{Receiver, Report},
    },
    xhci::{Driver, Endpoint, HubInfo, HubStatus, interfaces, interrupt_interval, mouse, set1},
    xhci::{
        bulk::Write,
        diagnostics::{PortNotes, Probe, Rejection},
        route::{Downstream, Route},
    },
};
use orbita_std::println;

const IOC: u32 = 1 << 5;
const NORMAL: u32 = 1 << 10;
const BULK: usize = 65536;

struct Pipe {
    endpoint: Endpoint,
    driver: Driver,
    ring: Ring,
    buffer: Dma,
    outstanding: u64,
    active: bool,
    failed: Option<u8>,
    receiver: Receiver,
    repeat: Option<(u8, f64)>,
    reported: bool,
    keys_reported: bool,
    input_reports: Option<MouseReports>,
    bitmap: Option<Bitmap>,
    volume: Option<VolumeKeys>,
    interface: u8,
}

impl Pipe {
    fn new(ep: Endpoint, driver: Driver, interface: u8, wide: bool) -> Result<Self> {
        Ok(Self {
            endpoint: ep,
            driver,
            ring: Ring::new(wide)?,
            buffer: Dma::new(
                if driver == Driver::Storage {
                    BULK
                } else {
                    4096
                },
                wide,
            )?,
            outstanding: 0,
            active: true,
            failed: None,
            receiver: Receiver::default(),
            repeat: None,
            reported: false,
            keys_reported: false,
            input_reports: None,
            bitmap: None,
            volume: None,
            interface,
        })
    }
    fn arm(&mut self, host: &Host, slot: u8) {
        self.outstanding = self.ring.push(
            self.buffer.address,
            u32::from(self.endpoint.packet),
            NORMAL | IOC | 4,
        );
        host.kick(slot, self.endpoint.dci);
    }
    fn release(&mut self, input: &mut Input) {
        self.active = false;
        self.repeat = None;
        if let Some(bitmap) = &mut self.bitmap {
            for &edge in bitmap.reset() {
                input.key(edge);
            }
        }
        for &edge in self.receiver.reset().as_slice() {
            input.key(edge);
        }
    }
    fn keys(input: &mut Input, repeat: &mut Option<(u8, f64)>, transitions: &[Transition]) {
        for &edge in transitions {
            if let Some((_, sc)) = set1(edge) {
                match edge {
                    Transition::KeyPressed(key)
                        if matches!(sc, 0x02..=0x0e | 0x10..=0x1b |
                                0x1e..=0x29 | 0x2b..=0x35 | 0x39 | 0x47..=0x53) =>
                    {
                        *repeat = Some((key.id(), now() + 0.45));
                    }
                    Transition::KeyReleased(key)
                        if repeat.is_some_and(|(id, _)| id == key.id()) =>
                    {
                        *repeat = None
                    }
                    _ => {}
                }
            }
            input.key(edge);
        }
    }

    fn report(&mut self, event: Event, input: &mut Input, changes: &mut u16) -> Result<()> {
        // A wireless receiver may share one 64-byte endpoint among
        // several report IDs. Preserve the complete transfer length.
        let mut bytes = [0; 1024];
        let n = event.length(self.endpoint.packet as usize)?;
        let bytes = bytes.get_mut(..n).ok_or("oversize HID report")?;
        self.buffer.copy_out(bytes);
        if let Some(bitmap) = &mut self.bitmap
            && let Some(edges) = bitmap.update(bytes)
        {
            Self::keys(input, &mut self.repeat, edges);
            if !edges.is_empty() && !self.keys_reported {
                self.keys_reported = true;
                println!(
                    "usb: Keyboard first input slot={} ep={} interface={} bytes={}",
                    event.slot, event.ep, self.interface, n
                );
            }
            return Ok(());
        }
        if let Some(action) = self.volume.as_mut().and_then(|keys| keys.update(bytes)) {
            if let Some(slot) = input.volume.iter_mut().find(|v| v.is_none()) {
                *slot = Some(action);
            }
            return Ok(());
        }
        let report = match self.driver {
            Driver::Keyboard => {
                if let Some(layout) = &self.input_reports {
                    self.receiver.decode(layout, bytes)
                } else {
                    self.receiver.keyboard(bytes)
                }
            }
            Driver::Mouse => {
                if let Some(layout) = &self.input_reports {
                    self.receiver.decode(layout, bytes)
                } else {
                    mouse(bytes).map(|(buttons, x, y, wheel)| {
                        self.receiver.motion(Motion {
                            buttons,
                            dx: x.into(),
                            dy: y.into(),
                            wheel: wheel.into(),
                        })
                    })
                }
            }
            Driver::Hub => {
                if let Some(&first) = bytes.first() {
                    *changes |= u16::from_le_bytes([first, bytes.get(1).copied().unwrap_or(0)]);
                }
                None
            }
            // A volume-only pipe may carry unrelated media reports.
            Driver::Hid if self.volume.is_some() => None,
            Driver::Hid => return Err("unclassified HID event"),
            Driver::Storage => return Err("unexpected storage event"),
        };
        let (kind, action, reported) = match report {
            Some(Report::Keyboard(report)) => {
                Self::keys(input, &mut self.repeat, report.transitions());
                (
                    Driver::Keyboard,
                    !report.transitions().is_empty(),
                    &mut self.keys_reported,
                )
            }
            Some(Report::Pen(sample)) => {
                if let Some(position) = sample.position {
                    input.pen = Some(position);
                }
                (Driver::Mouse, sample.position.is_some(), &mut self.reported)
            }
            Some(Report::Pointer(motion)) => {
                input.dx += i32::from(motion.dx);
                input.dy += i32::from(motion.dy);
                input.wheel += i32::from(motion.wheel);
                (
                    Driver::Mouse,
                    motion != Motion::default(),
                    &mut self.reported,
                )
            }
            None => return Ok(()),
        };
        if action && !*reported {
            *reported = true;
            println!(
                "usb: {:?} first input slot={} ep={} interface={} bytes={}",
                kind, event.slot, event.ep, self.interface, n
            );
        }
        Ok(())
    }
}

pub(super) struct Device {
    pub port: u8,
    vendor: u16,
    product: u16,
    pub slot: u8,
    pub disk: Option<usize>,
    /// The single BOT interface selected on a directly attached device.
    pub storage_interface: Option<u8>,
    pub speed: u8,
    pub hub: Option<HubInfo>,
    /// Unbound functions on immediate downstream ports only.
    pub notes: PortNotes,
    pub changes: u16,
    /// Indexed like the USB hub bitmap, with bit 0 reserved for the hub.
    pub children: [Downstream; 16],
    /// The complete path after the root port, including any upstream TT.
    pub route: Route,
    blocked: bool,
    _output: Dma,
    input: Dma,
    control: Ring,
    // EP0 payload during enumeration. On a direct storage device the same
    // DMA page stages an outbound CBW while control transfers are excluded.
    data: Dma,
    write: Write,
    pipes: Vec<Pipe>,
    #[cfg(feature = "test-kit")]
    bluetooth: Option<bluetooth::Adapter>,
}

impl Device {
    pub fn describe(&self, out: &mut alloc::string::String) {
        use core::fmt::Write;
        let _ = write!(out, "  port={}{}", self.port, self.route);
        let _ = write!(
            out,
            " slot={} speed={} {:04x}:{:04x}",
            self.slot, self.speed, self.vendor, self.product
        );
        #[cfg(feature = "test-kit")]
        if let Some(bt) = &self.bluetooth {
            bt.describe(out);
        }
        for p in &self.pipes {
            if p.endpoint.dci & 1 == 1 {
                let _ = write!(
                    out,
                    " {:?}{}",
                    p.driver,
                    if p.active { "" } else { " (offline)" }
                );
                if let Some(code) = p.failed {
                    let _ = write!(out, " completion={code}");
                }
                if let Some(keys) = &p.volume {
                    let _ = write!(out, " volume_id={}", keys.id());
                }
                if p.driver == Driver::Keyboard {
                    if let Some(id) = p.input_reports.as_ref().and_then(MouseReports::keyboard_id) {
                        let format = if p.bitmap.is_some() { "nkro" } else { "6kro" };
                        let _ = write!(out, " if={} report={format} id={id}", p.interface);
                    } else {
                        let _ = write!(out, " if={} boot", p.interface);
                    }
                }
                if p.driver == Driver::Mouse {
                    if let Some(id) = p.input_reports.as_ref().and_then(MouseReports::keyboard_id) {
                        let _ = write!(out, " Keyboard#{id}");
                    }
                    if let Some(pen) = p.input_reports.as_ref().and_then(MouseReports::pen_format) {
                        let _ = write!(
                            out,
                            " pen_id={} pen_bytes={} pen_XY={}/{}",
                            pen.id, pen.bytes, pen.x_bits, pen.y_bits
                        );
                    }
                    let mode = match &p.input_reports {
                        Some(map) if map.numbered() => "report-id",
                        Some(_) => "report",
                        None => "boot",
                    };
                    let _ = write!(out, " if={} {mode} max={}", p.interface, p.endpoint.packet);
                    if let Some(info) = p
                        .input_reports
                        .as_ref()
                        .and_then(MouseReports::pointer_format)
                    {
                        let _ = write!(
                            out,
                            " id={} bytes={} XY={}/{}",
                            info.id, info.bytes, info.x_bits, info.y_bits
                        );
                    }
                }
            }
        }
        if let (Some(id), Some(interface)) = (self.disk, self.storage_interface) {
            let _ = write!(out, " disk={id} interface={interface}");
        }
        out.push('\n');
    }

    pub fn attach(host: &mut Host, port: u8, probe: &mut Probe) -> Result<Self> {
        let speed = host.reset(port)?;
        Self::address(host, port, speed, Route::default(), probe)
    }

    pub fn address(
        host: &mut Host,
        port: u8,
        speed: u8,
        route: Route,
        probe: &mut Probe,
    ) -> Result<Self> {
        let wide = host.wide;
        let mut device = Self {
            route,
            hub: None,
            notes: PortNotes::default(),
            changes: 0,
            children: [Downstream::default(); 16],
            blocked: false,
            port,
            vendor: 0,
            product: 0,
            speed,
            slot: 0,
            disk: None,
            storage_interface: None,
            _output: Dma::new(4096, wide)?,
            input: Dma::new(4096, wide)?,
            data: Dma::new(4096, wide)?,
            write: Write::default(),
            control: Ring::new(wide)?,
            pipes: Vec::new(),
            #[cfg(feature = "test-kit")]
            bluetooth: None,
        };
        device.slot = host.enable(port, &device._output)?;
        if let Err(error) = device.setup(host, probe) {
            if host.disable(device.slot).is_err() {
                // A controller still able to fetch this context keeps it pinned.
                core::mem::forget(device);
                return Err("USB slot could not be disabled");
            }
            return Err(error);
        }
        Ok(device)
    }

    fn request(&mut self, host: &mut Host, setup: SetupPacket) -> Result<Vec<u8>> {
        self.control_request(host, setup, false)?
            .ok_or("control error")
    }

    // A receiver may reject an optional request on one HID interface.
    // Only an explicit STALL can be recovered. A timeout keeps EP0 pinned.
    fn control_request(
        &mut self,
        host: &mut Host,
        setup: SetupPacket,
        optional_hid: bool,
    ) -> Result<Option<Vec<u8>>> {
        if self.blocked || self.write.busy() {
            return Err("control endpoint offline");
        }
        let len = match setup.data_stage() {
            DataStage::In(n) => n,
            DataStage::None => 0,
        };
        if len > 4096 {
            return Err("control transfer too long");
        }
        self.control.push(
            u64::from_le_bytes(setup.to_bytes()),
            8,
            2 << 10 | 1 << 6 | if len != 0 { 3 << 16 } else { 0 },
        );
        if len != 0 {
            self.data.clear();
            #[cfg(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))]
            guard_lun_response(setup, &self.data);
            self.control
                .push(self.data.address, u32::from(len), 3 << 10 | 1 << 16);
        }
        let trb = self
            .control
            .push(0, 0, 4 << 10 | IOC | if len == 0 { 1 << 16 } else { 0 });
        // Never touch the shared EP0 data page again after an incomplete TD.
        self.blocked = true;
        let e = host.transfer(self.slot, 1, trb)?;
        if optional_hid && e.code == 6 {
            host.recover_control(self.slot, &self.control)?;
            self.blocked = false;
            println!(
                "usb: HID STALL recovered slot={} interface={} request={}",
                self.slot,
                setup.to_bytes()[4],
                setup.to_bytes()[1]
            );
            return Ok(None);
        }
        if e.code != 1 {
            println!(
                "usb: EP0 port={} request={} completion={}",
                self.port,
                setup.to_bytes()[1],
                e.code
            );
            return Err("control error");
        }
        self.blocked = false;
        let mut bytes = vec![0; usize::from(len)];
        self.data.copy_out(&mut bytes);
        Ok(Some(bytes))
    }

    fn slot_context(&self, stride: usize, last: u8) {
        let mut identity =
            (u32::from(last) << 27) | (u32::from(self.speed) << 20) | self.route.bits();
        let mut ports = u32::from(self.port) << 16;
        let mut translator = self.route.translator();
        if let Some(hub) = self.hub {
            identity |= 1 << 26;
            ports |= u32::from(hub.ports) << 24;
            if self.speed == 3 {
                translator |= u32::from(hub.think_time) << 16;
            }
        }
        self.input.write(stride, identity);
        self.input.write(stride + 1, ports);
        self.input.write(stride + 2, translator);
    }

    pub fn hub_status(&mut self, host: &mut Host, port: u8) -> Result<HubStatus> {
        let bytes = self.request(host, SetupPacket::hub_status(port))?;
        let status = HubStatus(u32::from_le_bytes(
            bytes.try_into().map_err(|_| "hub status")?,
        ));
        for bit in 16..=20 {
            if status.0 & (1 << bit) != 0 {
                self.request(host, SetupPacket::port_feature(port, bit, false))?;
            }
        }
        Ok(status)
    }

    pub fn hub_reset(&mut self, host: &mut Host, port: u8) -> Result<u8> {
        self.request(host, SetupPacket::port_feature(port, 4, true))?;
        for _ in 0..40 {
            super::delay(0.01);
            let status = self.hub_status(host, port)?;
            if !status.connected() {
                break;
            }
            if let Some(speed) = status.speed() {
                super::delay(0.01);
                return Ok(speed);
            }
        }
        Err("hub port reset failed")
    }

    fn setup(&mut self, host: &mut Host, probe: &mut Probe) -> Result<()> {
        let stride = host.stride;
        let default = match self.speed {
            1 | 2 => 8,
            3 => 64,
            _ => 512,
        };
        self.input.write(1, 3);
        self.slot_context(stride, 1);
        let ep0 = 2 * stride;
        self.input.write(ep0 + 1, default << 16 | 4 << 3 | 3 << 1);
        self.input.put64(ep0 + 2, self.control.dma.address | 1);
        self.input.write(ep0 + 4, 8);
        host.configure(self.slot, 11, &self.input)?;
        let prefix = self.request(host, SetupPacket::read_device_prefix())?;
        if prefix[..2] != [18, 1] {
            return Err("device descriptor prefix");
        }
        let packet = match (self.speed, prefix[7]) {
            (1, size @ (8 | 16 | 32 | 64)) => u32::from(size),
            (2, 8) => 8,
            (3, 64) => 64,
            (4 | 5, 9) => 512,
            _ => return Err("unsupported EP0 packet size"),
        };
        if packet != default {
            self.input.clear();
            self.input.write(1, 2);
            self.input.write(ep0 + 1, packet << 16);
            host.configure(self.slot, 13, &self.input)?;
        }
        let desc = self.request(host, SetupPacket::read_device())?;
        if desc[..8] != prefix[..] || desc[17] == 0 {
            return Err("bad device descriptor");
        }
        self.vendor = u16::from_le_bytes([desc[8], desc[9]]);
        self.product = u16::from_le_bytes([desc[10], desc[11]]);
        probe.identify(self.vendor, self.product, self.speed);
        println!(
            "usb: descriptor port={} slot={} vid={:04x} pid={:04x} configs={}",
            self.port, self.slot, self.vendor, self.product, desc[17]
        );
        let mut selected = None;
        for i in 0..desc[17].min(8) {
            let bytes = self.request(host, SetupPacket::read_configuration_header(i))?;
            let read =
                ConfigurationRead::new(i, &bytes).map_err(|_| "invalid configuration header")?;
            let data = self.request(host, read.request())?;
            let value = read.validate(&data).map_err(|_| "configuration changed")?;
            let mut candidates = interfaces(&data).ok_or("malformed configuration")?;
            // Storage remains exclusive to Live and to directly attached
            // devices. Enabling desktop input cannot activate a BOT pipe.
            if !crate::LIVE_USB {
                candidates.retain(|f| f.driver != Driver::Storage);
            }
            if !self.route.direct() {
                candidates.retain(|f| match f.driver {
                    Driver::Keyboard | Driver::Mouse | Driver::Hid => true,
                    Driver::Hub => self.route.can_host_hub(),
                    Driver::Storage => false,
                });
            }
            probe.configuration(&data, &candidates, crate::LIVE_USB, self.route);
            #[cfg(feature = "test-kit")]
            if self.route.direct()
                && candidates.is_empty()
                && let Some(endpoints) =
                    orbita_hw::bluetooth::usb::Endpoints::parse(&desc, &data, self.speed)
            {
                self.setup_hci(host, endpoints, value)?;
                probe.bound(0);
                return Ok(());
            }
            if !candidates.is_empty() {
                selected = Some((value, candidates));
                break;
            }
        }
        let (config, functions) = selected.ok_or("no supported interface")?;
        let has_hid = functions
            .iter()
            .any(|f| matches!(f.driver, Driver::Keyboard | Driver::Mouse | Driver::Hid));
        if has_hid {
            // HID report descriptors belong to the selected configuration.
            self.request(host, SetupPacket::set_configuration(config))?;
        }
        if let Some(hub) = functions.iter().find(|f| f.driver == Driver::Hub) {
            if functions.len() != 1 || !matches!(self.speed, 1 | 3) {
                return Err("unsupported hub");
            }
            self.request(host, SetupPacket::set_configuration(config))?;
            let desc = self.request(host, SetupPacket::hub_descriptor())?;
            self.hub =
                Some(HubInfo::parse(&desc, hub.input.packet).ok_or("invalid hub descriptor")?);
        }
        self.input.clear();
        let mut mask = 1u32;
        let mut last = 1;
        self.storage_interface = orbita_hw::xhci::unique_storage_interface(&functions);
        let mut storage = false;
        for interface in functions {
            let mut driver = interface.driver;
            let mut reports = None;
            if matches!(driver, Driver::Keyboard | Driver::Mouse | Driver::Hid)
                && interrupt_interval(self.speed, interface.input.interval).is_none()
            {
                probe.reject(interface.number, Rejection::Interval);
                println!(
                    "usb: HID slot={} interface={} invalid interrupt interval",
                    self.slot, interface.number
                );
                continue;
            }
            // A boot-keyboard interface can also expose a numbered
            // mouse and keyboard in Report Protocol. Never displace the
            // boot keyboard unless the whole combo layout is understood.
            if matches!(driver, Driver::Mouse | Driver::Hid)
                || (driver == Driver::Keyboard && interface.input.packet >= 9)
            {
                let mut rejected = Rejection::HidEndpoint;
                if let Some(setup) = interface
                    .report_len
                    .and_then(|len| SetupPacket::read_hid_report(interface.number, len))
                {
                    if let Some(bytes) = self.control_request(host, setup, true)? {
                        rejected = Rejection::Layout;
                        reports =
                            MouseReports::parse_input(&bytes, interface.input.packet).filter(|r| {
                                match driver {
                                    Driver::Keyboard => r.keyboard_id().is_some(),
                                    Driver::Mouse => r.has_pointer(),
                                    _ => true,
                                }
                            });
                    } else {
                        rejected = Rejection::ReportStall;
                    }
                }
                if let Some(layout) = &reports {
                    // USB reset defaults to Report Protocol (HID 1.11
                    // 7.2.6). A boot request would discard the descriptor's
                    // report IDs and high-resolution axes.
                    driver = if layout.has_pointer() {
                        Driver::Mouse
                    } else if layout.keyboard_id().is_some() {
                        Driver::Keyboard
                    } else {
                        Driver::Hid
                    };
                    if driver == Driver::Mouse
                        && let Some(id) = layout.keyboard_id()
                    {
                        println!(
                            "usb: HID combo slot={} interface={} keyboard_id={}",
                            self.slot, interface.number, id
                        );
                    }
                    println!(
                        "usb: HID slot={} interface={} mode=report ids={} layouts={} descriptor={}",
                        self.slot,
                        interface.number,
                        layout.numbered(),
                        layout.count() + usize::from(layout.pen_format().is_some()),
                        interface.report_len.unwrap_or(0)
                    );
                } else if driver == Driver::Hid {
                    // A touch surface or vendor channel cannot
                    // become a mouse just because it has interrupt input.
                    probe.reject(interface.number, rejected);
                    continue;
                }
            }
            if driver == Driver::Storage {
                if storage || self.speed == 2 {
                    probe.reject(interface.number, Rejection::StorageMode);
                    continue;
                }
                storage = true;
            } else if driver != Driver::Hub && reports.is_none() {
                let setup = SetupPacket::set_boot_protocol(interface.number);
                if self.control_request(host, setup, true)?.is_none() {
                    // An eight-byte boot interface may expose a standard
                    // Report layout even though it rejects SET_PROTOCOL.
                    // Try it only after the failed EP0 transfer was recovered.
                    if driver == Driver::Keyboard
                        && interface.input.packet == 8
                        && let Some(query) = interface
                            .report_len
                            .and_then(|n| SetupPacket::read_hid_report(interface.number, n))
                        && let Some(bytes) = self.control_request(host, query, true)?
                    {
                        reports = MouseReports::parse_input(&bytes, 8).filter(|layout| {
                            !layout.has_pointer() && layout.keyboard_id().is_some()
                        });
                    }
                    if reports.is_none() {
                        probe.reject(interface.number, Rejection::BootStall);
                        continue;
                    }
                } else {
                    println!(
                        "usb: HID slot={} interface={} mode=boot",
                        self.slot, interface.number
                    );
                }
            }
            for ep in [Some(interface.input), interface.output]
                .into_iter()
                .flatten()
            {
                let mut pipe = Pipe::new(ep, driver, interface.number, host.wide)?;
                pipe.input_reports = reports.take();
                pipe.volume = pipe.input_reports.as_ref().and_then(MouseReports::volume_keys);
                if let Some(layout) = &pipe.input_reports
                    && let Some(id) = layout.keyboard_id()
                {
                    pipe.bitmap = layout.keyboard_bitmap();
                    let mode = if pipe.bitmap.is_some() {
                        "nkro"
                    } else {
                        "6kro"
                    };
                    println!(
                        "usb: keys slot={} interface={} report={mode} id={id}",
                        self.slot, interface.number
                    );
                }
                if let Some(info) = pipe
                    .input_reports
                    .as_ref()
                    .and_then(MouseReports::pointer_format)
                {
                    println!(
                        "usb: pointer slot={} interface={} report_id={} bytes={} x_bits={} y_bits={}",
                        self.slot, interface.number, info.id, info.bytes, info.x_bits, info.y_bits
                    );
                }
                if let Some(info) = pipe.input_reports.as_ref().and_then(MouseReports::pen_format) {
                    println!(
                        "usb: pen slot={} interface={} report_id={} bytes={} x_bits={} y_bits={}",
                        self.slot, interface.number, info.id, info.bytes, info.x_bits, info.y_bits
                    );
                }
                let offset = (usize::from(ep.dci) + 1) * stride;
                let size = u32::from(ep.packet);
                let (kind, interval, avg) = if driver == Driver::Storage {
                    (if ep.dci & 1 == 1 { 6 } else { 2 }, 0, size)
                } else {
                    let interval = interrupt_interval(self.speed, ep.interval)
                        .ok_or("invalid interrupt interval")?;
                    (7, u32::from(interval), size | (size << 16))
                };
                self.input.write(offset, interval << 16);
                self.input
                    .write(offset + 1, size << 16 | kind << 3 | 3 << 1);
                self.input.put64(offset + 2, pipe.ring.dma.address | 1);
                self.input.write(offset + 4, avg);
                self.pipes.push(pipe);
                mask |= 1 << ep.dci;
                last = last.max(ep.dci);
            }
        }
        if self.pipes.is_empty() {
            return Err("no usable endpoints");
        }
        self.input.write(1, mask);
        self.slot_context(stride, last);
        host.configure(self.slot, 12, &self.input)?;
        if let Some(hub) = self.hub {
            for port in 1..=hub.ports {
                self.request(host, SetupPacket::port_feature(port, 8, true))?;
            }
            super::delay(0.1 + f64::from(hub.power_ms) / 1000.);
            self.changes = u16::MAX;
        } else if !has_hid {
            self.request(host, SetupPacket::set_configuration(config))?;
        }
        for pipe in &mut self.pipes {
            if pipe.driver != Driver::Storage {
                pipe.arm(host, self.slot);
            }
            if pipe.endpoint.dci & 1 != 0 {
                println!(
                    "usb: {:?} port={} speed={} slot={} endpoint={} packet={} vid={:02x}{:02x} pid={:02x}{:02x}",
                    pipe.driver,
                    self.port,
                    self.speed,
                    self.slot,
                    pipe.endpoint.dci,
                    pipe.endpoint.packet,
                    desc[9],
                    desc[8],
                    desc[11],
                    desc[10]
                );
            }
        }
        Ok(())
    }

    pub fn storage(&self) -> bool {
        self.pipes.iter().any(|pipe| pipe.driver == Driver::Storage)
    }

    pub fn poll(&mut self, event: Event, input: &mut Input) {
        #[cfg(feature = "test-kit")]
        if let Some(bt) = &mut self.bluetooth {
            bt.poll(event, &mut self.blocked);
            return;
        }
        if let Some(pipe) = self
            .pipes
            .iter_mut()
            .find(|p| p.active && p.endpoint.dci == event.ep)
        {
            if pipe.driver == Driver::Storage {
                self.write
                    .event(event.ep, event.trb, event.code, event.remaining, now());
                return;
            }
            if pipe.outstanding != event.trb {
                return;
            }
            pipe.outstanding = 0;
            if pipe.report(event, input, &mut self.changes).is_err() {
                println!(
                    "usb: interrupt endpoint stopped slot={} ep={} code={}",
                    event.slot, event.ep, event.code
                );
                pipe.failed = Some(event.code);
                pipe.release(input);
            }
        }
    }

    pub fn rearm(&mut self, host: &Host, input: &mut Input, time: f64) {
        #[cfg(feature = "test-kit")]
        if self.bluetooth.is_some() {
            self.service_hci(host, (time * 1000.) as u64);
            return;
        }
        for pipe in self
            .pipes
            .iter_mut()
            .filter(|p| p.active && p.driver != Driver::Storage)
        {
            if pipe.outstanding == 0 {
                pipe.arm(host, self.slot);
            }
            if let Some((id, when)) = pipe.repeat
                && time >= when
            {
                if let Some(usage) = orbita_hw::usb_hid::KeyboardUsage::from_id(id) {
                    input.key(Transition::KeyPressed(usage));
                }
                pipe.repeat = Some((id, time + 0.035));
            }
            if pipe.driver == Driver::Mouse {
                input.mice += 1;
                let buttons = pipe.receiver.buttons();
                if buttons & 1 != 0 {
                    // Two independent left captures have no unique pressure.
                    input.pen_pressure = if input.buttons & 1 == 0 {
                        pipe.receiver.pen_pressure()
                    } else {
                        None
                    };
                }
                input.buttons |= buttons;
            }
        }
    }

    /// Recover a stopped interrupt endpoint by re-enumerating only its
    /// input device. Never reset an active storage or hub function.
    pub fn input_halted(&self) -> bool {
        self.hub.is_none() && !self.storage() && self.pipes.iter().any(|pipe| !pipe.active)
    }

    pub fn detach(mut self, host: &mut Host, input: &mut Input) -> bool {
        #[cfg(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))]
        if self.disk.is_some() {
            crate::live::session::readonly::retire();
        }
        for p in &mut self.pipes {
            p.release(input);
        }
        if host.disable(self.slot).is_err() {
            core::mem::forget(self);
            return false;
        }
        true
    }
}

#[cfg(feature = "live-usb")]
enum BulkStage<'a> {
    Out(&'a [u8]),
    In(usize),
    #[cfg(feature = "live-telegram")]
    ReadStatus,
    #[cfg(any(feature = "desktop-usb-csw", feature = "desktop-csw-profile"))]
    CopyStatus { data: usize, out: &'a mut [u8] },
}

#[cfg(feature = "live-usb")]
impl Device {
    pub fn attached(&self, host: &Host) -> bool {
        !host.failed && host.status(self.port) & ((1 << 17) | 3) == 3
    }

    #[cfg(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))]
    pub(super) fn single_lun(&mut self, host: &mut Host, interface: u8) -> Result<()> {
        self.check_storage(host)?;
        let reply = self.request(host, SetupPacket::storage_max_lun(interface))?;
        if reply.as_slice() != [0] {
            return Err("USB single logical unit unconfirmed");
        }
        self.check_storage(host)
    }

    fn retire_storage(&mut self) {
        #[cfg(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))]
        crate::live::session::readonly::retire();
        for pipe in self
            .pipes
            .iter_mut()
            .filter(|p| p.driver == Driver::Storage)
        {
            pipe.active = false;
        }
    }

    // Both directions share one BOT command stream. Never start another
    // command if either endpoint is quarantined or the port changed.
    fn check_storage(&mut self, host: &Host) -> Result<()> {
        if !self.attached(host) {
            self.retire_storage();
            return Err("storage disconnected");
        }
        for pipe in self.pipes.iter().filter(|p| p.driver == Driver::Storage) {
            if !pipe.active {
                return Err("bulk endpoint offline");
            }
        }
        Ok(())
    }

    fn storage_pipe(&self, input: bool) -> Result<usize> {
        self.pipes
            .iter()
            .position(|p| {
                p.active && p.driver == Driver::Storage && (p.endpoint.dci & 1 == 1) == input
            })
            .ok_or("bulk endpoint offline")
    }

    fn submit_stage(&mut self, host: &Host, stage: Stage) -> Result<()> {
        let index = self.storage_pipe(stage == Stage::Status)?;
        let pipe = &mut self.pipes[index];
        let address = if stage == Stage::Command {
            self.data.address
        } else {
            pipe.buffer.address
        };
        let trb = pipe
            .ring
            .push(address, stage.bytes() as u32, NORMAL | IOC | 4);
        self.write.submitted(pipe.endpoint.dci, trb, now())?;
        host.kick(self.slot, pipe.endpoint.dci);
        Ok(())
    }

    pub fn start_out(&mut self, host: &mut Host, cbw: &[u8; 31], data: &[u8]) -> Result<()> {
        self.check_storage(host)?;
        if self.blocked || !self.route.direct() || self.hub.is_some() {
            return Err("USB storage control unavailable");
        }
        let out = self.storage_pipe(false)?;
        self.storage_pipe(true)?;
        self.write.begin(data.len())?;
        // The disk caller can reclaim its staging bytes immediately. No DMA
        // points to the user's buffer, a stack temporary, or a future slot.
        self.data.copy_in(cbw);
        if !data.is_empty() {
            self.pipes[out].buffer.copy_in(data);
        }
        self.submit_stage(host, Stage::Command)
    }

    pub fn poll_status(&mut self, host: &mut Host, data: &mut [u8; 13]) -> Result<bool> {
        self.check_storage(host)?;
        if let Step::Pending(ep, trb) = self.write.poll(now())
            && let Some(e) = host.poll_transfer(self.slot, ep, trb)?
        {
            self.write.event(e.ep, e.trb, e.code, e.remaining, now());
        }
        match self.write.poll(now()) {
            Step::Submit(stage) => {
                self.submit_stage(host, stage)?;
                Ok(false)
            }
            Step::Pending(..) => Ok(false),
            Step::Ready => {
                let input = self.storage_pipe(true)?;
                self.pipes[input].buffer.copy_out(data);
                self.write.consumed()?;
                Ok(true)
            }
            Step::Failed(error) => {
                self.retire_storage();
                Err(error)
            }
            Step::Idle => Err("no pending USB write"),
        }
    }

    /// Transfer one BOT stage. A READ(10) data stage may run bounded CPU
    /// work while the controller owns the endpoint's staging buffer.
    pub fn bulk(
        &mut self,
        host: &mut Host,
        out: Option<&[u8]>,
        input: Option<&mut [u8]>,
        work: Option<&mut dyn FnMut()>,
    ) -> Result<usize> {
        let stage = match (out, input.as_ref()) {
            (Some(data), None) => BulkStage::Out(data),
            (None, Some(data)) => BulkStage::In(data.len()),
            _ => return Err("bulk direction"),
        };
        let (buffer, count) = self.bulk_stage(host, stage, work)?;
        if let Some(data) = input {
            self.pipes[buffer].buffer.copy_out(&mut data[..count]);
        }
        Ok(count)
    }

    /// Keep the data in the IN buffer and receive the CSW on the same
    /// endpoint, using the OUT buffer freed by the completed command.
    #[cfg(feature = "live-telegram")]
    pub fn bulk_read<T>(
        &mut self,
        host: &mut Host,
        size: usize,
        work: &mut dyn FnMut(),
        finish: impl FnOnce(&[u8], &[u8]) -> T,
    ) -> Result<T> {
        let (data, count) = self.bulk_stage(host, BulkStage::In(size), Some(work))?;
        if count != size {
            return Err("short USB data");
        }
        let (status, count) = self.bulk_stage(host, BulkStage::ReadStatus, None)?;
        let mut csw = [0; 13];
        if count != csw.len() {
            return Err("short CSW");
        }
        self.pipes[status].buffer.copy_out(&mut csw);
        let buffer = &self.pipes[data].buffer;
        // SAFETY: both matching events and port checks succeeded. The
        // storage IN buffer contains exactly 'size' initialized bytes
        // within its BULK allocation. The CSW used a distinct OUT buffer.
        // The exclusive bus lock prevents reuse or detach until finish
        // returns, and its result type cannot borrow either slice.
        let bytes = unsafe { core::slice::from_raw_parts(buffer.address as *const u8, size) };
        Ok(finish(bytes, &csw))
    }

    // The caller retains one exclusive lease throughout these two
    // stages. Never hand out a DMA address or an unfinished read.
    #[cfg(any(feature = "desktop-usb-csw", feature = "desktop-csw-profile"))]
    pub(super) fn bulk_staged(
        &mut self,
        host: &mut Host,
        dst: &mut [u8],
        work: Option<&mut dyn FnMut()>,
        accepted: impl FnOnce(usize, &Device, &Host) -> Result<()>,
        csw: &mut [u8; 13],
    ) -> Result<usize> {
        let (data, count) = self.bulk_stage(host, BulkStage::In(dst.len()), work)?;
        if count != dst.len() {
            return Err("short USB data");
        }
        accepted(count, self, host)?;
        let stage = BulkStage::CopyStatus { data, out: dst };
        let (buffer, count) = self.bulk_stage(host, stage, None)?;
        if count != csw.len() {
            return Err("short CSW");
        }
        self.pipes[buffer].buffer.copy_out(csw);
        Ok(count)
    }

    // Return the completed buffer index and exact count. Every stage
    // checks both directions, including after any earlier timeout.
    fn bulk_stage(
        &mut self,
        host: &mut Host,
        stage: BulkStage<'_>,
        work: Option<&mut dyn FnMut()>,
    ) -> Result<(usize, usize)> {
        let (input, use_in_buffer, len) = match &stage {
            BulkStage::Out(data) => (false, false, data.len()),
            BulkStage::In(len) => (true, true, *len),
            #[cfg(any(feature = "desktop-usb-csw", feature = "desktop-csw-profile"))]
            BulkStage::CopyStatus { .. } => (true, false, 13),
            #[cfg(feature = "live-telegram")]
            BulkStage::ReadStatus => (true, false, 13),
        };
        if len == 0 || len > BULK {
            return Err("bulk length");
        }
        self.check_storage(host)?;
        if self.write.busy() {
            return Err("USB write outstanding");
        }
        let index = self.storage_pipe(input)?;
        let buffer = if input == use_in_buffer {
            index
        } else {
            self.storage_pipe(use_in_buffer)?
        };
        let dma = &self.pipes[buffer].buffer;
        if let BulkStage::Out(data) = &stage {
            dma.copy_in(data);
        }
        let address = dma.address;
        #[cfg(any(feature = "desktop-usb-csw", feature = "desktop-csw-profile"))]
        if let BulkStage::CopyStatus { data, out } = &stage
            && (*data != index || index == buffer || out.is_empty() || out.len() > BULK
                || work.is_some()
                || address.abs_diff(self.pipes[index].buffer.address) < BULK as u64)
        {
            return Err("invalid USB status buffers");
        }
        let pipe = &mut self.pipes[index];
        let ptr = pipe.ring.push(address, len as u32, NORMAL | IOC | 4);
        // A timeout leaves the DMA buffer owned by the controller. Keep
        // it allocated and offline until the slot can be disabled.
        pipe.active = false;
        let event = match stage {
            #[cfg(any(feature = "desktop-usb-csw", feature = "desktop-csw-profile"))]
            BulkStage::CopyStatus { out, .. } => {
                // The data TRB completed. IN now targets the separate
                // buffer freed by CBW. Copy only into the still-private
                // destination, inside the original status timeout.
                let mut copied = false;
                let mut copy = || {
                    if !copied {
                        pipe.buffer.copy_out(out);
                        copied = true;
                    }
                };
                let event = host.transfer_with_work(self.slot, pipe.endpoint.dci, ptr, Some(&mut copy))?;
                if !copied {
                    return Err("USB data copy skipped");
                }
                event
            }
            _ => host.transfer_with_work(self.slot, pipe.endpoint.dci, ptr, work)?,
        };
        let count = match event.length(len) {
            Ok(n) => n,
            Err(e) => {
                println!(
                    "usb: bulk failure port={} ep={} completion={}",
                    self.port, event.ep, event.code
                );
                pipe.active = false;
                return Err(e);
            }
        };
        if host.status(self.port) & ((1 << 17) | 3) != 3 {
            return Err("storage changed");
        }
        pipe.active = true;
        Ok((buffer, count))
    }
}

// EP0 reports completion of the status TRB. An empty data stage can still
// leave a successful status, and a cleared byte would claim LUN zero.
// For this exact one-byte request require DMA to overwrite a forbidden LUN.
#[cfg(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))]
fn guard_lun_response(setup: SetupPacket, data: &Dma) {
    if setup == SetupPacket::storage_max_lun(setup.to_bytes()[4]) {
        data.copy_in(&[0xff]);
    }
}

#[cfg(all(test, any(feature = "test-source-desktop-usb", feature = "desktop-usb-files")))]
#[test]
fn a_short_get_max_lun_cannot_confirm_single_disk() {
    let data = Dma::new(4096, true).unwrap();
    let mut response = [0u8; 1];
    for interface in [0, 7, 255] {
        data.clear();
        guard_lun_response(SetupPacket::storage_max_lun(interface), &data);
        data.copy_out(&mut response);
        assert_ne!(response, [0]);
        data.copy_in(&[0]);
        data.copy_out(&mut response);
        assert_eq!(response, [0]);
    }
    data.clear();
    guard_lun_response(SetupPacket::read_hid_report(7, 1).unwrap(), &data);
    data.copy_out(&mut response);
    assert_eq!(response, [0]);
}
