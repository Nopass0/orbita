//! Polled xHCI USB serial transmission for a dedicated QEMU development
//! controller. Only a single USB 2 root port and a supported FTDI adapter
//! are accepted. The caller explicitly enables each diagnostic session.
//! There are no receive commands or general-purpose memory access requests.
//!
//! Reference: xHCI revision 1.2, sections 4.2, 4.3, 4.6, 5.4–5.6 and 6.
mod descriptors;
mod rings;
use crate::{
    PciAddress, PciDevice, read_config_u32,
    usb_config::{ConfigurationHeader, configuration_header},
    usb_control::{DataStage, SetupPacket},
    write_config_u32,
    xhci_observation::Observation,
};
use alloc::boxed::Box;
use core::{
    ptr,
    sync::atomic::{Ordering, fence},
};
use descriptors::Endpoint;
use rings::{Dma, Event, IOC, Ring, kind};

const HALT: u32 = 1;
const RESET: u32 = 2;
const NOT_READY: u32 = 1 << 11;
const CONNECT: u32 = 1;
const ENABLED: u32 = 1 << 1;
const PORT_RESET: u32 = 1 << 4;
const POWER: u32 = 1 << 9;
const PORT_CHANGE: u32 = 1 << 17;
const MAX_DESCRIPTOR: usize = 512;
const SLOT: u32 = 1 << 24;

/// Public link state suitable for display by the system settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    /// No telemetry is being transmitted.
    Off,
    /// Reset or endpoint enumeration is in flight.
    Starting,
    /// The output endpoint has been configured.
    Ready,
    /// No supported serial adapter is attached.
    Unplugged,
    /// Startup or transfer failed. A new explicit enable retries.
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Off,
    Halt,
    Reset,
    Start,
    Port,
    Slot,
    Address,
    Device,
    Packet,
    Header,
    Config(ConfigurationHeader),
    Endpoint,
    Configure,
    Ready,
    Output,
    Failed(Link),
}

struct Regs {
    base: usize,
    aperture: usize,
    op: usize,
    irq: usize,
    doorbell: usize,
}
impl Regs {
    fn location(&self, offset: usize) -> *mut u32 {
        assert!(offset & 3 == 0 && offset <= self.aperture - 4);
        (self.base + offset) as *mut u32
    }
    fn get(&self, offset: usize) -> u32 {
        // SAFETY: exclusive validated MMIO aperture for the life of the driver.
        unsafe { ptr::read_volatile(self.location(offset)) }
    }
    fn put(&self, offset: usize, value: u32) {
        unsafe { ptr::write_volatile(self.location(offset), value) }
    }
    fn address(&self, offset: usize, address: u64) {
        self.put(offset, address as u32);
        self.put(offset + 4, (address >> 32) as u32);
    }
    fn port(&self) -> u32 {
        self.get(self.op + 0x400)
    }
    fn ring(&self, slot: usize, value: u32) {
        fence(Ordering::SeqCst);
        self.put(self.doorbell + 4 * slot, value);
    }
}

#[derive(Clone, Copy, Debug)]
struct Token {
    addr: u64,
    ep: u8,
}

impl Token {
    fn accepts(self, e: Event) -> bool {
        e.token == self.addr
            && e.code == 1
            && e.slot == 1
            && if self.ep == 0 {
                e.ty == 33
            } else {
                e.ty == 32 && e.ep == self.ep && e.length == 0
            }
    }
}

/// Single-client asynchronous controller. Only an explicit start allows
/// writes to the PCI command or host controller registers.
pub struct SerialPort {
    pci: PciAddress,
    regs: Regs,
    stride: usize,
    dma: Option<Box<Dma>>,
    command: Ring,
    control: Ring,
    bulk: Ring,
    events: Ring,
    pending: Option<Token>,
    phase: Phase,
    since: u64,
    endpoint: Option<Endpoint>,
    header: Option<ConfigurationHeader>,
    sent: u64,
    last_error: Option<&'static str>,
    active: bool,
}

