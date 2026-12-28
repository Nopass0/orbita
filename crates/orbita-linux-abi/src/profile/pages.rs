//! Authenticated sector window for a read-only, unmounted archive.
//! No path creates a Store, executable or runtime handle from a partial volume.
use super::{BLOCK, HEADER, LINKS, PIN, REQUIRED, Telegram};
use crate::store::{Directory, Record};
use alloc::{borrow::Cow, string::String, vec::Vec};
use core::ops::Range;
use sha2::{Digest, Sha256};

mod inventory;

const SECTOR: usize = 512;
type Result<T> = core::result::Result<T, &'static str>;

/// Random access to one file on a sector device. All reads are relative
/// to the file. A backend must not expose arbitrary device sectors.
pub trait TelegramSectors {
    /// Length in bytes, excluding any padding of the final sector.
    fn file_len(&mut self) -> Result<u64>;

    /// Read file-relative sectors, returning the number of bytes filled.
    /// Both offset and capacity are multiples of 512 bytes. Only padding
    /// beyond the logical end of the last sector may be omitted.
    fn read_sectors(&mut self, offset: u64, dst: &mut [u8]) -> Result<usize>;
}

fn buffer(len: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len).map_err(|_| "profile memory")?;
    bytes.resize(len, 0);
    Ok(bytes)
}

/// An index of the pinned archive's files and links, before mutable
/// filesystem overlays. File contents are authenticated on demand.
/// A directory is not proof of a fully verified volume.
pub struct TelegramDirectory<R> {
    window: Window<R>,
    index: Directory,
}

impl<R: TelegramSectors> TelegramDirectory<R> {
    /// Authenticate the pinned table and every record needed to resolve
    /// names. Skip payload extents, never unverified archive headers.
    pub fn open(disk: R) -> core::result::Result<Self, String> {
        Self::scan(Window::open(disk)?)?.required_files()
    }

    fn required_files(mut self) -> core::result::Result<Self, String> {
        for (link, dest) in LINKS {
            self.index.alias(link, dest);
        }
        for path in REQUIRED {
            self.index.file(path)?;
        }
        Ok(self)
    }

    fn scan(window: Window<R>) -> core::result::Result<Self, String> {
        Self::scan_with(window, |_, _| Ok(()))
    }

    fn scan_with(
        mut window: Window<R>,
        mut inspect: impl FnMut(&Window<R>, Range<usize>) -> Result<()>,
    ) -> core::result::Result<Self, String> {
        let index = Directory::scan(window.body_len(), |record| match record {
            Record::Read(pos, out) => {
                out.copy_from_slice(&window.span(pos..pos + out.len())?);
                Ok(())
            }
            Record::Extent(range) => inspect(&window, range),
        })?;
        Ok(Self { window, index })
    }

    /// Check the complete ORBIMG3 segment plan and recover the interpreter
    /// name without reading the program body or issuing an executable.
    pub fn check_program(&mut self, path: &str) -> Result<Option<String>> {
        self.window.program(self.index.file(path)?)
    }

    // Keep the simulator separate from the public, member-relative API.
    #[cfg(all(test, not(target_os = "orbita")))]
    pub(crate) fn into_parts(self) -> (Window<R>, Directory) {
        (self.window, self.index)
    }

    /// Size from the authenticated directory, without touching file bytes.
    pub fn size(&self, path: &str) -> Result<usize> {
        Ok(self.index.file(path)?.len())
    }

    /// Authenticate a file-relative span of at most 256 KiB. A request
    /// crossing a block boundary yields nothing until both hashes match.
    /// No read, including a cached one, is allowed after a device error.
    pub fn span(&mut self, path: &str, range: Range<usize>) -> Result<Cow<'_, [u8]>> {
        let file = self.index.file(path)?;
        if range.start > range.end || range.end > file.len() {
            return Err("member range");
        }
        self.window
            .span(file.start + range.start..file.start + range.end)
    }
}

/// Each request covers one or two pinned blocks. Only the last block
/// survives the call, including the still untrusted next-sector prefix.
pub(crate) struct Window<R> {
    disk: R,
    size: usize,
    first: usize,
    table: Vec<u8>,
    block: Vec<u8>,
    // Body offset and corresponding in-buffer start. Keep an unaligned
    // block in place instead of shifting up to 256 KiB per random read.
    ready: Option<(usize, usize)>,
    failed: Option<&'static str>,
    #[cfg(test)]
    pub(crate) reads: Vec<Range<usize>>,
    #[cfg(test)]
    pub(crate) verified: usize,
}

impl<R: TelegramSectors> Window<R> {
    pub(crate) fn open(disk: R) -> Result<Self> {
        Self::begin(disk, PIN)
    }

