//! Single-disk ZIP32. Only entries explicitly requested by the parser are
//! materialized. No archive member is ever extracted to a guest path.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
mod ranges;
pub use ranges::android_manifest_at;
#[cfg(any(test, feature = "sector-headers"))]
pub use ranges::android_manifest_sector_layout_at;
pub use ranges::dex::{AndroidDex, AndroidModulePlan, AndroidModules, AndroidPrimary};
pub use ranges::provider::AndroidProviderFiles;
pub use ranges::{MAX_MANIFEST_REPORT, android_manifest_layout_at, android_manifest_report_at};
pub mod volume;
#[cfg(any(test, feature = "write"))]
mod writer;
#[cfg(any(test, feature = "write"))]
pub use writer::Writer;

use Error::Archive as Bad;

/// Hard upper bound for any borrowed ZIP32 archive.
pub const MAX_ARCHIVE: usize = 8 * 1024 * 1024;

/// Larger on-disk archives may be indexed for metadata only.
/// Index never exposes the general-purpose Archive extraction interface.
pub const MAX_INDEX: usize = 64 * 1024 * 1024;
const INDEX_EXPANDED: usize = 128 * 1024 * 1024;
const MAX_EXPANDED: usize = 24 * 1024 * 1024;
const MAX_ENTRIES: usize = 2048;
// Only Index can exceed the ordinary archive entry count. One fallible
// allocation covers its entire directory, including overlap checks.
const MAX_INDEX_ENTRIES: usize = 5120;
const NAME_BYTES: usize = 240;
const METADATA: usize = 256 * 1024;

fn valid_name(name: &str) -> bool {
    (1..=NAME_BYTES).contains(&name.len())
        && !name.contains(['\\', ':'])
        && !name.chars().any(char::is_control)
        && name
            .strip_suffix('/')
            .unwrap_or(name)
            .split('/')
            .all(|s| !matches!(s, "" | "." | ".."))
}

/// Bounded archive processing failures.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// Invalid directory, file name, size or unsupported compression.
    Archive,
    /// Malformed compressed stream or CRC mismatch.
    Integrity,
    /// A configured resource bound was exceeded.
    Limit,
}
type Result<T> = core::result::Result<T, Error>;
use alloc::{borrow::Cow, vec::Vec};
use miniz_oxide::inflate::{
    TINFLStatus,
    core::{
        DecompressorOxide, decompress, inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF,
    },
};

fn short(input: &[u8], pos: usize) -> Result<usize> {
    let b = input.get(pos..pos + 2).ok_or(Bad)?;
    Ok(u16::from_le_bytes([b[0], b[1]]) as usize)
}

fn long(input: &[u8], pos: usize) -> Result<usize> {
    let b = input.get(pos..pos + 4).ok_or(Bad)?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
}

struct Entry<'a> {
    packed: &'a [u8],
    size: usize,
    crc: u32,
    deflated: bool,
}

/// Maximum number of decoded bytes for a header preview.
pub const HEADER_BYTES: usize = 112;

/// Untrusted preview of a member in a validated ZIP directory. This does
/// not verify a member's CRC, authenticity or executable compatibility.
/// Preview bytes must never be used to authorize or launch a program.
pub struct Header {
    /// Uncompressed length as declared in the ZIP directory.
    pub declared: usize,
    /// At most `HEADER_BYTES` bytes from the start of a member. `None` if
    /// decoding would exceed the separate, fixed header input budget.
    pub prefix: Option<Vec<u8>>,
}

// Names borrow validated UTF-8 from the central directory. Keep two ZIP32
// offsets, not a second slice and copies of the CRC, method and lengths.
struct Record<'a> {
    name: &'a str,
    central: u32,
    end: u32, // exclusive end of the local record, including any descriptor
}

const _: () = assert!(MAX_INDEX_ENTRIES * core::mem::size_of::<Record<'static>>() <= 120 * 1024);

/// Validated ZIP32 directory referencing immutable, untrusted input.
pub struct Archive<'a> {
    bytes: &'a [u8],
    records: Vec<Record<'a>>,
}

/// Checked ZIP32 boundaries for an outer package signature. All offsets
/// refer to the exact byte sequence indexed by the caller. A host
/// reading ranges must keep the source stable throughout the check.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Layout {
    /// Exclusive end of the final local record, including its descriptor.
    pub records_end: usize,
    /// Start of the central directory.
    pub central: usize,
    /// Start of the End of Central Directory record, including its comment.
    pub eocd: usize,
}

