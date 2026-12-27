//! Single-pass ORBSNAP1 input. The decoder must validate the final checksum
//! before replacing the working tree, including on a fallback generation.
use super::{
    Device, MAX_STATE, Result, SECTOR, crc32,
    snapshot::{BLOCK, WrittenBlock, append_block},
    update_crc,
};
use alloc::{
    sync::{Arc, Weak},
    vec::Vec,
};

/// Sequential input for a bounded Live snapshot. Call [Self::finish] before
/// making any decoded settings or file tree visible.
pub trait SnapshotSource {
    /// Logical bytes left, excluding final sector padding.
    fn remaining(&self) -> usize;
    /// Consume exactly this many snapshot bytes.
    fn read_into(&mut self, dst: &mut [u8]) -> Result<()>;
    /// Decode one ordinary file. Only exact input bytes can prime a bank's
    /// cache. Later file changes detach the observation using Arc semantics.
    fn read_file(&mut self, length: usize) -> Result<Arc<Vec<u8>>> {
        read_body(self, length)
    }
    /// Require end-of-record and verify any underlying media checksum.
    fn finish(&self) -> Result<()>;
}

fn read_body(source: &mut (impl SnapshotSource + ?Sized), length: usize) -> Result<Arc<Vec<u8>>> {
    if length > MAX_STATE || length > source.remaining() {
        return Err("truncated Live file");
    }
    let mut data = Vec::new();
    data.try_reserve_exact(length)
        .map_err(|_| "USB state out of memory")?;
    data.resize(length, 0);
    source.read_into(&mut data)?;
    Ok(Arc::new(data))
}

impl SnapshotSource for &[u8] {
    fn remaining(&self) -> usize {
        self.len()
    }

    fn read_into(&mut self, dst: &mut [u8]) -> Result<()> {
        let (bytes, rest) = self
            .split_at_checked(dst.len())
            .ok_or("truncated Live tree")?;
        dst.copy_from_slice(bytes);
        *self = rest;
        Ok(())
    }

    fn finish(&self) -> Result<()> {
        if !self.is_empty() {
            return Err("invalid Live tree size");
        }
        Ok(())
    }
}

pub(super) struct Stream<'a, D> {
    dev: &'a mut D,
    next: u32,
    left: usize,
    length: usize,
    pub(super) cached: Vec<Option<WrittenBlock>>,
    buffer: Vec<u8>,
    from: usize,
    to: usize,
    crc: u32,
    expected: u32,
    pub(super) io_error: Option<&'static str>,
}

impl<'a, D: Device> Stream<'a, D> {
    pub(super) fn open(dev: &'a mut D, first: u32, length: usize, expected: u32) -> Result<Self> {
        let mut buffer = Vec::new();
        let capacity = length.min(65536).next_multiple_of(SECTOR);
        buffer
            .try_reserve_exact(capacity)
            .map_err(|_| "USB state out of memory")?;
        buffer.resize(capacity, 0);
        let mut cached = Vec::new();
        cached
            .try_reserve_exact(length / BLOCK)
            .map_err(|_| "USB state out of memory")?;
        Ok(Self {
            dev,
            next: first,
            left: length,
            length,
            cached,
            buffer,
            from: 0,
            to: 0,
            crc: 0,
            expected,
            io_error: None,
        })
    }
}

impl<D: Device> SnapshotSource for Stream<'_, D> {
    fn remaining(&self) -> usize {
        self.left
    }

    fn read_into(&mut self, mut dst: &mut [u8]) -> Result<()> {
        if dst.len() > self.left {
            return Err("truncated Live tree");
        }
        while !dst.is_empty() {
            if self.from == self.to {
                let n = self.left.min(self.buffer.len());
                let padded = n.next_multiple_of(SECTOR);
                if let Err(e) = self.dev.read(self.next, &mut self.buffer[..padded]) {
                    self.io_error = Some(e);
                    return Err(e);
                }
                // Transfer boundaries are multiples of BLOCK, except for
                // the final partial block. Compute each CRC just once.
                for block in self.buffer[..n].chunks(BLOCK) {
                    if block.len() == BLOCK {
                        let crc = crc32(block);
                        self.crc = append_block(self.crc, crc);
                        self.cached.push(Some(WrittenBlock {
                            body: Weak::new(),
                            offset: 0,
                            crc,
                        }));
                    } else {
                        self.crc = update_crc(self.crc, block);
                    }
                }
                self.next += (padded / SECTOR) as u32;
                self.from = 0;
                self.to = n;
            }
            let n = dst.len().min(self.to - self.from);
            dst[..n].copy_from_slice(&self.buffer[self.from..self.from + n]);
            self.from += n;
            self.left -= n;
            dst = &mut dst[n..];
        }
        Ok(())
    }

    fn read_file(&mut self, length: usize) -> Result<Arc<Vec<u8>>> {
        let start = self.length - self.left;
        let body = read_body(self, length)?;
        // Exclude both partial boundaries, which can contain other files'
        // metadata. A failed checksum discards this provisional cache.
        let end = (start + length) / BLOCK;
        for (i, slot) in self.cached[..end].iter_mut().enumerate().skip(start.div_ceil(BLOCK)) {
            if let Some(block) = slot {
                block.body = Arc::downgrade(&body);
                block.offset = i * BLOCK - start;
            }
        }
        Ok(body)
    }

    fn finish(&self) -> Result<()> {
        if self.left != 0 {
            return Err("invalid Live tree size");
        }
        if self.crc != self.expected {
            return Err("USB checksum mismatch");
        }
        Ok(())
    }
}
