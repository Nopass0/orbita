//! Polled xHCI 1.x host. Only the BSP owns the controller. PCI and DMA
//! addresses are identity mapped on x86-64 after ExitBootServices.
use super::{Result, now};
use alloc::{
    alloc::{alloc_zeroed, dealloc},
    collections::VecDeque,
    vec,
    vec::Vec,
};
use core::{
    alloc::Layout,
    ptr,
    sync::atomic::{Ordering, fence},
};
use orbita_hw::{
    PciAddress, PciBarKind, PciDevice, read_config_u32, write_config_u32,
    xhci::{
        Producer,
        dma32::{Lease, Pool, scratchpads},
    },
    xhci_layout::{self, XhciLayout},
};

const PAGE: usize = 4096;
const TRBS: usize = 256;

static DMA32: spin::Mutex<Option<Pool>> = spin::Mutex::new(None);

/// Reserve low pages only in boots with narrow controllers and a high
/// heap. The diagnostic feature forces that path even on wide hardware.
pub(crate) fn reserve_dma32(heap_end: usize) {
    use uefi::boot::{AllocateType, MemoryType, allocate_pages};
    let force_32 = cfg!(feature = "xhci-dma32");
    if heap_end <= 1usize << 32 && !force_32 {
        return;
    }
    let pages = crate::xhci_firmware::dma32_pages(force_32);
    if pages == 0 {
        return;
    }
    let mut count = pages;
    while count >= 128 {
        if let Ok(ptr) = allocate_pages(
            AllocateType::MaxAddress(u64::from(u32::MAX)),
            MemoryType::LOADER_DATA,
            count,
        ) {
            // LOADER_DATA remains excluded from frame allocation. No memory
            // is read or written until a lease has been granted to xHCI.
            let base = ptr.as_ptr() as u64;
            *DMA32.lock() = Pool::new(base, count);
            orbita_platform::log_line_fmt(format_args!(
                "usb: DMA32 pool pages={count} base=0x{base:x}"
            ));
            return;
        }
        count /= 2;
    }
    orbita_platform::log_line("usb: DMA32 pool unavailable, low heap required");
}

/// An allocation with a stable address until the slot has been disabled.
pub(super) struct Dma {
    pub address: u64,
    layout: Layout,
    lease: Option<Lease>,
}

impl Dma {
    pub fn new(bytes: usize, wide: bool) -> Result<Self> {
        let layout = Layout::from_size_align(bytes, if bytes == 65536 { 65536 } else { PAGE })
            .map_err(|_| "invalid DMA layout")?;
        if !wide {
            let lease = DMA32
                .lock()
                .as_mut()
                .and_then(|pool| pool.take(bytes, layout.align()));
            if let Some(lease) = lease {
                let address = lease.address();
                // SAFETY: the exclusive span is identity mapped, bounded
                // by the pool and not yet visible to the controller.
                unsafe { ptr::write_bytes(address as *mut u8, 0, bytes) };
                return Ok(Self {
                    address,
                    layout,
                    lease: Some(lease),
                });
            }
        }
        // SAFETY: the kernel heap is identity-mapped RAM. No stack-backed DMA.
        let address = unsafe { alloc_zeroed(layout) } as u64;
        if address == 0 {
            return Err("DMA allocation");
        }
        let area = Self {
            address,
            layout,
            lease: None,
        };
        if !wide && address + bytes as u64 > 1 << 32 {
            return Err("DMA above 4 GiB");
        }
        Ok(area)
    }
    pub fn read(&self, index: usize) -> u32 {
        assert!(index < self.layout.size() / 4);
        // SAFETY: a word in the aligned allocation above. DMA is coherent.
        unsafe { ptr::read_volatile((self.address as *const u32).add(index)) }
    }
    pub fn write(&self, index: usize, value: u32) {
        assert!(index < self.layout.size() / 4);
        // SAFETY: the CPU owns this descriptor until publishing its cycle bit.
        unsafe { ptr::write_volatile((self.address as *mut u32).add(index), value) };
    }
    pub fn put64(&self, index: usize, value: u64) {
        self.write(index, value as u32);
        self.write(index + 1, (value >> 32) as u32);
    }
    pub fn clear(&self) {
        // SAFETY: input contexts are reused only after command completion.
        unsafe { ptr::write_bytes(self.address as *mut u8, 0, self.layout.size()) };
    }
    #[cfg(any(feature = "live-usb", feature = "test-kit"))]
    pub fn copy_in(&self, data: &[u8]) {
        assert!(data.len() <= self.layout.size());
        // SAFETY: the staging page is owned by the driver, distinct from data.
        unsafe { ptr::copy_nonoverlapping(data.as_ptr(), self.address as *mut u8, data.len()) };
    }
    pub fn copy_out(&self, data: &mut [u8]) {
        assert!(data.len() <= self.layout.size());
        // SAFETY: only called after completion of the in-flight transfer.
        unsafe {
            ptr::copy_nonoverlapping(self.address as *const u8, data.as_mut_ptr(), data.len())
        };
    }
}

