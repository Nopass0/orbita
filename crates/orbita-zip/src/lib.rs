//! Single-disk ZIP32. Only entries explicitly requested by the parser are
//! materialized. No archive member is ever extracted to a guest path.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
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
const MAX_EXPANDED: usize = 24 * 1024 * 1024;
const MAX_ENTRIES: usize = 2048;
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
use alloc::{borrow::Cow, collections::BTreeMap, vec::Vec};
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

/// Validated ZIP32 directory referencing immutable, untrusted input.
pub struct Archive<'a>(BTreeMap<&'a str, Entry<'a>>);

/// Checked ZIP32 boundaries for an outer package signature. All offsets
/// refer to the exact slice passed to [Archive::open_with_layout] or
/// [Index::open_with_layout].
#[derive(Clone, Copy, Debug)]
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
    /// Validate the same names, offsets, bounds and headers as Archive.
    pub fn open(bytes: &'a [u8]) -> Result<Self> {
        Self::open_with_layout(bytes).map(|(index, _)| index)
    }

    /// Check the same local records and directory while preserving the original
    /// offsets for outer package signature verification. Does not confer access
    /// to Archive's extraction methods or raise the installation size limit.
    pub fn open_with_layout(bytes: &'a [u8]) -> Result<(Self, Layout)> {
        let (archive, layout) = Archive::checked(bytes, MAX_INDEX, 128 * 1024 * 1024)?;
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
        if self
            .archive
            .0
            .get(name.as_str())
            .is_some_and(|e| e.packed.len() > MAX + 64 * 1024)
        {
            return Err(Error::Limit);
        }
        self.archive.extract(&name, MAX.min(remaining))
    }

    /// Borrow a stored Android resource table for indexed, read-only
    /// previews. Compressed tables still share the small metadata limit.
    /// No other member gets this larger budget. CRC is checked both ways.
    pub fn android_resources(&self) -> Result<Option<Cow<'a, [u8]>>> {
        const NAME: &str = "resources.arsc";
        let Some(entry) = self.archive.0.get(NAME) else {
            return Ok(None);
        };
        if entry.deflated {
            return Ok(self.metadata(NAME)?.map(Cow::Owned));
        }
        entry.checked_data(4 * 1024 * 1024).map(Some)
    }

    /// Read one small metadata entry, checking the compressed size as
    /// well as the inflated size. No unbounded stream can reach inflate.
    pub fn metadata(&self, name: &str) -> Result<Option<Vec<u8>>> {
        if self
            .archive
            .0
            .get(name)
            .is_some_and(|e| e.packed.len() > METADATA + 4096)
        {
            return Err(Error::Limit);
        }
        self.archive.extract(name, METADATA)
    }
}

impl<'a> Archive<'a> {
    /// Validate local and central headers, file ranges, metadata and names.
    pub fn open(bytes: &'a [u8]) -> Result<Self> {
        Self::open_with_layout(bytes).map(|(archive, _)| archive)
    }

    /// Return the same validated archive and its checked ZIP boundaries.
    pub fn open_with_layout(bytes: &'a [u8]) -> Result<(Self, Layout)> {
        Self::checked(bytes, MAX_ARCHIVE, MAX_EXPANDED)
    }

