//! A distinct linked desktop profile. This module knows only the wire
//! reply and the intervals the pinned reader actually obtained. No section,
//! dynamic entry, symbol name, or relocation is parsed by this consumer.
use super::{
    AUX, Arc, ConsoleImage, Cow, Error, Gate, HEADER, MAX_AUX, PAGE, PIE_LOAD, PIE_SPAN, Platform,
    Program, RECORD, REQUEST, Region, Result, Step, Vec, check_payload, word,
};
use core::ops::Range;

/// Maximum immutable input accepted by the linked desktop profile.
pub const MAX_DESKTOP_FILE: usize = 320 << 20;
const SIZE: core::ops::RangeInclusive<usize> = 1 << 20..=MAX_DESKTOP_FILE;
const MAX_MAPPED: u64 = 384 << 20;
const SPANS: usize = 3;
const REPLY: usize = HEADER + SPANS * RECORD;
const PROFILE: u32 = 4;
const CATALOG: u32 = 0x7fff;

#[derive(Default)]
pub(super) struct Metadata([Option<Range<usize>>; 2]);

impl Metadata {
    pub(super) fn record(&mut self, range: Range<usize>, table: usize) -> bool {
        if range.end > table {
            return false;
        }
        match (&self.0[0], &self.0[1]) {
            (None, None) if range.len() == 28 => self.0[0] = Some(range),
            (Some(first), None) if (32..=3584).contains(&range.len()) && range.start >= first.end => {
                self.0[1] = Some(range);
            }
            _ => return false,
        }
        true
    }

    pub(super) fn bytes(&self) -> usize {
        self.0.iter().flatten().map(Range::len).sum()
    }
}

/// Validated spans for a main requiring the separate pinned linker.
/// The image has no conversion to a static command or legacy catalog.
pub struct DesktopImage<'a>(ConsoleImage<'a>, u16);

impl<'a> DesktopImage<'a> {
    /// Desktop IDs in the reader's fixed order. Bit 0 is mandatory libc,
    /// bit 14 is the system linker. These bits confer no filesystem access.
    pub fn imports(&self) -> u16 {
        self.1
    }

    /// The precise immutable input version used in the reader's system calls.
    pub fn version(&self) -> Arc<Vec<u8>> {
        self.0.version()
    }

    /// Borrowed, checked spans with a kernel-selected provisional bias.
    pub fn program(&self) -> &Program<'a> {
        self.0.program()
    }

    /// Number of checked load mappings.
    pub fn regions(&self) -> usize {
        self.program().regions().len()
    }

    /// Provisional origin used by all addresses in the mapping plan.
    pub fn origin(&self) -> u64 {
        PIE_LOAD
    }

    /// Checked startup table address and record count.
    pub fn auxiliary(&self) -> (u64, u64) {
        self.program().phdr.expect("desktop profile requires an auxiliary table")
    }
}

impl Gate {
    pub(in crate::native) fn desktop(size: usize) -> Result<Self> {
        if !SIZE.contains(&size) {
            return Err(Error::Limit);
        }
        Ok(Self {
            step: Step::DesktopHeader,
            desktop: Some(Metadata::default()),
            ..Self::default()
        })
    }

