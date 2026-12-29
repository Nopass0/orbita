//! One pass over local ZIP records, then only manifest and DEX payloads.
//! No filesystem paths, authentication or execution capabilities.
use super::*;
use crate::{DecompressorOxide, TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF, TINFLStatus, decompress};
use miniz_oxide::inflate::core::inflate_flags::TINFL_FLAG_HAS_MORE_INPUT;

const MAX_FILES: usize = 4;
const MAX_DEX: usize = 16 << 20;
const TOTAL: usize = 24 << 20;

/// Bounded read-only selector for canonical root DEX files of one stable APK.
/// Only the manifest and DEX members can be opened. The package signature,
/// resources, native libraries and execution policy remain unchecked.
pub struct AndroidDex<F> {
    source: Parts<F>,
    members: [Option<Member>; MAX_FILES],
    count: usize,
}

impl<F: FnMut(usize, &mut [u8]) -> Option<usize>> Prefix for AndroidDex<F> {
    fn read<'a>(&'a mut self, at: usize, out: &'a mut [u8]) -> Result<&'a [u8]> {
        self.source.read(at, out)
    }

    fn member(&mut self, name: &str, offset: usize, entry: &[u8]) -> Result<()> {
        self.source.member(name, offset, entry)?;
        let Some(suffix) = name
            .strip_prefix("classes")
            .and_then(|s| s.strip_suffix(".dex"))
        else {
            return Ok(());
        };
        let index = match suffix {
            "" => 0,
            "2" => 1,
            "3" => 2,
            "4" => 3,
            _ if suffix.bytes().all(|c| c.is_ascii_digit()) => return Err(Bad),
            _ => return Ok(()),
        };
        let slot = &mut self.members[index];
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
        if size > MAX_INDEX {
            return Err(Error::Limit);
        }
        let mut archive = Self {
            source: Parts {
                end: size,
                reader: read_at,
                manifest: None,
            },
            count: 0,
            members: [const { None }; MAX_FILES],
        };
        {
            let (dir, data) = archive
                .source
                .directory(MAX_INDEX_ENTRIES, DIRECTORY_LIMIT)?;
            dir.validate(&data, INDEX_EXPANDED, &mut archive)?;
        }
        if archive.count == 0 {
            return Err(Bad);
        }
        let (mut decoded, mut packed) = (0usize, 0usize);
        for item in &archive.members[..archive.count] {
            let m = item.as_ref().ok_or(Bad)?;
            if m.size > MAX_DEX || m.packed > MAX_DEX + TRANSFER {
                return Err(Error::Limit);
            }
            decoded += m.size;
            packed += m.packed;
        }
        if decoded > TOTAL || packed > TOTAL + MAX_FILES * TRANSFER {
            return Err(Error::Limit);
        }
        let manifest = archive.source.payload()?.ok_or(Bad)?;
        Ok((manifest, archive))
    }

    /// Number of contiguous canonical DEX members, from one to four.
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
        let bytes = if m.deflated {
            self.inflate(&m)?
        } else {
            self.source.bytes(m.offset, m.packed)?
        };
        if bytes.len() != m.size || crc32fast::hash(&bytes) != m.crc {
            return Err(Error::Integrity);
        }
        Ok(bytes)
    }

    fn inflate(&mut self, m: &Member) -> Result<Vec<u8>> {
        let mut decoder = DecompressorOxide::new();
        let mut input = Vec::new();
        let mut out = Vec::new();
        let chunk = TRANSFER.min(m.packed);
        input.try_reserve_exact(chunk).map_err(|_| Error::Limit)?;
        input.resize(chunk, 0);
        out.try_reserve_exact(m.size).map_err(|_| Error::Limit)?;
        out.resize(m.size, 0);
        let (mut pos, mut filled) = (0usize, 0usize);
        while pos < m.packed {
            let n = TRANSFER.min(m.packed - pos);
            self.source.read(m.offset + pos, &mut input[..n])?;
            let more = pos + n < m.packed;
            let flags = TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF
                | if more { TINFL_FLAG_HAS_MORE_INPUT } else { 0 };
            let (status, read, written) =
                decompress(&mut decoder, &input[..n], &mut out, filled, flags);
            if read != n || written > m.size - filled {
                return Err(Error::Integrity);
            }
            pos += read;
            filled += written;
            match status {
                TINFLStatus::NeedsMoreInput if more => {}
                TINFLStatus::Done if !more && filled == m.size => return Ok(out),
                _ => return Err(Error::Integrity),
            }
        }
        Err(Error::Integrity)
    }
}
