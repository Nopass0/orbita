//! Private files use independent batches of initialized physical pages.
//! Only the kernel owns the addresses. A tree snapshot shares the old
//! batches until an overlapping edit, including their allocation charge.
use super::{Bytes, Result, Store};
use alloc::{boxed::Box, rc::Rc, vec::Vec};
use core::cell::Cell;

/// Number of independently allocated 4 KiB pages in a file block.
pub const BLOCK_PAGES: usize = 16;
const PAGE: usize = 4096;
const SIZE: usize = PAGE * BLOCK_PAGES;
const THRESHOLD: usize = 1 << 20;
const MAX: usize = 512 << 20;

mod pool;

#[cfg(all(feature = "source-outcome", feature = "source-tools", not(feature = "tools")))]
pub(crate) use pool::Sample;

/// Fresh, zero-filled file pages. The kernel retains exclusive ownership
/// until drop and never maps these frames directly into a process.
pub trait FileBlock {
    /// Read one page of a live block.
    fn page(&self, index: usize) -> &[u8; PAGE];
    /// Mutate one page that has no other readers.
    fn page_mut(&mut self, index: usize) -> &mut [u8; PAGE];
}

/// Allocate a complete block or return all partial allocations on failure.
pub type AllocateBlock = fn() -> core::result::Result<Box<dyn FileBlock>, FrameRefusal>;

/// A stopped owner's frame allocator can decline an entire batch without
/// transferring ownership. Either reason permits ordinary heap storage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    all(feature = "tools", not(test)),
    expect(dead_code, reason = "only the kernel or a test can issue a frame batch")
)]
pub enum FrameRefusal {
    /// A new batch would encroach on the scheduler's frame reserve.
    Reserve,
    /// The frame ledger issued only a prefix. It has been released.
    Short,
}

#[derive(Clone, Default)]
pub(crate) struct Pool {
    // Shared by every snapshot and every charged block. Retired files and
    // detached snapshots continue to count until their final owner drops.
    live: Rc<Cell<usize>>,
    heap: Rc<Cell<usize>>,
    sample: Cell<pool::Sample>,
    #[cfg(test)]
    test_heap: Option<(usize, usize)>,
    #[cfg(test)]
    allocate: Option<AllocateBlock>,
    #[cfg(test)]
    limit: Option<usize>,
}

impl Pool {
    fn allocator(&self) -> Option<AllocateBlock> {
        #[cfg(test)]
        if self.allocate.is_some() {
            return self.allocate;
        }
        #[cfg(not(feature = "tools"))]
        return (crate::kernel::services()?.file_block)();
        #[cfg(feature = "tools")]
        None
    }
}

struct Chunk {
    pages: Box<dyn FileBlock>,
    live: Rc<Cell<usize>>,
}

impl Drop for Chunk {
    fn drop(&mut self) {
        self.live.set(self.live.get() - 1);
    }
}

#[derive(Default)]
pub(crate) struct File {
    chunks: Vec<Rc<Chunk>>,
    len: usize,
    #[cfg(test)]
    pub(crate) bytes_read: Cell<usize>,
}

impl File {
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    pub(crate) fn capacity(&self) -> usize {
        self.chunks.len() * SIZE
    }

    fn fork(&self) -> Result<Self> {
        let mut chunks = Vec::new();
        chunks
            .try_reserve_exact(self.chunks.len())
            .map_err(|_| 12)?;
        chunks.extend_from_slice(&self.chunks);
        Ok(Self {
            chunks,
            len: self.len,
            #[cfg(test)]
            bytes_read: Cell::default(),
        })
    }

    pub(crate) fn read(
        &self,
        start: usize,
        count: usize,
        mut visit: impl FnMut(usize, &[u8]) -> Result<()>,
    ) -> Result<usize> {
        let n = count.min(self.len.saturating_sub(start));
        let mut done = 0;
        while done < n {
            let pos = start + done;
            let page = self.chunks[pos / SIZE].pages.page(pos % SIZE / PAGE);
            let off = pos % PAGE;
            let take = (n - done).min(PAGE - off);
            visit(done, &page[off..off + take])?;
            #[cfg(test)]
            self.bytes_read.set(self.bytes_read.get().saturating_add(take));
            done += take;
        }
        Ok(n)
    }

    pub(super) fn snapshot(&self) -> Result<Bytes> {
        let mut data = Vec::new();
        data.try_reserve_exact(self.len).map_err(|_| 12)?;
        self.read(0, self.len, |_, piece| {
            data.extend_from_slice(piece);
            Ok(())
        })?;
        Ok(Rc::new(data.into()))
    }

    // Acquire the complete extension and detach only shared blocks touched
    // by this operation. Never publish a partial reserve or a partial COW.
    fn prepare(
        &mut self,
        pool: &Pool,
        start: usize,
        end: usize,
    ) -> Result<Vec<(usize, Rc<Chunk>)>> {
        if end > MAX {
            return Err(27);
        }
        let prior = self.chunks.len();
        let needed = end.div_ceil(SIZE);
        self.chunks
            .try_reserve(needed.saturating_sub(prior))
            .map_err(|_| 12)?;
        let mut copies = Vec::new();
        for i in start / SIZE..needed.min(prior) {
            let old = &self.chunks[i];
            if Rc::strong_count(old) == 1 {
                continue;
            }
            copies.try_reserve(1).map_err(|_| 12)?;
            let mut new = pool.take()?;
            let dst = &mut Rc::get_mut(&mut new).unwrap().pages;
            for page in 0..BLOCK_PAGES {
                dst.page_mut(page).copy_from_slice(old.pages.page(page));
            }
            copies.push((i, new));
        }
        for _ in prior..needed {
            match pool.take() {
                Ok(block) => self.chunks.push(block),
                Err(e) => {
                    self.chunks.truncate(prior);
                    return Err(e);
                }
            }
        }
        for (i, block) in &mut copies {
            core::mem::swap(&mut self.chunks[*i], block);
        }
        Ok(copies)
    }

