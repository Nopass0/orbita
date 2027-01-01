//! A synchronous miss belongs to one stopped Memory. There is no global
//! address-to-file lookup, outstanding request or state shared by processes.
use super::{EFAULT, EINVAL, ENOMEM, FileSnapshot, MAP_BASE, Memory, PAGE, Result, down, extent};
use crate::store::pending::Member;
use alloc::{rc::Rc, vec::Vec};

#[cfg(feature = "demand-reuse")]
mod reuse;
#[cfg(feature = "command-pages")]
mod command;

// RX width and touch probes have a fixed contract of at most 16 leaves.
// Keep the diagnostic builds and the independent 32 KiB policy unchanged.
#[cfg(feature = "source-r128")]
pub(super) const RX_NEAR: bool = cfg!(all(
    feature = "source-rx128-near",
    not(any(feature = "source-rx32", feature = "launch-touch", feature = "launch-groups"))
));

#[derive(Clone)]
pub(super) struct Mapping {
    file: Rc<Member>,
    #[cfg(feature = "source-reuse")]
    selection: Option<alloc::rc::Weak<()>>,
    #[cfg(feature = "source-reuse-stats")]
    publication: Option<core::cell::Cell<(u32, u64, bool)>>,
    base: u64,
    end: u64,
}

impl Mapping {
    fn read(&self, at: u64, size: usize) -> Result<Vec<u8>> {
        if at < self.base || at.checked_add(size as u64).is_none_or(|v| v > self.end) {
            return Err(EFAULT);
        }
        let bytes = self.file.read((at - self.base) as usize, size)?;
        if bytes.len() != size {
            return Err(5);
        }
        Ok(bytes)
    }
}

enum Request {
    Single,
    Fault,
    // Exclusive end of an already checked mprotect or madvise interval.
    Populate(u64),
}

impl Memory {
    #[cfg(all(feature = "launch-groups", not(target_os = "orbita")))]
    pub(crate) fn group_probe(&self) -> Option<&crate::runtime::GroupProbe> {
        self.primary.as_ref()?.file.group_probe()
    }

    #[cfg(any(feature = "source-reexec", feature = "source-crashpad"))]
    pub(crate) fn active_source(&self, source: &alloc::sync::Arc<dyn orbita_fs::FileSource>) -> bool {
        self.parked == 0 && self.primary.as_ref().is_some_and(|m| m.file.owns_source(source))
    }

    // Only a freshly checked admission may label an image. A fork
    // retains the label and any replacement starts without one.
    #[cfg(feature = "source-reuse")]
    pub(crate) fn bind_selection(&mut self, selection: &Rc<()>) -> bool {
        let Some(mapping) = self.primary.as_mut() else { return false };
        if self.parked != 0 || mapping.selection.is_some() {
            return false;
        }
        mapping.selection = Some(Rc::downgrade(selection));
        true
    }

    #[cfg(feature = "source-reuse")]
    pub(crate) fn has_selection(&self, selection: &Rc<()>) -> bool {
        self.primary.as_ref().and_then(|m| m.selection.as_ref())
            .is_some_and(|id| id.ptr_eq(&Rc::downgrade(selection)))
    }

    // Attach to a successfully validated main. The marker follows the
    // mapping over fork and exchange, never a path, fd or numeric PID.
    #[cfg(feature = "source-reuse-stats")]
    pub(crate) fn observe_selection(&mut self) {
        if let Some(mapping) = self.primary.as_mut() {
            mapping.publication = Some(Default::default());
        }
    }

    #[cfg(feature = "source-reuse-stats")]
    fn published(&self, rights: u32, pages: u64, shared: bool) {
        if let Some(event) = self.primary.as_ref().and_then(|m| m.publication.as_ref()) {
            event.set((rights, pages, shared));
        }
    }

    #[cfg(feature = "source-reuse-stats")]
    pub(crate) fn take_publication(&self) -> Option<(u32, u64, bool)> {
        Some(self.primary.as_ref()?.publication.as_ref()?.take())
    }

    pub(crate) fn has_primary(&self) -> bool {
        self.primary.is_some()
    }

    pub(crate) fn primary_range(&self) -> Option<core::ops::Range<u64>> {
        self.primary.as_ref().map(|m| m.base..m.end)
    }

