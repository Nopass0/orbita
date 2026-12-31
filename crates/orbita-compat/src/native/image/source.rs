//! Bounded, single-use reply from the pinned user-mode reader. Source files
//! never go through the ORBIMG encoder. The reader can neither name a file
//! nor supply bytes, pointers, credentials or relocation callbacks. The
//! catalog profile may select a bounded set of system IDs only.
use super::{
    Arc, ConsoleImage, Cow, END, Error, LOW, PAGE, Platform, Program, Region, Result, Vec,
    PIE_LOAD, PIE_SPAN, check_payload, word,
};

const REQUEST: usize = 64;
const AUX: usize = 56;
const MAX_AUX: usize = 64;
const RECORD: usize = 20;
const HEADER: usize = 24;
const MAX_REGIONS: usize = 48;
const MAX_REPLY: usize = HEADER + MAX_REGIONS * RECORD;

#[cfg(feature = "source-verified-pages")]
pub mod pages;

mod pin;
pub use pin::{READER_BYTES, READER_DIGEST};

#[cfg(feature = "source-desktop")]
mod desktop;
#[cfg(all(test, feature = "source-desktop-tool"))]
pub(crate) mod tool_sample;
#[cfg(feature = "source-desktop")]
mod desktop_pin;
#[cfg(feature = "source-desktop")]
pub use desktop::{DesktopImage, MAX_DESKTOP_FILE};
#[cfg(feature = "source-desktop")]
pub use desktop_pin::DESKTOP_READER_DIGEST;
#[cfg(all(feature = "source-desktop", feature = "storage"))]
mod access;
#[cfg(all(feature = "source-desktop", feature = "storage"))]
pub use access::{authorize_desktop, desktop_file, mounted_program};
#[cfg(feature = "source-desktop-disk")]
pub use desktop::DiskImage;
#[cfg(feature = "source-desktop-crashpad")]
pub use desktop::crashpad;
#[cfg(feature = "source-desktop-origin")]
pub use desktop::origin;
#[cfg(feature = "source-desktop-extra")]
pub use desktop::extra::{DesktopSupplement, EXTRA_BYTES, EXTRA_INDEX_BYTES};
#[cfg(feature = "source-desktop-disk")]
pub use access::{CompactFile, MIN_COMPACT_FILE, desktop_source, selected_source};

#[derive(Default, PartialEq, Eq)]
enum Step {
    #[default]
    Header,
    #[cfg(feature = "source-desktop")]
    DesktopHeader,
    #[cfg(feature = "source-desktop")]
    DesktopTail,
    Auxiliary,
    Reply,
    Exit,
    Done,
    Failed,
}

#[derive(Default)]
pub(in crate::native) struct Gate {
    step: Step,
    input: usize,
    output: usize,
    extra: Option<core::ops::Range<usize>>,
    #[cfg(feature = "source-dynamic")]
    names: Metadata,
    #[cfg(feature = "source-desktop")]
    desktop: Option<desktop::Metadata>,
}

/// An admission consumes the reader. A dynamically linked command never
/// yields a directly executable console image.
pub enum Launch<'a> {
    /// Fixed or self-relocating program with no external dependencies.
    Static(ConsoleImage<'a>),
    /// A position-independent main requiring the pinned system linker.
    #[cfg(feature = "source-dynamic")]
    Linked(LinkedImage<'a>),
}

impl<'a> Launch<'a> {
    fn image(&self) -> &ConsoleImage<'a> {
        match self {
            Self::Static(image) => image,
            #[cfg(feature = "source-dynamic")]
            Self::Linked(image) => &image.0,
        }
    }

    /// The same immutable input previously given to the reader.
    pub fn version(&self) -> Arc<Vec<u8>> {
        self.image().version()
    }

    /// Count validated mappings without exposing an entry point to the caller.
    pub fn regions(&self) -> usize {
        self.image().program().regions().len()
    }

    /// Refuse to return a direct entry for an interpreter-dependent program.
    pub fn into_static(self) -> Result<ConsoleImage<'a>> {
        match self {
            Self::Static(image) => Ok(image),
            #[cfg(feature = "source-dynamic")]
            Self::Linked(_) => Err(Error::Format),
        }
    }
}

#[cfg(feature = "source-dynamic")]
mod linked;
#[cfg(feature = "source-dynamic")]
pub use linked::LinkedImage;
#[cfg(feature = "source-dynamic")]
use linked::Metadata;

impl Gate {
    /// Nothing can switch the reader to ordinary file or SDK dispatch.
    pub(in crate::native) fn accept(&mut self, nr: u64, [fd, _, n, ..]: [u64; 6]) -> bool {
        self.step = match (&self.step, nr, fd) {
            (Step::Header, 0, 0) if n == REQUEST as u64 => Step::Auxiliary,
            #[cfg(feature = "source-desktop")]
            (Step::DesktopHeader, 0, 0) if n == 16 => Step::DesktopTail,
            #[cfg(feature = "source-desktop")]
            (Step::DesktopTail, 0, 0) if n == 48 => Step::Auxiliary,
            (Step::Auxiliary, 0, 0)
                if n > 0 && n <= (AUX * MAX_AUX) as u64 && n.is_multiple_of(AUX as u64) =>
            {
                self.input = REQUEST + n as usize;
                Step::Reply
            }
            (Step::Reply, 1, 1) if ((HEADER + RECORD) as u64..=MAX_REPLY as u64).contains(&n) => {
                self.output = n as usize;
                Step::Exit
            }
            (Step::Exit, 60, 0) => Step::Done,
            _ => Step::Failed,
        };
        self.step != Step::Failed
    }