impl SerialPort {
    /// Accept only a dedicated QEMU controller reported by firmware and
    /// independently matched against the live, post-firmware inventory.
    ///
    /// # Safety
    ///
    /// After ExitBootServices the caller grants exclusive use of this
    /// device, its assigned identity-mapped BAR and coherent identity-mapped
    /// heap. No other driver, firmware or CPU may program the controller.
    pub unsafe fn bind(
        device: &PciDevice,
        observation: &Observation,
    ) -> Result<Self, &'static str> {
        let layout = observation.layout();
        let (base, len) = observation.aperture();
        if !observation.matches_inventory(device)
            || layout.ports != 1
            || len != 0x4000
            || base < 4096
            || base.checked_add(len as u64).is_none()
            || read_config_u32(device.address, 4) & 2 == 0
        {
            return Err("dedicated xHCI controller required");
        }
        let regs = Regs {
            base: base as usize,
            aperture: len,
            op: layout.operational.start,
            irq: layout.runtime.start + 0x20,
            doorbell: layout.doorbells.start,
        };
        let mut prefix = [0u8; crate::xhci_layout::XHCI_CAP_PREFIX_LEN];
        for (i, part) in prefix.chunks_exact_mut(4).enumerate() {
            part.copy_from_slice(&regs.get(4 * i).to_le_bytes());
        }
        if crate::xhci_layout::decode(&prefix, len).as_ref() != Ok(layout)
            || regs.get(8) >> 21 != 0
            || regs.get(regs.op + 8) & 1 == 0
        {
            return Err("xHCI capability or page size");
        }
        let stride = if regs.get(0x10) & 4 != 0 { 16 } else { 8 };
        Ok(Self {
            pci: device.address,
            regs,
            stride,
            dma: None,
            command: Ring::default(),
            control: Ring::default(),
            bulk: Ring::default(),
            events: Ring::default(),
            pending: None,
            phase: Phase::Off,
            since: 0,
            endpoint: None,
            header: None,
            sent: 0,
            last_error: None,
            active: false,
        })
    }

    /// Current state without performing any I/O.
    pub fn link(&self) -> Link {
        match self.phase {
            Phase::Off => Link::Off,
            Phase::Failed(state) => state,
            Phase::Ready | Phase::Output => Link::Ready,
            _ => Link::Starting,
        }
    }

    /// Last failure description, intended for the local driver log.
    pub fn error(&self) -> Option<&'static str> {
        self.last_error
    }

    /// Number of reports for which the controller returned successful completion.
    pub fn sent(&self) -> u64 {
        self.sent
    }

    /// Whether a new report can be accepted without waiting for a previous one.
    pub fn writable(&self) -> bool {
        self.phase == Phase::Ready
    }

    fn fail(&mut self, why: &'static str, state: Link) {
        self.stop();
        self.last_error = Some(why);
        self.phase = Phase::Failed(state);
    }

    /// Begin asynchronous acquisition of the port. No spin or reset waits
    /// run in the frame loop. A second start never interrupts an active TD.
    pub fn start(&mut self, ms: u64) {
        if self.phase != Phase::Off {
            return;
        }
        let dma = self.dma.get_or_insert_with(Dma::new);
        if self.regs.get(0x10) & 1 == 0 && dma.data.address() + 4095 > u32::MAX as u64 {
            self.fail("controller requires low DMA memory", Link::Failed);
            return;
        }
        let cmd = read_config_u32(self.pci, 4) & 0xffff;
        if cmd & 2 == 0 {
            self.fail("xHCI BAR disabled", Link::Failed);
            return;
        }
        write_config_u32(self.pci, 4, cmd | 4);
        self.regs.put(self.regs.op, 0);
        self.active = true;
        self.since = ms;
        self.phase = Phase::Halt;
        self.last_error = None;
        self.pending = None;
        self.sent = 0;
    }

    /// Stop scheduling immediately. DMA-owned pages stay pinned until
    /// hardware acknowledges halt, including across a quick disable/enable.
    pub fn stop(&mut self) {
        if self.active {
            self.regs.put(self.regs.op, 0);
        }
        self.phase = Phase::Off;
        self.pending = None;
    }

    fn setup_rings(&mut self) {
        self.command = Ring::default();
        self.control = Ring::default();
        self.bulk = Ring::default();
        self.events = Ring::default();
        self.endpoint = None;
        self.header = None;
        let d = self.dma.as_ref().unwrap();
        d.reset();
        let r = &self.regs;
        fence(Ordering::SeqCst);
        r.put(r.op + 0x38, 1);
        r.address(r.op + 0x30, d.dcbaa.address());
        r.address(r.op + 0x18, d.command.address() | 1);
        r.put(r.irq, 0);
        r.put(r.irq + 8, 1);
        r.address(r.irq + 24, d.events.address());
        r.address(r.irq + 16, d.erst.address());
        r.put(r.op, 1);
    }

    fn command(&mut self, addr: u64, flags: u32) {
        let dma = self.dma.as_ref().unwrap();
        let addr = self.command.enqueue(&dma.command, addr, 0, flags);
        self.pending = Some(Token { addr, ep: 0 });
        self.regs.ring(0, 0);
    }

    fn control(&mut self, request: SetupPacket) {
        let d = self.dma.as_ref().unwrap();
        let p = &d.control;
        let incoming = matches!(request.data_stage(), DataStage::In(_));
        let transfer = if incoming { 3 << 16 } else { 0 };
        self.control.enqueue(
            p,
            u64::from_le_bytes(request.to_bytes()),
            8,
            kind(2) | (1 << 6) | transfer,
        );
        if let DataStage::In(len) = request.data_stage() {
            d.data.clear();
            self.control
                .enqueue(p, d.data.address(), u32::from(len), kind(3) | (1 << 16));
        }
        let addr =
            self.control
                .enqueue(p, 0, 0, kind(4) | IOC | if incoming { 0 } else { 1 << 16 });
        self.pending = Some(Token { addr, ep: 1 });
        self.regs.ring(1, 1);
    }

    fn event(&mut self) -> Result<bool, &'static str> {
        let Some(pending) = self.pending else {
            return Ok(true);
        };
        let page = &self.dma.as_ref().unwrap().events;
        for _ in 0..8 {
            let Some(event) = self.events.next(page) else {
                return Ok(false);
            };
            fence(Ordering::SeqCst);
            self.regs
                .address(self.regs.irq + 24, self.events.head(page) | 8);
            if event.ty == 34 {
                continue;
            }
            if !pending.accepts(event) {
                return Err(match event.code {
                    6 => "USB endpoint stalled",
                    13 => "USB short packet",
                    17 => "xHCI parameter error",
                    19 => "xHCI context error",
                    _ => "unexpected USB completion",
                });
            }
            self.pending = None;
            return Ok(true);
        }
        Ok(false)
    }

    fn address(&mut self) {
        let d = self.dma.as_ref().unwrap();
        let stride = self.stride;
        // A dedicated USB 2 full-speed root port. Slot 1, USB default
        // control endpoint, DCS=1. Start with the legal 8-byte packet size.
        d.input.put(1, 3);
        d.input.put(stride, (1 << 27) | (1 << 20));
        d.input.put(stride + 1, 1 << 16);
        let ep = 2 * stride;
        d.input.put(ep + 1, (8 << 16) | (4 << 3) | (3 << 1));
        d.input.address_at(ep + 2, d.control.address() | 1);
        d.input.put(ep + 4, 8);
        self.command(d.input.address(), SLOT | kind(11));
    }

    fn evaluate_packet(&mut self, max: u8) {
        let d = self.dma.as_ref().unwrap();
        d.input.clear();
        d.input.put(1, 2);
        d.input.put(self.stride * 2 + 1, (max as u32) << 16);
        self.command(d.input.address(), SLOT | kind(13));
    }

    fn endpoint(&mut self, bulk: Endpoint) {
        let d = self.dma.as_ref().unwrap();
        self.endpoint = Some(bulk);
        d.input.clear();
        d.input.put(1, 1 | (1 << bulk.dci));
        let stride = self.stride;
        d.input.put(
            stride,
            (d.out.get(0) & 0x07ff_ffff) | ((bulk.dci as u32) << 27),
        );
        d.input.put(stride + 1, d.out.get(1));
        d.input.put(stride + 2, d.out.get(2));
        let ctx = (bulk.dci as usize + 1) * stride;
        d.input
            .put(ctx + 1, ((bulk.packet as u32) << 16) | (2 << 3) | (3 << 1));
        d.input.address_at(ctx + 2, d.bulk.address() | 1);
        d.input.put(ctx + 4, 32);
        self.command(d.input.address(), SLOT | kind(12));
    }

    /// Submit a bounded byte string. There is never a queue of samples from
    /// an earlier session to drain when the user turns the switch off.
    pub fn try_send(&mut self, bytes: &[u8], ms: u64) -> bool {
        if self.phase != Phase::Ready || bytes.is_empty() || bytes.len() > 128 {
            return false;
        }
        let Some(ep) = self.endpoint else {
            return false;
        };
        let d = self.dma.as_ref().unwrap();
        d.data.write(bytes);
        let addr = self
            .bulk
            .enqueue(&d.bulk, d.data.address(), bytes.len() as u32, kind(1) | IOC);
        self.pending = Some(Token { addr, ep: ep.dci });
        self.regs.ring(1, ep.dci as u32);
        self.phase = Phase::Output;
        self.since = ms;
        true
    }

    fn step(&mut self) -> Result<Phase, &'static str> {
        let r = &self.regs;
        let status = r.get(r.op + 4);
        let port = r.port();
        if !matches!(
            self.phase,
            Phase::Halt | Phase::Reset | Phase::Start | Phase::Port
        ) {
            if port & (PORT_CHANGE | CONNECT | ENABLED) != CONNECT | ENABLED {
                return Err("USB unplugged");
            }
            if status & (HALT | (1 << 2) | (1 << 12)) != 0 {
                return Err("xHCI stopped");
            }
        }
        if !self.event()? {
            return Ok(self.phase);
        }
        let r = &self.regs;
        Ok(match self.phase {
            Phase::Halt if status & HALT != 0 && status & NOT_READY == 0 => {
                r.put(r.op, RESET);
                Phase::Reset
            }
            Phase::Reset if r.get(r.op) & RESET == 0 && status & NOT_READY == 0 => {
                self.setup_rings();
                Phase::Start
            }
            Phase::Start if status & HALT == 0 => {
                if port & CONNECT == 0 {
                    return Err("USB unplugged");
                }
                r.put(r.op + 0x400, POWER | PORT_RESET | PORT_CHANGE);
                Phase::Port
            }
            Phase::Port if port & PORT_RESET == 0 && port & ENABLED != 0 => {
                if port & CONNECT == 0 {
                    return Err("USB unplugged");
                }
                if (port >> 10) & 15 != 1 {
                    return Err("USB full speed required");
                }
                r.put(r.op + 0x400, POWER | (0x7f << 17));
                self.command(0, kind(9));
                Phase::Slot
            }
            Phase::Slot => {
                self.address();
                Phase::Address
            }
            Phase::Address => {
                self.control(SetupPacket::read_device());
                Phase::Device
            }
            Phase::Device => {
                let mut data = [0; 18];
                self.dma.as_ref().unwrap().data.read(&mut data);
                let size = descriptors::device(&data).ok_or("USB serial adapter not recognized")?;
                if size != 8 {
                    self.evaluate_packet(size);
                    Phase::Packet
                } else {
                    self.control(SetupPacket::read_configuration_header(0));
                    Phase::Header
                }
            }
            Phase::Packet => {
                self.control(SetupPacket::read_configuration_header(0));
                Phase::Header
            }
            Phase::Header => {
                let mut data = [0; 9];
                self.dma.as_ref().unwrap().data.read(&mut data);
                let header = configuration_header(&data).map_err(|_| "USB configuration header")?;
                if header.total_length() as usize > MAX_DESCRIPTOR {
                    return Err("USB descriptor exceeds limit");
                }
                self.control(SetupPacket::read_configuration(0, header));
                Phase::Config(header)
            }
            Phase::Config(header) => {
                let mut data = [0; MAX_DESCRIPTOR];
                let part = &mut data[..header.total_length() as usize];
                self.dma.as_ref().unwrap().data.read(part);
                if configuration_header(part) != Ok(header) {
                    return Err("USB configuration changed");
                }
                let bulk = descriptors::ftdi(part).ok_or("USB serial endpoint not recognized")?;
                self.header = Some(header);
                self.endpoint(bulk);
                Phase::Endpoint
            }
            Phase::Endpoint => {
                self.control(SetupPacket::set_configuration(
                    self.header.unwrap().configuration_value(),
                ));
                Phase::Configure
            }
            Phase::Configure => Phase::Ready,
            Phase::Output => {
                self.sent = self.sent.saturating_add(1);
                Phase::Ready
            }
            phase => phase,
        })
    }

    /// Poll at most eight controller transitions. Waits for reset, completion
    /// and adapter configuration are always split across scheduler ticks.
    pub fn poll(&mut self, ms: u64) -> Link {
        for _ in 0..8 {
            if matches!(self.phase, Phase::Off | Phase::Failed(_)) {
                break;
            }
            match self.step() {
                Ok(next) if next != self.phase => {
                    self.since = ms;
                    self.phase = next;
                }
                Ok(Phase::Ready) => break,
                Ok(_) if ms.saturating_sub(self.since) > 4000 => {
                    self.fail("xHCI timeout", Link::Failed);
                    break;
                }
                Ok(_) => break,
                Err(why) => {
                    let state = if why == "USB unplugged" {
                        Link::Unplugged
                    } else {
                        Link::Failed
                    };
                    self.fail(why, state);
                    break;
                }
            }
        }
        self.link()
    }
}

