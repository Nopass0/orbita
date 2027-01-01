//! One pass over local ZIP records, then only manifest and DEX payloads.
//! No filesystem paths, authentication or execution capabilities.
use super::*;
use crate::{DecompressorOxide, TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF, TINFLStatus, decompress};
use miniz_oxide::inflate::core::inflate_flags::TINFL_FLAG_HAS_MORE_INPUT;

mod plan;
pub use plan::AndroidModulePlan;

const MAX_FILES: usize = 4;
const MAX_DEX: usize = 16 << 20;
const TOTAL: usize = 24 << 20;

/// Bounded read-only selector for canonical root DEX files of one stable APK.
/// Only the manifest and DEX members can be opened. The package signature,
/// resources, native libraries and execution policy remain unchecked.
pub struct AndroidDex<F, const FILES: usize = MAX_FILES> {
    source: Parts<F>,
    members: [Option<Member>; FILES],
    count: usize,
    provider: Option<alloc::boxed::Box<provider::AndroidProviderFiles>>,
}

impl<F: FnMut(usize, &mut [u8]) -> Option<usize>, const FILES: usize> Prefix
    for AndroidDex<F, FILES>
{
    fn read<'a>(&'a mut self, at: usize, out: &'a mut [u8]) -> Result<&'a [u8]> {
        self.source.read(at, out)
    }

    fn member(&mut self, name: &str, offset: usize, entry: &[u8]) -> Result<()> {
        self.source.member(name, offset, entry)?;
        self.record(name, offset, entry)
    }
}

impl<F, const FILES: usize> AndroidDex<F, FILES> {
    fn record(&mut self, name: &str, offset: usize, entry: &[u8]) -> Result<()> {
        // An unsupported optional index neither cancels DEX validation
        // nor exposes a partial file list. Every ZIP record is checked.
        if let Some(files) = &mut self.provider
            && files.record(name, offset, entry).is_err()
        {
            self.provider = None;
        }
        let Some(suffix) = name
            .strip_prefix("classes")
            .and_then(|s| s.strip_suffix(".dex"))
        else {
            return Ok(());
        };
        let index = if suffix.is_empty() {
            0
        } else if !suffix.bytes().all(|c| c.is_ascii_digit()) {
            return Ok(());
        } else {
            let number = suffix.parse::<usize>().map_err(|_| Bad)?;
            if number < 2 || suffix.starts_with('0') {
                return Err(Bad);
            }
            number - 1
        };
        let slot = self.members.get_mut(index).ok_or(Bad)?;
        if slot.is_some() {
            return Err(Bad);
        }
        *slot = Some(Member {
            offset,
            packed: long(entry, 20)?,
            size: long(entry, 24)?,
            crc: long(entry, 16)? as u32,
            deflated: short(entry, 10)? == 8,
        });
        self.count += 1;
        Ok(())
    }
}

impl<F: FnMut(usize, &mut [u8]) -> Option<usize>> AndroidDex<F> {
    /// Validate ZIP32 records, count and aggregate sizes before reading any
    /// DEX payload. Return the checked manifest and single-use member reader.
    /// The callback must fill each buffer (at most 64 KiB) with the requested
    /// version's bytes and report their exact count. Errors abort the read.
    pub fn open(size: usize, read_at: F) -> Result<(Vec<u8>, Self)> {
        let (manifest, members, _) = Self::checked(size, read_at, NORMAL, false)?;
        Ok((manifest, members))
    }
}

struct Limits {
    size: usize,
    entries: usize,
    directory: usize,
    expanded: usize,
    dex: usize,
}

const NORMAL: Limits = Limits {
    size: MAX_INDEX,
    entries: MAX_INDEX_ENTRIES,
    directory: DIRECTORY_LIMIT,
    expanded: INDEX_EXPANDED,
    dex: TOTAL,
};
const REPORT: Limits = Limits {
    size: MAX_MANIFEST_REPORT,
    entries: REPORT_ENTRIES,
    directory: REPORT_DIRECTORY,
    expanded: REPORT_EXPANDED,
    dex: 64 << 20,
};

/// Inspect only AndroidManifest.xml and classes.dex. No secondary member,
/// resource or native code can be extracted through this result. The
/// caller remains responsible for authentication and version stability.
pub struct AndroidPrimary {
    /// Validated offsets of the original ZIP32 archive.
    pub layout: crate::Layout,
    /// CRC-checked binary manifest.
    pub manifest: Vec<u8>,
    /// CRC-checked primary DEX, at most 16 MiB.
    pub dex: Vec<u8>,
    /// Count of contiguous root DEX entries, including unextracted entries.
    pub files: usize,
}