    pub(crate) fn begin(mut disk: R, pin: &str) -> Result<Self> {
        let (size, first, digest) = Telegram::layout(pin)?;
        if disk.file_len()? != (first + size) as u64 {
            return Err("length");
        }
        let prefix = first.next_multiple_of(SECTOR);
        let mut table = buffer(prefix)?;
        if disk.read_sectors(0, &mut table)? != prefix {
            return Err("table");
        }
        if !Telegram::header(&table[..first], size, digest) {
            return Err("pin");
        }
        Ok(Self {
            disk,
            size,
            first,
            table,
            block: buffer(BLOCK + SECTOR)?,
            ready: None,
            failed: None,
            #[cfg(test)]
            reads: core::iter::once(0..prefix).collect(),
            #[cfg(test)]
            verified: 0,
        })
    }

    pub(crate) fn body_len(&self) -> usize {
        self.size
    }

    #[cfg(all(test, not(target_os = "orbita")))]
    pub(crate) fn sector_bytes(&self) -> usize {
        self.reads.iter().map(Range::len).sum()
    }

    // `start` is a checked, block-aligned offset in the tar body.
    fn fill(&mut self, start: usize) -> Result<usize> {
        if let Some((at, origin)) = self.ready
            && at == start
        {
            return Ok(origin);
        }
        let previous = self.ready.take();
        let len = BLOCK.min(self.size - start);
        let skew = self.first % SECTOR;
        let prefix = match previous {
            _ if start == 0 => {
                let tail = &self.table[self.first..];
                self.block[..tail.len()].copy_from_slice(tail);
                tail.len()
            }
            Some((at, origin)) if at + BLOCK == start && skew != 0 => {
                let tail = SECTOR - skew;
                let from = origin + BLOCK;
                self.block.copy_within(from..from + tail, 0);
                tail
            }
            _ => 0,
        };
        // A cold unaligned request includes the preceding part of one
        // sector. It cannot be credited to either neighbouring block.
        let before = if prefix == 0 { skew } else { 0 };
        let begin = self.first + start + prefix - before;
        let stop = (self.first + start + len).next_multiple_of(SECTOR);
        let n = stop - begin;
        #[cfg(test)]
        self.reads.push(begin..stop);
        let received = self
            .disk
            .read_sectors(begin as u64, &mut self.block[prefix..prefix + n])?;
        if !(n.min(self.first + self.size - begin)..=n).contains(&received) {
            return Err("body");
        }
        let slot = HEADER + 32 * (start / BLOCK);
        if Sha256::digest(&self.block[before..before + len])[..] != self.table[slot..slot + 32] {
            return Err("digest");
        }
        #[cfg(test)]
        {
            self.verified += 1;
        }
        self.ready = Some((start, before));
        Ok(before)
    }

    fn ensure(&mut self, start: usize) -> Result<usize> {
        self.fill(start)
            .inspect_err(|&reason| self.failed = Some(reason))
    }

    /// A span crossing a hash boundary remains private until both
    /// halves are verified. There is no partial-success path.
    pub(crate) fn span(&mut self, range: Range<usize>) -> Result<Cow<'_, [u8]>> {
        if let Some(reason) = self.failed {
            return Err(reason);
        }
        if range.start > range.end || range.end > self.size || range.len() > BLOCK {
            return Err("range");
        }
        if range.is_empty() {
            return Ok(Cow::Borrowed(&[]));
        }
        let offset = range.start % BLOCK;
        let start = range.start - offset;
        let origin = self.ensure(start)?;
        let from = origin + offset;
        if offset + range.len() <= BLOCK {
            return Ok(Cow::Borrowed(&self.block[from..from + range.len()]));
        }
        let mut data = Vec::new();
        data.try_reserve_exact(range.len())
            .map_err(|_| "profile memory")?;
        data.extend_from_slice(&self.block[from..origin + BLOCK]);
        let next = self.ensure(start + BLOCK)?;
        data.extend_from_slice(&self.block[next..next + range.len() - data.len()]);
        Ok(Cow::Owned(data))
    }
}

#[cfg(all(test, not(target_os = "orbita")))]
impl<R: std::io::Read + std::io::Seek> TelegramSectors for R {
    fn file_len(&mut self) -> Result<u64> {
        self.seek(std::io::SeekFrom::End(0)).map_err(|_| "length")
    }

    fn read_sectors(&mut self, offset: u64, dst: &mut [u8]) -> Result<usize> {
        use std::io::SeekFrom;
        assert_eq!(offset % 512, 0);
        assert!(dst.len().is_multiple_of(SECTOR) && dst.len() <= BLOCK + SECTOR);
        self.seek(SeekFrom::Start(offset)).map_err(|_| "seek")?;
        let n = dst.len();
        let mut rest = &mut dst[..];
        while !rest.is_empty() {
            let n = self.read(rest).map_err(|_| "body")?;
            if n == 0 {
                break;
            }
            rest = &mut rest[n..];
        }
        Ok(n - rest.len())
    }
}

#[cfg(all(test, not(target_os = "orbita")))]
mod tests;
