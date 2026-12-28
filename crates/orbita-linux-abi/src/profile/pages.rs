//! A host-side verification window. No constructor yields a Telegram,
//! Store, executable or handle acceptable to the desktop runtime.
use super::{BLOCK, HEADER, PIN, Telegram};
use alloc::{borrow::Cow, vec, vec::Vec};
use core::ops::Range;
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom};

const SECTOR: usize = 512;
type Result<T> = core::result::Result<T, &'static str>;

/// Each request covers one or two pinned blocks. Only the last block
/// survives the call, including the still untrusted next-sector prefix.
pub(crate) struct Window<R> {
    disk: R,
    size: usize,
    first: usize,
    table: Vec<u8>,
    block: Vec<u8>,
    ready: Option<usize>,
    failed: Option<&'static str>,
    pub(crate) reads: Vec<Range<usize>>,
    pub(crate) verified: usize,
}

impl<R: Read + Seek> Window<R> {
    pub(crate) fn open(disk: R) -> Result<Self> {
        Self::begin(disk, PIN)
    }

    pub(crate) fn begin(mut disk: R, pin: &str) -> Result<Self> {
        let (size, first, digest) = Telegram::layout(pin)?;
        if disk.seek(SeekFrom::End(0)).map_err(|_| "length")? != (first + size) as u64 {
            return Err("length");
        }
        let prefix = first.next_multiple_of(SECTOR);
        let mut table = vec![0; prefix];
        disk.rewind().map_err(|_| "seek")?;
        disk.read_exact(&mut table).map_err(|_| "table")?;
        if !Telegram::header(&table[..first], size, digest) {
            return Err("pin");
        }
        Ok(Self {
            disk,
            size,
            first,
            table,
            block: vec![0; BLOCK + SECTOR],
            ready: None,
            failed: None,
            reads: core::iter::once(0..prefix).collect(),
            verified: 0,
        })
    }

    pub(crate) fn body_len(&self) -> usize {
        self.size
    }

    pub(crate) fn sector_bytes(&self) -> usize {
        self.reads.iter().map(Range::len).sum()
    }

    // `start` is a checked, block-aligned offset in the tar body.
    fn fill(&mut self, start: usize) -> Result<()> {
        if self.ready == Some(start) {
            return Ok(());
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
            Some(at) if at + BLOCK == start && skew != 0 => {
                let tail = SECTOR - skew;
                self.block.copy_within(BLOCK..BLOCK + tail, 0);
                tail
            }
            _ => 0,
        };
        // A cold unaligned request includes the preceding part of one
        // sector. It cannot be credited to either neighbouring block.
        let before = if prefix == 0 { skew } else { 0 };
        let begin = self.first + start + prefix - before;
        let stop = (self.first + start + len).next_multiple_of(SECTOR);
        let n = stop.min(self.first + self.size) - begin;
        self.reads.push(begin..stop);
        self.disk
            .seek(SeekFrom::Start(begin as u64))
            .map_err(|_| "seek")?;
        self.disk
            .read_exact(&mut self.block[prefix..prefix + n])
            .map_err(|_| "body")?;
        if before > 0 {
            self.block.copy_within(before..n, 0);
        }
        let slot = HEADER + 32 * (start / BLOCK);
        if Sha256::digest(&self.block[..len])[..] != self.table[slot..slot + 32] {
            return Err("digest");
        }
        self.verified += 1;
        self.ready = Some(start);
        Ok(())
    }

    fn ensure(&mut self, start: usize) -> Result<()> {
        if let Err(reason) = self.fill(start) {
            self.failed = Some(reason);
            return Err(reason);
        }
        Ok(())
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
        self.ensure(start)?;
        if offset + range.len() <= BLOCK {
            return Ok(Cow::Borrowed(&self.block[offset..offset + range.len()]));
        }
        let mut data = Vec::with_capacity(range.len());
        data.extend_from_slice(&self.block[offset..BLOCK]);
        self.ensure(start + BLOCK)?;
        data.extend_from_slice(&self.block[..range.len() - data.len()]);
        Ok(Cow::Owned(data))
    }
}

#[test]
fn table_and_every_requested_block_are_independently_required() {
    use std::io::Cursor;
    let (file, pin) = super::tests::sample();
    let first = file.len() - BLOCK - SECTOR;
    assert!(Window::begin(Cursor::new(&file[..file.len() - 1]), &pin).is_err());
    for at in [0, HEADER, first - 1] {
        let mut bad = file.clone();
        bad[at] ^= 1;
        assert!(Window::begin(Cursor::new(bad), &pin).is_err());
    }
    for at in [first, first + BLOCK - 1, first + BLOCK, file.len() - 1] {
        let mut bad = file.clone();
        bad[at] ^= 1;
        let mut w = Window::begin(Cursor::new(bad), &pin).unwrap();
        assert_eq!(w.span(BLOCK - 1..BLOCK + 1), Err("digest"));
        let requests = w.reads.len();
        assert_eq!(w.span(0..1), Err("digest"));
        assert_eq!(w.span(0..0), Err("digest"));
        assert_eq!(w.reads.len(), requests);
        assert_eq!(w.verified, usize::from(at >= first + BLOCK));
    }
}

#[test]
fn rejected_extents_and_short_reads_cannot_poison_a_cache_hit() {
    use std::io::Cursor;
    let (file, pin) = super::tests::sample();
    let mut w = Window::begin(Cursor::new(file), &pin).unwrap();
    for r in [0..BLOCK + 1, usize::MAX..usize::MAX, w.size..w.size + 1] {
        assert_eq!(w.span(r), Err("range"));
    }
    assert!(w.span(0..0).unwrap().is_empty());
    assert_eq!(w.reads.len(), 1);
    assert_eq!(&*w.span(BLOCK..BLOCK + SECTOR).unwrap(), &[37; SECTOR]);
    assert_eq!(w.reads.len(), 2);
    w.disk.get_mut().truncate(w.first + 2 * SECTOR);
    assert_eq!(w.span(0..1), Err("body"));
    assert_eq!(w.span(BLOCK..BLOCK + 1), Err("body"));
    assert_eq!(w.reads.len(), 3);
}