/// Read-only directory of a local archive. This has a separate size policy
/// from executable packages. No member is copied when indexing the file.
pub struct Index<'a> {
    archive: Archive<'a>,
}

impl<'a> Index<'a> {
    /// Validate the same names, offsets and headers as Archive. This read-only
    /// directory accepts at most 5120 entries and 128 MiB of declared output.
    pub fn open(bytes: &'a [u8]) -> Result<Self> {
        Self::open_with_layout(bytes).map(|(index, _)| index)
    }

    /// Check the same local records and directory while preserving the original
    /// offsets for outer package signature verification. Does not confer access
    /// to Archive's extraction methods or raise the installation size limit.
    pub fn open_with_layout(bytes: &'a [u8]) -> Result<(Self, Layout)> {
        let (archive, layout) =
            Archive::checked(bytes, MAX_INDEX, INDEX_EXPANDED, MAX_INDEX_ENTRIES)?;
        Ok((Self { archive }, layout))
    }

    /// Enumerate validated names without reading any member contents.
    pub fn names(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.archive.names()
    }

    /// Inspect an unverified header for diagnostics only. At most 4096
    /// bytes of compressed input and 112 bytes of output are processed.
    pub fn header(&self, name: &str) -> Option<Header> {
        self.archive.header(name)
    }

    /// Host diagnostics can inspect one canonical Android DEX member at a time.
    /// This is intentionally unavailable in firmware and bare-metal builds.
    /// The caller supplies its remaining aggregate budget. No caller passes a
    /// path and the normal metadata and installation bounds are unchanged.
    #[cfg(any(unix, windows))]
    pub fn android_dex(&self, number: usize, remaining: usize) -> Result<Option<Vec<u8>>> {
        const MAX: usize = 16 * 1024 * 1024;
        let name = match number {
            1 => alloc::string::String::from("classes.dex"),
            2..=32 => alloc::format!("classes{number}.dex"),
            _ => return Err(Error::Limit),
        };
        self.read_owned(&name, MAX.min(remaining), MAX + 64 * 1024)
    }

    /// Borrow a stored Android resource table for indexed, read-only
    /// previews. Compressed tables still share the small metadata limit.
    /// No other member gets this larger budget. CRC is checked both ways.
    pub fn android_resources(&self) -> Result<Option<Cow<'a, [u8]>>> {
        const NAME: &str = "resources.arsc";
        let Some(entry) = self.archive.entry(NAME)? else {
            return Ok(None);
        };
        if entry.deflated {
            if entry.packed.len() > METADATA + 4096 {
                return Err(Error::Limit);
            }
            return entry.checked_data(METADATA).map(Some);
        }
        entry.checked_data(4 * 1024 * 1024).map(Some)
    }

    /// Read one small metadata entry, checking the compressed size as
    /// well as the inflated size. No unbounded stream can reach inflate.
    pub fn metadata(&self, name: &str) -> Result<Option<Vec<u8>>> {
        self.read_owned(name, METADATA, METADATA + 4096)
    }

    fn read_owned(&self, name: &str, limit: usize, packed: usize) -> Result<Option<Vec<u8>>> {
        let Some(entry) = self.archive.entry(name)? else {
            return Ok(None);
        };
        if entry.packed.len() > packed {
            return Err(Error::Limit);
        }
        entry.owned_data(limit).map(Some)
    }
}

impl<'a> Archive<'a> {
    /// Validate local and central headers, file ranges, metadata and names.
    pub fn open(bytes: &'a [u8]) -> Result<Self> {
        Self::open_with_layout(bytes).map(|(archive, _)| archive)
    }

    /// Return the same validated archive and its checked ZIP boundaries.
    pub fn open_with_layout(bytes: &'a [u8]) -> Result<(Self, Layout)> {
        Self::checked(bytes, MAX_ARCHIVE, MAX_EXPANDED, MAX_ENTRIES)
    }

    fn checked(
        bytes: &'a [u8],
        file_limit: usize,
        total_limit: usize,
        entry_limit: usize,
    ) -> Result<(Self, Layout)> {
        let (archive, layout, _) =
            Self::checked_with(bytes, file_limit, total_limit, entry_limit, |prefix| prefix)?;
        Ok((archive, layout))
    }