impl Drop for Dma {
    fn drop(&mut self) {
        if let Some(lease) = self.lease.take() {
            // Controller teardown paths intentionally leak a live allocation
            // on timeout. A dropped Dma can always be recycled.
            DMA32
                .lock()
                .as_mut()
                .expect("reserved USB DMA32 pool")
                .release(lease);
            return;
        }
        // SAFETY: resources stay owned until controller or endpoint quiescence.
        unsafe { dealloc(self.address as *mut u8, self.layout) };
    }
}

pub(super) struct Ring {
    pub dma: Dma,
    next: Producer,
}

impl Ring {
    pub fn new(wide: bool) -> Result<Self> {
        Ok(Self {
            dma: Dma::new(PAGE, wide)?,
            next: Producer::default(),
        })
    }
    pub fn push(&mut self, ptr: u64, status: u32, flags: u32) -> u64 {
        let (i, cycle, wrap) = self.next.reserve();
        let w = i * 4;
        if wrap {
            let link = (TRBS - 1) * 4;
            self.dma.put64(link, self.dma.address);
            self.dma.write(link + 2, 0);
            fence(Ordering::Release);
            self.dma.write(link + 3, (6 << 10) | 2 | cycle);
        }
        self.dma.put64(w, ptr);
        self.dma.write(w + 2, status);
        fence(Ordering::Release);
        self.dma.write(w + 3, flags | cycle);
        self.dma.address + i as u64 * 16
    }
}

#[derive(Clone, Copy)]
pub(super) struct Event {
    pub trb: u64,
    pub code: u8,
    pub slot: u8,
    pub ep: u8,
    pub kind: u8,
    pub remaining: usize,
}

impl Event {
    pub fn length(self, request: usize) -> Result<usize> {
        if !matches!(self.code, 1 | 13) {
            return Err("transfer error");
        }
        request
            .checked_sub(self.remaining)
            .ok_or("invalid completion size")
    }
}

#[derive(Clone, Copy)]
struct Registers {
    base: u64,
    size: usize,
}