    fn record_names(
        &mut self, range: core::ops::Range<usize>, table: core::ops::Range<usize>,
        #[cfg(feature = "source-desktop-tool")] size: usize,
    ) -> bool {
        #[cfg(feature = "source-desktop")]
        if let Some(metadata) = &mut self.desktop {
            #[cfg(feature = "source-desktop-tool")]
            if metadata.trailing(&range, &table) {
                return metadata.record_tool(range, table, size, self.input);
            }
            return metadata.record(range, table.start);
        }
        #[cfg(feature = "source-dynamic")]
        {
            self.names.record(range, table)
        }
        #[cfg(not(feature = "source-dynamic"))]
        {
            let _ = (range, table);
            false
        }
    }

    /// Allow one table read and, for a linked profile, at most four
    /// disjoint fields before the reply. Only the first 28-byte field
    /// may follow the table, subject to checked trailing data. The
    /// source is the same pinned stdin. No handle lookup or seek is involved.
    /// A denied range or failed user copy permanently closes the gate.
    pub(in crate::native) fn read_extra(
        &mut self,
        input: Option<&(Arc<Vec<u8>>, usize)>,
        [fd, _, len, offset, ..]: [u64; 6],
        copy: impl FnOnce(&[u8]) -> bool,
    ) -> bool {
        let Some((bytes, used)) = input else {
            self.step = Step::Failed;
            return false;
        };
        self.extra_request(*used, bytes.len(), fd, len, offset, |range| copy(&bytes[range]))
    }

    // Validate all bounds and advance only after the restricted copy succeeds.
    fn extra_request(
        &mut self, used: usize, size: usize, fd: u64, len: u64, offset: u64,
        fetch: impl FnOnce(core::ops::Range<usize>) -> bool,
    ) -> bool {
        let prior = core::mem::replace(&mut self.step, Step::Failed);
        if prior != Step::Reply || fd != 0
            || used != self.input || offset < self.input as u64
            || offset.checked_add(len).is_none_or(|end| end > size as u64)
        {
            return false;
        }
        let range = offset as usize..(offset + len) as usize;
        if let Some(table) = &self.extra {
            if !self.record_names(
                range.clone(), table.clone(), #[cfg(feature = "source-desktop-tool")] size,
            ) {
                return false;
            }
        } else {
            if !offset.is_multiple_of(8) || !(32..=3584).contains(&len) || !len.is_multiple_of(16) {
                return false;
            }
            self.extra = Some(range.clone());
        }
        if !fetch(range) {
            return false;
        }
        self.step = Step::Reply;
        true
    }

    pub(in crate::native) fn extra_bytes(&self) -> usize {
        let bytes = self.extra.as_ref().map_or(0, |range| range.len());
        #[cfg(feature = "source-dynamic")]
        let bytes = bytes + self.names.bytes();
        #[cfg(feature = "source-desktop")]
        let bytes = bytes + self.desktop.as_ref().map_or(0, desktop::Metadata::bytes);
        bytes
    }

