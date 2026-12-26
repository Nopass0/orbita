//! QEMU virt's AArch64 boot contract. No heap, no unchecked tree offsets.
//! Only direct children of the root have untranslated physical addresses.
//! Reject other boards before using these addresses for allocation or DMA.

use core::ops::Range;

// Separate, read-only physical board assessment. The virtual board
// contract below intentionally remains exclusive to QEMU virt.
#[path = "board/sdm845.rs"]
pub mod sdm845;

/// Base of RAM on the reference machine.
pub const RAM: usize = 0x4000_0000;
/// The early identity map covers at most the first GiB of RAM.
pub const END: usize = RAM + (1 << 30);
/// Maximum DTB size allowed by the AArch64 Image protocol.
pub const MAX_TREE: usize = 2 << 20;
/// Lower bound on the firmware's device description.
pub const HEADER: usize = 40;
/// GICv2 distributor and CPU interface.
pub const GICD: usize = 0x0800_0000;
/// GICv2 CPU interface.
pub const GICC: usize = 0x0801_0000;
/// PL011 UART.
pub const UART: usize = 0x0900_0000;
/// PL031 real-time clock.
pub const RTC: usize = 0x0901_0000;
/// First VirtIO MMIO slot.
pub const MMIO: usize = 0x0a00_0000;
/// Size of each slot, config space included.
pub const SLOT: usize = 0x200;

/// Capabilities declared by a supported virtual board.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Board {
    /// Contiguous physical memory size.
    pub ram: usize,
    /// Bit set for each slot declared by the device tree.
    pub slots: u32,
    /// A PL031 with a matching register window is present.
    pub clock: bool,
    /// A GICv2 interrupt controller is present for timer wakeup.
    pub timer: bool,
    /// Secondary Cortex-A72 targets suitable for PSCI CPU_ON over HVC.
    /// Bit zero is never set. Unsupported topologies remain single-core.
    pub secondaries: u8,
}

fn word(data: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_be_bytes(data.get(at..)?.get(..4)?.try_into().ok()?) as usize)
}

fn take<'a>(stream: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let bytes = stream.get(..n)?;
    *stream = stream.get(n.checked_add(3)? & !3..)?;
    Some(bytes)
}

fn nul(text: &[u8]) -> Option<&[u8]> {
    text.get(..text.iter().position(|&b| b == 0)?)
}

/// Validate the size before constructing a slice for the whole tree.
pub fn tree_size(header: &[u8]) -> Option<usize> {
    let size = word(header, 4)?;
    (header.len() >= HEADER
        && word(header, 0)? == 0xd00d_feed
        && word(header, 20)? == 17
        && word(header, 24)? <= 17
        && (HEADER..=MAX_TREE).contains(&size))
    .then_some(size)
}

#[derive(Default)]
struct Device<'a> {
    kind: &'a [u8],
    reg: &'a [u8],
    memory: bool,
    psci: bool,
    hvc: bool,
    cpu_on: bool,
    cpus: bool,
    cells: u8,
    disabled: bool,
}

#[derive(Default)]
struct Cpu {
    possible: bool,
    class: bool,
    a72: bool,
    psci: bool,
    index: Option<u8>,
}

impl Cpu {
    fn property(&mut self, key: &[u8], data: &[u8]) {
        match key {
            b"device_type" => self.class = data == b"cpu\0",
            b"compatible" => self.a72 = data == b"arm,cortex-a72\0",
            b"enable-method" => self.psci = data == b"psci\0",
            b"status" => self.possible &= matches!(data, b"okay\0" | b"ok\0"),
            b"reg" => {
                self.index = match data {
                    [0, 0, 0, id @ 0..=3] => Some(*id),
                    _ => None,
                }
            }
            _ => {}
        }
    }
}