impl AndroidPrimary {
    /// Use the manifest report's directory limits. All DEX names and
    /// declared sizes must pass the static analysis bounds of 32 files
    /// and 64 MiB aggregate. Only the first DEX is decoded. Each read must
    /// return its exact byte count, up to 64 KiB, from a single version.
    pub fn read_at(
        size: usize,
        read_at: impl FnMut(usize, &mut [u8]) -> Option<usize>,
    ) -> Result<Self> {
        let (manifest, mut members, layout) =
            AndroidDex::<_, 32>::checked(size, read_at, REPORT, false)?;
        Ok(Self {
            layout,
            manifest,
            files: members.files(),
            dex: members.take(1)?,
        })
    }
}

impl<F: FnMut(usize, &mut [u8]) -> Option<usize>, const FILES: usize> AndroidDex<F, FILES> {
    fn empty(size: usize, read_at: F, provider: bool) -> Self {
        Self {
            source: Parts {
                end: size,
                reader: read_at,
                manifest: None,
            },
            count: 0,
            provider: provider.then(Default::default),
            members: [const { None }; FILES],
        }
    }

    fn checked(
        size: usize,
        read_at: F,
        limits: Limits,
        provider: bool,
    ) -> Result<(Vec<u8>, Self, crate::Layout)> {
        if size > limits.size {
            return Err(Error::Limit);
        }
        let mut archive = Self::empty(size, read_at, provider);
        let layout = {
            let (dir, data) = archive.source.directory(limits.entries, limits.directory)?;
            dir.validate(&data, limits.expanded, &mut archive)?.1
        };
        archive.check_members(limits)?;
        let manifest = archive.source.payload()?.ok_or(Bad)?;
        Ok((manifest, archive, layout))
    }

    fn check_members(&self, limits: Limits) -> Result<()> {
        if self.count == 0 {
            return Err(Bad);
        }
        let (mut decoded, mut packed) = (0usize, 0usize);
        for item in &self.members[..self.count] {
            let m = item.as_ref().ok_or(Bad)?;
            if m.size > MAX_DEX || m.packed > MAX_DEX + TRANSFER {
                return Err(Error::Limit);
            }
            decoded += m.size;
            packed += m.packed;
        }
        if decoded > limits.dex || packed > limits.dex + FILES * TRANSFER {
            return Err(Error::Limit);
        }
        Ok(())
    }

    /// Number of contiguous canonical DEX members in this selector.
    pub fn files(&self) -> usize {
        self.count
    }

    /// Fetch a single canonical member by its 1-based DEX number. Each slot
    /// is consumed even on failure. CRC, stream end and output size must all
    /// match. No packed copy of a large compressed DEX is retained.
    pub fn take(&mut self, number: usize) -> Result<Vec<u8>> {
        let m = self
            .members
            .get_mut(number.checked_sub(1).ok_or(Bad)?)
            .and_then(Option::take)
            .ok_or(Bad)?;
        self.extract(&m)
    }

    // Split off the prefix only when a whole aligned page follows it.
    // A partial page still passes through the signed reader's cache.
    fn first_chunk(m: &Member) -> usize {
        let prefix = TRANSFER - m.offset % TRANSFER;
        if m.packed >= prefix + TRANSFER {
            prefix
        } else {
            TRANSFER.min(m.packed)
        }
    }

    fn extract(&mut self, m: &Member) -> Result<Vec<u8>> {
        let mut storage = Vec::new();
        self.extract_into(m, &mut storage)?;
        Ok(storage)
    }

    fn extract_into(&mut self, m: &Member, storage: &mut Vec<u8>) -> Result<()> {
        if !m.deflated && m.packed != m.size {
            return Err(Error::Integrity);
        }
        if !m.deflated {
            // A stored member exposes its destination to the source. No
            // callback may observe another member's decoded bytes.
            let old = storage.len().min(m.size);
            storage[..old].fill(0);
        }
        if storage.len() < m.size {
            storage
                .try_reserve_exact(m.size - storage.len())
                .map_err(|_| Error::Limit)?;
            storage.resize(m.size, 0);
        }
        let out = &mut storage[..m.size];
        if m.deflated {
            // A fresh non-wrapping decoder starts at output offset zero.
            // Back-references cannot precede this member. No partial result
            // reaches the visitor, even if a shorter stream has a valid CRC.
            self.inflate(m, out)?;
        } else {
            let first = Self::first_chunk(m);
            self.source.read(m.offset, &mut out[..first])?;
            self.source.read(m.offset + first, &mut out[first..])?;
        }
        if crc32fast::hash(out) != m.crc {
            return Err(Error::Integrity);
        }
        Ok(())
    }