    pub(in crate::native) fn finish<T>(
        self,
        version: &Arc<Vec<u8>>,
        used: usize,
        reply: &[u8],
        run: impl FnOnce(Launch<'_>, usize) -> T,
    ) -> Result<T> {
        #[cfg(feature = "source-desktop")]
        if self.desktop.is_some() {
            return Err(Error::Format);
        }
        if self.step != Step::Done || self.input != used || self.output != reply.len() {
            return Err(Error::Format);
        }
        #[cfg(feature = "source-dynamic")]
        let imports = self.names.complete(word(reply.get(..HEADER).ok_or(Error::Format)?, 20))?;
        #[cfg(not(feature = "source-dynamic"))]
        let imports = 0;
        let program = validate_plan(version, used, reply, self.extra.clone(), imports)?;
        let image = ConsoleImage { version, program };
        #[cfg(feature = "source-dynamic")]
        if imports != 0 {
            let plan = LinkedImage::new(image, self.names, imports, reply, self.extra.ok_or(Error::Layout)?)?;
            return Ok(run(Launch::Linked(plan), used));
        }
        Ok(run(Launch::Static(image), used))
    }
}

// The caller holds the immutable input until the installed image and all
// its borrows disappear. A relative plan requires an actual, successful
// metadata read. The only permitted load bias is selected here.
fn validate_plan<'a>(
    source: &'a [u8],
    used: usize,
    reply: &[u8],
    extra: Option<core::ops::Range<usize>>,
    imports: u16,
) -> Result<Program<'a>> {
    let relative = extra.is_some();
    let (head, body) = reply.split_at_checked(HEADER).ok_or(Error::Format)?;
    let count = word(head, 12) as usize;
    let nr = word(head, 16) as usize;
    let profile = if imports > 1 {
        3 | (u32::from(imports) << 8)
    } else {
        u32::from(relative) + u32::from(imports)
    };
    if head[..8] != *b"ORBRNG\x01\x01"
        || imports != 0 && !relative
        || word(head, 20) != profile
        || !(1..=MAX_AUX).contains(&count)
        || REQUEST + count * AUX != used
        || used > source.len()
        || source.len() > crate::MAX_FILE
        || !(1..=MAX_REGIONS).contains(&nr)
        || nr > count
        || nr * RECORD != body.len()
    {
        return Err(Error::Format);
    }
    let (base, mut lower, upper) = if relative {
        if word(body, 0) != 0 || word(body, 4) != 0 || word(body, 16) != 4 {
            return Err(Error::Layout);
        }
        (PIE_LOAD, PIE_LOAD, PIE_LOAD + PIE_SPAN)
    } else {
        (0, LOW, END)
    };
    let entry = base + u64::from(word(head, 8));
    let mut regions = Vec::with_capacity(nr);
    let mut contained = !relative;
    let mut file_end = 0;
    let mut total = 0;
    let mut has_entry = false;
    let mut phdr = None;
    for row in body.chunks_exact(RECORD) {
        let address = base + u64::from(word(row, 0));
        let offset = word(row, 4) as usize;
        let data = word(row, 8) as usize;
        let memory = u64::from(word(row, 12));
        let rights = match word(row, 16) {
            4 => 1,
            5 if data > 0 && data as u64 == memory => 5,
            6 => 3,
            _ => return Err(Error::Layout),
        };
        // Input fields are u32. Page rounding and all sums fit in u64.
        // An unaligned segment starts inside its own private zeroed page.
        // No file byte before p_offset is part of the initialized span.
        let padding = address % PAGE;
        let page = address - padding;
        let length = (padding + memory).next_multiple_of(PAGE);
        total += length;
        if memory == 0
            || data as u64 > memory
            || page < lower
            || page + length > upper
            || offset as u64 % PAGE != padding
            || (data != 0 && offset != 0 && offset < used)
            || total > crate::MAX_IMAGE as u64
            || (data != 0 && offset < file_end)
        {
            return Err(Error::Layout);
        }
        let bytes = source
            .get(offset..offset.checked_add(data).ok_or(Error::Layout)?)
            .ok_or(Error::Layout)?;
        if rights == 3 && extra.as_ref().is_some_and(|range| {
            offset <= range.start && range.end <= offset + data
        }) {
            contained = true;
        }
        let prefix = if offset == 0 && data != 0 {
            // Keep auxiliary startup data at its original address and zero
            // the leading wrapper in private memory, just like v2 import.
            if data < used || rights == 3 || entry < address + used as u64 && entry >= address {
                return Err(Error::Layout);
            }
            phdr = Some((address + REQUEST as u64, count as u64));
            REQUEST
        } else {
            0
        };
        let initialized = &bytes[prefix..];
        check_payload(initialized)?;
        has_entry |= rights == 5 && (address..address + data as u64).contains(&entry);
        lower = page + length;
        if data != 0 {
            file_end = offset + data;
        }
        regions.push(Region {
            address: page,
            length,
            prefix: padding + prefix as u64,
            rights,
            data: Cow::Borrowed(initialized),
        });
    }
    if !has_entry || !contained || relative && phdr.is_none() {
        return Err(Error::Layout);
    }
    Ok(Program {
        entry,
        platform: Platform::Linux,
        regions,
        imports: Vec::new(),
        phdr,
        tls_directory: None,
    })
}

/// Reopen through the current desktop authority, never through an alias,
/// deferred package name, inherited root authority or a process UID map.
#[cfg(feature = "storage")]
pub fn authorize(
    fs: &mut orbita_fs::MemoryVolume,
    uid: u32,
    path: &str,
    source: &Arc<Vec<u8>>,
) -> core::result::Result<(), orbita_fs::FsError> {
    use orbita_fs::{AccessRequest, DesktopFiles, FsError};
    if !(REQUEST + AUX..=crate::MAX_FILE).contains(&source.len())
        || !path.starts_with("/home/user/")
        || path.ends_with(".orbimg")
    {
        return Err(FsError::PermissionDenied);
    }
    let mut home = DesktopFiles::bind(fs, uid)?;
    let access = AccessRequest { execute: true, ..AccessRequest::READ };
    let file = home.lookup(path, access)?;
    if file.is_directory() || file.uid != uid {
        return Err(FsError::PermissionDenied);
    }
    let handle = home.open(path, AccessRequest::READ, None, false, false, false)?;
    if !Arc::ptr_eq(source, &home.version(handle)?) {
        return Err(FsError::PermissionDenied);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