impl Registers {
    fn discover(device: &PciDevice) -> Result<Self> {
        let pci = device.address;
        let bar = device.bars[0].ok_or("no BAR0")?;
        if pci.segment != 0
            || device.header_type & 0x7f != 0
            || bar.base < 0x1000
            || bar.kind == PciBarKind::IoPort
        {
            return Err("invalid BAR0");
        }
        // PCI sizing after firmware exit. Preserve the assigned address and
        // do not write 1 to any W1C status bit while disabling address decode.
        let cmd = read_config_u32(pci, 4) & 0xffff;
        let lo = read_config_u32(pci, 0x10);
        let hi = read_config_u32(pci, 0x14);
        let wide = bar.kind == PciBarKind::Mmio64;
        write_config_u32(pci, 4, cmd & !6);
        write_config_u32(pci, 0x10, u32::MAX);
        if wide {
            write_config_u32(pci, 0x14, u32::MAX);
        }
        let upper = if wide {
            read_config_u32(pci, 0x14)
        } else {
            u32::MAX
        };
        let mask = (u64::from(upper) << 32) | u64::from(read_config_u32(pci, 0x10) & !15);
        write_config_u32(pci, 0x10, lo);
        if wide {
            write_config_u32(pci, 0x14, hi);
        }
        write_config_u32(pci, 4, cmd);
        let size = mask.wrapping_neg();
        if !size.is_power_of_two()
            || size < PAGE as u64
            || bar.base % size != 0
            || bar.base.checked_add(size).is_none_or(|end| end > 1 << 47)
        {
            return Err("invalid register aperture");
        }
        write_config_u32(pci, 4, cmd | 2);
        Ok(Self {
            base: bar.base,
            size: size.min(0x20_0000) as usize,
        })
    }
    fn read(self, offset: usize) -> u32 {
        assert!(offset % 4 == 0 && offset <= self.size - 4);
        // SAFETY: checked xHCI MMIO offset in the assigned, mapped BAR.
        unsafe { ptr::read_volatile((self.base as usize + offset) as *const u32) }
    }
    fn write(self, offset: usize, value: u32) {
        assert!(offset % 4 == 0 && offset <= self.size - 4);
        // SAFETY: only the owner thread modifies these registers.
        unsafe { ptr::write_volatile((self.base as usize + offset) as *mut u32, value) };
    }
    fn write64(self, offset: usize, value: u64) {
        self.write(offset, value as u32);
        self.write(offset + 4, (value >> 32) as u32);
    }
    fn wait(self, offset: usize, mask: u32, value: u32, seconds: f64) -> bool {
        let end = now() + seconds;
        loop {
            if self.read(offset) & mask == value {
                return true;
            }
            if now() >= end {
                return false;
            }
            core::hint::spin_loop();
        }
    }
    fn handoff(self, hcc: u32, ports: &mut [Protocol]) -> Result<()> {
        let mut off = (hcc >> 16) as usize * 4;
        for _ in 0..128 {
            if off == 0 {
                return Ok(());
            }
            if off < 0x20 || off > self.size - 8 {
                return Err("xHCI extended capability");
            }
            let header = self.read(off);
            match header as u8 {
                1 => {
                    self.write(off, header | (1 << 24));
                    if !self.wait(off, 1 << 16, 0, 1.) {
                        return Err("BIOS ownership timeout");
                    }
                    // Disable legacy USB SMI sources and acknowledge pending events.
                    self.write(off + 4, (self.read(off + 4) & 0x1fe2_1fee) | 0xe011_0000);
                }
                2 if off <= self.size - 16 => {
                    let range = self.read(off + 8);
                    let first = (range & 255) as usize;
                    let count = ((range >> 8) & 255) as usize;
                    if first == 0 || first + count > ports.len() {
                        return Err("bad root port range");
                    }
                    ports[first..first + count].fill(Protocol {
                        superspeed: header >> 24 >= 3,
                        slot_type: self.read(off + 12) & 31,
                    });
                }
                _ => {}
            }
            let next = (header >> 8) & 255;
            if next == 0 {
                return Ok(());
            }
            off += next as usize * 4;
        }
        Err("excessive xHCI capabilities")
    }
}

#[derive(Clone, Copy, Default)]
struct Protocol {
    superspeed: bool,
    slot_type: u32,
}

pub(super) struct Host {
    pub pci: PciAddress,
    regs: Registers,
    layout: XhciLayout,
    ports: Vec<Protocol>,
    pub wide: bool,
    pub stride: usize,
    dcbaa: Dma,
    commands: Ring,
    events: Dma,
    _erst: Dma,
    _scratch: Vec<Dma>,
    index: usize,
    cycle: u32,
    pending: VecDeque<Event>,
    pub failed: bool,
}