    // A caller can observe entries while the same validator checks the
    // archive. Keep the original directory boundary for every prefix.
    fn checked_with<P: ranges::Prefix>(
        bytes: &'a [u8],
        file_limit: usize,
        total_limit: usize,
        entry_limit: usize,
        make: impl FnOnce(&'a [u8]) -> P,
    ) -> Result<(Self, Layout, P)> {
        if bytes.len() > file_limit {
            return Err(Error::Limit);
        }
        let dir = Directory::find(bytes, bytes.len(), entry_limit)?;
        let bytes_in_directory = bytes.get(dir.central..dir.end).ok_or(Bad)?;
        let mut prefix = make(&bytes[..dir.central]);
        let (records, layout) = dir.validate(bytes_in_directory, total_limit, &mut prefix)?;
        Ok((Self { bytes, records }, layout, prefix))
    }
}

struct Directory {
    central: usize,
    end: usize,
    count: usize,
}

impl Directory {
    // The final fixed record and the complete comment are in `bytes`.
    fn find(bytes: &[u8], size: usize, entry_limit: usize) -> Result<Self> {
        let base = size.checked_sub(bytes.len()).ok_or(Bad)?;
        let last = bytes.len().checked_sub(22).ok_or(Bad)?;
        let end = (last.saturating_sub(65535)..=last)
            .rev()
            .find(|&n| &bytes[n..n + 4] == b"PK\x05\x06" && short(bytes, n + 20) == Ok(last - n))
            .ok_or(Bad)?;
        let count = short(bytes, end + 10)?;
        if count > entry_limit {
            return Err(Error::Limit);
        }
        let central = long(bytes, end + 16)?;
        let directory_len = long(bytes, end + 12)?;
        // A valid central record needs 46 fixed bytes and a nonempty name.
        // Reject an impossible count before reserving the directory.
        if count == 0
            || directory_len < count * 47
            || short(bytes, end + 8)? != count
            || long(bytes, end + 4)? != 0
            || central.checked_add(directory_len) != Some(base + end)
        {
            return Err(Bad);
        }
        Ok(Self {
            central,
            end: base + end,
            count,
        })
    }

    // Keep one ZIP validator for both a borrowed file and a seekable
    // source. No payload may be returned until *all* records validate.
    fn validate<'a>(
        self,
        bytes: &'a [u8],
        total_limit: usize,
        prefix: &mut impl ranges::Prefix,
    ) -> Result<(Vec<Record<'a>>, Layout)> {
        let Self {
            central,
            end,
            count,
        } = self;
        let mut pos = 0;
        let mut records = Vec::new();
        records.try_reserve_exact(count).map_err(|_| Error::Limit)?;
        let mut records_end = 0;
        let mut ordered = true;
        let mut total = 0usize;
        for _ in 0..count {
            let directory_at = central + pos;
            let entry = bytes.get(pos..).ok_or(Bad)?;
            if !entry.starts_with(b"PK\x01\x02") || short(entry, 34)? != 0 {
                return Err(Bad);
            }
            let flags = short(entry, 8)?;
            let method = short(entry, 10)?;
            let compressed = long(entry, 20)?;
            let size = long(entry, 24)?;
            let n = short(entry, 28)?;
            let kind = (long(entry, 38)? >> 16) & 0xf000;
            if !(1..=NAME_BYTES).contains(&n)
                || flags & !0x80e != 0
                || !matches!(method, 0 | 8)
                || !matches!(kind, 0 | 0x8000 | 0x4000)
                || (method == 0 && size != compressed)
            {
                return Err(Bad);
            }
            total = total.checked_add(size).ok_or(Error::Limit)?;
            if total > total_limit {
                return Err(Error::Limit);
            }
            let name = core::str::from_utf8(entry.get(46..46 + n).ok_or(Bad)?).map_err(|_| Bad)?;
            if !valid_name(name) || name.ends_with('/') && size != 0 {
                return Err(Bad);
            }
            pos += 46 + n + short(entry, 30)? + short(entry, 32)?;
            let origin = long(entry, 42)?;
            let mut header = [0; 30 + NAME_BYTES];
            let local = prefix.local_header(
                origin,
                &mut header[..30 + n],
                bytes.get(pos..).unwrap_or_default(),
            )?;
            if !local.starts_with(b"PK\x03\x04")
                || short(local, 6)? != flags
                || short(local, 8)? != method
                || short(local, 26)? != n
                || local.get(30..30 + n) != Some(name.as_bytes())
            {
                return Err(Bad);
            }
            let offset = origin.checked_add(30 + n + short(local, 28)?).ok_or(Bad)?;
            let mut stop = offset
                .checked_add(compressed)
                .filter(|&v| v <= central)
                .ok_or(Bad)?;
            if flags & 8 != 0 {
                for i in [0, 4, 8] {
                    let v = long(local, 14 + i)?;
                    if v != 0 && v != long(entry, 16 + i)? {
                        return Err(Bad);
                    }
                }
                // A data descriptor has either 12 bytes or a four-byte
                // signature followed by those same CRC and sizes.
                let mut descriptor = [0; 16];
                let len = (central - stop).min(descriptor.len());
                let data = prefix.read(stop, &mut descriptor[..len])?;
                let start = if long(data, 0)? == 0x08074b50 { 4 } else { 0 };
                if data.get(start..start + 12) != entry.get(16..28) {
                    return Err(Bad);
                }
                stop += start + 12;
            } else if local.get(14..26) != entry.get(16..28) {
                return Err(Bad);
            }
            prefix.member(name, offset, entry)?;
            ordered &= origin >= records_end;
            records_end = stop;
            records.push(Record {
                name,
                central: u32::try_from(directory_at).map_err(|_| Bad)?,
                end: u32::try_from(records_end).map_err(|_| Bad)?,
            });
        }
        if pos != bytes.len() {
            return Err(Bad);
        }
        if !ordered {
            // A central directory need not follow local record order. Valid
            // nonempty, disjoint ranges have the same start and end order.
            // Sort this same buffer in place, then check every boundary.
            records.sort_unstable_by_key(|r| r.end);
            records_end = 0;
            for record in &records {
                if long(bytes, record.central as usize - central + 42)? < records_end {
                    return Err(Bad);
                }
                records_end = record.end as usize;
            }
        }
        records.sort_unstable_by(|a, b| a.name.cmp(b.name));
        if records.windows(2).any(|r| r[0].name == r[1].name) {
            return Err(Bad);
        }
        let layout = Layout {
            records_end,
            central,
            eocd: end,
        };
        Ok((records, layout))
    }
}

