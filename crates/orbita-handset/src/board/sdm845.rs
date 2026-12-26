//! Preliminary OnePlus 6 (enchilada) description, separate from QEMU virt.
//! This reports firmware declarations only. No mapping, allocator, peripheral
//! access or authorization to boot an image follows from a successful parse.
use crate::panel::Panel;
use core::ops::Range;

#[path = "sdm845/tree.rs"]
mod tree;
use tree::Fields;

const RAM_BASE: u64 = 0x8000_0000;
const LIMIT: u64 = 1 << 40;
const MAX_RAM: u64 = 16 << 30;

/// Reason for rejecting a hardware description.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Invalid header, structure, offsets, names or cell format.
    Tree,
    /// Product, SoC or board revision do not match this exact profile.
    Identity,
    /// Invalid, ambiguous or missing physical RAM description.
    Memory,
    /// Invalid firmware reservation or overlapping address interval.
    Reservation,
    /// The optional inherited framebuffer is incompatible or unbounded.
    Framebuffer,
}

/// A validated simple-framebuffer description, not a pointer to mapped RAM.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Framebuffer {
    /// Physical byte address from the descriptor. Never dereferenced here.
    pub address: u64,
    /// Decimal panel dimensions checked by the common phone policy.
    pub panel: Panel,
    /// Bytes between consecutive rows.
    pub stride: u32,
}

/// Bounded inventory. Empty DRAM size means the bootloader has not filled
/// the Linux reference tree's zero-sized placeholder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    /// Total size of disjoint firmware-declared RAM banks, before reservations.
    pub ram_bytes: Option<u64>,
    /// Number of actual banks, excluding the placeholder.
    pub banks: usize,
    /// Number of immutable address reservations.
    pub fixed: usize,
    /// Size of all fixed ranges, including FDT header reservations.
    pub fixed_bytes: u64,
    /// Count of dynamic reservations still requiring platform allocation.
    pub dynamic: usize,
    /// Total requested in the dynamic nodes, excluding padding.
    pub dynamic_bytes: u64,
    /// Optional display metadata. It confers no permission to write.
    pub framebuffer: Option<Framebuffer>,
}

#[derive(Clone, Copy, Default)]
struct Span {
    start: u64,
    end: u64,
}

fn number(data: &[u8]) -> Option<u64> {
    Some(u64::from_be_bytes(data.try_into().ok()?))
}

impl Span {
    fn decode(pair: &[u8]) -> Option<Self> {
        let start = number(pair.get(..8)?)?;
        let end = start.checked_add(number(pair.get(8..)?)?)?;
        (end <= LIMIT && end > start).then_some(Self { start, end })
    }
    fn contains(self, item: Self) -> bool {
        self.start <= item.start && item.end <= self.end
    }
    fn intersects(self, item: Self) -> bool {
        self.start < item.end && item.start < self.end
    }
    fn size(self) -> u64 {
        self.end - self.start
    }
}

struct Intervals<const N: usize> {
    slots: [Span; N],
    n: usize,
}
impl<const N: usize> Default for Intervals<N> {
    fn default() -> Self {
        Self {
            slots: [Span::default(); N],
            n: 0,
        }
    }
}
impl<const N: usize> Intervals<N> {
    fn items(&self) -> &[Span] {
        &self.slots[..self.n]
    }
    fn add(&mut self, span: Span) -> Option<()> {
        if self.items().iter().any(|old| old.intersects(span)) {
            return None;
        }
        *self.slots.get_mut(self.n)? = span;
        self.n += 1;
        Some(())
    }
    fn bytes(&self) -> u64 {
        // All intervals are disjoint and below the address ceiling.
        self.items().iter().map(|r| r.size()).sum()
    }
}

fn cells(f: &Fields<'_>) -> bool {
    f.address == Some(&2u32.to_be_bytes()) && f.cells == Some(&2u32.to_be_bytes())
}

fn enabled(f: &Fields<'_>) -> bool {
    matches!(f.status, None | Some(b"okay\0" | b"ok\0"))
}

#[derive(Default)]
struct Inventory {
    ram: Intervals<8>,
    reserved: Intervals<64>,
    dynamic: usize,
    requested: u64,
    memory_node: bool,
    reserved_node: bool,
    chosen: bool,
    display: Option<(Framebuffer, Span)>,
}

