//! Immutable v5 command pages. The same snapshot that passed the directory
//! and mapping checks is pinned by Rc until its last mapping is gone. No
//! device access, path lookup or mutable alias occurs on a page fault.
use crate::{
    image::{Image, Loaded, Segment, desktop},
    memory::{Memory, PAGE, Result, down},
    store::{
        Bytes,
        pending::{Installed, Member, Reader},
    },
};
use alloc::{rc::Rc, string::String, vec::Vec};
use core::{cell::Cell, ops::Range};

/// Cumulative measurements of one command tree. Multiple execs count
/// separately. A frame can be installed once per address space.
#[derive(Clone, Copy, Default, Debug)]
pub struct PageCounters {
    /// Number of large command images for which initial copies were deferred.
    pub images: u64,
    /// Bytes in full read-only or executable pages at load time.
    pub deferred: u64,
    /// Bytes populated synchronously, including the entry and auxiliary table.
    pub populated: u64,
    /// Completed user-mode read faults.
    pub reads: u64,
    /// Completed user-mode instruction fetch faults.
    pub fetches: u64,
}

pub(crate) type Monitor = Rc<Cell<PageCounters>>;

// For small programs the normal loader already copies fewer than 32
// 64-KiB groups. Do not add a hardware trap for each of these groups.
const MIN_DEFERRED: u64 = 2 << 20;

#[derive(Clone)]
struct Extent {
    virtual_bytes: Range<usize>,
    file_start: usize,
    rights: u32,
}

struct Snapshot {
    file: Bytes,
    extents: Vec<Extent>,
    totals: Monitor,
}

impl Snapshot {
    fn at(&self, pos: usize) -> Result<&Extent> {
        let index = self.extents.partition_point(|e| e.virtual_bytes.end <= pos);
        self.extents
            .get(index)
            .filter(|e| e.virtual_bytes.contains(&pos))
            .ok_or(14)
    }

    fn backing(&self, extent: &Extent, bytes: Range<usize>) -> Result<&[u8]> {
        if bytes.is_empty()
            || bytes.start < extent.virtual_bytes.start
            || bytes.end > extent.virtual_bytes.end
        {
            return Err(14);
        }
        let at = extent
            .file_start
            .checked_add(bytes.start - extent.virtual_bytes.start)
            .ok_or(14)?;
        self.file
            .get(at..at.checked_add(bytes.len()).ok_or(14)?)
            .ok_or(14)
    }
}

impl Reader for Snapshot {
    fn failed(&self) -> bool {
        false
    }

    fn primary_block(&self, _: &str, offset: usize) -> Option<Range<usize>> {
        Some(self.at(offset).ok()?.virtual_bytes.clone())
    }

    fn visit_primary(
        &self,
        _: &str,
        range: Range<usize>,
        install: &mut dyn FnMut(&[u8]) -> Result<u64>,
    ) -> Result<Option<u64>> {
        let extent = self.at(range.start)?;
        install(self.backing(extent, range)?).map(Some)
    }

    fn load(&self, _: &str, range: Range<usize>, rights: Option<u32>) -> Result<Option<Vec<u8>>> {
        if rights.is_some() || range.is_empty() {
            return Err(14);
        }
        // Kernel copyin may span adjacent areas that have merged despite
        // different file offsets. Never assume virtual adjacency in the file.
        let mut out = Vec::new();
        out.try_reserve_exact(range.len()).map_err(|_| 12)?;
        let mut pos = range.start;
        while pos < range.end {
            let extent = self.at(pos)?;
            let end = extent.virtual_bytes.end.min(range.end);
            out.extend_from_slice(self.backing(extent, pos..end)?);
            pos = end;
        }
        Ok(Some(out))
    }

    fn installed_primary(&self, done: Installed) {
        let mut total = self.totals.get();
        total.populated = total
            .populated
            .saturating_add(done.pages.saturating_mul(PAGE));
        match done.hardware {
            Some(4) => total.reads = total.reads.saturating_add(1),
            Some(20) => total.fetches = total.fetches.saturating_add(1),
            _ => {}
        }
        self.totals.set(total);
    }
}

impl Segment {
    pub(in crate::image) fn command_prefix(&self) -> u64 {
        if !matches!(self.protection(), 1 | 5) || self.file == 0 {
            return 0;
        }
        // The regular loader copies the bytes before an unaligned start
        // from the preceding file page. It zeroes the last partial page.
        // Include the former only if an entire data page is available.
        down(self.address % PAGE + self.file as u64)
    }
}

impl Image {
    pub(crate) fn page_command(
        &self,
        file: &Bytes,
        vm: &mut Memory,
        totals: &Monitor,
    ) -> core::result::Result<Option<Loaded>, &'static str> {
        if self.fixed.is_some()
            || vm.slot() != 0
            || !file.starts_with(&desktop::MAGIC)
            || self.interpreter.as_deref() != Some(super::INTERPRETER)
        {
            return Ok(None);
        }
        let deferred: u64 = self.segments.iter().map(Segment::command_prefix).sum();
        if deferred < MIN_DEFERRED {
            return Ok(None);
        }
        let mut extents = Vec::new();
        extents
            .try_reserve_exact(self.segments.len())
            .map_err(|_| "command page metadata")?;
        for segment in &self.segments {
            let size = segment.command_prefix() as usize;
            if size == 0 {
                continue;
            }
            let address = down(segment.address) as usize;
            let from = segment
                .offset
                .checked_sub((segment.address % PAGE) as usize)
                .ok_or("command prefix outside image")?;
            let end = address.checked_add(size).ok_or("command page overflow")?;
            if end > self.end as usize || from.checked_add(size).is_none_or(|n| n > file.len()) {
                return Err("command extent outside image");
            }
            extents.push(Extent {
                virtual_bytes: address..end,
                file_start: from,
                rights: segment.protection(),
            });
        }
        let snapshot = Rc::new(Snapshot {
            file: file.clone(),
            extents,
            totals: totals.clone(),
        });
        let owner = Rc::new(Member::new(
            String::new(),
            self.end as usize,
            snapshot.clone(),
        ));
        let base = vm
            .allocate(self.end, self.alignment, 0)
            .map_err(|_| "no address range for command")?;
        let before = totals.get();
        let result = (|| {
            vm.reserve_command(
                base,
                owner,
                snapshot.extents.iter().map(|e| {
                    (
                        e.virtual_bytes.start as u64..e.virtual_bytes.end as u64,
                        e.rights,
                    )
                }),
            )
            .map_err(|_| "command page reservation")?;
            let loaded = self.install_regions(file, vm, base, 0, None, true)?;
            let table_end = self.phdr + 56 * self.phnum as u64;
            for at in (down(self.phdr)..table_end).step_by(PAGE as usize) {
                vm.populate_command_header(base + at)
                    .map_err(|_| "command header page")?;
            }
            vm.prepare_primary_pc(loaded.entry)
                .map_err(|_| "command entry page")?;
            let mut total = totals.get();
            total.images = total.images.saturating_add(1);
            total.deferred = total.deferred.saturating_add(deferred);
            totals.set(total);
            Ok(Some(loaded))
        })();
        if result.is_err() {
            totals.set(before);
            vm.release(base, self.end)
                .map_err(|_| "command rollback failed")?;
        }
        result
    }
}

#[cfg(test)]
mod tests;