impl<'a> Archive<'a> {
    /// Enumerate UTF-8 names with no implicit extraction or I/O.
    pub fn names(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.records.iter().map(|record| record.name)
    }

    // Revisit only previously validated fields in the same immutable slice.
    // With a data descriptor the sizes and CRC come from the central record.
    fn entry(&self, name: &str) -> Result<Option<Entry<'a>>> {
        let Ok(i) = self.records.binary_search_by(|r| r.name.cmp(name)) else {
            return Ok(None);
        };
        let record = &self.records[i];
        let central = self.bytes.get(record.central as usize..).ok_or(Bad)?;
        let origin = long(central, 42)?;
        let local = self.bytes.get(origin..record.end as usize).ok_or(Bad)?;
        let offset = 30 + record.name.len() + short(local, 28)?;
        let stop = offset.checked_add(long(central, 20)?).ok_or(Bad)?;
        Ok(Some(Entry {
            packed: local.get(offset..stop).ok_or(Bad)?,
            size: long(central, 24)?,
            crc: long(central, 16)? as u32,
            deflated: short(central, 10)? == 8,
        }))
    }

    /// Show a small, unverified prefix for diagnostics. Unlike extract,
    /// this never expands a full large entry, verifies CRC or permits a
    /// caller to choose the offset or amount of data processed.
    pub fn header(&self, name: &str) -> Option<Header> {
        let e = self.entry(name).ok()??;
        let n = e.size.min(HEADER_BYTES);
        let prefix = if n == 0 {
            Some(Vec::new())
        } else if e.deflated {
            // Bound both dimensions: even a stream with long empty block
            // runs cannot spend an unbounded amount of work per preview.
            let input = &e.packed[..e.packed.len().min(4096)];
            let mut out = alloc::vec![0; n];
            let (status, read, written) = decompress(
                &mut DecompressorOxide::new(),
                input,
                &mut out,
                0,
                TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF,
            );
            let complete = e.size == n && status == TINFLStatus::Done && read == e.packed.len();
            let partial = e.size > n && status == TINFLStatus::HasMoreOutput;
            (written == n && (complete || partial)).then_some(out)
        } else {
            e.packed.get(..n).map(<[u8]>::to_vec)
        };
        Some(Header {
            declared: e.size,
            prefix,
        })
    }

    /// Validate the complete member's length and CRC within `limit` bytes.
    /// Stored data borrows the original archive. Deflate returns an owned buffer.
    pub fn extract_cow(&self, name: &str, limit: usize) -> Result<Option<Cow<'a, [u8]>>> {
        self.entry(name)?.map(|e| e.checked_data(limit)).transpose()
    }

    /// Check a single entry's length and CRC and decompress up to `limit` bytes.
    pub fn extract(&self, name: &str, limit: usize) -> Result<Option<Vec<u8>>> {
        self.entry(name)?.map(|e| e.owned_data(limit)).transpose()
    }
}