    pub(crate) fn fault_ranges(&self) -> Option<crate::kernel::FaultRanges> {
        let image = self.primary_range();
        #[cfg(feature = "stack-pages")]
        {
            let stack = self.stack_range();
            (image.is_some() || stack.is_some()).then_some(crate::kernel::FaultRanges { image, stack })
        }
        #[cfg(not(feature = "stack-pages"))]
        { image }
    }

    pub(super) fn clear_released_primary(&mut self, at: u64, end: u64) {
        if self
            .primary
            .as_ref()
            .is_some_and(|m| m.base < end && m.end > at)
            && !self.areas.iter().any(|a| a.deferred_primary())
        {
            self.primary = None;
        }
    }

    // The approved first LOAD starts at virtual and file offset zero.
    // The private range has already been reserved by the ordinary allocator.
    pub(crate) fn reserve_primary(
        &mut self,
        base: u64,
        len: u64,
        data: Option<core::ops::Range<u64>>,
        file: Rc<Member>,
    ) -> Result<()> {
        let text_end = extent(base, len)?;
        let end = if let Some(r) = &data {
            // Exactly one partial RX tail separates the two complete
            // file-backed regions. Never include this page in either.
            if !cfg!(feature = "demand-readonly")
                || r.start != len.checked_add(PAGE).ok_or(EINVAL)?
                || r.is_empty()
                || r.end > file.len as u64
                || !r.end.is_multiple_of(PAGE)
            {
                return Err(EINVAL);
            }
            extent(base, r.end)?
        } else {
            text_end
        };
        if base < MAP_BASE
            || self.parked != 0
            || self.has_primary()
            || !len.is_multiple_of(PAGE)
            || len > file.len as u64
        {
            return Err(EINVAL);
        }
        let a = self.areas.get(self.first(base)).ok_or(ENOMEM)?;
        if a.lo > base
            || a.hi < end
            || a.backed
            || a.prot != 0
            || a.noexec
            || a.anonymous
            || a.immutable
            || a.file != FileSnapshot::None
            || a.shared.is_some()
        {
            return Err(EINVAL);
        }
        self.areas.try_reserve(4).map_err(|_| ENOMEM)?;
        let first = self.split(base);
        let mut last = self.split(text_end);
        self.areas[first].prot = 5;
        self.areas[first].immutable = true;
        if let Some(r) = data {
            let index = self.split(base + r.start);
            last = self.split(end);
            self.areas[index].prot = 1;
            self.areas[index].immutable = true;
        }
        self.primary = Some(Mapping {
            file, base, end,
            #[cfg(feature = "source-reuse")]
            selection: None,
            #[cfg(feature = "source-reuse-stats")]
            publication: None,
        });
        self.merge(first, last);
        Ok(())
    }

    fn pending_at(&self, at: u64) -> bool {
        self.areas
            .get(self.first(at))
            .is_some_and(|a| a.lo <= at && a.deferred_primary())
    }

    // A timer or signal may point the next entry at a missing RX page.
    // Other PCs remain subject to the normal kernel entry validation.
    pub(crate) fn prepare_primary_pc(&mut self, pc: u64) -> Result<()> {
        if self.has_primary() && self.pending_at(pc) {
            self.resolve_primary(pc, 0x14)?;
        }
        Ok(())
    }

    // Only non-present CPL3 reads (4) and instruction fetches (20).
    // Refuse writes, protection faults, supervisor accesses and all other
    // error bits before checking the medium or allocating a physical leaf.
    pub(crate) fn resolve_primary(&mut self, address: u64, error: u64) -> Result<()> {
        self.install_primary(address, error, Request::Single).map(|_| ())
    }

    pub(crate) fn fault_primary(&mut self, address: u64, error: u64) -> bool {
        self.install_primary(address, error, Request::Fault).is_ok()
    }

    #[cfg(feature = "demand-cluster")]
    fn cluster_bounds(&self, m: &Mapping, page: u64) -> Option<core::ops::Range<u64>> {
        self.cluster_at(m, page, 16 * PAGE)
    }

