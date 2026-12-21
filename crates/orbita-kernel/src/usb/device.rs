//! Root devices and HID children of a USB 2.0 hub. EP0 uses control transfers, HID uses one
//! outstanding interrupt transfer per interface. Bulk staging buffers are
//! 64 KiB aligned so no Normal TRB crosses a 64 KiB DMA boundary.
use super::{
    Input, Result,
    controller::{Dma, Event, Host, Ring},
    now,
};
use alloc::{vec, vec::Vec};
use orbita_hw::{
    usb_config::configuration_header,
    usb_control::{DataStage, SetupPacket},
    usb_hid::{BootKeyboard, Transition},
    xhci::{Driver, Endpoint, HubInfo, HubStatus, interfaces, interrupt_interval, mouse, set1},
};
use orbita_std::println;

const IOC: u32 = 1 << 5;
const NORMAL: u32 = 1 << 10;
const BULK: usize = 65536;

#[derive(Clone, Copy)]
enum StatusRead {
    Idle,
    Pending { trb: u64, deadline: f64 },
    Ready,
    Failed(&'static str),
}

struct Pipe {
    endpoint: Endpoint,
    driver: Driver,
    ring: Ring,
    buffer: Dma,
    outstanding: u64,
    status: StatusRead,
    active: bool,
    buttons: u8,
    keys: BootKeyboard,
    repeat: Option<(u8, f64)>,
    reported: bool,
}

impl Pipe {
    fn new(ep: Endpoint, driver: Driver, wide: bool) -> Result<Self> {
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
            status: StatusRead::Idle,
            active: true,
            buttons: 0,
            keys: BootKeyboard::default(),
            repeat: None,
            reported: false,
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
        self.buttons = 0;
        for &edge in self.keys.reset().as_slice() {
            input.key(edge);
        }
    }
    fn report(&mut self, event: Event, input: &mut Input, changes: &mut u16) -> Result<()> {
        let mut bytes = [0; 8];
        let n = event
            .length(self.endpoint.packet as usize)?
            .min(bytes.len());
        self.buffer.copy_out(&mut bytes[..n]);
        let action = match self.driver {
            Driver::Keyboard => {
                let Ok(report) = self.keys.update(&bytes[..n]) else {
                    return Ok(());
                };
                for &edge in report.transitions() {
                    if let Some((_, sc)) = set1(edge) {
                        match edge {
                            Transition::KeyPressed(key)
                                if matches!(sc, 0x02..=0x0e | 0x10..=0x1b |
                                0x1e..=0x29 | 0x2b..=0x35 | 0x39 | 0x47..=0x53) =>
                            {
                                self.repeat = Some((key.id(), now() + 0.45));
                            }
                            Transition::KeyReleased(key)
                                if self.repeat.is_some_and(|(id, _)| id == key.id()) =>
                            {
                                self.repeat = None
                            }
                            _ => {}
                        }
                    }
                    input.key(edge);
                }
                !report.transitions().is_empty()
            }
            Driver::Mouse => {
                let Some((buttons, x, y, wheel)) = mouse(&bytes[..n]) else {
                    return Ok(());
                };
                self.buttons = buttons;
                input.dx += i32::from(x);
                input.dy += i32::from(y);
                input.wheel += i32::from(wheel);
                buttons != 0 || x != 0 || y != 0 || wheel != 0
            }
            Driver::Hub => {
                *changes |= u16::from_le_bytes([bytes[0], bytes[1]]);
                false
            }
            Driver::Storage => return Err("unexpected storage event"),
        };
        if action && !self.reported {
            self.reported = true;
            println!(
                "usb: {:?} first input slot={} ep={}",
                self.driver, event.slot, event.ep
            );
        }
        Ok(())
    }
}

pub(super) struct Device {
    pub port: u8,
    pub slot: u8,
    pub disk: Option<usize>,
    pub speed: u8,
    pub hub: Option<HubInfo>,
    pub changes: u16,
    // Parent xHCI slot, downstream port and parent speed.
    pub parent: Option<(u8, u8, u8)>,
    blocked: bool,
    _output: Dma,
    input: Dma,
    control: Ring,
    data: Dma,
    pipes: Vec<Pipe>,
}

impl Device {
    pub fn describe(&self, out: &mut alloc::string::String) {
        use core::fmt::Write;
        let _ = write!(out, "  port={}", self.port);
        if let Some((_, downstream, _)) = self.parent {
            let _ = write!(out, ".{downstream}");
        }
        let _ = write!(out, " slot={} speed={}", self.slot, self.speed);
        for p in &self.pipes {
            if p.endpoint.dci & 1 == 1 {
                let _ = write!(
                    out,
                    " {:?}{}",
                    p.driver,
                    if p.active { "" } else { " (offline)" }
                );
            }
        }
        out.push('\n');
    }