impl<'a> Entry<'a> {
    fn owned_data(&self, limit: usize) -> Result<Vec<u8>> {
        match self.checked_data(limit)? {
            Cow::Owned(data) => Ok(data),
            Cow::Borrowed(data) => {
                // Keep allocation failure recoverable for callers needing a copy.
                let mut out = Vec::new();
                out.try_reserve_exact(data.len())
                    .map_err(|_| Error::Limit)?;
                out.extend_from_slice(data);
                Ok(out)
            }
        }
    }

    fn checked_data(&self, limit: usize) -> Result<Cow<'a, [u8]>> {
        if self.size > limit {
            return Err(Error::Limit);
        }
        let data = if self.deflated {
            let mut out = Vec::new();
            out.try_reserve_exact(self.size).map_err(|_| Error::Limit)?;
            out.resize(self.size, 0);
            let (status, read, written) = decompress(
                &mut DecompressorOxide::new(),
                self.packed,
                &mut out,
                0,
                TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF,
            );
            if status != TINFLStatus::Done || read != self.packed.len() || written != self.size {
                return Err(Error::Integrity);
            }
            Cow::Owned(out)
        } else {
            Cow::Borrowed(self.packed)
        };
        if data.len() != self.size || crc32fast::hash(&data) != self.crc {
            return Err(Error::Integrity);
        }
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    mod dex_ranges;
    mod manifest_ranges;
    mod manifest_sectors;
    use super::*;

    #[test]
    fn checked_views_borrow_only_stored_members_and_preserve_limits_and_crc() {
        let bytes = alloc::vec![0x5a; 8193];
        let packed = miniz_oxide::deflate::compress_to_vec(&bytes, 6);
        for deflated in [false, true] {
            let mut entry = Entry {
                packed: if deflated { &packed } else { &bytes },
                size: bytes.len(),
                crc: crc32fast::hash(&bytes),
                deflated,
            };
            let raw = member("member", &entry);
            let archive = Archive::open(&raw).unwrap();
            assert_eq!(archive.extract_cow("missing", 0), Ok(None));
            let limit = bytes.len();
            assert_eq!(archive.extract_cow("member", limit - 1), Err(Error::Limit));
            let view = archive.extract_cow("member", limit).unwrap().unwrap();
            assert_eq!(view.as_ref(), bytes.as_slice());
            assert_eq!(matches!(view, Cow::Borrowed(_)), !deflated);
            let start = 30 + "member".len();
            let payload = &raw[start..start + entry.packed.len()];
            assert_eq!(core::ptr::eq(view.as_ref(), payload), !deflated);
            let copy = archive.extract("member", limit).unwrap().unwrap();
            assert_eq!(copy, bytes);
            assert_ne!(copy.as_ptr(), payload.as_ptr());

            entry.size += 1;
            assert_eq!(entry.checked_data(limit + 1), Err(Error::Integrity));
            entry.size = limit;
            entry.crc ^= 1;
            let raw = member("member", &entry);
            let archive = Archive::open(&raw).unwrap();
            assert_eq!(archive.extract_cow("member", limit), Err(Error::Integrity));
            assert_eq!(archive.extract("member", limit), Err(Error::Integrity));
        }
    }

    #[test]
    fn checked_view_rejects_extra_bytes_after_complete_deflate_stream() {
        let bytes = b"one member";
        let mut packed = miniz_oxide::deflate::compress_to_vec(bytes, 6);
        packed.push(42);
        let entry = Entry {
            packed: &packed,
            size: bytes.len(),
            crc: crc32fast::hash(bytes),
            deflated: true,
        };
        assert_eq!(entry.checked_data(bytes.len()), Err(Error::Integrity));
    }