    #[cfg(feature = "demand-cluster")]
    fn cluster_at(&self, m: &Mapping, page: u64, limit: u64) -> Option<core::ops::Range<u64>> {
        let area = self.areas.get(self.first(page))?;
        let block = m.file.primary_block(page.checked_sub(m.base)? as usize)?;
        // initialize() is atomic on a single PT. Never combine leaves
        // across PTs even when the authenticated span straddles a boundary.
        #[cfg(feature = "demand-block")]
        let limit = if m.file.use_full_block() {
            if block.len() > (64 * PAGE) as usize {
                return None;
            }
            crate::context::MAP_CHUNK
        } else {
            limit
        };
        let group = page - page % limit;
        let start = m
            .base
            .checked_add(block.start as u64)?
            .max(area.lo)
            .max(group);
        let end = m
            .base
            .checked_add(block.end as u64)?
            .min(area.hi)
            .min(group.checked_add(limit)?);
        (start <= page
            && page.checked_add(PAGE)? <= end
            && start >= m.base
            && end <= m.end
            && end - start > PAGE
            && (start | end).is_multiple_of(PAGE))
        .then_some(start..end)
    }

    fn primary_bytes(
        &self,
        page: u64,
        _hardware: bool,
        _requested_end: Option<u64>,
    ) -> Result<(u64, Vec<u8>)> {
        let mapping = self.primary.as_ref().ok_or(EFAULT)?;
        #[cfg(feature = "demand-cluster")]
        let span = if _hardware {
            self.cluster_bounds(mapping, page)
        } else {
            // Explicit population consumes only the requested suffix of
            // one block, area and page table. No preceding or future page.
            _requested_end.filter(|&end| end > page + PAGE).and_then(|end| {
                let group = self.cluster_bounds(mapping, page)?;
                let stop = end.min(group.end).min(page + 16 * PAGE);
                (stop > page + PAGE).then_some(page..stop)
            })
        };
        #[cfg(feature = "demand-cluster")]
        if let Some(range) = span {
            match mapping.read(range.start, (range.end - range.start) as usize) {
                Ok(bytes) => return Ok((range.start, bytes)),
                // The scratch buffer was unavailable. Only the original
                // page is mandatory. Never retry an I/O or integrity error.
                Err(ENOMEM) => {}
                Err(e) => return Err(e),
            }
        }
        Ok((page, mapping.read(page, PAGE as usize)?))
    }

    // A captured address lies inside the original envelope, which may now
    // contain holes or replacement VMAs. Only explicit denials qualify.
    // An accessible resident VMA with a missing PTE is an internal failure.
    pub(crate) fn primary_denied(&self, address: u64, error: u64) -> bool {
        let Some(mapping) = &self.primary else {
            return false;
        };
        if self.parked != 0
            || !matches!(error, 4 | 20)
            || !(mapping.base..mapping.end).contains(&address)
        {
            return false;
        }
        let area = self
            .areas
            .get(self.first(address))
            .filter(|a| a.lo <= address);
        let denied = area.is_none_or(|a| {
            a.prot == 0 || (error == 20 && a.prot == 1 && a.deferred_primary())
        });
        denied && mapping.file.primary_authorized()
    }

    fn request_rights(&self, address: u64, error: u64) -> Result<u32> {
        if self.parked != 0 || !matches!(error, 4 | 20) || !self.pending_at(address) {
            return Err(EFAULT);
        }
        let prot = self.areas[self.first(address)].prot;
        if error == 20 && prot != 5 {
            return Err(EFAULT);
        }
        Ok(prot)
    }

    fn publish_primary(
        &mut self,
        page: u64,
        at: u64,
        prot: u32,
        bytes: &[u8],
    ) -> Result<(u64, u64, u64)> {
        let len = bytes.len() as u64;
        let publishing = crate::time::Instant::now();
        let pages = match self.initialize(at, len, prot, bytes, true) {
            Ok(()) => len / PAGE,
            #[cfg(feature = "demand-cluster")]
            Err(ENOMEM) if len > PAGE => {
                // One aligned group cannot cross a PT. A failed reservation
                // publishes nothing. Reuse the same verified bytes and try
                // the requested leaf alone without another disk operation.
                let from = (page - at) as usize;
                self.initialize(page, PAGE, prot, &bytes[from..from + PAGE as usize], true)?;
                1
            }
            Err(e) => return Err(e),
        };
        // On ENOMEM only the faulting page was installed, even if the
        // original authenticated slice started several leaves earlier.
        let first = if pages == 1 { page } else { at };
        Ok((pages, publishing.elapsed().as_nanos() as u64, first))
    }