impl Drop for SerialPort {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        self.stop();
        if self.regs.get(self.regs.op + 4) & HALT == 0 {
            // Never free memory that the hardware could still address.
            if let Some(pages) = self.dma.take() {
                let _ = Box::leak(pages);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn acknowledgements_match_one_slot_endpoint_type_and_token() {
        let pending = Token {
            addr: 0x1234_5000,
            ep: 4,
        };
        let good = Event {
            slot: 1,
            ep: 4,
            code: 1,
            ty: 32,
            length: 0,
            token: pending.addr,
        };
        assert!(pending.accepts(good));
        for bad in [
            Event { ep: 1, ..good },
            Event { ty: 33, ..good },
            Event { token: 0, ..good },
            Event { slot: 2, ..good },
            Event { length: 12, ..good },
            Event { code: 13, ..good },
        ] {
            assert!(!pending.accepts(bad));
        }
        let command = Token { ep: 0, ..pending };
        assert!(command.accepts(Event {
            ty: 33,
            ep: 0,
            ..good
        }));
    }
    fn mock(mem: &mut [u32; 4096]) -> SerialPort {
        SerialPort {
            pci: PciAddress {
                bus: 0,
                device: 1,
                segment: 0,
                function: 0,
            },
            regs: Regs {
                base: mem.as_mut_ptr() as usize,
                aperture: 16384,
                op: 0x40,
                irq: 0x1020,
                doorbell: 0x2000,
            },
            stride: 8,
            dma: Some(Dma::new()),
            command: Ring::default(),
            control: Ring::default(),
            bulk: Ring::default(),
            events: Ring::default(),
            pending: None,
            phase: Phase::Halt,
            since: 0,
            endpoint: None,
            header: None,
            sent: 0,
            last_error: None,
            active: false,
        }
    }
    #[test]
    fn delayed_completion_uses_one_report_buffer_and_no_unplugged_output() {
        let mut mem = [0u32; 4096];
        let mut port = mock(&mut mem);
        port.phase = Phase::Ready;
        port.endpoint = Some(Endpoint { dci: 4, packet: 64 });
        port.regs.put(0x440, CONNECT | ENABLED);
        assert!(!port.try_send(&[1; 129], 0));
        assert!(port.try_send(b"ORB 60\n", 0));
        assert!(!port.try_send(b"ORB 55\n", 20));
        assert_eq!(port.poll(100), Link::Ready);
        assert!(!port.writable());
        let event = &port.dma.as_ref().unwrap().events;
        event.address_at(0, port.pending.unwrap().addr);
        event.put(2, 1 << 24);
        event.put(3, SLOT | (4 << 16) | kind(32) | 1);
        assert_eq!(port.poll(140), Link::Ready);
        assert!(port.writable());
        assert_eq!(port.sent(), 1);
        port.regs.put(0x440, PORT_CHANGE | CONNECT | ENABLED);
        assert_eq!(port.poll(200), Link::Unplugged);
        assert!(!port.try_send(b"ORB 59\n", 205));
        port.stop();
        assert_eq!(port.poll(300), Link::Off);
    }
    #[test]
    fn run_reset_and_context_setup_are_incremental_and_time_out() {
        let mut mem = [0u32; 4096];
        let mut port = mock(&mut mem);
        port.regs.put(0x44, HALT);
        assert_eq!(port.poll(7), Link::Starting);
        assert_eq!(port.phase, Phase::Reset);
        port.regs.put(0x40, 0);
        port.poll(9);
        assert_eq!(port.phase, Phase::Start);
        port.regs.put(0x44, 0);
        port.regs.put(0x440, POWER | CONNECT);
        port.poll(10);
        assert_eq!(port.phase, Phase::Port);
        port.regs.put(0x440, POWER | CONNECT | ENABLED | 1 << 10);
        port.phase = port.step().unwrap();
        // Model the W1C register outside the fake MMIO array.
        port.regs.put(0x440, POWER | CONNECT | ENABLED | 1 << 10);
        assert_eq!(port.phase, Phase::Slot);
        assert_eq!(port.poll(80), Link::Starting);
        assert_eq!(port.dma.as_ref().unwrap().command.get(3), kind(9) | 1);
        assert_eq!(port.poll(5000), Link::Failed);
        assert_eq!(port.error(), Some("xHCI timeout"));
    }
}