    fn checked(bytes: &'a [u8], file_limit: usize, total_limit: usize) -> Result<(Self, Layout)> {
        if bytes.len() > file_limit {
            return Err(Error::Limit);
        }
        let last = bytes.len().checked_sub(22).ok_or(Bad)?;
        let end = (last.saturating_sub(65535)..=last)
            .rev()
            .find(|&n| &bytes[n..n + 4] == b"PK\x05\x06" && short(bytes, n + 20) == Ok(last - n))
            .ok_or(Bad)?;
        let count = short(bytes, end + 10)?;
        if count > MAX_ENTRIES {
            return Err(Error::Limit);
        }
        let mut pos = long(bytes, end + 16)?;
        let central = pos;
        if count == 0
            || short(bytes, end + 8)? != count
            || long(bytes, end + 4)? != 0
            || pos.checked_add(long(bytes, end + 12)?) != Some(end)
        {
            return Err(Bad);
        }
        let prefix = bytes.get(..central).ok_or(Bad)?;
        let mut files = BTreeMap::new();
        let mut ranges = Vec::with_capacity(count);
        let mut total = 0usize;
        for _ in 0..count {
            let entry = bytes.get(pos..end).ok_or(Bad)?;
            if !entry.starts_with(b"PK\x01\x02") || short(entry, 34)? != 0 {
                return Err(Bad);
            }
            let flags = short(entry, 8)?;
            let method = short(entry, 10)?;
            let crc = long(entry, 16)?;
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
            let local = prefix.get(origin..).ok_or(Bad)?;
            if !local.starts_with(b"PK\x03\x04")
                || short(local, 6)? != flags
                || short(local, 8)? != method
                || short(local, 26)? != n
                || local.get(30..30 + n) != Some(name.as_bytes())
            {
                return Err(Bad);
            }
            let offset = 30 + n + short(local, 28)?;
            let mut stop = offset.checked_add(compressed).ok_or(Bad)?;
            let packed = local.get(offset..stop).ok_or(Bad)?;
            if flags & 8 != 0 {
                let signature = long(local, stop)? == 0x08074b50;
                if signature {
                    stop += 4;
                }
                if local.get(stop..stop + 12) != entry.get(16..28) {
                    return Err(Bad);
                }
                stop += 12;
                for i in [0, 4, 8] {
                    let v = long(local, 14 + i)?;
                    if v != 0 && v != long(entry, 16 + i)? {
                        return Err(Bad);
                    }
                }
            } else if local.get(14..26) != entry.get(16..28) {
                return Err(Bad);
            }
            ranges.push((origin, origin + stop));
            let record = Entry {
                packed,
                size,
                crc: crc as u32,
                deflated: method == 8,
            };
            if files.insert(name, record).is_some() {
                return Err(Bad);
            }
        }
        ranges.sort_unstable();
        if pos != end || ranges.windows(2).any(|r| r[0].1 > r[1].0) {
            return Err(Bad);
        }
        let layout = Layout {
            records_end: ranges.last().ok_or(Bad)?.1,
            central,
            eocd: end,
        };
        Ok((Self(files), layout))
    }

    /// Enumerate UTF-8 names with no implicit extraction or I/O.
    pub fn names(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.0.keys().copied()
    }

    /// Show a small, unverified prefix for diagnostics. Unlike extract,
    /// this never expands a full large entry, verifies CRC or permits a
    /// caller to choose the offset or amount of data processed.
    pub fn header(&self, name: &str) -> Option<Header> {
        let e = self.0.get(name)?;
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
        self.0.get(name).map(|e| e.checked_data(limit)).transpose()
    }

    /// Check a single entry's length and CRC and decompress up to `limit` bytes.
    pub fn extract(&self, name: &str, limit: usize) -> Result<Option<Vec<u8>>> {
        match self.extract_cow(name, limit)? {
            None => Ok(None),
            Some(Cow::Owned(data)) => Ok(Some(data)),
            Some(Cow::Borrowed(data)) => {
                // Keep allocation failure recoverable for callers needing a copy.
                let mut out = Vec::new();
                out.try_reserve_exact(data.len())
                    .map_err(|_| Error::Limit)?;
                out.extend_from_slice(data);
                Ok(Some(out))
            }
        }
    }
}

impl<'a> Entry<'a> {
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
    use super::*;