    pub(in crate::native) fn finish_desktop<T>(
        self,
        version: &Arc<Vec<u8>>,
        used: usize,
        reply: &[u8],
        run: impl FnOnce(DesktopImage<'_>, usize) -> T,
    ) -> Result<T> {
        let plan = self.plan(version.len(), used, reply)?;
        let mut regions = Vec::with_capacity(SPANS);
        for s in plan.spans {
            let bytes = version.get(s.data).ok_or(Error::Layout)?;
            check_payload(bytes)?;
            regions.push(Region {
                address: s.address,
                length: s.length,
                prefix: s.skip,
                rights: s.rights,
                data: Cow::Borrowed(bytes),
            });
        }
        let program = Program {
            entry: plan.entry,
            platform: Platform::Linux,
            regions,
            imports: Vec::new(),
            phdr: Some(plan.auxiliary),
            tls_directory: None,
        };
        Ok(run(DesktopImage(ConsoleImage { version, program }, plan.imports), used))
    }

    fn plan(self, size: usize, used: usize, reply: &[u8]) -> Result<Plan> {
        if self.step != Step::Done || self.input != used || self.output != reply.len() {
            return Err(Error::Format);
        }
        let table = self.extra.ok_or(Error::Format)?;
        let [Some(interpreter), Some(names)] = self.desktop.ok_or(Error::Format)?.0 else {
            return Err(Error::Format);
        };
        validate(size, used, reply, table, [interpreter, names])
    }
}

struct Span {
    address: u64,
    length: u64,
    skip: u64,
    rights: u32,
    data: Range<usize>,
}

// The resident and immutable range paths share all interval, import,
// entry, read history and protection checks before fetching any payload.
struct Plan {
    entry: u64,
    auxiliary: (u64, u64),
    imports: u16,
    spans: Vec<Span>,
}

// Exact profile shape. Keep the console reader's thresholds, permission
// rules and catalog entirely independent of these larger desktop bounds.
fn validate(
    size: usize,
    used: usize,
    reply: &[u8],
    table: Range<usize>,
    names: [Range<usize>; 2],
) -> Result<Plan> {
    if !SIZE.contains(&size) || reply.len() != REPLY {
        return Err(Error::Limit);
    }
    let (head, body) = reply.split_at(HEADER);
    let count = word(head, 12) as usize;
    let profile = word(head, 20);
    let imports = profile >> 8;
    if head[..8] != *b"ORBRNG\x01\x01"
        || profile & 0xff != PROFILE
        || imports & !CATALOG != 0
        || imports & 1 == 0
        || !(7..=MAX_AUX).contains(&count)
        || used != REQUEST + count * AUX
        || word(head, 16) as usize != SPANS
    {
        return Err(Error::Format);
    }
    let entry = PIE_LOAD + u64::from(word(head, 8));
    let mut spans = Vec::with_capacity(SPANS);
    let mut lower = PIE_LOAD;
    let mut file_end = 0;
    let mut total = 0;
    for (i, row) in body.chunks_exact(RECORD).enumerate() {
        let relative = u64::from(word(row, 0));
        let address = PIE_LOAD + relative;
        let offset = word(row, 4) as usize;
        let data = word(row, 8) as usize;
        let memory = u64::from(word(row, 12));
        let flags = word(row, 16);
        let end = offset.checked_add(data).ok_or(Error::Layout)?;
        if end > size {
            return Err(Error::Layout);
        }
        // Wire fields are u32. Include leading and trailing padding in the
        // mapped budget, reject any sharing of file bytes or virtual pages.
        let padding = address % PAGE;
        let page = address - padding;
        let length = (padding + memory).next_multiple_of(PAGE);
        total += length;
        if data == 0
            || data as u64 > memory
            || page < lower
            || page + length > PIE_LOAD + PIE_SPAN
            || offset as u64 % PAGE != padding
            || offset < file_end
            || total > MAX_MAPPED
        {
            return Err(Error::Layout);
        }
        let contains = |range: &Range<usize>| range.start >= offset && range.end <= end;
        let (rights, prefix) = match (i, flags) {
            (0, 5) if relative == 0
                && offset == 0
                && data as u64 == memory
                && (address + used as u64..address + memory).contains(&entry) =>
            {
                // The immutable input is untouched. Only this private
                // mapping skips the 64-byte wrapper, preserving the table.
                (5, REQUEST)
            }
            (1, 4) if relative == offset as u64 && names.iter().all(contains) => (1, 0),
            (2, 6) if contains(&table) => (3, 0),
            _ => return Err(Error::Layout),
        };
        spans.push(Span {
            address: page,
            length,
            skip: padding + prefix as u64,
            rights,
            data: offset.checked_add(prefix).filter(|&v| v <= end).ok_or(Error::Layout)?..end,
        });
        lower = page + length;
        file_end = end;
    }
    Ok(Plan {
        entry,
        auxiliary: (PIE_LOAD + REQUEST as u64, count as u64),
        imports: imports as u16,
        spans,
    })
}

#[cfg(feature = "source-desktop-disk")]
mod disk;
#[cfg(feature = "source-desktop-disk")]
pub use disk::DiskImage;

#[cfg(test)]
mod tests;