    #[test]
    fn headers_only_consume_the_prefix_even_when_the_payload_is_compressed() {
        let bytes: Vec<u8> = (0..9000).map(|i| (i % 251) as u8).collect();
        let packed = miniz_oxide::deflate::compress_to_vec(&bytes, 6);
        for deflated in [false, true] {
            let raw = member(
                "a",
                &Entry {
                    packed: if deflated { &packed } else { &bytes },
                    size: bytes.len(),
                    crc: 0, // intentionally unverified
                    deflated,
                },
            );
            let zip = Archive::open(&raw).unwrap();
            let summary = zip.header("a").unwrap();
            assert_eq!(summary.declared, bytes.len());
            assert_eq!(summary.prefix.as_deref(), Some(&bytes[..HEADER_BYTES]));
            assert!(zip.header("b").is_none());
            assert_eq!(zip.extract("a", bytes.len()), Err(Error::Integrity));
        }
    }

    #[test]
    #[cfg(any(unix, windows))]
    fn android_diagnostic_requires_an_exact_member_crc_and_both_size_limits() {
        let bytes = alloc::vec![80; METADATA + 1];
        let packed = miniz_oxide::deflate::compress_to_vec(&bytes, 6);
        for deflated in [false, true] {
            let mut value = Entry {
                packed: if deflated { &packed } else { &bytes },
                size: bytes.len(),
                crc: crc32fast::hash(&bytes),
                deflated,
            };
            let raw = member("classes.dex", &value);
            let index = Index::open(&raw).unwrap();
            assert_eq!(index.metadata("classes.dex"), Err(Error::Limit));
            assert_eq!(index.android_dex(0, usize::MAX), Err(Error::Limit));
            assert_eq!(index.android_dex(33, usize::MAX), Err(Error::Limit));
            assert_eq!(index.android_dex(2, usize::MAX), Ok(None));
            assert_eq!(index.android_dex(1, METADATA), Err(Error::Limit));
            assert_eq!(
                index.android_dex(1, bytes.len()).unwrap().as_deref(),
                Some(bytes.as_slice())
            );
            value.crc ^= 1;
            let raw = member("classes.dex", &value);
            let index = Index::open(&raw).unwrap();
            assert_eq!(index.android_dex(1, usize::MAX), Err(Error::Integrity));
            value.deflated = true;
            value.size = 16 * 1024 * 1024 + 1;
            let raw = member("classes.dex", &value);
            let index = Index::open(&raw).unwrap();
            assert_eq!(index.android_dex(1, usize::MAX), Err(Error::Limit));
        }
    }