    #[test]
    fn checked_views_borrow_only_stored_members_and_preserve_limits_and_crc() {
        let bytes = alloc::vec![0x5a; 8193];
        let packed = miniz_oxide::deflate::compress_to_vec(&bytes, 6);
        for deflated in [false, true] {
            let mut archive = Archive(BTreeMap::new());
            archive.0.insert(
                "member",
                Entry {
                    packed: if deflated { &packed } else { &bytes },
                    size: bytes.len(),
                    crc: crc32fast::hash(&bytes),
                    deflated,
                },
            );
            assert_eq!(archive.extract_cow("missing", 0), Ok(None));
            let limit = bytes.len();
            assert_eq!(archive.extract_cow("member", limit - 1), Err(Error::Limit));
            let view = archive.extract_cow("member", limit).unwrap().unwrap();
            assert_eq!(view.as_ref(), bytes.as_slice());
            assert_eq!(matches!(view, Cow::Borrowed(_)), !deflated);
            assert_eq!(core::ptr::eq(view.as_ref(), bytes.as_slice()), !deflated);
            let copy = archive.extract("member", limit).unwrap().unwrap();
            assert_eq!(copy, bytes);
            assert_ne!(copy.as_ptr(), bytes.as_ptr());

            archive.0.get_mut("member").unwrap().size += 1;
            assert_eq!(
                archive.extract_cow("member", limit + 1),
                Err(Error::Integrity)
            );
            archive.0.get_mut("member").unwrap().size = limit;
            archive.0.get_mut("member").unwrap().crc ^= 1;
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
            let mut entries = BTreeMap::new();
            entries.insert(
                "a",
                Entry {
                    packed: if deflated { &packed } else { &bytes },
                    size: bytes.len(),
                    crc: 0, // intentionally unverified
                    deflated,
                },
            );
            let zip = Archive(entries);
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
            let value = Entry {
                packed: if deflated { &packed } else { &bytes },
                size: bytes.len(),
                crc: crc32fast::hash(&bytes),
                deflated,
            };
            let mut archive = Archive(BTreeMap::new());
            archive.0.insert("classes.dex", value);
            let mut index = Index { archive };
            assert_eq!(index.metadata("classes.dex"), Err(Error::Limit));
            assert_eq!(index.android_dex(0, usize::MAX), Err(Error::Limit));
            assert_eq!(index.android_dex(33, usize::MAX), Err(Error::Limit));
            assert_eq!(index.android_dex(2, usize::MAX), Ok(None));
            assert_eq!(index.android_dex(1, METADATA), Err(Error::Limit));
            assert_eq!(
                index.android_dex(1, bytes.len()).unwrap().as_deref(),
                Some(bytes.as_slice())
            );
            index.archive.0.get_mut("classes.dex").unwrap().crc ^= 1;
            assert_eq!(index.android_dex(1, usize::MAX), Err(Error::Integrity));
            index.archive.0.get_mut("classes.dex").unwrap().size = 16 * 1024 * 1024 + 1;
            assert_eq!(index.android_dex(1, usize::MAX), Err(Error::Limit));
        }
    }

    #[test]
    fn large_resource_previews_borrow_only_the_exact_stored_table_after_crc() {
        let raw = alloc::vec![7; METADATA + 1];
        let mut index = Index {
            archive: Archive(BTreeMap::new()),
        };
        let entry = || Entry {
            packed: &raw,
            size: raw.len(),
            crc: crc32fast::hash(&raw),
            deflated: false,
        };
        index.archive.0.insert("nested/resources.arsc", entry());
        assert_eq!(index.android_resources(), Ok(None));
        index.archive.0.insert("resources.arsc", entry());
        assert_eq!(index.metadata("resources.arsc"), Err(Error::Limit));
        let view = index.android_resources().unwrap().unwrap();
        assert!(core::ptr::eq(&*view, raw.as_slice()));
        fn resource<'a, 'b>(i: &'a mut Index<'b>) -> &'a mut Entry<'b> {
            i.archive.0.get_mut("resources.arsc").unwrap()
        }
        resource(&mut index).deflated = true;
        assert_eq!(index.android_resources(), Err(Error::Limit));
        resource(&mut index).deflated = false;
        resource(&mut index).crc ^= 1;
        assert_eq!(index.android_resources(), Err(Error::Integrity));
        resource(&mut index).size = 4 * 1024 * 1024 + 1;
        assert_eq!(index.android_resources(), Err(Error::Limit));
    }

    #[test]
    fn empty_or_unreadable_streams_never_supply_truncated_header_data() {
        let mut entries = BTreeMap::new();
        for (name, size, packed) in [("bad", 512, &[0, 1][..]), ("small", 0, &[][..])] {
            entries.insert(
                name,
                Entry {
                    packed,
                    size,
                    crc: 0,
                    deflated: true,
                },
            );
        }
        let zip = Index {
            archive: Archive(entries),
        };
        assert!(zip.header("bad").unwrap().prefix.is_none());
        assert_eq!(zip.header("small").unwrap().prefix, Some(Vec::new()));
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

    // A self-contained ZIP32 file with one stored, zero-length member.
    fn archive(name: &str) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&[0; 20]);
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&[0; 2]);
        out.extend_from_slice(name.as_bytes());
        let start = out.len();
        out.extend_from_slice(b"PK\x01\x02");
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_within(4..30);
        out.extend_from_slice(&[0; 14]);
        out.extend_from_slice(name.as_bytes());
        let size = out.len() - start;
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&[1, 0, 1, 0]);
        out.extend_from_slice(&(size as u32).to_le_bytes());
        out.extend_from_slice(&(start as u32).to_le_bytes());
        out.extend_from_slice(&[0; 2]);
        out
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
