//! Bounded, unauthenticated manifest reads. Borrowed ZIP parsers use the
//! same directory walk with direct slices. A range source never becomes
//! an Archive or exposes an installation or execution handle.
pub(super) mod dex;
pub(super) mod provider;
#[cfg(any(test, feature = "sector-headers"))]
mod sectors;
use super::{
    Bad, Directory, Entry, Error, INDEX_EXPANDED, MAX_INDEX, MAX_INDEX_ENTRIES, METADATA, Result,
    long, short,
};
use alloc::{borrow::Cow, vec::Vec};

const DIRECTORY_LIMIT: usize = 2 << 20;
const TRANSFER: usize = 64 * 1024;

// Every prefix read is restricted to the bytes before the directory.
pub(super) trait Prefix {
    fn read<'a>(&'a mut self, offset: usize, scratch: &'a mut [u8]) -> Result<&'a [u8]>;
    // The remaining directory supplies optional location hints only. The
    // caller still validates every entry and its original local header.
    fn local_header<'a>(
        &'a mut self,
        offset: usize,
        scratch: &'a mut [u8],
        _following: &[u8],
    ) -> Result<&'a [u8]> {
        self.read(offset, scratch)
    }

    fn member(&mut self, _name: &str, _offset: usize, _entry: &[u8]) -> Result<()> {
        Ok(())
    }
}

impl Prefix for &[u8] {
    #[inline]
    fn read<'a>(&'a mut self, offset: usize, scratch: &'a mut [u8]) -> Result<&'a [u8]> {
        self.get(offset..offset.checked_add(scratch.len()).ok_or(Bad)?)
            .ok_or(Bad)
    }
}

#[derive(Clone)]
struct Member {
    offset: usize,
    packed: usize,
    size: usize,
    crc: u32,
    deflated: bool,
}

struct Parts<F> {
    end: usize,
    reader: F,
    manifest: Option<Member>,
}

impl<F: FnMut(usize, &mut [u8]) -> Option<usize>> Prefix for Parts<F> {
    fn read<'a>(&'a mut self, offset: usize, scratch: &'a mut [u8]) -> Result<&'a [u8]> {
        if offset
            .checked_add(scratch.len())
            .is_none_or(|n| n > self.end)
        {
            return Err(Bad);
        }
        let mut at = offset;
        for chunk in scratch.chunks_mut(TRANSFER) {
            if (self.reader)(at, chunk) != Some(chunk.len()) {
                return Err(Bad);
            }
            at += chunk.len();
        }
        Ok(scratch)
    }

    fn member(&mut self, name: &str, offset: usize, entry: &[u8]) -> Result<()> {
        if name == "AndroidManifest.xml" {
            self.manifest = Some(Member {
                offset,
                packed: long(entry, 20)?,
                size: long(entry, 24)?,
                crc: long(entry, 16)? as u32,
                deflated: short(entry, 10)? == 8,
            });
        }
        Ok(())
    }
}

impl<F: FnMut(usize, &mut [u8]) -> Option<usize>> Parts<F> {
    fn bytes(&mut self, at: usize, len: usize) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        out.try_reserve_exact(len).map_err(|_| Error::Limit)?;
        out.resize(len, 0);
        self.read(at, &mut out)?;
        Ok(out)
    }

    fn locate(&mut self, entries: usize) -> Result<Directory> {
        let mut fixed = [0; 22];
        let last = self.end.checked_sub(fixed.len()).ok_or(Bad)?;
        self.read(last, &mut fixed)?;
        // Nearly all APKs have no ZIP comment. Avoid reading up to 64 KiB
        // at the end of the file unless a longer search is necessary.
        if fixed.starts_with(b"PK\x05\x06") && short(&fixed, 20)? == 0 {
            return Directory::find(&fixed, self.end, entries);
        }
        let start = last.saturating_sub(u16::MAX as usize);
        let tail = self.bytes(start, self.end - start)?;
        Directory::find(&tail, self.end, entries)
    }

    fn directory(&mut self, entries: usize, limit: usize) -> Result<(Directory, Vec<u8>)> {
        let dir = self.locate(entries)?;
        let len = dir.end - dir.central;
        if len > limit {
            return Err(Error::Limit);
        }
        let data = self.bytes(dir.central, len)?;
        self.end = dir.central;
        Ok((dir, data))
    }

    fn manifest(mut self) -> Result<Option<Vec<u8>>> {
        {
            let (dir, data) = self.directory(MAX_INDEX_ENTRIES, DIRECTORY_LIMIT)?;
            dir.validate(&data, INDEX_EXPANDED, &mut self)?;
        }
        // Directory bytes and sorting workspace have been released.
        self.payload()
    }

    fn payload(&mut self) -> Result<Option<Vec<u8>>> {
        let Some(m) = self.manifest.take() else {
            return Ok(None);
        };
        if m.packed > METADATA + 4096 || m.size > METADATA {
            return Err(Error::Limit);
        }
        let data = self.bytes(m.offset, m.packed)?;
        let entry = Entry {
            packed: &data,
            size: m.size,
            crc: m.crc,
            deflated: m.deflated,
        };
        Ok(Some(match entry.checked_data(METADATA)? {
            Cow::Borrowed(_) => data,
            Cow::Owned(bytes) => bytes,
        }))
    }
}