    fn inflate(&mut self, m: &Member, out: &mut [u8]) -> Result<()> {
        let mut decoder = DecompressorOxide::new();
        let mut input = Vec::new();
        let chunk = TRANSFER.min(m.packed);
        input.try_reserve_exact(chunk).map_err(|_| Error::Limit)?;
        input.resize(chunk, 0);
        let (mut pos, mut filled) = (0usize, 0usize);
        while pos < m.packed {
            let n = if pos == 0 {
                Self::first_chunk(m)
            } else {
                TRANSFER.min(m.packed - pos)
            };
            self.source.read(m.offset + pos, &mut input[..n])?;
            let more = pos + n < m.packed;
            let flags = TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF
                | if more { TINFL_FLAG_HAS_MORE_INPUT } else { 0 };
            let (status, read, written) = decompress(&mut decoder, &input[..n], out, filled, flags);
            if read != n || written > m.size - filled {
                return Err(Error::Integrity);
            }
            pos += read;
            filled += written;
            match status {
                TINFLStatus::NeedsMoreInput if more => {}
                TINFLStatus::Done if !more && filled == m.size => return Ok(()),
                _ => return Err(Error::Integrity),
            }
        }
        Err(Error::Integrity)
    }
}

/// Two bounded passes over canonical DEX members for static analysis. The caller
/// must authenticate the archive independently and serve one immutable version.
/// None of these reads install or authorize an APK.
pub struct AndroidModules<F>(AndroidDex<F, 32>);

impl<F: FnMut(usize, &mut [u8]) -> Option<usize>> AndroidModules<F> {
    /// Check the manifest, directory, and aggregate sizes before reading a DEX.
    /// At most 32 members, 16 MiB per member and 64 MiB in total are accepted.
    /// Every requested range (up to 64 KiB) must return its exact byte count.
    pub fn open(size: usize, read_at: F) -> Result<(Vec<u8>, Self, crate::Layout)> {
        let (manifest, archive, layout) = AndroidDex::checked(size, read_at, REPORT, false)?;
        Ok((manifest, Self(archive), layout))
    }

    /// Perform the same full ZIP validation as [Self::open]. Retain
    /// optional table and XML locations only, without reading payloads.
    pub fn with_provider_files(size: usize, read_at: F) -> Result<(Vec<u8>, Self, crate::Layout)> {
        let (manifest, archive, layout) = AndroidDex::checked(size, read_at, REPORT, true)?;
        Ok((manifest, Self(archive), layout))
    }

    /// Move the bounded, untrusted XML index out once. No index is
    /// available on ordinary reads or if a resource limit was exceeded.
    pub fn take_provider_files(&mut self) -> Option<provider::AndroidProviderFiles> {
        self.0.provider.take().map(|index| *index)
    }

    /// Visit each checked member once, then return only the original primary
    /// allocation. No selective second pass is available on this path.
    /// The visitor borrows exactly the current member and receives its
    /// one-based number and allocation capacity. Secondary members share
    /// one bounded allocation, dropped before return. The caller remains
    /// responsible for authenticating the source and its version.
    pub fn scan_application<E: From<Error>>(
        self,
        mut visit: impl FnMut(usize, &[u8], usize) -> core::result::Result<(), E>,
    ) -> core::result::Result<Vec<u8>, E> {
        self.scan_application_with_primary(|file, body, capacity, _| visit(file, body, capacity))
    }

    /// Like [`Self::scan_application`], with the immutable primary member
    /// available as the fourth argument of every visit. On the first visit
    /// the two slices refer to the same allocation. This allows cross-file
    /// references to be checked without copying bytes or rereading entries.
    /// The caller must still authenticate the entire source before use.
    pub fn scan_application_with_primary<E: From<Error>>(
        mut self,
        mut visit: impl FnMut(usize, &[u8], usize, &[u8]) -> core::result::Result<(), E>,
    ) -> core::result::Result<Vec<u8>, E> {
        let primary = self.0.take(1)?;
        visit(1, &primary, primary.capacity(), &primary)?;
        let count = self.0.files();
        // All sizes passed check_members before the manifest was returned.
        // Reserve once, then grow only the initialized prefix as necessary.
        let largest = self.0.members[1..count]
            .iter()
            .flatten()
            .map(|m| m.size)
            .max()
            .unwrap_or(0);
        let mut secondary = Vec::new();
        secondary
            .try_reserve_exact(largest)
            .map_err(|_| Error::Limit)?;
        for i in 1..count {
            let m = self.0.members[i].take().ok_or(Bad)?;
            self.0.extract_into(&m, &mut secondary)?;
            visit(i + 1, &secondary[..m.size], secondary.capacity(), &primary)?;
        }
        Ok(primary)
    }

    /// Visit all DEX files in numeric order. The callback borrows the sole
    /// decoded member and receives its one-based number and allocation capacity.
    /// A failure drops the reader. On success each member is available for
    /// one additional selective read through the same checked ZIP offsets.
    pub fn scan<E: From<Error>>(
        mut self,
        mut visit: impl FnMut(usize, &[u8], usize) -> core::result::Result<(), E>,
    ) -> core::result::Result<AndroidDex<F, 32>, E> {
        for i in 0..self.0.files() {
            let entry = self.0.members[i].take().ok_or(Bad)?;
            let bytes = self.0.extract(&entry)?;
            self.0.members[i] = Some(entry);
            visit(i + 1, &bytes, bytes.capacity())?;
        }
        Ok(self.0)
    }
}