    // A spatial hint only. Never request the previous pages or use them
    // to authorize a new read. Check the still-resident prefix in this
    // root, so an unmap, a hole or a private writable copy breaks the run.
    #[cfg(feature = "source-r128")]
    fn follows_data(&self, m: &Mapping, page: u64, start: u64) -> bool {
        if !cfg!(feature = "source-r128-seq") {
            return true;
        }
        if page != start {
            return false;
        }
        // The resident prefix can survive jumps across the entire image.
        // A temporal hint can only narrow this request, never authorize it.
        #[cfg(feature = "source-r128-next")]
        if self.last_primary_data_end != start {
            return false;
        }
        let Some(previous) = start.checked_sub(16 * PAGE).filter(|&at| at >= m.base) else {
            return false;
        };
        let Some(area) = self.areas.get(self.first(previous)) else {
            return false;
        };
        area.lo <= previous
            && area.hi == start
            && area.prot == 1
            && area.immutable
            && area.file == FileSnapshot::None
            && area.program_pages()
            && m.file.primary_block((start - m.base) as usize)
                .is_some_and(|block| block.start as u64 <= previous - m.base)
    }

    // Code can be entered from either direction. Inspect only the two
    // immediately adjacent 64 KiB groups in this root. A hint never reads
    // the medium, resolves a missing leaf or authorizes a new mapping.
    #[cfg(feature = "source-r128")]
    fn near_text(&self, m: &Mapping, group: &core::ops::Range<u64>) -> bool {
        const NEIGHBOR: u64 = 16 * PAGE;
        let Some(block) = m.file.primary_block((group.start - m.base) as usize) else {
            return false;
        };
        let resident = |start: u64| {
            let Some(end) = start.checked_add(NEIGHBOR) else { return false };
            start >= m.base && end <= m.end
                && start - m.base >= block.start as u64
                && end - m.base <= block.end as u64
                && self.areas.get(self.first(start)).is_some_and(|a| {
                    a.lo <= start && end <= a.hi && a.prot == 5 && a.immutable
                        && a.file == FileSnapshot::None && a.program_pages()
                        && !a.dont_fork && !a.wipe_on_fork
                })
        };
        group.start.checked_sub(NEIGHBOR).is_some_and(resident) || resident(group.end)
    }

    #[cfg(feature = "demand-borrow")]
    fn borrow_primary(
        &mut self, page: u64, prot: u32, _error: u64,
    ) -> Result<Option<(u64, u64, u64)>> {
        // The same approved VMA, PT and block limits apply to borrowed
        // bytes as to a staged read. No disk failure permits a retry.
        // A wide attempt requires a complete aligned interval inside a
        // single still-deferred VMA, source extent and page table. Only
        // the immutable desktop provider can accept this request. Data
        // accesses to text never qualify for a wider instruction fetch.
        #[cfg(feature = "source-r128")]
        if prot == 1 || (RX_NEAR && prot == 5 && _error == 20) {
            // A sequential read-only fault may use a larger private copy
            // only out of a contiguous verified startup buffer. The wider
            // request cannot issue I/O. Legacy probes count at most 32 pages.
            let cached = prot == 1 && cfg!(all(
                feature = "source-cache-r256",
                not(any(feature = "launch-touch", feature = "launch-groups"))
            ));
            let widths: &[u64] = if cached { &[64 * PAGE, 32 * PAGE] } else { &[32 * PAGE] };
            for &width in widths {
                let m = self.primary.as_ref().ok_or(EFAULT)?;
                if let Some(group) = self.cluster_at(m, page, width)
                    && group.end - group.start == width
                    && group.start.is_multiple_of(width)
                    && group.start / super::MAP_CHUNK == (group.end - 1) / super::MAP_CHUNK
                    && (if prot == 1 { self.follows_data(m, page, group.start) }
                        else { self.near_text(m, &group) })
                    && let Some(done) = self.borrow_group(page, prot, group, true)?
                {
                    return Ok(Some(done));
                }
            }
        }
        let m = self.primary.as_ref().ok_or(EFAULT)?;
        let range = self.cluster_bounds(m, page).unwrap_or(page..page + PAGE);
        // Narrow after the normal file/VMA/PT checks. Never change the
        // coverage of a COW alias, a resident image or an eager read.
        #[cfg(feature = "source-rx32")]
        let range = if prot == 5 && m.file.original_rx(page.checked_sub(m.base).ok_or(EFAULT)? as usize) {
            const WIDTH: u64 = 8 * PAGE;
            let lo = page - page % WIDTH;
            let hi = lo.checked_add(WIDTH).ok_or(EFAULT)?;
            range.start.max(lo)..range.end.min(hi)
        } else {
            range
        };
        self.borrow_group(page, prot, range, false)
    }