/// Read only AndroidManifest.xml from a stable, untrusted file version.
/// Every callback must fill the output and return its exact byte count.
/// A failed or short read rejects the result. Individual transfers are
/// at most 64 KiB, and central-directory storage is limited to 2 MiB.
/// The size, count, declared output and metadata limits of [super::Index]
/// still apply. The ZIP directory and manifest CRC are checked, not the
/// publisher, other payloads or code. Never use this for authorization.
pub fn android_manifest_at(
    size: usize,
    read_at: impl FnMut(usize, &mut [u8]) -> Option<usize>,
) -> Result<Option<Vec<u8>>> {
    if size > MAX_INDEX {
        return Err(Error::Limit);
    }
    Parts {
        end: size,
        reader: read_at,
        manifest: None,
    }
    .manifest()
}

/// Ceiling for a seekable APK manifest report. This does not
/// change the limits of a borrowed Index or an installable archive.
pub const MAX_MANIFEST_REPORT: usize = 512 * 1024 * 1024;
const REPORT_ENTRIES: usize = 32_768;
const REPORT_DIRECTORY: usize = 4 * 1024 * 1024;
const REPORT_EXPANDED: usize = 2 * MAX_MANIFEST_REPORT;

/// Inspect the binary manifest and validated entry names of one stable
/// ZIP32 file. The callback receives no extraction handle.
/// Like [android_manifest_at], all local headers and descriptors are
/// checked, but only the manifest payload is decoded and CRC-checked.
/// The publisher, code and other payloads remain unverified.
///
/// No more than 32,768 directory records, 4 MiB of directory data or
/// 1 GiB of declared output are accepted. Each read is at most 64 KiB.
/// Manifest storage and decompression retain the normal metadata limits.
pub fn android_manifest_report_at<T>(
    size: usize,
    read_at: impl FnMut(usize, &mut [u8]) -> Option<usize>,
    report: impl FnOnce(&[u8], &mut dyn Iterator<Item = &str>) -> T,
) -> Result<Option<T>> {
    Ok(android_manifest_layout_at(size, read_at, report)?.map(|(result, _)| result))
}

/// Return the same bounded report as [android_manifest_report_at] together
/// with the validated ZIP32 offsets for an independent signature check.
/// Offsets alone do not authenticate the contents. The source must remain
/// unchanged until the caller has finished reading the signed sections.
pub fn android_manifest_layout_at<T>(
    size: usize,
    read_at: impl FnMut(usize, &mut [u8]) -> Option<usize>,
    report: impl FnOnce(&[u8], &mut dyn Iterator<Item = &str>) -> T,
) -> Result<Option<(T, super::Layout)>> {
    layout(size, read_at, report, false)
}

/// Validate the same report as [android_manifest_layout_at] on an immutable
/// 512-byte sector device. A temporary 16 KiB window combines overlapping
/// or adjacent local-header sectors. A request may include padding within
/// a required sector. No header, descriptor or manifest check is skipped.
/// The window is released before this function returns. As with the byte
/// reader, only a separate signature check can authenticate the data.
#[cfg(any(test, feature = "sector-headers"))]
pub fn android_manifest_sector_layout_at<T>(
    size: usize,
    read_at: impl FnMut(usize, &mut [u8]) -> Option<usize>,
    report: impl FnOnce(&[u8], &mut dyn Iterator<Item = &str>) -> T,
) -> Result<Option<(T, super::Layout)>> {
    layout(size, read_at, report, true)
}

fn layout<T>(
    size: usize,
    read_at: impl FnMut(usize, &mut [u8]) -> Option<usize>,
    report: impl FnOnce(&[u8], &mut dyn Iterator<Item = &str>) -> T,
    sectors: bool,
) -> Result<Option<(T, super::Layout)>> {
    if size > MAX_MANIFEST_REPORT {
        return Err(Error::Limit);
    }
    let mut parts = Parts {
        end: size,
        reader: read_at,
        manifest: None,
    };
    let (dir, data) = parts.directory(REPORT_ENTRIES, REPORT_DIRECTORY)?;
    let (records, layout) = match sectors {
        #[cfg(any(test, feature = "sector-headers"))]
        true => dir.validate(
            &data,
            REPORT_EXPANDED,
            &mut sectors::Headers::new(&mut parts)?,
        )?,
        _ => dir.validate(&data, REPORT_EXPANDED, &mut parts)?,
    };
    let Some(raw) = parts.payload()? else {
        return Ok(None);
    };
    let mut names = records.iter().map(|r| r.name);
    Ok(Some((report(&raw, &mut names), layout)))
}