    pub fn attach(host: &mut Host, port: u8) -> Result<Self> {
        let speed = host.reset(port)?;
        Self::address(host, port, speed, None)
    }

    pub fn address(
        host: &mut Host,
        port: u8,
        speed: u8,
        parent: Option<(u8, u8, u8)>,
    ) -> Result<Self> {
        let wide = host.wide;
        let mut device = Self {
            parent,
            hub: None,
            changes: 0,
            blocked: false,
            port,
            speed,
            slot: 0,
            disk: None,
            _output: Dma::new(4096, wide)?,
            input: Dma::new(4096, wide)?,
            data: Dma::new(4096, wide)?,
            control: Ring::new(wide)?,
            pipes: Vec::new(),
        };
        device.slot = host.enable(port, &device._output)?;
        if let Err(error) = device.setup(host) {
            if host.disable(device.slot).is_err() {
                // A controller still able to fetch this context keeps it pinned.
                core::mem::forget(device);
            }
            return Err(error);
        }
        Ok(device)
    }

    fn request(&mut self, host: &mut Host, setup: SetupPacket) -> Result<Vec<u8>> {
        if self.blocked {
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
            self.control
                .push(self.data.address, u32::from(len), 3 << 10 | 1 << 16);
        }
        let trb = self
            .control
            .push(0, 0, 4 << 10 | IOC | if len == 0 { 1 << 16 } else { 0 });
        // Never touch the shared EP0 data page again after an incomplete TD.
        self.blocked = true;
        let e = host.transfer(self.slot, 1, trb)?;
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
        Ok(bytes)
    }