impl Host {
    pub fn uses_dma32(&self) -> bool {
        self.dcbaa.lease.is_some()
    }

    pub fn start(device: &PciDevice) -> Result<Self> {
        let regs = Registers::discover(device)?;
        let mut prefix = [0u8; xhci_layout::XHCI_CAP_PREFIX_LEN];
        for (i, word) in prefix.chunks_mut(4).enumerate() {
            word.copy_from_slice(&regs.read(i * 4).to_le_bytes());
        }
        let layout = xhci_layout::decode(&prefix, regs.size).map_err(|_| "capability geometry")?;
        let hcc = regs.read(0x10);
        let mut ports = vec![Protocol::default(); layout.ports as usize + 1];
        regs.handoff(hcc, &mut ports)?;
        let op = layout.operational.start;
        let rt = layout.runtime.start + 0x20;
        if !regs.wait(op + 4, 1 << 11, 0, 1.) {
            return Err("controller not ready");
        }
        regs.write(op, 0);
        if !regs.wait(op + 4, 1, 1, 0.1) {
            return Err("halt timeout");
        }
        regs.write(op, 2);
        if !regs.wait(op, 2, 0, 1.) || !regs.wait(op + 4, 1 << 11, 0, 1.) {
            return Err("reset timeout");
        }
        if regs.read(op + 8) & 1 == 0 {
            return Err("4K pages unsupported");
        }
        let wide = hcc & 1 != 0 && !cfg!(feature = "xhci-dma32");
        let stride = if hcc & 4 != 0 { 16 } else { 8 }; // dwords
        let dcbaa = Dma::new(PAGE, wide)?;
        let mut scratch = Vec::new();
        let hcs2 = regs.read(8);
        let count = scratchpads(hcs2);
        if count != 0 {
            let list = Dma::new((count * 8).max(PAGE), wide)?;
            for n in 0..count {
                let page = Dma::new(PAGE, wide)?;
                list.put64(n * 2, page.address);
                scratch.push(page);
            }
            dcbaa.put64(0, list.address);
            scratch.push(list);
        }
        let commands = Ring::new(wide)?;
        let events = Dma::new(PAGE, wide)?;
        let erst = Dma::new(PAGE, wide)?;
        erst.put64(0, events.address);
        erst.write(2, TRBS as u32);
        fence(Ordering::Release);
        let cmd = read_config_u32(device.address, 4) & 0xffff;
        write_config_u32(device.address, 4, cmd | 6 | (1 << 10));
        regs.write(op + 0x38, u32::from(layout.slots.min(32)));
        regs.write64(op + 0x30, dcbaa.address);
        regs.write64(op + 0x18, commands.dma.address | 1);
        regs.write(rt, 1);
        regs.write(rt + 8, 1);
        regs.write64(rt + 0x18, events.address);
        regs.write64(rt + 0x10, erst.address);
        let host = Self {
            pci: device.address,
            regs,
            layout,
            ports,
            wide,
            stride,
            dcbaa,
            commands,
            events,
            _erst: erst,
            _scratch: scratch,
            index: 0,
            cycle: 1,
            pending: VecDeque::new(),
            failed: false,
        };
        regs.write(op, 1);
        if !regs.wait(op + 4, 1, 0, 0.1) {
            // Never return live DMA pages to the general allocator.
            core::mem::forget(host);
            return Err("start timeout");
        }
        Ok(host)
    }