    fn fill(
        &mut self,
        start: usize,
        end: usize,
        mut visit: impl FnMut(usize, &mut [u8]) -> Result<()>,
    ) -> Result<()> {
        let mut pos = start;
        while pos < end {
            let chunk = Rc::get_mut(&mut self.chunks[pos / SIZE]).unwrap();
            let page = chunk.pages.page_mut(pos % SIZE / PAGE);
            let off = pos % PAGE;
            let take = (end - pos).min(PAGE - off);
            visit(pos - start, &mut page[off..off + take])?;
            pos += take;
        }
        Ok(())
    }

    // A new tail may be copied straight from the stopped process. On a
    // delayed fault clear unpublished bytes in the previous reservation,
    // return new pages and restore the exact pre-write sharing and charge.
    pub(crate) fn append(
        &mut self,
        pool: &Pool,
        start: usize,
        end: usize,
        copy: impl FnMut(usize, &mut [u8]) -> Result<()>,
    ) -> Result<()> {
        if start < self.len || end < start {
            return Err(22);
        }
        let prior = self.chunks.len();
        let copies = self.prepare(pool, start, end)?;
        if let Err(error) = self.fill(start, end, copy) {
            self.fill(start, end.min(prior * SIZE), |_, part| {
                part.fill(0);
                Ok(())
            })?;
            self.chunks.truncate(prior);
            for (i, block) in copies {
                self.chunks[i] = block;
            }
            return Err(error);
        }
        self.len = end;
        Ok(())
    }

    pub(crate) fn write(&mut self, pool: &Pool, start: usize, data: &[u8]) -> Result<()> {
        let end = start.checked_add(data.len()).ok_or(27)?;
        self.prepare(pool, start, end)?;
        self.fill(start, end, |off, part| {
            part.copy_from_slice(&data[off..off + part.len()]);
            Ok(())
        })?;
        self.len = self.len.max(end);
        Ok(())
    }

    pub(crate) fn resize(&mut self, pool: &Pool, end: usize, keep: bool) -> Result<()> {
        if end > self.len {
            // Padding after EOF is always zero. No existing byte changes.
            self.prepare(pool, self.capacity(), end)?;
        } else if !keep && end < self.len {
            let retained = end.div_ceil(SIZE);
            let tail = retained * SIZE;
            if end < tail {
                self.prepare(pool, end, tail)?;
                self.fill(end, tail, |_, part| {
                    part.fill(0);
                    Ok(())
                })?;
            }
            self.chunks.truncate(retained);
        }
        if !keep {
            self.len = end;
        }
        Ok(())
    }
}

impl Store {
    pub(crate) fn use_blocks(&self, key: &str, end: usize) -> bool {
        self.blocks.contains_key(key)
            || end >= THRESHOLD
                && !key.starts_with("/dev/")
                && !self.immutable_path(key)
                && self.pool.allocator().is_some()
    }

    // All access checks precede this operation. The old contiguous file
    // stays available until the first paged edit has fully succeeded.
    pub(crate) fn edit_blocks(
        &mut self,
        key: &str,
        edit: impl FnOnce(&mut File, &Pool) -> Result<()>,
    ) -> Result<()> {
        // Observe this attempted edit only. Another process, even one
        // sharing the same tree, never inherits the previous counters.
        self.pool.sample.set(pool::Sample::default());
        if let Some(current) = self.blocks.get_mut(key) {
            if let Some(file) = Rc::get_mut(current) {
                return edit(file, &self.pool);
            }
            let mut detached = current.fork()?;
            edit(&mut detached, &self.pool)?;
            *current = Rc::new(detached);
            return Ok(());
        }
        let bytes = self.files.get(key).ok_or(9)?;
        let mut file = File::default();
        file.write(&self.pool, 0, bytes)?;
        edit(&mut file, &self.pool)?;
        self.blocks.insert(key.into(), Rc::new(file));
        self.files.remove(key);
        // Alias names point to the same primary key, never another body.
        for (alias, owner) in &self.hardlinks {
            if owner == key {
                self.files.remove(alias);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
impl Store {
    pub(crate) fn test_heap_blocks(&mut self, limit: usize, free: usize) -> Rc<Cell<usize>> {
        self.pool.test_heap = Some((limit, free));
        self.pool.heap.clone()
    }

    pub(crate) fn test_blocks(&mut self, limit: usize) -> Rc<Cell<usize>> {
        struct TestBlock(Vec<[u8; PAGE]>);
        impl FileBlock for TestBlock {
            fn page(&self, index: usize) -> &[u8; PAGE] {
                &self.0[index]
            }
            fn page_mut(&mut self, index: usize) -> &mut [u8; PAGE] {
                &mut self.0[index]
            }
        }
        self.pool.allocate =
            Some(|| Ok(Box::new(TestBlock(alloc::vec![[0; PAGE]; BLOCK_PAGES]))));
        self.pool.limit = Some(limit);
        self.pool.live.clone()
    }
}