impl Inventory {
    fn root(&self, f: &Fields<'_>) -> Result<(), Error> {
        if f.compatible != Some(b"oneplus,enchilada\0qcom,sdm845\0")
            || f.msm != Some(&[0, 0, 1, 0x41, 0, 2, 0, 1])
            || f.board != Some(&[0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0x45, 0x9b, 0, 0, 0, 22])
        {
            return Err(Error::Identity);
        }
        if !cells(f) || !enabled(f) {
            return Err(Error::Tree);
        }
        Ok(())
    }
    fn child(&mut self, name: &[u8], f: &Fields<'_>) -> Result<(), Error> {
        match name {
            b"reserved-memory" => {
                if self.reserved_node || !enabled(f) || !cells(f) || f.ranges != Some(b"") {
                    return Err(Error::Reservation);
                }
                self.reserved_node = true;
            }
            b"chosen" => {
                if self.chosen
                    || !enabled(f)
                    || (f.address.is_some() || f.cells.is_some()) && !cells(f)
                    || f.ranges.is_some_and(|r| !r.is_empty())
                {
                    return Err(Error::Tree);
                }
                self.chosen = true;
            }
            _ if name.starts_with(b"memory@") || name == b"memory" || f.device == Some(b"memory\0") => {
                if self.memory_node
                    || !enabled(f)
                    || name != b"memory@80000000"
                    || f.device != Some(b"memory\0")
                {
                    return Err(Error::Memory);
                }
                self.memory_node = true;
                let reg = f.reg.ok_or(Error::Memory)?;
                if reg.len() == 16 && number(&reg[..8]) == Some(RAM_BASE) && number(&reg[8..]) == Some(0) {
                    return Ok(());
                }
                if reg.is_empty() || reg.len() % 16 != 0 {
                    return Err(Error::Memory);
                }
                for pair in reg.chunks_exact(16) {
                    let span = Span::decode(pair).ok_or(Error::Memory)?;
                    if span.start < RAM_BASE
                        || span.start & 4095 != 0
                        || span.end & 4095 != 0
                        || span.end > RAM_BASE + MAX_RAM
                        || self.ram.n == 0 && span.start != RAM_BASE
                    {
                        return Err(Error::Memory);
                    }
                    self.ram.add(span).ok_or(Error::Memory)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn reserve(&mut self, span: Span) -> Result<(), Error> {
        if span.start < RAM_BASE || span.end > RAM_BASE + MAX_RAM {
            return Err(Error::Reservation);
        }
        self.reserved.add(span).ok_or(Error::Reservation)
    }

    fn reservation(&mut self, f: &Fields<'_>) -> Result<(), Error> {
        if !enabled(f) {
            return Err(Error::Reservation);
        }
        if let Some(reg) = f.reg {
            if reg.is_empty() || reg.len() % 16 != 0 || f.size.is_some() || f.alloc.is_some() {
                return Err(Error::Reservation);
            }
            for pair in reg.chunks_exact(16) {
                self.reserve(Span::decode(pair).ok_or(Error::Reservation)?)?;
            }
            return Ok(());
        }
        let size = f.size.and_then(number).ok_or(Error::Reservation)?;
        if self.dynamic >= 32
            || size == 0
            || size > MAX_RAM
            || f.alignment
                .is_some_and(|a| number(a).is_none_or(|n| !n.is_power_of_two() || n > MAX_RAM))
        {
            return Err(Error::Reservation);
        }
        if let Some(bounds) = f.alloc {
            if bounds.is_empty() || bounds.len() % 16 != 0 {
                return Err(Error::Reservation);
            }
            for pair in bounds.chunks_exact(16) {
                let r = Span::decode(pair).ok_or(Error::Reservation)?;
                if r.size() < size || r.end <= RAM_BASE {
                    return Err(Error::Reservation);
                }
            }
        }
        self.dynamic += 1;
        self.requested += size;
        if self.requested > MAX_RAM {
            return Err(Error::Reservation);
        }
        Ok(())
    }

    fn display(&mut self, name: &[u8], f: &Fields<'_>) -> Result<(), Error> {
        if !name.starts_with(b"framebuffer@") && f.compatible != Some(b"simple-framebuffer\0") {
            return Ok(());
        }
        if self.display.is_some()
            || !enabled(f)
            || f.compatible != Some(b"simple-framebuffer\0")
            || !matches!(f.format, Some(b"x8r8g8b8\0" | b"a8r8g8b8\0"))
        {
            return Err(Error::Framebuffer);
        }
        let get = |v: Option<&[u8]>| -> Result<u32, Error> {
            let b = v.ok_or(Error::Framebuffer)?;
            Ok(u32::from_be_bytes(b.try_into().map_err(|_| Error::Framebuffer)?))
        };
        let panel = Panel::new(get(f.width)?, get(f.height)?).ok_or(Error::Framebuffer)?;
        let stride = get(f.stride)?;
        let reg = f.reg.and_then(Span::decode).ok_or(Error::Framebuffer)?;
        if panel.width != 1080
            || panel.height != 2280
            || stride < panel.width * 4
            || stride > 16384
            || stride & 3 != 0
            || reg.start & 3 != 0
            || u64::from(stride) * u64::from(panel.height) > reg.size()
        {
            return Err(Error::Framebuffer);
        }
        self.display = Some((
            Framebuffer {
                address: reg.start,
                panel,
                stride,
            },
            reg,
        ));
        Ok(())
    }

    fn contains(&self, region: Span) -> bool {
        self.ram.items().iter().any(|bank| bank.contains(region))
    }

    fn finish(self) -> Result<Report, Error> {
        if !self.memory_node {
            return Err(Error::Memory);
        }
        if !self.reserved_node || self.reserved.n == 0 {
            return Err(Error::Reservation);
        }
        let total = self.ram.bytes();
        let fixed_bytes = self.reserved.bytes();
        if self.ram.n > 0
            && (self.reserved.items().iter().any(|r| !self.contains(*r))
                || fixed_bytes + self.requested >= total)
        {
            return Err(Error::Reservation);
        }
        if let Some((_, span)) = self.display
            && (!self.contains(span) || self.reserved.items().iter().any(|r| r.intersects(span)))
        {
            return Err(Error::Framebuffer);
        }
        Ok(Report {
            ram_bytes: (total > 0).then_some(total),
            banks: self.ram.n,
            fixed: self.reserved.n,
            fixed_bytes,
            dynamic: self.dynamic,
            dynamic_bytes: self.requested,
            framebuffer: self.display.map(|t| t.0),
        })
    }
}

/// Inspect a complete v17 flattened tree. A valid reference tree can still
/// lack actual memory banks or a display. Never use this as a boot gate.
pub fn inspect(data: &[u8]) -> Result<Report, Error> {
    let mut state = Inventory::default();
    tree::walk(data, &mut state)?;
    state.finish()
}