    #[cfg(feature = "demand-borrow")]
    #[inline]
    fn borrow_group(
        &mut self, page: u64, prot: u32, range: core::ops::Range<u64>, _pair: bool,
    ) -> Result<Option<(u64, u64, u64)>> {
        let m = self.primary.as_ref().ok_or(EFAULT)?;
        let start = range.start.checked_sub(m.base).ok_or(EFAULT)? as usize;
        let end = range.end.checked_sub(m.base).ok_or(EFAULT)? as usize;
        if range.end > m.end {
            return Err(EFAULT);
        }
        let file = m.file.clone();
        let mut published = None;
        let mut install = |bytes: &[u8]| {
            if bytes.len() != end - start || published.is_some() {
                return Err(5);
            }
            let result = self.publish_primary(page, range.start, prot, bytes)?;
            published = Some(result);
            Ok(result.0)
        };
        #[cfg(feature = "source-r128")]
        let pages = if _pair {
            file.visit_primary_window(start..end, prot, &mut install)?
        } else {
            file.visit_primary(start..end, &mut install)?
        };
        #[cfg(not(feature = "source-r128"))]
        let pages = file.visit_primary(start..end, &mut install)?;
        // A provider may decline before invoking the callback. Never
        // retry after publishing, or acknowledge a page not installed.
        match (pages, published) {
            (None, None) => Ok(None),
            (Some(n), Some(result)) if n == result.0 => Ok(Some(result)),
            _ => Err(5),
        }
    }

    fn install_primary(&mut self, address: u64, error: u64, request: Request) -> Result<u64> {
        let prot = self.request_rights(address, error)?;
        let (hardware, requested_end) = match request {
            Request::Single => (false, None),
            Request::Fault => (true, None),
            Request::Populate(end) => (false, Some(end)),
        };
        let started = crate::time::Instant::now();
        let page = down(address);
        #[cfg(feature = "demand-borrow")]
        let direct = if hardware {
            self.borrow_primary(page, prot, error)?
        } else {
            None
        };
        #[cfg(not(feature = "demand-borrow"))]
        let direct = None;
        let (pages, publish_ns, _first) = if let Some(result) = direct {
            result
        } else {
            let (at, bytes) = self.primary_bytes(page, hardware, requested_end)?;
            self.publish_primary(page, at, prot, &bytes)?
        };
        #[cfg(feature = "source-r128-next")]
        {
            // Track what was actually published after any pressure fallback.
            // Code, soft faults and short groups all break the read sequence.
            self.last_primary_data_end = if hardware && prot == 1 && pages >= 16 {
                _first + pages * PAGE
            } else {
                0
            };
        }
        if let Some(m) = &self.primary {
            let fault_ns = if hardware { started.elapsed().as_nanos() as u64 } else { 0 };
            #[cfg(feature = "launch-touch")]
            if hardware {
                // Use the committed count and first page after an ENOMEM
                // fallback, not the wider range that was attempted.
                self.arrival = Some(crate::runtime::Publication {
                    first: (_first - m.base) / PAGE,
                    slot: (page - _first) / PAGE,
                    count: pages,
                    rights: prot,
                    fault_ns,
                    publish_ns,
                });
            }
            #[cfg(feature = "source-reuse-stats")]
            if hardware {
                self.published(prot, pages, false);
            }
            m.file.installed_primary(crate::store::pending::Installed {
                #[cfg(feature = "demand-block")]
                first_page: (_first - m.base) / PAGE,
                #[cfg(feature = "demand-reuse")]
                reused: false,
                hardware: hardware.then_some(error),
                rights: prot,
                pages,
                publish_ns,
                fault_ns,
            });
        }
        Ok(pages)
    }