    #[test]
    fn large_resource_previews_borrow_only_the_exact_stored_table_after_crc() {
        let raw = alloc::vec![7; METADATA + 1];
        let mut entry = Entry {
            packed: &raw,
            size: raw.len(),
            crc: crc32fast::hash(&raw),
            deflated: false,
        };
        let nested = member("nested/resources.arsc", &entry);
        assert_eq!(Index::open(&nested).unwrap().android_resources(), Ok(None));
        let name = "resources.arsc";
        let bytes = member(name, &entry);
        let index = Index::open(&bytes).unwrap();
        assert_eq!(index.metadata(name), Err(Error::Limit));
        let view = index.android_resources().unwrap().unwrap();
        let start = 30 + name.len();
        assert!(core::ptr::eq(&*view, &bytes[start..start + raw.len()]));
        let read = |e: &Entry<'_>| {
            let bytes = member(name, e);
            Index::open(&bytes).unwrap().android_resources().map(|_| ())
        };
        entry.deflated = true;
        assert_eq!(read(&entry), Err(Error::Limit));
        entry.deflated = false;
        entry.crc ^= 1;
        assert_eq!(read(&entry), Err(Error::Integrity));
        let large = alloc::vec![0; 4 * 1024 * 1024 + 1];
        entry.packed = &large;
        entry.size = large.len();
        assert_eq!(read(&entry), Err(Error::Limit));
    }

    #[test]
    fn empty_or_unreadable_streams_never_supply_truncated_header_data() {
        for (name, size, packed) in [("bad", 512, &[0, 1][..]), ("small", 0, &[][..])] {
            let bytes = member(
                name,
                &Entry {
                    packed,
                    size,
                    crc: 0,
                    deflated: true,
                },
            );
            let zip = Index::open(&bytes).unwrap();
            assert_eq!(zip.header(name).unwrap().prefix, (size == 0).then(Vec::new));
        }
    }

    #[test]
    fn read_only_index_preserves_all_outer_signature_boundaries() {
        let mut bytes = archive("AndroidManifest.xml");
        let (_, expected) = Archive::open_with_layout(&bytes).unwrap();
        let (_, got) = Index::open_with_layout(&bytes).unwrap();
        assert_eq!(got.records_end, expected.records_end);
        assert_eq!(got.central, expected.central);
        assert_eq!(got.eocd, expected.eocd);
        bytes.pop();
        assert!(Index::open_with_layout(&bytes).is_err());
    }

    // ZIP32 test input, independent of the writer's count and path checks.
    #[derive(Default)]
    struct Fixture {
        body: Vec<u8>,
        directory: Vec<u8>,
        count: u16,
    }

    impl Fixture {
        fn push(&mut self, name: &str, entry: &Entry<'_>) {
            let at = self.body.len();
            self.body.extend_from_slice(b"PK\x03\x04");
            let method = if entry.deflated { 8 } else { 0 };
            self.body
                .extend_from_slice(&[20, 0, 0, 0, method, 0, 0, 0, 0, 0]);
            self.body.extend_from_slice(&entry.crc.to_le_bytes());
            self.body
                .extend_from_slice(&(entry.packed.len() as u32).to_le_bytes());
            self.body
                .extend_from_slice(&(entry.size as u32).to_le_bytes());
            self.body
                .extend_from_slice(&(name.len() as u16).to_le_bytes());
            self.body.extend_from_slice(&[0; 2]);
            self.directory.extend_from_slice(b"PK\x01\x02\x14\x00");
            self.directory.extend_from_slice(&self.body[at + 4..]);
            self.directory.extend_from_slice(&[0; 10]);
            self.directory.extend_from_slice(&(at as u32).to_le_bytes());
            self.directory.extend_from_slice(name.as_bytes());
            self.body.extend_from_slice(name.as_bytes());
            self.body.extend_from_slice(entry.packed);
            self.count += 1;
        }

        fn finish(mut self) -> Vec<u8> {
            let start = self.body.len();
            self.body.extend_from_slice(&self.directory);
            self.body.extend_from_slice(b"PK\x05\x06");
            self.body.extend_from_slice(&[0; 4]);
            self.body.extend_from_slice(&self.count.to_le_bytes());
            self.body.extend_from_slice(&self.count.to_le_bytes());
            self.body
                .extend_from_slice(&(self.directory.len() as u32).to_le_bytes());
            self.body.extend_from_slice(&(start as u32).to_le_bytes());
            self.body.extend_from_slice(&[0; 2]);
            self.body
        }
    }

    fn member(name: &str, entry: &Entry<'_>) -> Vec<u8> {
        let mut fixture = Fixture::default();
        fixture.push(name, entry);
        fixture.finish()
    }

    fn stored(data: &[u8]) -> Entry<'_> {
        Entry {
            packed: data,
            size: data.len(),
            crc: crc32fast::hash(data),
            deflated: false,
        }
    }

    fn archive(name: &str) -> Vec<u8> {
        member(name, &stored(&[]))
    }

    #[test]
    fn compact_index_count_and_memory_are_separate_from_archive_admission() {
        let build = |count| {
            let mut fixture = Fixture::default();
            for i in (0..count).rev() {
                fixture.push(&alloc::format!("item{i:04}"), &stored(&[42]));
            }
            fixture.finish()
        };
        let bytes = build(MAX_INDEX_ENTRIES);
        assert!(matches!(Archive::open(&bytes), Err(Error::Limit)));
        let index = Index::open(&bytes).unwrap();
        assert_eq!(index.names().count(), MAX_INDEX_ENTRIES);
        assert_eq!(index.names().next(), Some("item0000"));
        assert_eq!(index.names().last(), Some("item5119"));
        assert_eq!(index.metadata("item4888").unwrap().unwrap(), [42]);
        let record_size = core::mem::size_of::<Record<'_>>();
        assert!(index.archive.records.capacity() * record_size <= 120 * 1024);
        assert!(matches!(
            Index::open(&build(MAX_INDEX_ENTRIES + 1)),
            Err(Error::Limit)
        ));

        // The larger directory budget must not hide a late malformed record.
        let mut invalid = bytes;
        let last = invalid.len() - 22 - (46 + "item0000".len());
        invalid[last + 46] = b'/';
        let local = long(&invalid, last + 42).unwrap();
        invalid[local + 30] = b'/';
        assert!(matches!(Index::open(&invalid), Err(Error::Archive)));
    }

    #[test]
    fn compact_index_orders_by_name_after_validating_every_physical_range() {
        for shuffled in [false, true] {
            let make = |last| {
                let mut fixture = Fixture::default();
                for (name, data) in [("c", b'3'), ("a", b'1'), (last, b'2')] {
                    fixture.push(name, &stored(&[data]));
                }
                if shuffled {
                    fixture.directory.rotate_left(47);
                }
                fixture
            };
            let mut fixture = make("b");
            let end = fixture.body.len();
            fixture.body.extend_from_slice(&[0; 16]); // gap before central directory
            let bytes = fixture.finish();
            let (index, layout) = Index::open_with_layout(&bytes).unwrap();
            assert_eq!(layout.records_end, end);
            assert_eq!(layout.central, end + 16);
            assert!(index.names().eq(["a", "b", "c"]));
            assert_eq!(index.metadata("c").unwrap().unwrap().as_slice(), b"3");
            let duplicate = make("c").finish();
            assert!(matches!(Index::open(&duplicate), Err(Error::Archive)));
            let mut overlap = make("b");
            // The first member includes one byte of the next local header.
            let directory_at = if shuffled { 94 } else { 0 };
            for offset in [0, 4] {
                overlap.body[18 + offset] = 2;
                overlap.directory[directory_at + 20 + offset] = 2;
            }
            let bytes = overlap.finish();
            assert!(matches!(Index::open(&bytes), Err(Error::Archive)));
            assert!(matches!(Archive::open(&bytes), Err(Error::Archive)));
        }
    }

    #[test]
    fn compact_index_revisits_payload_after_extra_fields_and_data_descriptors() {
        for signed in [false, true] {
            let mut fixture = Fixture::default();
            fixture.push("a", &stored(b"hello"));
            fixture.body[6] = 8;
            fixture.directory[8] = 8;
            fixture.body[14..26].fill(0);
            fixture.body[28] = 4;
            fixture.body.splice(31..31, [0x12, 0x34, 0, 0]);
            if signed {
                fixture.body.extend_from_slice(b"PK\x07\x08");
            }
            fixture.body.extend_from_slice(&fixture.directory[16..28]);
            let end = fixture.body.len();
            let mut bytes = fixture.finish();
            let (zip, layout) = Index::open_with_layout(&bytes).unwrap();
            assert_eq!(layout.records_end, end);
            assert_eq!(zip.metadata("a").unwrap().unwrap().as_slice(), b"hello");
            bytes[end - 1] ^= 1;
            assert!(matches!(Index::open(&bytes), Err(Error::Archive)));
        }
    }

    #[test]
    fn explicit_extract_distinguishes_empty_missing_and_malformed() {
        let bytes = archive("assets/icon");
        let z = Archive::open(&bytes).unwrap();
        assert_eq!(z.names().next(), Some("assets/icon"));
        assert_eq!(z.extract("assets/icon", 0), Ok(Some(Vec::new())));
        assert_eq!(z.extract("missing", 0), Ok(None));
        for len in 0..bytes.len() {
            assert!(Archive::open(&bytes[..len]).is_err())
        }
        for name in [
            "",
            "/absolute",
            "./local",
            "a//b",
            "../parent",
            "a\\b",
            "x:\n",
        ] {
            assert!(Archive::open(&archive(name)).is_err())
        }
    }

    #[test]
    fn crc_directory_and_member_identity_are_checked_separately() {
        let mut data = archive("small");
        let start = 35;
        data[14] = 1;
        assert!(Archive::open(&data).is_err());
        data[start + 16] = 1;
        assert_eq!(
            Archive::open(&data).unwrap().extract("small", 1),
            Err(Error::Integrity)
        );
        let data = archive("small");
        for offset in [
            30,
            start + 46,
            start + 42,
            start + 34,
            data.len() - 18,
            data.len() - 6,
        ] {
            let mut edited = data.clone();
            edited[offset] ^= 1;
            assert!(Archive::open(&edited).is_err(), "offset {offset}")
        }
    }
}