    pub fn ports(&self) -> u8 {
        self.layout.ports
    }
    fn port_offset(&self, port: u8) -> usize {
        self.layout.operational.start + 0x400 + usize::from(port - 1) * 16
    }
    pub fn status(&self, port: u8) -> u32 {
        self.regs.read(self.port_offset(port))
    }
    pub fn acknowledge(&self, port: u8) {
        let r = self.port_offset(port);
        let status = self.regs.read(r);
        self.regs
            .write(r, status & ((7 << 25) | (3 << 14) | (127 << 17)) | (1 << 9));
    }
    pub fn reset(&self, port: u8) -> Result<u8> {
        let reg = self.port_offset(port);
        let status = self.status(port);
        let ss = self.ports[port as usize].superspeed || (status >> 10) & 15 >= 4;
        if !ss || status & 2 == 0 {
            self.regs
                .write(reg, 1 << 9 | if ss { 1 << 31 } else { 1 << 4 });
            if !self.regs.wait(reg, (1 << 4) | 3, 3, 0.4) {
                return Err("port reset timeout");
            }
        }
        let until = now() + 0.010;
        while now() < until {
            core::hint::spin_loop();
        }
        let speed = ((self.status(port) >> 10) & 15) as u8;
        self.acknowledge(port);
        if !(1..=5).contains(&speed) {
            return Err("unknown port speed");
        }
        Ok(speed)
    }

    fn event(&mut self) -> Option<Event> {
        let w = self.index * 4;
        let flags = self.events.read(w + 3);
        if flags & 1 != self.cycle {
            return None;
        }
        fence(Ordering::Acquire);
        let status = self.events.read(w + 2);
        let event = Event {
            trb: u64::from(self.events.read(w)) | (u64::from(self.events.read(w + 1)) << 32),
            code: (status >> 24) as u8,
            remaining: (status & 0xff_ffff) as usize,
            ep: ((flags >> 16) & 31) as u8,
            slot: (flags >> 24) as u8,
            kind: ((flags >> 10) & 63) as u8,
        };
        self.index += 1;
        if self.index == TRBS {
            self.index = 0;
            self.cycle ^= 1;
        }
        fence(Ordering::Release);
        self.regs.write64(
            self.layout.runtime.start + 0x38,
            self.events.address + self.index as u64 * 16 + 8,
        );
        Some(event)
    }

    fn await_event(
        &mut self,
        trb: u64,
        slot: u8,
        ep: u8,
        work: Option<&mut dyn FnMut()>,
    ) -> Result<Event> {
        let end = now() + if ep == 1 { 0.8 } else { 2. };
        // The doorbell has been rung. Count bounded CPU work against the
        // original timeout and always consume the transfer's own event.
        if let Some(work) = work {
            work();
        }
        let mut spins = 0u32;
        loop {
            if let Some(e) = self.event() {
                match e.kind {
                    33 if slot == 0 && e.trb == trb => return Ok(e),
                    32 if slot != 0 && e.slot == slot && e.ep == ep => {
                        if e.trb == trb || !matches!(e.code, 1 | 13) {
                            return Ok(e);
                        }
                    }
                    32 => self.pending.push_back(e),
                    37 => {
                        self.failed = true;
                        return Err("host controller event");
                    }
                    _ => {}
                }
            }
            spins = spins.wrapping_add(1);
            if spins & 255 == 0 && now() >= end {
                // Only a command-ring timeout invalidates the whole
                // controller. A timed-out endpoint retires its own DMA.
                if slot == 0 {
                    self.failed = true;
                }
                return Err("xHCI completion timeout");
            }
            core::hint::spin_loop();
        }
    }

    pub fn kick(&self, slot: u8, ep: u8) {
        fence(Ordering::Release);
        self.regs.write(
            self.layout.doorbells.start + slot as usize * 4,
            u32::from(ep),
        );
    }
    pub fn transfer(&mut self, slot: u8, ep: u8, trb: u64) -> Result<Event> {
        self.transfer_with_work(slot, ep, trb, None)
    }