    /// A measurement can look only at a still resident, unmodified primary span.
    /// This checks metadata only. Never touch the device or acquire a file handle.
    #[cfg(feature = "launch-touch")]
    pub(crate) fn observed_span(
        &self, expected: u64, page: u64, count: u8, prot: u32,
    ) -> Option<(u64, u8)> {
        let m = self.primary.as_ref()?;
        if self.parked != 0 || m.base != expected || !(1..=16).contains(&count)
            || !matches!(prot, 1 | 5)
        {
            return None;
        }
        let relative = page.checked_mul(PAGE)?;
        let at = m.base.checked_add(relative)?;
        let a = self.areas.get(self.first(at))?;
        if at < a.lo || !a.immutable || !a.backed || a.prot != prot || a.shared.is_some() {
            return None;
        }
        let extent = m.file.primary_block(usize::try_from(relative).ok()?)?;
        if relative < extent.start as u64 {
            return None;
        }
        let limit = m.base.checked_add(extent.end as u64)?.min(m.end).min(a.hi);
        let room = limit.checked_sub(at)?;
        if room < u64::from(count) * PAGE {
            return None;
        }
        // Aligned windows no larger than 256 KiB cannot straddle a 2 MiB PT.
        let mut width = 0;
        if count == 16 {
            for n in [4u8, 2, 1] {
                let bytes = u64::from(n) * 16 * PAGE;
                if at.is_multiple_of(bytes) && room >= bytes {
                    width = n;
                    break;
                }
            }
        }
        Some((at, width))
    }

    // Full mprotect/madvise eligibility is checked by the caller first.
    // A failed read cannot replace a missing file page with anonymous zeros.
    pub(super) fn populate_primary(&mut self, at: u64, end: u64) -> Result<()> {
        let Some(m) = &self.primary else {
            return Ok(());
        };
        let mut pos = at.max(m.base);
        let end = end.min(m.end);
        while pos < end {
            let area = *self.areas.get(self.first(pos)).ok_or(EFAULT)?;
            if area.lo > pos {
                return Err(EFAULT);
            }
            let next = area.hi.min(end);
            if area.deferred_primary() {
                while pos < next {
                    // On frame pressure publish_primary can commit just
                    // one page. Advance only over what was published.
                    let count = self.install_primary(pos, 4, Request::Populate(next))?;
                    pos += count * PAGE;
                }
            } else {
                pos = next;
            }
        }
        Ok(())
    }

    // Kernel copyin is allowed on logical RX regions even without PTEs.
    // Stage the complete range, including its resident portions, so a late
    // device failure exposes no prefix to the caller. A kernel fault never
    // triggers any disk operation.
    pub(super) fn read_primary(&self, at: u64, end: u64) -> Result<Option<Vec<u8>>> {
        let mapping = self.primary.as_ref();
        if mapping.is_none_or(|m| end <= m.base || at >= m.end)
            && !self.stack_overlaps(at, end)
        {
            return Ok(None);
        }
        let first = self.first_for_copy(at);
        let areas = || {
            self.areas[first..]
                .iter()
                .take_while(|a| a.lo < end)
        };
        if !areas().any(|a| a.deferred_primary() || a.deferred_stack()) {
            return Ok(None);
        }
        if self.parked != 0 {
            return Err(EFAULT);
        }
        let len = (end - at) as usize;
        // Mapping::read owns a completely checked result already. If it
        // covers the whole request, no intermediate allocation is needed.
        let area = self.areas[first];
        if area.hi >= end && area.deferred_primary() {
            return mapping.ok_or(EFAULT)?.read(at, len).map(Some);
        }
        let mut staged = Vec::new();
        staged.try_reserve_exact(len).map_err(|_| ENOMEM)?;
        staged.resize(len, 0);
        for area in areas() {
            let begin = at.max(area.lo);
            let limit = end.min(area.hi);
            let part = &mut staged[(begin - at) as usize..(limit - at) as usize];
            if area.deferred_primary() {
                part.copy_from_slice(&mapping.ok_or(EFAULT)?.read(begin, part.len())?);
            } else if area.deferred_stack() {
                // A fresh uncommitted stack page has no previous contents.
                // The staging buffer already contains the required zeros.
                continue;
            } else if area.backed {
                self.copy_backed(begin, part)?;
            } else {
                return Err(EFAULT);
            }
        }
        Ok(Some(staged))
    }
}

#[cfg(test)]
impl Memory {
    pub(crate) fn primary_base(&self) -> u64 {
        self.primary.as_ref().unwrap().base
    }
}

#[cfg(test)]
mod tests;
