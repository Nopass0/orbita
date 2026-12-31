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
const CATALOG: u64 = 0x7fff;
const SPLIT_PROFILE: u32 = 5;
const SPLIT_SPANS: usize = 4;
const SPLIT_REPLY: usize = HEADER + SPLIT_SPANS * RECORD + 8;
const SPLIT_CATALOG: u64 = (1 << 37) - 1;

// The caller selects the permitted protocol and catalog independently of
// the reader's result. A private reply is never an ordinary split profile.
struct Catalog(u32, u64);
const GENERAL: Catalog = Catalog(SPLIT_PROFILE, SPLIT_CATALOG);
// IDs present in the pinned source-desktop.lock archive, including exact
// aliases. A known ID alone does not authorize an absent system library.
const INSTALLED: u64 = 0x18_0ddf_ffff;
const _: () = assert!(INSTALLED & CATALOG == CATALOG && INSTALLED & !SPLIT_CATALOG == 0);

#[derive(Default)]
pub(super) struct Metadata(
    [Option<Range<usize>>; 3],
    #[cfg(feature = "source-desktop-tool")] Option<Range<usize>>,
);

impl Metadata {
    pub(super) fn record(&mut self, range: Range<usize>, table: usize) -> bool {
        if range.end > table {
            return false;
        }
        match &self.0 {
            [None, None, None] if range.len() == 28 => self.0[0] = Some(range),
            [Some(first), None, None]
                if (32..=3584).contains(&range.len()) && range.start >= first.end =>
            {
                self.0[1] = Some(range);
            }
            // Only the separate reply with four LOADs may finish after
            // this read. Together the two buffers still fit in 3584 bytes.
            [Some(_), Some(rows), None]
                if rows.start.is_multiple_of(4) && rows.end.is_multiple_of(8)
                    && rows.len() % 16 < 8 && range.start >= rows.end + 16
                    && (10..=3584 - rows.len()).contains(&range.len()) =>
            {
                self.0[2] = Some(range);
            }
            _ => return false,
        }
        true
    }

    pub(super) fn bytes(&self) -> usize {
        let total = self.0.iter().flatten().map(Range::len).sum::<usize>();
        #[cfg(feature = "source-desktop-tool")]
        let total = total + self.1.as_ref().map_or(0, Range::len);
        total
    }
}

/// Validated spans for a main requiring the separate pinned linker.
/// The image has no conversion to a static command or legacy catalog.
pub struct DesktopImage<'a>(ConsoleImage<'a>, u64);

impl<'a> DesktopImage<'a> {
    /// Desktop IDs in the reader's fixed order. Bit 0 is mandatory libc,
    /// bit 14 is the system linker. Bits 15..36 require the four-span
    /// profile and a present, pinned component on the system volume.
    /// These bits confer no filesystem access.
    pub fn imports(&self) -> u64 {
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
        let mut regions = Vec::with_capacity(plan.spans.len());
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
        let plan = self.layout(size, used, reply)?;
        if plan.imports & !INSTALLED != 0 {
            return Err(Error::Dynamic);
        }
        Ok(plan)
    }

    fn layout(self, size: usize, used: usize, reply: &[u8]) -> Result<Plan> {
        if self.step != Step::Done || self.input != used || self.output != reply.len() {
            return Err(Error::Format);
        }
        let table = self.extra.ok_or(Error::Format)?;
        let metadata = self.desktop.ok_or(Error::Format)?;
        #[cfg(feature = "source-desktop-tool")]
        if metadata.1.is_some() {
            return Err(Error::Format);
        }
        let [Some(interpreter), Some(names), suffix] = metadata.0 else {
            return Err(Error::Format);
        };
        validate(size, used, reply, table, [interpreter, names], suffix, GENERAL,
            #[cfg(feature = "source-desktop-tool")] None)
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
    imports: u64,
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
    suffix: Option<Range<usize>>,
    catalog: Catalog,
    #[cfg(feature = "source-desktop-tool")] relocated: Option<Range<usize>>,
) -> Result<Plan> {
    // Never infer the protocol solely from the caller's profile byte.
    // The exact number and order of metadata reads bind the reply shape.
    let split = suffix.is_some();
    let (records, expected, wide_profile) = if split {
        (SPLIT_SPANS, SPLIT_REPLY, catalog.0)
    } else {
        (SPANS, REPLY, 0)
    };
    #[cfg(feature = "source-desktop-tool")]
    let (records, expected, wide_profile) = if relocated.is_some() {
        (tool::SPANS, tool::REPLY, tool::PROFILE)
    } else {
        (records, expected, wide_profile)
    };
    if !SIZE.contains(&size) || reply.len() != expected {
        return Err(Error::Limit);
    }
    let (head, rest) = reply.split_at(HEADER);
    let (body, tail) = rest.split_at(records * RECORD);
    let count = word(head, 12) as usize;
    let profile = word(head, 20);
    let (imports, catalog) = if split {
        if profile != wide_profile {
            return Err(Error::Format);
        }
        (u64::from_le_bytes(tail.try_into().map_err(|_| Error::Format)?), catalog.1)
    } else {
        if profile & 0xff != PROFILE {
            return Err(Error::Format);
        }
        (u64::from(profile >> 8), CATALOG)
    };
    if head[..8] != *b"ORBRNG\x01\x01"
        || imports & !catalog != 0
        || imports & 1 == 0
        || !(4 + records..=MAX_AUX).contains(&count)
        || used != REQUEST + count * AUX
        || word(head, 16) as usize != records
    {
        return Err(Error::Format);
    }
    let entry = PIE_LOAD + u64::from(word(head, 8));
    let mut spans = Vec::with_capacity(records);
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
        let (rights, prefix) = match (split, i, flags) {
            (false, 0, 5) if relative == 0
                && offset == 0
                && data as u64 == memory
                && (address + used as u64..address + memory).contains(&entry) =>
            {
                // The immutable input is untouched. Only this private
                // mapping skips the 64-byte wrapper, preserving the table.
                (5, REQUEST)
            }
            (false, 1, 4) if relative == offset as u64 && names.iter().all(contains) => (1, 0),
            (true, 0, 4) if relative == 0 && offset == 0 && data as u64 == memory
                && names.iter().all(contains) && suffix.as_ref().is_some_and(contains) =>
            {
                // Preserve AT_PHDR, but do not map the original wrapper.
                (1, REQUEST)
            }
            (true, 1, 5) if data as u64 == memory
                && (address..address + memory).contains(&entry) => (5, 0),
            (_, 2, 6) if contains(&table) => (3, 0),
            (true, 3, 6) => (3, 0),
            #[cfg(feature = "source-desktop-tool")]
            (true, 4, 6) if relocated.as_ref().is_some_and(contains) => (3, 0),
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
        imports,
        spans,
    })
}

#[cfg(feature = "source-desktop-tool")]
mod tool;
#[cfg(feature = "source-desktop-crashpad")]
pub mod crashpad;
#[cfg(feature = "source-desktop-origin")]
pub mod origin;
#[cfg(feature = "source-desktop-disk")]
mod disk;
#[cfg(feature = "source-desktop-extra")]
pub(super) mod extra;
#[cfg(feature = "source-desktop-disk")]
pub use disk::DiskImage;

#[cfg(test)]
mod tests;