impl Board {
    /// Parse only the strictly supported virt topology. Do not turn
    /// unrecognized firmware data into a new MMIO mapping.
    pub fn parse(data: &[u8]) -> Option<Self> {
        let data = data.get(..tree_size(data)?)?;
        let start = word(data, 8)?;
        let names = word(data, 12)?;
        let reservations = word(data, 16)?;
        if reservations < HEADER
            || reservations & 7 != 0
            || start & 3 != 0
            || data.get(reservations..reservations.checked_add(16)?)? != [0; 16]
            || start < reservations + 16
            || names < start.checked_add(word(data, 36)?)?
        {
            return None;
        }
        let strings = data.get(names..)?.get(..word(data, 32)?)?;
        let mut stream = data.get(start..)?.get(..word(data, 36)?)?;
        let mut depth = 0usize;
        let mut board = Self::default();
        let mut dev = Device::default();
        let mut psci = false;
        let mut cpu = Cpu::default();
        let mut cores = 0u8;
        let mut root = false;
        let mut uart = false;
        let mut cells = 0u8;
        let mut seen = false;
        loop {
            match word(take(&mut stream, 4)?, 0)? {
                1 => {
                    let name = nul(stream)?;
                    take(&mut stream, name.len() + 1)?;
                    if depth >= 48 || depth == 0 && (seen || !name.is_empty()) {
                        return None;
                    }
                    if depth == 1 {
                        if name.split(|&b| b == b'@').next() == Some(&b"reserved-memory"[..]) {
                            return None;
                        }
                        dev = Device::default();
                        dev.psci = name == b"psci";
                        dev.cpus = name == b"cpus";
                    } else if depth == 2 && dev.cpus {
                        cpu = Cpu {
                            possible: name.starts_with(b"cpu@"),
                            ..Default::default()
                        };
                    }
                    seen = true;
                    depth += 1;
                }
                2 => {
                    depth = depth.checked_sub(1)?;
                    if depth == 2
                        && dev.cpus
                        && !dev.disabled
                        && dev.cells == 3
                        && cpu.possible
                        && cpu.a72
                        && cpu.class
                        && cpu.psci
                        && let Some(id) = cpu.index
                    {
                        if cores & (1 << id) != 0 {
                            return None;
                        }
                        cores |= 1 << id;
                    }
                    if depth == 1 && !dev.disabled {
                        let has =
                            |label: &[u8]| dev.kind.split(|&b| b == 0).any(|name| name == label);
                        if dev.psci && has(b"arm,psci-0.2") && dev.hvc && dev.cpu_on {
                            psci = true;
                        }
                        if has(b"arm,cortex-a15-gic") {
                            board.timer = dev.reg.len() == 32
                                && [GICD, GICC].into_iter().enumerate().all(|(n, expected)| {
                                    let base = n * 16;
                                    word(dev.reg, base) == Some(0)
                                        && word(dev.reg, base + 4) == Some(expected)
                                        && word(dev.reg, base + 8) == Some(0)
                                        && word(dev.reg, base + 12) == Some(0x1_0000)
                                });
                            continue;
                        }
                        if !dev.memory
                            && !has(b"arm,pl011")
                            && !has(b"arm,pl031")
                            && !has(b"virtio,mmio")
                        {
                            continue;
                        }
                        if dev.reg.len() != 16 || word(dev.reg, 0)? != 0 || word(dev.reg, 8)? != 0 {
                            return None;
                        }
                        let address = word(dev.reg, 4)?;
                        let bytes = word(dev.reg, 12)?;
                        if dev.memory {
                            if board.ram != 0
                                || address != RAM
                                || !(384 << 20..=END - RAM).contains(&bytes)
                            {
                                return None;
                            }
                            board.ram = bytes;
                        } else if has(b"virtio,mmio") {
                            let offset = address.checked_sub(MMIO)?;
                            if offset % SLOT != 0 || offset >= SLOT * 32 || bytes != SLOT {
                                return None;
                            }
                            let bit = 1 << (offset / SLOT);
                            if board.slots & bit != 0 {
                                return None;
                            }
                            board.slots |= bit;
                        } else if has(b"arm,pl011") && address == UART && bytes >= 0x20 {
                            uart = true;
                        } else if has(b"arm,pl031") && address == RTC && bytes >= 4 {
                            board.clock = true;
                        }
                    }
                }
                3 if depth > 0 => {
                    let len = word(take(&mut stream, 4)?, 0)?;
                    let name = nul(strings.get(word(take(&mut stream, 4)?, 0)?..)?)?;
                    let value = take(&mut stream, len)?;
                    match (depth, name) {
                        (1, b"compatible") => root = value == b"linux,dummy-virt\0",
                        (1, b"#address-cells") if value == 2u32.to_be_bytes() => cells |= 1,
                        (1, b"#size-cells") if value == 2u32.to_be_bytes() => cells |= 2,
                        (2, b"device_type") => dev.memory = value == b"memory\0",
                        (2, b"compatible") => dev.kind = value,
                        (2, b"status") => dev.disabled = !matches!(value, b"okay\0" | b"ok\0"),
                        (2, b"reg") => dev.reg = value,
                        (2, b"#address-cells") if value == 1u32.to_be_bytes() => dev.cells |= 1,
                        (2, b"#size-cells") if value == 0u32.to_be_bytes() => dev.cells |= 2,
                        (2, b"method") => dev.hvc = value == b"hvc\0",
                        (2, b"cpu_on") => dev.cpu_on = value == 0xc4000003u32.to_be_bytes(),
                        (3, key) if dev.cpus => cpu.property(key, value),
                        _ => {}
                    }
                }
                4 => {}
                9 if depth == 0
                    && root
                    && uart
                    && cells == 3
                    && board.ram > 0
                    && board.slots != 0 =>
                {
                    if board.timer && psci && cores & 1 != 0 {
                        board.secondaries = cores & !1;
                    }
                    return Some(board);
                }
                _ => return None,
            }
        }
    }

    /// Choose the largest mapped span clear of the image, stack and FDT.
    /// The loader may place the DTB before or after the image.
    pub fn heap(self, image_end: usize, tree: Range<usize>) -> Option<Range<usize>> {
        let limit = RAM.checked_add(self.ram)?;
        let base = image_end.checked_add(4095)? & !4095;
        if limit > END
            || base >= limit
            || image_end < RAM
            || tree.start < RAM
            || tree.end <= tree.start
            || tree.end > limit
            || (tree.start < image_end && tree.end > RAM + 0x8_0000)
        {
            return None;
        }
        let a = base..(tree.start & !4095);
        let b = base.max((tree.end + 4095) & !4095)..(limit & !4095);
        let choice = if a.len() > b.len() { a } else { b };
        (choice.len() >= 128 << 20)
            .then_some(choice.start..choice.end.min(choice.start + (320 << 20)))
    }
}