    fn slot_context(&self, stride: usize, last: u8) {
        let mut identity = (u32::from(last) << 27) | (u32::from(self.speed) << 20);
        let mut ports = u32::from(self.port) << 16;
        let mut translator = 0;
        if let Some((slot, downstream, parent_speed)) = self.parent {
            identity |= u32::from(downstream);
            if parent_speed == 3 && self.speed < 3 {
                translator = u32::from(slot) | u32::from(downstream) << 8;
            }
        }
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

    fn setup(&mut self, host: &mut Host) -> Result<()> {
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
        let mut selected = None;
        for i in 0..desc[17].min(8) {
            let bytes = self.request(host, SetupPacket::read_configuration_header(i))?;
            let header =
                configuration_header(&bytes).map_err(|_| "invalid configuration header")?;
            let data = self.request(host, SetupPacket::read_configuration(i, header))?;
            if data[..9] != bytes {
                return Err("configuration changed");
            }
            let mut candidates = interfaces(&data).ok_or("malformed configuration")?;
            // A disk behind a hub must never match an EFI root-port binding.
            if self.parent.is_some() {
                candidates.retain(|f| matches!(f.driver, Driver::Keyboard | Driver::Mouse));
            }
            if !candidates.is_empty() {
                selected = Some((header.configuration_value(), candidates));
                break;
            }
        }
        let (config, functions) = selected.ok_or("no supported interface")?;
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
        let mut storage = false;
        let mut protocols = Vec::new();
        for interface in functions {
            let driver = interface.driver;
            if driver == Driver::Storage {
                if storage || self.speed == 2 {
                    continue;
                }
                storage = true;
            } else if driver != Driver::Hub {
                protocols.push(interface.number);
            }
            for ep in [Some(interface.input), interface.output]
                .into_iter()
                .flatten()
            {
                let pipe = Pipe::new(ep, driver, host.wide)?;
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
        } else {
            self.request(host, SetupPacket::set_configuration(config))?;
        }
        for number in protocols {
            self.request(host, SetupPacket::set_boot_protocol(number))?;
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
        self.pipes.iter().any(|p| p.driver == Driver::Storage)
    }
    pub fn has_mouse(&self) -> bool {
        self.pipes
            .iter()
            .any(|p| p.active && p.driver == Driver::Mouse)
    }

    pub fn poll(&mut self, event: Event, input: &mut Input) {
        if let Some(pipe) = self
            .pipes
            .iter_mut()
            .find(|p| p.active && p.endpoint.dci == event.ep)
        {
            if pipe.driver == Driver::Storage {
                if let StatusRead::Pending { trb, deadline } = pipe.status
                    && trb == event.trb
                {
                    pipe.status = if now() >= deadline {
                        StatusRead::Failed("USB status timeout")
                    } else if event.code != 1 || event.length(13) != Ok(13) {
                        StatusRead::Failed("USB status transfer failed or short")
                    } else {
                        StatusRead::Ready
                    };
                    pipe.active = matches!(pipe.status, StatusRead::Ready);
                }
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
                pipe.release(input);
            }
        }
    }

    pub fn rearm(&mut self, host: &Host, input: &mut Input, time: f64) {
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
                input.mouse = true;
                input.buttons |= pipe.buttons;
            }
        }
    }

    pub fn detach(mut self, host: &mut Host, input: &mut Input) {
        for p in &mut self.pipes {
            p.release(input);
        }
        if host.disable(self.slot).is_err() {
            core::mem::forget(self);
        }
    }

    pub fn attached(&self, host: &Host) -> bool {
        !host.failed && host.status(self.port) & ((1 << 17) | 3) == 3
    }

    // Both directions share one BOT command stream. Never start another
    // command if either endpoint is quarantined or the port changed.
    fn check_storage(&mut self, host: &Host) -> Result<()> {
        if !self.attached(host) {
            for pipe in self
                .pipes
                .iter_mut()
                .filter(|p| p.driver == Driver::Storage)
            {
                pipe.active = false;
            }
            return Err("storage disconnected");
        }
        for pipe in self.pipes.iter().filter(|p| p.driver == Driver::Storage) {
            if let StatusRead::Failed(error) = pipe.status {
                return Err(error);
            }
            if !pipe.active {
                return Err("bulk endpoint offline");
            }
        }
        Ok(())
    }

    pub fn poll_status(&mut self, host: &Host, data: &mut [u8; 13]) -> Result<bool> {
        self.check_storage(host)?;
        let pipe = self
            .pipes
            .iter_mut()
            .find(|p| p.driver == Driver::Storage && p.endpoint.dci & 1 == 1)
            .ok_or("bulk IN endpoint missing")?;
        match pipe.status {
            StatusRead::Idle => {
                // Only the pipe-owned page is ever visible to the controller.
                let trb = pipe.ring.push(pipe.buffer.address, 13, NORMAL | IOC | 4);
                pipe.status = StatusRead::Pending {
                    trb,
                    deadline: now() + 60.0,
                };
                host.kick(self.slot, pipe.endpoint.dci);
                Ok(false)
            }
            StatusRead::Pending { deadline, .. } if now() >= deadline => {
                // A late completion cannot authorize reuse of this DMA buffer.
                // It remains pinned until successful Disable Slot.
                pipe.active = false;
                pipe.status = StatusRead::Failed("USB status timeout");
                Err("USB status timeout")
            }
            StatusRead::Pending { .. } => Ok(false),
            StatusRead::Ready => {
                pipe.buffer.copy_out(data);
                pipe.status = StatusRead::Idle;
                Ok(true)
            }
            StatusRead::Failed(error) => Err(error),
        }
    }

    pub fn bulk(
        &mut self,
        host: &mut Host,
        out: Option<&[u8]>,
        input: Option<&mut [u8]>,
    ) -> Result<usize> {
        let len = out.map_or_else(
            || input.as_ref().map_or(0, |buf| buf.len()),
            |buf| buf.len(),
        );
        if len == 0 || len > BULK {
            return Err("bulk length");
        }
        self.check_storage(host)?;
        if self
            .pipes
            .iter()
            .any(|p| !matches!(p.status, StatusRead::Idle))
        {
            return Err("USB status outstanding");
        }
        let pipe = self
            .pipes
            .iter_mut()
            .find(|p| {
                p.active
                    && p.driver == Driver::Storage
                    && (p.endpoint.dci & 1 == 1) == input.is_some()
            })
            .ok_or("bulk endpoint offline")?;
        if let Some(data) = out {
            pipe.buffer.copy_in(data);
        }
        let ptr = pipe
            .ring
            .push(pipe.buffer.address, len as u32, NORMAL | IOC | 4);
        // A timeout leaves the DMA buffer owned by the controller. Keep
        // it allocated and offline until the slot can be disabled.
        pipe.active = false;
        let event = host.transfer(self.slot, pipe.endpoint.dci, ptr)?;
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
        if let Some(data) = input {
            pipe.buffer.copy_out(&mut data[..count]);
        }
        pipe.active = true;
        Ok(count)
    }
}