    /// Ring the endpoint doorbell and await its matching event. Optional
    /// work runs once before polling and must not access the USB stack.
    pub fn transfer_with_work(
        &mut self,
        slot: u8,
        ep: u8,
        trb: u64,
        work: Option<&mut dyn FnMut()>,
    ) -> Result<Event> {
        if self.failed {
            return Err("host offline");
        }
        self.kick(slot, ep);
        self.await_event(trb, slot, ep, work)
    }
    fn command(&mut self, pointer: u64, flags: u32) -> Result<u8> {
        if self.failed {
            return Err("host offline");
        }
        let trb = self.commands.push(pointer, 0, flags);
        self.kick(0, 0);
        let e = self.await_event(trb, 0, 0, None)?;
        if e.code != 1 {
            orbita_std::println!(
                "usb: command {} failed completion={}",
                (flags >> 10) & 63,
                e.code
            );
            return Err("command rejected");
        }
        Ok(e.slot)
    }
    /// xHCI 4.6.8–9. Only an EP0 STALL completion permits this path.
    /// Reset to Stopped, skip the failed TD (including its status TRB)
    /// and preserve the producer cycle across the Link TRB. No new work
    /// may be submitted if either command fails or times out.
    pub fn recover_control(&mut self, slot: u8, ring: &Ring) -> Result<()> {
        if self.failed || slot == 0 || slot > self.layout.slots.min(32) {
            return Err("invalid control recovery");
        }
        let target = u32::from(slot) << 24 | 1 << 16;
        if self.command(0, target | 14 << 10)? != slot {
            return Err("control reset slot mismatch");
        }
        let (offset, cycle) = ring.next.dequeue();
        let dequeue = (ring.dma.address + offset as u64) | u64::from(cycle);
        if self.command(dequeue, target | 16 << 10)? != slot {
            return Err("control dequeue slot mismatch");
        }
        Ok(())
    }
    pub fn enable(&mut self, port: u8, output: &Dma) -> Result<u8> {
        let slot = self.command(0, 9 << 10 | (self.ports[port as usize].slot_type << 16))?;
        if slot == 0 || slot > self.layout.slots.min(32) {
            return Err("invalid slot");
        }
        self.dcbaa.put64(usize::from(slot) * 2, output.address);
        Ok(slot)
    }
    pub fn disable(&mut self, slot: u8) -> Result<()> {
        self.command(0, (10 << 10) | (u32::from(slot) << 24))?;
        self.dcbaa.put64(usize::from(slot) * 2, 0);
        self.pending.retain(|e| e.slot != slot);
        Ok(())
    }
    pub fn configure(&mut self, slot: u8, kind: u32, input: &Dma) -> Result<()> {
        self.command(input.address, kind << 10 | (u32::from(slot) << 24))
            .map(|_| ())
    }
    /// Check a single storage completion without blocking or consuming HID.
    /// USB polling will deliver unrelated transfers in their original order.
    #[cfg(feature = "live-usb")]
    pub fn poll_transfer(&mut self, slot: u8, ep: u8, trb: u64) -> Result<Option<Event>> {
        let matches = |event: &Event| event.slot == slot && event.ep == ep && event.trb == trb;
        if let Some(at) = self.pending.iter().position(matches) {
            return Ok(self.pending.remove(at));
        }
        for _ in 0..16 {
            let Some(e) = self.event() else { break };
            match e.kind {
                32 if matches(&e) => return Ok(Some(e)),
                32 => self.pending.push_back(e),
                37 => {
                    self.failed = true;
                    return Err("host controller event");
                }
                _ => {}
            }
        }
        Ok(None)
    }

    pub fn next(&mut self) -> Option<Event> {
        if let Some(e) = self.pending.pop_front() {
            return Some(e);
        }
        for _ in 0..TRBS {
            let e = self.event()?;
            if e.kind == 32 {
                return Some(e);
            }
            if e.kind == 37 {
                self.failed = true;
                return None;
            }
        }
        None
    }
}
