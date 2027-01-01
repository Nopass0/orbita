//! Sparse guest mappings. Reservations have no physical cost. Commit at
//! most 2 MiB at a time and roll back an incomplete multi-chunk allocation.
//! Host tests use ordinary owned bytes, never a host virtual-memory syscall.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
#[cfg(any(target_os = "orbita", target_os = "uefi"))]
use crate::context;
use crate::context::{
    COMMIT, FIXED_BASE, FIXED_END, HIGH, MAP_BASE, MAP_CHUNK, PROTECT, RELEASE,
};

/// Size in bytes of a page in the process address space.
pub const PAGE: u64 = 4096;
/// Round an address down to the containing page.
pub const fn down(v: u64) -> u64 {
    v & !(PAGE - 1)
}
/// Round a length up to a page, returning None on overflow.
pub fn up(v: u64) -> Option<u64> {
    v.checked_add(PAGE - 1).map(down)
}
/// A Linux ABI result carrying a positive errno on failure.
pub type Result<T> = core::result::Result<T, i32>;
const EINVAL: i32 = 22;
const EFAULT: i32 = 14;
const ENOMEM: i32 = 12;

#[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ProtectionDenial {
    WritableCode,
    NoExec,
    SharedCeiling,
    ReadOnly,
    Filter,
}

#[cfg(all(not(feature = "tools"), not(target_os = "orbita")))]
mod initialized;
#[cfg(all(feature = "fork-profile", not(feature = "tools")))]
pub(crate) mod fork_profile;
#[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
pub(super) mod policy;
#[cfg(all(feature = "demand-primary", not(any(feature = "tools", target_os = "orbita"))))]
mod primary;
#[cfg(all(feature = "source-desktop-pages", not(any(feature = "tools", target_os = "orbita"))))]
mod desktop;
#[cfg(all(feature = "stack-pages", not(any(feature = "tools", target_os = "orbita"))))]
mod deferred_stack;
#[cfg(all(feature = "stack-profile", not(any(feature = "tools", target_os = "orbita"))))]
mod initial_stack;
mod names;
pub(crate) use names::MapSnapshot;
mod program;
mod resident;
#[cfg(not(feature = "tools"))]
mod remap;
mod resize;
#[cfg(test)]
mod dump_policy;
#[cfg(test)]
mod reservations;
mod shared;

#[cfg(not(any(target_os = "orbita", target_os = "uefi")))]
type HostPage = alloc::rc::Rc<core::cell::RefCell<Box<[u8; 4096]>>>;

// Private file mappings have no authority to supply an executable to
// execve. Only the loader sets Area::immutable for that purpose. A clean
// mmap becomes a possible alias only after a successful private fork.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FileSnapshot {
    None,
    Clean,
    Inherited,
}

#[derive(Clone, Copy, Debug)]
struct Area {
    lo: u64,
    hi: u64,
    prot: u32,
    backed: bool,
    #[cfg(all(feature = "stack-pages", not(any(feature = "tools", target_os = "orbita"))))]
    stack: Option<deferred_stack::Kind>,
    anonymous: bool,
    name: u16,
    dont_fork: bool,
    wipe_on_fork: bool,
    dont_dump: bool,
    noexec: bool,
    immutable: bool,
    file: FileSnapshot,
    shared: Option<shared::Shared>,
}

impl Area {
    fn deferred_stack(&self) -> bool {
        #[cfg(all(feature = "stack-pages", not(any(feature = "tools", target_os = "orbita"))))]
        { self.stack.is_some() }
        #[cfg(not(all(feature = "stack-pages", not(any(feature = "tools", target_os = "orbita")))))]
        { false }
    }

    // Only reserve_primary can designate an unbacked immutable primary area.
    // MAP_FIXED replacement, PROT_NONE and anonymous allocations cannot
    // acquire this identity merely by reusing the same virtual address.
    fn deferred_primary(&self) -> bool {
        cfg!(all(feature = "demand-primary", not(any(feature = "tools", target_os = "orbita"))))
            && !self.backed && self.immutable && !self.noexec
            && (self.prot == 5 || (cfg!(feature = "demand-readonly") && self.prot == 1))
            && !self.anonymous && self.shared.is_none() && self.file == FileSnapshot::None
    }

    fn program_pages(&self) -> bool {
        self.backed
            && matches!(self.prot, 1 | 5)
            && !self.noexec
            && !self.anonymous
            && self.shared.is_none()
    }

    // A pair may still have a live translation on a second CPU. The
    // single-owner experiment never lends a leaf to that profile.
    fn private_fork(&self) -> bool {
        cfg!(all(feature = "private-fork", target_os = "uefi",
            not(any(feature = "parallel-quantum", feature = "tools"))))
            && self.can_lend()
    }

    fn can_lend(&self) -> bool {
        self.lo >= MAP_BASE && self.backed && self.anonymous
            && matches!(self.prot, 2 | 3) && !self.dont_fork && !self.wipe_on_fork
            && !self.immutable && self.file == FileSnapshot::None && self.shared.is_none()
    }

    fn direct_fork(&self) -> bool {
        cfg!(not(any(feature = "tools", target_os = "orbita")))
            && self.lo >= MAP_BASE
            && (self.immutable || self.file != FileSnapshot::None)
            && self.program_pages()
    }

    // Nonzero x86 user mappings are readable. Writes (including a
    // read-modify-write) always require the current write bit.
    fn permits(&self, needed: u32) -> bool {
        (needed == 0 || self.prot != 0) && (needed & 2 == 0 || self.prot & 2 != 0)
    }

    fn adjacent(self, next: Area) -> bool {
        self.hi == next.lo
            && self.prot == next.prot
            && self.backed == next.backed
            && self.deferred_stack() == next.deferred_stack()
            && self.anonymous == next.anonymous
            && self.name == next.name
            && self.dont_fork == next.dont_fork
            && self.wipe_on_fork == next.wipe_on_fork
            && self.dont_dump == next.dont_dump
            && self.noexec == next.noexec
            && self.immutable == next.immutable
            && self.file == next.file
            && self.shared == next.shared
    }
}

#[derive(Default)]
/// Ordered virtual mappings of one active or parked process.
pub struct Memory {
    // Zero denotes the active sparse window. Inactive spaces own a slot:
    // their drop path must never issue unmap against the current addresses.
    parked: u32,
    #[cfg(all(feature = "demand-primary", not(any(feature = "tools", target_os = "orbita"))))]
    primary: Option<primary::Mapping>,
    // A new address space starts without a read hint, including after fork.
    #[cfg(all(feature = "source-r128-next", not(any(feature = "tools", target_os = "orbita"))))]
    last_primary_data_end: u64,
    #[cfg(all(feature = "launch-touch", not(any(feature = "tools", target_os = "orbita"))))]
    pub(crate) arrival: Option<crate::runtime::Publication>,
    #[cfg(all(feature = "stack-pages", not(any(feature = "tools", target_os = "orbita"))))]
    stack: Option<core::ops::Range<u64>>,
    // One hint, never a permission. An edit can only lose the optimization.
    #[cfg(all(feature = "worker-pages", not(any(feature = "tools", target_os = "orbita"))))]
    pending_thread_stack: Option<core::ops::Range<u64>>,
    program: Option<program::Program>,
    #[cfg(not(feature = "tools"))]
    last_file: Option<remap::FilePages>,
    areas: Vec<Area>,
    names: Vec<names::Label>,
    map_owner: Option<alloc::rc::Rc<()>>,
    resident: resident::Resident,
    // Only search hints, never mappings, pointers, or protection bits.
    // Threads revisiting a poll table often access the same few pages.
    recent: [core::sync::atomic::AtomicUsize; 8],
    // Every byte from MAP_BASE + PAGE up to this hint is occupied.
    // Keep the first hole even when a large or aligned request skips it.
    prefix_end: u64,
    #[cfg(not(any(target_os = "orbita", target_os = "uefi")))]
    pages: alloc::collections::BTreeMap<u64, HostPage>,
    #[cfg(test)]
    budget: Option<usize>,
    /// Observe or reject a page operation in the host backend.
    #[cfg(all(test, not(feature = "tools")))]
    pub(crate) page_probe: Option<fn(u64, u64, u64, u32) -> bool>,
}

fn extent(at: u64, len: u64) -> Result<u64> {
    if len == 0 || at % PAGE != 0 || at < FIXED_BASE {
        return Err(EINVAL);
    }
    at.checked_add(up(len).ok_or(ENOMEM)?)
        .filter(|e| (*e <= HIGH && at >= MAP_BASE) || *e <= FIXED_END)
        .ok_or(ENOMEM)
}

impl Memory {
    #[cfg(all(feature = "demand-primary", not(any(feature = "tools", target_os = "orbita"))))]
    fn stack_overlaps(&self, _at: u64, _end: u64) -> bool {
        #[cfg(all(feature = "stack-pages", not(any(feature = "tools", target_os = "orbita"))))]
        { self.stack.as_ref().is_some_and(|s| s.start < _end && _at < s.end) }
        #[cfg(not(all(feature = "stack-pages", not(any(feature = "tools", target_os = "orbita")))))]
        { false }
    }

    pub(super) fn slot(&self) -> u32 {
        self.parked
    }

    /// Create an empty parked address space for a validated nonzero slot.
    pub fn empty_slot(slot: u32) -> Result<Self> {
        if !(1..=crate::context::PARKED_SPACES as u32).contains(&slot) {
            return Err(EINVAL);
        }
        let mut space = Self::default();
        space.parked = slot;
        Ok(space)
    }

    // Child metadata after a successful fork. Never record addresses or data.
    #[cfg(all(feature = "launch-profile", not(feature = "tools")))]
    pub(crate) fn private_fork_sizes(
        &self,
        mut visit: impl FnMut(u64),
        #[cfg(feature = "fork-profile")] shape: &mut fork_profile::Layout,
    ) {
        for a in &self.areas {
            #[cfg(feature = "fork-profile")]
            shape.include(a);
            if a.backed
                && a.lo >= MAP_BASE
                && a.anonymous
                && a.shared.is_none()
                && !a.immutable
                && !a.wipe_on_fork
                && !a.dont_fork
                && !a.direct_fork()
            {
                visit(a.hi - a.lo);
            }
        }
    }

    pub(super) fn fork(&mut self, slot: u32) -> Result<Self> {
        if self.parked != 0 {
            return Err(95);
        }
        #[cfg(all(feature = "worker-pages", not(any(feature = "tools", target_os = "orbita"))))]
        { self.pending_thread_stack = None; }
        let mut child = Self::empty_slot(slot)?;
        child
            .areas
            .try_reserve_exact(self.areas.len())
            .map_err(|_| ENOMEM)?;
        // Inherit names, never authority to read an open snapshot of
        // the parent's mappings. A child has its own address space.
        child.names.try_reserve_exact(self.names.len()).map_err(|_| ENOMEM)?;
        child.names.extend_from_slice(&self.names);
        child.program = self.program.clone();
        #[cfg(all(feature = "demand-primary", not(any(feature = "tools", target_os = "orbita"))))]
        {
            child.primary = self.primary.clone();
        }
        child.prefix_end = self.prefix_end;
        for area in &self.areas {
            // Omit reservations, private pages and aliases alike. The
            // child's first vacancy can now precede the parent's hint.
            if area.dont_fork {
                if area.lo >= MAP_BASE {
                    child.prefix_end = child.prefix_end.min(area.lo);
                }
                continue;
            }
            child.areas.push(*area);
            if !area.backed {
                continue;
            }
            let mut at = area.lo;
            let direct = area.direct_fork() || area.private_fork();
            // Both roots are stopped. Drop discards the whole child slot
            // if a later extent or a private copy fails.
            while at < area.hi {
                let limit = if direct {
                    MAP_CHUNK - at % MAP_CHUNK
                } else {
                    MAP_CHUNK
                };
                let len = (area.hi - at).min(limit);
                self.fork_chunk(&mut child, area, at, len, direct)?;
                at += len;
            }
            child.resident.add(area.hi - area.lo);
        }
        #[cfg(all(feature = "stack-pages", not(any(feature = "tools", target_os = "orbita"))))]
        if self.stack.is_some() {
            child.stack = self.stack.clone();
            child.forget_stack(0, u64::MAX);
        }
        // All mappings succeeded. From here on either process must detach
        // the inherited private file pages before PROT_NONE or a write.
        // Do not change the parent's metadata on a partial fork.
        let mut changed = false;
        for (parent, copy) in self
            .areas
            .iter_mut()
            .filter(|a| !a.dont_fork)
            .zip(&mut child.areas)
        {
            debug_assert_eq!(parent.lo, copy.lo);
            if parent.file == FileSnapshot::Clean && parent.direct_fork() {
                parent.file = FileSnapshot::Inherited;
                copy.file = FileSnapshot::Inherited;
                changed = true;
            }
        }
        if changed {
            self.merge(0, self.areas.len());
            child.merge(0, child.areas.len());
        }
        Ok(child)
    }

    #[cfg(any(target_os = "orbita", target_os = "uefi"))]
    fn fork_chunk(
        &self,
        child: &mut Self,
        area: &Area,
        at: u64,
        len: u64,
        direct: bool,
    ) -> Result<()> {
        let slot = child.parked;
        if direct || area.wipe_on_fork {
            #[cfg(all(target_os = "uefi", not(feature = "tools")))]
            {
                use crate::kernel::ProgramMapping;
                let mapping = if area.wipe_on_fork {
                    ProgramMapping::ZeroFork { slot, at }
                } else if area.private_fork() {
                    ProgramMapping::PrivateFork { slot, at }
                } else {
                    ProgramMapping::Fork { slot, at }
                };
                return context::map_program(mapping, len, area.prot)
                    .then_some(())
                    .ok_or(ENOMEM);
            }
            #[cfg(any(target_os = "orbita", feature = "tools"))]
            return Err(ENOMEM);
        }
        if !context::copy_range(slot, at, len) {
            return Err(ENOMEM);
        }
        // SAFETY: this runtime holds the stopped active space and
        // the fresh child slot, with no Rust borrows in either.
        if (area.shared.is_some() || area.immutable)
            && !unsafe { context::alias_range(slot, at, at, len) }
        {
            return Err(ENOMEM);
        }
        Ok(())
    }

    #[cfg(not(any(target_os = "orbita", target_os = "uefi")))]
    fn fork_chunk(
        &self,
        child: &mut Self,
        area: &Area,
        at: u64,
        len: u64,
        direct: bool,
    ) -> Result<()> {
        // Classify the first operation on the vacant child range. A shared
        // mapping going through COPY_RANGE still incurs its temporary copy.
        #[cfg(all(test, not(feature = "tools")))]
        if let Some(probe) = self.page_probe {
            use orbita_abi::context::{ALIAS, COPY_RANGE};
            let op = if area.wipe_on_fork {
                COMMIT
            } else if direct {
                ALIAS
            } else {
                COPY_RANGE
            };
            if !probe(op, at, len, area.prot) {
                return Err(ENOMEM);
            }
        }
        for addr in (at..at + len).step_by(PAGE as usize) {
            let page = if area.wipe_on_fork {
                alloc::rc::Rc::new(core::cell::RefCell::new(Box::new([0; 4096])))
            } else {
                let bytes = self.pages.get(&addr).ok_or(ENOMEM)?;
                if direct || area.shared.is_some() || area.immutable {
                    bytes.clone()
                } else {
                    alloc::rc::Rc::new(core::cell::RefCell::new(bytes.borrow().clone()))
                }
            };
            child.pages.insert(addr, page);
        }
        Ok(())
    }

    /// Swap the active space and a parked one, including their mapping metadata.
    pub fn exchange(&mut self, other: &mut Self) -> Result<()> {
        let slot = other.parked;
        if self.parked != 0 || slot == 0 {
            return Err(95);
        }
        #[cfg(any(target_os = "orbita", target_os = "uefi"))]
        // SAFETY: sparse addresses are integers outside copy_in/out. Both
        // guests have stopped, and all Rust allocations are in the ABI heap.
        if !unsafe { context::exchange(slot) } {
            return Err(ENOMEM);
        }
        core::mem::swap(self, other);
        self.parked = 0;
        other.parked = slot;
        Ok(())
    }

    fn first(&self, at: u64) -> usize {
        self.areas.partition_point(|a| a.hi <= at)
    }

    pub(crate) fn executable_at(&self, at: u64) -> bool {
        self.areas.get(self.first(at)).is_some_and(|a|
            a.lo <= at && a.backed && !a.noexec && a.prot & 6 == 4)
    }

    #[inline]
    fn first_for_copy(&self, at: u64) -> usize {
        use core::sync::atomic::Ordering::Relaxed;
        let hint = &self.recent[(((at >> 12) ^ (at >> 21)) & 7) as usize];
        let index = hint.load(Relaxed);
        // A split, merge, unmap or replacement can leave any stale index.
        // Disjoint, sorted ranges prove that a live containing range is
        // exactly the lower bound. Gaps always need the full search.
        if self.areas.get(index).is_some_and(|a| a.lo <= at && at < a.hi) {
            return index;
        }
        let current = self.first(at);
        hint.store(current, Relaxed);
        current
    }

    fn checked(&self, at: u64, len: u64, needed: u32) -> Result<u64> {
        let end = at.checked_add(len).ok_or(EFAULT)?;
        if end > HIGH || at < FIXED_BASE || (at < MAP_BASE && end > FIXED_END) {
            return Err(EFAULT);
        }
        if len == 0 {
            return Ok(end);
        }
        let first = self.first_for_copy(at);
        let area = self.areas.get(first).ok_or(EFAULT)?;
        if area.lo > at || !area.permits(needed) {
            return Err(EFAULT);
        }
        // Most copies fit in this live area, even across page boundaries.
        if end <= area.hi {
            return Ok(end);
        }
        let mut cursor = area.hi;
        for a in &self.areas[first + 1..] {
            if a.lo > cursor || !a.permits(needed) {
                return Err(EFAULT);
            }
            if end <= a.hi {
                return Ok(end);
            }
            cursor = a.hi;
        }
        Err(EFAULT)
    }

    /// Report residency from the active process's mapping metadata. A page
    /// protected with PROT_NONE may still have physical backing. A reservation
    /// without backing must never be faulted in by a query.
    pub(super) fn mincore(&mut self, at: u64, len: u64, out: u64) -> Result<u64> {
        if at % PAGE != 0 || self.parked != 0 {
            return Err(EINVAL);
        }
        if len == 0 {
            return Ok(0);
        }
        let bytes = up(len).ok_or(ENOMEM)?;
        let end = self.checked(at, bytes, 0).map_err(|_| ENOMEM)?;
        self.writable(out, (bytes / PAGE) as usize)?;
        // Copyout can split stack metadata. Resolve the result range before
        // keeping any index into the area list, including overlapping queries.
        #[cfg(all(feature = "stack-pages", not(any(feature = "tools", target_os = "orbita"))))]
        self.populate_stack(out, out + bytes / PAGE)?;
        // Validate both complete ranges before the first output byte. The
        // destination can overlap the query, so never read process contents.
        static ZERO: [u8; 4096] = [0; 4096];
        static ONE: [u8; 4096] = [1; 4096];
        let mut i = self.first(at);
        let mut cursor = at;
        while cursor < end {
            let area = self.areas[i];
            let bits = if area.backed { &ONE } else { &ZERO };
            let stop = end.min(area.hi);
            while cursor < stop {
                let n = ((stop - cursor) / PAGE).min(bits.len() as u64);
                self.write(out + (cursor - at) / PAGE, &bits[..n as usize])?;
                cursor += n * PAGE;
            }
            i += 1;
        }
        Ok(0)
    }

    fn cut(&mut self, i: usize, at: u64) {
        let area = self.areas[i];
        debug_assert!(area.lo < at && at < area.hi);
        self.areas[i].hi = at;
        self.areas.insert(i + 1, Area { lo: at, ..area });
    }

    fn split(&mut self, at: u64) -> usize {
        let i = self.first(at);
        if self.areas.get(i).is_some_and(|a| a.lo < at) {
            self.cut(i, at);
            return i + 1;
        }
        i
    }

    // Reserve both cuts before changing either boundary. A complete VMA
    // can still be released with a full metadata vector and no spare RAM.
    fn split_range(&mut self, lo: u64, hi: u64) -> Result<(usize, usize)> {
        debug_assert!(lo <= hi);
        let first = self.first(lo);
        let Some(&start) = self.areas.get(first) else {
            return Ok((first, first));
        };
        let last = if hi <= start.hi {
            first + usize::from(hi == start.hi)
        } else {
            self.first(hi)
        };
        let left = start.lo < lo;
        let right = lo != hi && self.areas.get(last).is_some_and(|a| a.lo < hi);
        let cuts = usize::from(left) + usize::from(right);
        self.areas.try_reserve(cuts).map_err(|_| ENOMEM)?;
        if left && right {
            // Move the untouched tail once, then the intervening areas.
            // If both cuts are in one area the second move is empty.
            let end = self.areas[last];
            let n = self.areas.len();
            self.areas.extend([start, end]);
            self.areas.copy_within(last + 1..n, last + 3);
            self.areas.copy_within(first + 1..last + 1, first + 2);
            self.areas[first].hi = lo;
            self.areas[first + 1] = Area { lo, ..start };
            self.areas[last + 1].hi = hi;
            self.areas[last + 2] = Area { lo: hi, ..end };
        } else if left {
            self.cut(first, lo);
        } else if right {
            self.cut(last, hi);
        }
        Ok((first + usize::from(left), last + cuts))
    }

    // Only the modified interval and its two boundaries can have become
    // mergeable. A JIT changes one page at a time in a large address space.
    fn merge(&mut self, first: usize, last: usize) {
        let mut dest = first.saturating_sub(1);
        let end = (last + 1).min(self.areas.len());
        for i in dest + 1..end {
            let next = self.areas[i];
            if self.areas[dest].adjacent(next) {
                self.areas[dest].hi = next.hi;
            } else {
                dest += 1;
                if dest != i {
                    self.areas[dest] = next;
                }
            }
        }
        if dest + 1 < end {
            self.areas.drain(dest + 1..end);
        }
    }

    // Write access to raw pages is confined to this module. A mapping is
    // never accessed while its user code is running on a CPU.
    fn change(&mut self, op: u64, lo: u64, hi: u64, prot: u32) -> Result<()> {
        self.change_chunks(op, lo, hi, prot, None)
    }

    fn change_chunks(
        &mut self,
        op: u64,
        lo: u64,
        hi: u64,
        prot: u32,
        previous: Option<u32>,
    ) -> Result<()> {
        // Forget the whole range before granting even temporary write
        // access or replacing any of its frames, including a partial change.
        #[cfg(not(feature = "tools"))]
        if (op != PROTECT || prot & 2 != 0)
            && self
                .last_file
                .as_ref()
                .is_some_and(|f| f.lo < hi && lo < f.hi)
        {
            self.last_file = None;
        }
        let mut cursor = lo;
        while cursor < hi {
            let n = (hi - cursor).min(MAP_CHUNK);
            #[cfg(any(target_os = "orbita", target_os = "uefi"))]
            // SAFETY: bounded, page-aligned, checked against our own VMAs.
            let ok = unsafe { context::pages(op, cursor, n, prot) };
            #[cfg(not(any(target_os = "orbita", target_os = "uefi")))]
            let ok = self.simulate(op, cursor, n, prot);
            if !ok {
                // Each operation is atomic for one chunk. Restore the
                // successful prefix only, never touch the failed chunk.
                if cursor != lo {
                    if op == COMMIT {
                        self.change(RELEASE, lo, cursor, 0)?;
                    } else if let Some(old) = previous {
                        self.change(PROTECT, lo, cursor, old)?;
                    }
                }
                return Err(ENOMEM);
            }
            cursor += n;
        }
        Ok(())
    }
    #[cfg(not(any(target_os = "orbita", target_os = "uefi")))]
    fn simulate(&mut self, op: u64, start: u64, n: u64, _prot: u32) -> bool {
        #[cfg(all(test, not(feature = "tools")))]
        if self
            .page_probe
            .is_some_and(|probe| !probe(op, start, n, _prot))
        {
            return false;
        }
        #[cfg(test)]
        if op == COMMIT
            && self
                .budget
                .is_some_and(|b| b < self.pages.len() + n as usize / 4096)
        {
            return false;
        }
        for at in (start..start + n).step_by(4096) {
            match op {
                COMMIT => {
                    let page = alloc::rc::Rc::new(core::cell::RefCell::new(Box::new([0; 4096])));
                    assert!(self.pages.insert(at, page).is_none());
                }
                RELEASE => {
                    self.pages.remove(&at);
                }
                PROTECT => assert!(self.pages.contains_key(&at)),
                _ => unreachable!(),
            }
        }
        true
    }

    /// Map an unused interval at a fixed page address, reserving inaccessible pages lazily.
    pub fn map(&mut self, at: u64, len: u64, prot: u32) -> Result<u64> {
        self.map_as(at, len, prot, false)
    }

    pub(super) fn map_as(&mut self, at: u64, len: u64, prot: u32, anonymous: bool) -> Result<u64> {
        self.map_at(self.first(at), at, len, prot, anonymous)
    }

    // The gap finder already knows the insertion index. Validate both
    // boundaries before committing pages, even when the index is a hint.
    fn map_at(
        &mut self, index: usize, at: u64, len: u64, prot: u32, anonymous: bool,
    ) -> Result<u64> {
        let end = extent(at, len)?;
        if prot > 7 {
            return Err(EINVAL);
        }
        #[cfg(not(feature = "tools"))]
        if prot & 6 == 6 {
            return Err(13);
        }
        let left = index.checked_sub(1).and_then(|i| self.areas.get(i));
        let right = self.areas.get(index);
        if index > self.areas.len() || left.is_some_and(|a| a.hi > at)
            || right.is_some_and(|a| a.lo < end)
        {
            return Err(17);
        }
        let fresh = Area {
            lo: at,
            hi: end,
            prot,
            backed: prot != 0,
            #[cfg(all(feature = "stack-pages", not(any(feature = "tools", target_os = "orbita"))))]
            stack: None,
            anonymous,
            name: 0,
            dont_fork: false,
            wipe_on_fork: false,
            dont_dump: false,
            noexec: false,
            immutable: false,
            file: FileSnapshot::None,
            shared: None,
        };
        // Use the final inheritance and zero-fill policy from the start.
        // Never split an unrelated file mapping to tag an anonymous page.
        let joins_left = left.is_some_and(|a| a.adjacent(fresh));
        let joins_right = right.is_some_and(|a| fresh.adjacent(*a));
        if !joins_left && !joins_right {
            self.areas.try_reserve(1).map_err(|_| ENOMEM)?;
        }
        if prot != 0 {
            self.change(COMMIT, at, end, prot)?;
            self.resident.add(end - at);
        }
        match (joins_left, joins_right) {
            (false, false) => self.areas.insert(index, fresh),
            (false, true) => self.areas[index].lo = at,
            (true, false) => self.areas[index - 1].hi = end,
            (true, true) => self.areas[index - 1].hi = self.areas.remove(index).hi,
        }
        if at == self.prefix_end {
            self.prefix_end = end;
        }
        Ok(at)
    }

    /// Lock this freshly allocated non-executable mapping against later
    /// mprotect upgrades. Splitting and forking preserve the restriction.
    pub(crate) fn noexec(&mut self, at: u64, len: u64) -> Result<()> {
        let end = extent(at, len)?;
        self.checked(at, end - at, 0).map_err(|_| ENOMEM)?;
        let first = self.split(at);
        let last = self.split(end);
        for area in &mut self.areas[first..last] {
            area.noexec = true;
        }
        self.merge(first, last);
        Ok(())
    }

    /// Find and map an aligned unused interval with the requested permissions.
    pub fn allocate(&mut self, len: u64, align: u64, prot: u32) -> Result<u64> {
        self.allocate_as(len, align, prot, false)
    }

    pub(super) fn allocate_as(
        &mut self, len: u64, align: u64, prot: u32, anonymous: bool,
    ) -> Result<u64> {
        if !align.is_power_of_two() || align < PAGE || align > HIGH - MAP_BASE {
            return Err(EINVAL);
        }
        let align_up = |at: u64| (at + align - 1) & !(align - 1);
        let base = MAP_BASE + PAGE;
        let span = extent(base, len)? - base;
        let mut prefix = self.prefix_end.max(base);
        let mut index = if self.areas.last().is_none_or(|a| a.hi <= prefix) {
            self.areas.len()
        } else {
            self.first(prefix)
        };
        while let Some(a) = self.areas.get(index)
            && a.lo <= prefix
        {
            prefix = a.hi;
            index += 1;
        }
        self.prefix_end = prefix;
        let mut cursor = align_up(prefix);
        while let Some(a) = self.areas.get(index) {
            if a.lo.saturating_sub(cursor) >= span {
                break;
            }
            if a.hi > cursor {
                cursor = align_up(a.hi);
            }
            index += 1;
        }
        self.map_at(index, cursor, len, prot, anonymous)
    }

    /// Release the backed pages and reservations in an address range.
    pub fn release(&mut self, at: u64, len: u64) -> Result<()> {
        // Including replacement through MAP_FIXED and mremap.
        #[cfg(all(feature = "worker-pages", not(any(feature = "tools", target_os = "orbita"))))]
        { self.pending_thread_stack = None; }
        let end = extent(at, len)?;
        let first = self.first(at);
        // Only a surviving prefix and suffix of the same VMA need a
        // new entry. A late RELEASE failure can also leave such a suffix.
        if let Some(a) = self.areas.get(first)
            && a.lo < at
            && (end < a.hi || a.backed && a.hi - at > MAP_CHUNK)
        {
            self.areas.try_reserve(1).map_err(|_| ENOMEM)?;
        }
        let mut last = first;
        let mut released = 0;
        while let Some(&area) = self.areas.get(last)
            && area.lo < end
        {
            if area.backed {
                let lo = at.max(area.lo);
                let hi = end.min(area.hi);
                if let Err((cursor, e)) = self.release_pages(lo, hi) {
                    released += cursor - lo;
                    if released != 0 {
                        self.finish_release(first, last, at, cursor, released);
                    }
                    return Err(e);
                }
                released += hi - lo;
            }
            if area.hi > end {
                break;
            }
            last += 1;
        }
        self.finish_release(first, last, at, end, released);
        Ok(())
    }

    // One chunk is atomic. On failure report the first page still
    // backed, so both munmap and MADV_DONTNEED can publish the prefix.
    fn release_pages(&mut self, mut lo: u64, hi: u64) -> core::result::Result<(), (u64, i32)> {
        while lo < hi {
            let next = hi.min(lo + MAP_CHUNK);
            self.change(RELEASE, lo, next, 0).map_err(|e| (lo, e))?;
            lo = next;
        }
        Ok(())
    }

    // first and last are the original lower bounds of at and end.
    // Trim surviving edges directly and move the untouched tail once.
    fn finish_release(&mut self, first: usize, last: usize, at: u64, end: u64, released: u64) {
        let left = self.areas.get(first).is_some_and(|a| a.lo < at);
        if left && first == last {
            let tail = Area { lo: end, ..self.areas[first] };
            self.areas[first].hi = at;
            self.areas.insert(first + 1, tail);
        } else {
            if left {
                self.areas[first].hi = at;
            }
            if let Some(a) = self.areas.get_mut(last).filter(|a| a.lo < end) {
                a.lo = end;
            }
            let remove = first + usize::from(left);
            if remove < last {
                self.areas.drain(remove..last);
            }
        }
        self.resident.remove(released);
        #[cfg(all(feature = "demand-primary", not(any(feature = "tools", target_os = "orbita"))))]
        self.clear_released_primary(at, end);
        #[cfg(all(feature = "stack-pages", not(any(feature = "tools", target_os = "orbita"))))]
        self.forget_stack(at, end);
        if at >= MAP_BASE {
            self.prefix_end = self.prefix_end.min(at);
        }
    }

    // Fixtures can mark a subrange of an existing mapping. Production
    // mmap inserts the anonymous flag together with the new interval.
    #[cfg(test)]
    pub(super) fn anonymous(&mut self, at: u64, len: u64) -> Result<()> {
        let end = extent(at, len)?;
        self.checked(at, end - at, 0).map_err(|_| ENOMEM)?;
        let first = self.split(at);
        let last = self.split(end);
        for area in &mut self.areas[first..last] {
            area.anonymous = true;
        }
        self.merge(first, last);
        Ok(())
    }

    /// Validate a kernel write that will be issued only after the new
    /// private address space is selected. Do this before publishing its PID.
    pub(super) fn fork_writable(&self, at: u64, len: usize) -> Result<()> {
        let end = self.checked(at, len as u64, 2)?;
        if self.areas[self.first(at)..]
            .iter()
            .take_while(|area| area.lo < end)
            .any(|area| area.dont_fork)
        {
            return Err(EFAULT);
        }
        Ok(())
    }

    /// Handle advisory policy while all threads of this mapping are stopped.
    /// Fork inheritance belongs to the mapping, not to the issuing thread.
    pub(super) fn advise(&mut self, at: u64, len: u64, advice: u32) -> Result<u64> {
        if self.parked != 0
            || at % PAGE != 0
            || !matches!(advice, 0..=4 | 8 | 10 | 11 | 14..=19 | 22 | 23)
            || matches!(advice, 18 | 19)
                && cfg!(any(target_os = "orbita", all(target_os = "uefi", feature = "tools")))
        {
            return Err(EINVAL);
        }
        if len == 0 {
            return Ok(0);
        }
        let bytes = up(len).ok_or(EINVAL)?;
        at.checked_add(bytes).ok_or(EINVAL)?;
        // PROT_NONE is still a valid reservation. Never populate a page
        // to process a hint, or partially apply a flag across a hole.
        let end = self.checked(at, bytes, 0).map_err(|_| ENOMEM)?;
        match advice {
            4 => self.discard_checked(at, end)?,
            8 => {
                // MADV_FREE is lazy and restricted to private anonymous
                // mappings. Contents may remain until the OS reclaims them.
                if self.areas[self.first(at)..]
                    .iter()
                    .take_while(|a| a.lo < end)
                    .any(|a| !a.anonymous)
                {
                    return Err(EINVAL);
                }
            }
            16 | 17 => {
                // DONTDUMP belongs to each mapping. DODUMP only clears
                // that flag. Neither call exports data or grants access.
                let excluded = advice == 16;
                if self.areas[self.first(at)..]
                    .iter()
                    .take_while(|a| a.lo < end)
                    .any(|a| a.dont_dump != excluded)
                {
                    let (first, last) = self.split_range(at, end)?;
                    for area in &mut self.areas[first..last] {
                        area.dont_dump = excluded;
                    }
                    self.merge(first, last);
                }
            }
            10 | 11 | 18 | 19 => {
                // WIPEONFORK needs private anonymous memory. Only the
                // sparse backend can create zeroed leaves in a parked root.
                if advice == 18
                    && (at < MAP_BASE
                        || self.areas[self.first(at)..]
                            .iter()
                            .take_while(|a| a.lo < end)
                            .any(|a| !a.anonymous))
                {
                    return Err(EINVAL);
                }
                let (first, last) = self.split_range(at, end)?;
                for area in &mut self.areas[first..last] {
                    // These flags are independent. DONTFORK takes priority
                    // until DOFORK re-enables inheritance.
                    if matches!(advice, 10 | 11) {
                        area.dont_fork = advice == 10;
                    } else {
                        area.wipe_on_fork = advice == 18;
                    }
                }
                self.merge(first, last);
            }
            22 | 23 => {
                // Validate every page before populating immutable code.
                // Never upgrade an inaccessible reservation.
                let needed = if advice == 22 { 1 } else { 2 };
                if self.areas[self.first(at)..]
                    .iter()
                    .take_while(|a| a.lo < end)
                    .any(|a| (!a.backed && !a.deferred_primary() && !a.deferred_stack()) || a.prot & needed == 0)
                {
                    return Err(EINVAL);
                }
                #[cfg(all(feature = "demand-primary", not(any(feature = "tools", target_os = "orbita"))))]
                self.populate_primary(at, end)?;
                #[cfg(all(feature = "stack-pages", not(any(feature = "tools", target_os = "orbita"))))]
                self.populate_stack(at, end)?;
            }
            _ => {}
        }
        Ok(0)
    }

    // MADV_DONTNEED on the full range already checked by advise.
    // Only a backed PROT_NONE region changes its backing metadata.
    // Clearing live writable pages can leave the VMA table untouched.
    fn discard_checked(&mut self, at: u64, end: u64) -> Result<()> {
        let start = self.first_for_copy(at);
        let mut stop = start;
        let mut releasing = false;
        let mut may_split = false;
        for area in self.areas[start..].iter().take_while(|a| a.lo < end) {
            if !area.anonymous || area.prot != 0 && area.prot & 2 == 0 {
                return Err(EINVAL);
            }
            if area.backed && area.prot == 0 {
                releasing = true;
                may_split |= area.hi.min(end) - area.lo.max(at) > MAP_CHUNK;
            }
            stop += 1;
        }
        let (first, last) = if releasing {
            self.split_range(at, end)?
        } else {
            (start, stop)
        };
        // At most one partial failure. Reserve its boundary before
        // changing any backing or clearing live writable bytes.
        if may_split && self.areas.try_reserve(1).is_err() {
            self.merge(first, last);
            return Err(ENOMEM);
        }
        for i in first..last {
            let a = self.areas[i];
            if !a.backed {
                continue;
            }
            if a.prot == 0 {
                if let Err((cursor, e)) = self.release_pages(a.lo, a.hi) {
                    if cursor != a.lo {
                        self.areas[i].hi = cursor;
                        self.areas[i].backed = false;
                        self.areas.insert(i + 1, Area { lo: cursor, ..a });
                        self.resident.remove(cursor - a.lo);
                    }
                    self.merge(first, last + usize::from(cursor != a.lo));
                    return Err(e);
                }
                self.areas[i].backed = false;
                self.resident.remove(a.hi - a.lo);
                continue;
            }
            let lo = a.lo.max(at);
            let hi = a.hi.min(end);
            #[cfg(target_os = "uefi")]
            if !context::clear(lo, (hi - lo) as usize) {
                if releasing {
                    self.merge(first, last);
                }
                return Err(EFAULT);
            }
            #[cfg(target_os = "orbita")]
            // SAFETY: the range is a committed, writable, private guest
            // mapping. All of its guest threads are stopped during this call.
            unsafe {
                core::ptr::write_bytes(lo as *mut u8, 0, (hi - lo) as usize);
            }
            #[cfg(not(any(target_os = "orbita", target_os = "uefi")))]
            for (_, bytes) in self.pages.range_mut(lo..hi) {
                bytes.borrow_mut().fill(0);
            }
        }
        if releasing {
            self.merge(first, last);
        }
        Ok(())
    }
    // Called only for an actual EACCES from protect. Inspect metadata
    // alone, without reading guest pages or retaining any syscall argument.
    #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
    pub(super) fn protection_denial(
        &self, at: u64, len: u64, prot: u32,
    ) -> Option<ProtectionDenial> {
        if prot & 6 == 6 {
            return Some(ProtectionDenial::WritableCode);
        }
        let end = extent(at, len).ok()?;
        for area in self.areas[self.first(at)..].iter().take_while(|a| a.lo < end) {
            if area.noexec && prot & 4 != 0 {
                return Some(ProtectionDenial::NoExec);
            }
            if let Some(shared) = area.shared {
                if prot & !shared.ceiling != 0 {
                    return Some(ProtectionDenial::SharedCeiling);
                }
                if prot & 2 != 0 && !shared.writable {
                    return Some(ProtectionDenial::ReadOnly);
                }
            }
        }
        None
    }

    /// Change permissions on a fully mapped interval.
    pub fn protect(&mut self, at: u64, len: u64, prot: u32) -> Result<()> {
        if prot > 7 {
            return Err(EINVAL);
        }
        #[cfg(not(feature = "tools"))]
        if prot & 6 == 6 {
            return Err(13);
        }
        #[cfg(all(feature = "worker-pages", not(any(feature = "tools", target_os = "orbita"))))]
        let candidate = self.pending_thread_stack.take();
        let end = extent(at, len)?;
        if let Some(a) = self.areas.get(self.first(at))
            && a.lo <= at
            && a.hi >= end
        {
            if a.prot == prot {
                return Ok(());
            }
        } else {
            self.checked(at, end - at, 0).map_err(|_| ENOMEM)?;
        }
        if self.areas[self.first(at)..]
            .iter()
            .take_while(|area| area.lo < end)
            .any(|area| {
                (area.noexec && prot & 4 != 0)
                    || area.shared.is_some_and(|s| {
                        prot & !s.ceiling != 0 || (prot & 2 != 0 && !s.writable)
                    })
            })
        {
            return Err(13);
        }
        #[cfg(all(feature = "worker-pages", not(any(feature = "tools", target_os = "orbita"))))]
        if prot == 3 && let Some(reservation) = candidate
            && self.enable_thread_stack(reservation, at, end)?
        {
            return Ok(());
        }
        #[cfg(all(feature = "demand-primary", not(any(feature = "tools", target_os = "orbita"))))]
        self.populate_primary(at, end)?;
        #[cfg(all(feature = "stack-pages", not(any(feature = "tools", target_os = "orbita"))))]
        self.populate_stack(at, end)?;
        let (first, last) = self.split_range(at, end)?;
        // Detach the entire range before allowing a single write. Also
        // detach before PROT_NONE: the kernel only copies readable pages.
        if prot == 0 || prot & 2 != 0 {
            for i in first..last {
                let a = self.areas[i];
                if (a.immutable || a.file == FileSnapshot::Inherited)
                    && let Err(e) = self.private_program(a.lo, a.hi)
                {
                    self.merge(first, last);
                    return Err(e);
                }
            }
        }
        for i in first..last {
            let a = self.areas[i];
            if a.prot == prot {
                continue;
            }
            let result = if a.backed {
                self.change_chunks(PROTECT, a.lo, a.hi, prot, Some(a.prot))
            } else {
                self.change(COMMIT, a.lo, a.hi, prot)
            };
            if let Err(e) = result {
                for j in first..i {
                    let old = self.areas[j];
                    if old.prot != prot {
                        self.change(
                            if old.backed { PROTECT } else { RELEASE },
                            old.lo,
                            old.hi,
                            old.prot,
                        )?;
                    }
                }
                self.merge(first, last);
                return Err(e);
            }
        }
        for a in &mut self.areas[first..last] {
            a.prot = prot;
            if !a.backed && prot != 0 {
                self.resident.add(a.hi - a.lo);
                a.backed = true;
            }
            a.immutable &= prot != 0 && prot & 2 == 0;
            if prot == 0 || prot & 2 != 0 {
                a.file = FileSnapshot::None;
            }
        }
        self.merge(first, last);
        Ok(())
    }

    /// Check read access across the complete range.
    pub fn readable(&self, at: u64, len: usize) -> Result<()> {
        if len != 0 {
            self.checked(at, len as u64, 1)?;
        }
        Ok(())
    }
    /// Check write access across the complete range.
    pub fn writable(&self, at: u64, len: usize) -> Result<()> {
        if len != 0 {
            self.checked(at, len as u64, 2)?;
        }
        Ok(())
    }
    /// Copy checked process bytes into an existing buffer.
    pub fn copy_out(&self, at: u64, out: &mut [u8]) -> Result<()> {
        self.copy_out_checked(at, out, false)
    }
    /// Read a buffer that must also be writable, even if no bytes change.
    /// Subsequent writes still check their own destinations.
    pub(crate) fn copy_out_for_update(&self, at: u64, out: &mut [u8]) -> Result<()> {
        self.copy_out_checked(at, out, true)
    }
    fn copy_out_checked(&self, at: u64, out: &mut [u8], writable: bool) -> Result<()> {
        if out.is_empty() {
            return Ok(());
        }
        if let Some(data) = self.prepare_read(at, out.len(), writable)? {
            out.copy_from_slice(&data);
            return Ok(());
        }
        self.copy_backed(at, out)
    }

    // Check the whole nonempty interval before any allocation or media
    // access. A stopped space cannot change underneath a backed copy.
    // Both readers can consume one completed logical copy of missing pages.
    #[inline]
    fn prepare_read(&self, at: u64, len: usize, writable: bool) -> Result<Option<Vec<u8>>> {
        let _end = self.checked(at, len as u64, if writable { 3 } else { 1 })?;
        #[cfg(all(feature = "demand-primary", not(any(feature = "tools", target_os = "orbita"))))]
        if (!writable && self.has_primary()) || self.stack_overlaps(at, _end) {
            return self.read_primary(at, _end);
        }
        Ok(None)
    }
    // Only use this after checking permissions and excluding deferred pages.
    fn copy_backed(&self, at: u64, out: &mut [u8]) -> Result<()> {
        #[cfg(target_os = "uefi")]
        if !context::read(at, out) { return Err(EFAULT); }
        #[cfg(target_os = "orbita")]
        // SAFETY: all pages are committed and readable and disjoint from
        // Rust allocations. The guest is stopped while servicing this call.
        unsafe {
            core::ptr::copy_nonoverlapping(at as *const u8, out.as_mut_ptr(), out.len())
        };
        #[cfg(not(any(target_os = "orbita", target_os = "uefi")))]
        {
            let mut n = 0;
            while n < out.len() {
                let base = at + n as u64;
                let i = (base % PAGE) as usize;
                let count = (out.len() - n).min(4096 - i);
                out[n..n + count].copy_from_slice(&self.pages[&down(base)].borrow()[i..i + count]);
                n += count;
            }
        }
        Ok(())
    }
    /// Return a copy of the requested process bytes.
    pub fn read(&self, at: u64, len: usize) -> Result<Vec<u8>> {
        if len == 0 {
            return Ok(Vec::new());
        }
        if let Some(data) = self.prepare_read(at, len, false)? {
            return Ok(data);
        }
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(len).map_err(|_| ENOMEM)?;
        bytes.resize(len, 0);
        self.copy_backed(at, &mut bytes)?;
        Ok(bytes)
    }
    /// Copy a buffer into a fully writable process interval.
    pub fn write(&mut self, at: u64, bytes: &[u8]) -> Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        self.writable(at, bytes.len())?;
        #[cfg(all(feature = "stack-pages", not(any(feature = "tools", target_os = "orbita"))))]
        self.populate_stack(at, at + bytes.len() as u64)?;
        #[cfg(target_os = "uefi")]
        if !context::write(at, bytes) { return Err(EFAULT); }
        #[cfg(target_os = "orbita")]
        // SAFETY: destination lies in committed writable guest pages only.
        unsafe {
            core::ptr::copy_nonoverlapping(bytes.as_ptr(), at as *mut u8, bytes.len())
        };
        #[cfg(not(any(target_os = "orbita", target_os = "uefi")))]
        {
            let mut n = 0;
            while n < bytes.len() {
                let base = at + n as u64;
                let i = (base % PAGE) as usize;
                let count = (bytes.len() - n).min(4096 - i);
                self.pages[&down(base)].borrow_mut()[i..i + count]
                    .copy_from_slice(&bytes[n..n + count]);
                n += count;
            }
        }
        Ok(())
    }
    /// Read a little-endian 64-bit word, allowing unaligned access.
    pub fn word(&self, at: u64) -> Result<u64> {
        let mut b = [0; 8];
        self.copy_out(at, &mut b)?;
        Ok(u64::from_le_bytes(b))
    }
    /// Store a little-endian 64-bit word, allowing unaligned access.
    pub fn put(&mut self, at: u64, val: u64) -> Result<()> {
        self.write(at, &val.to_le_bytes())
    }
    /// Read a NUL-terminated UTF-8 path within the Linux path limit.
    pub fn string(&self, at: u64) -> Result<String> {
        self.read_c_string(at, 4096, 36)
    }

    /// Read one NUL-terminated argument without changing the path limit.
    /// The terminator consumes one byte of both per-string and total budgets.
    pub(crate) fn argument(&self, at: u64, remaining: usize) -> Result<String> {
        self.read_c_string(at, remaining.min(crate::stack::MAX_ARG_STRING), 7)
    }

    fn read_c_string(&self, at: u64, limit: usize, too_long: i32) -> Result<String> {
        let mut s = Vec::new();
        while s.len() < limit {
            let addr = at.checked_add(s.len() as u64).ok_or(EFAULT)?;
            let mut bytes = [0; 128];
            let n = bytes
                .len()
                .min((PAGE - addr % PAGE) as usize)
                .min(limit - s.len());
            self.copy_out(addr, &mut bytes[..n])?;
            if let Some(i) = bytes[..n].iter().position(|&b| b == 0) {
                s.extend_from_slice(&bytes[..i]);
                return String::from_utf8(s).map_err(|_| EINVAL);
            }
            s.extend_from_slice(&bytes[..n]);
        }
        Err(too_long)
    }
}
impl Drop for Memory {
    fn drop(&mut self) {
        if self.parked != 0 {
            #[cfg(any(target_os = "orbita", target_os = "uefi"))]
            let _ = context::discard(self.parked);
            return;
        }
        while let Some(a) = self.areas.pop() {
            if a.backed {
                let _ = self.change(RELEASE, a.lo, a.hi, 0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canonical(m: &Memory) {
        assert!(m.areas.iter().all(|a| a.lo < a.hi));
        for pair in m.areas.windows(2) {
            assert!(pair[0].hi <= pair[1].lo);
            assert!(!pair[0].adjacent(pair[1]));
        }
    }

    #[test]
    fn copy_for_update_matches_both_access_checks_before_copying() {
        let mut m = Memory::default();
        let base = m.allocate(2 * PAGE, PAGE, 3).unwrap();
        let at = base + PAGE - 1;
        m.write(at, &[42, 17]).unwrap();
        for prot in 0..=7 {
            #[cfg(not(feature = "tools"))]
            if prot & 6 == 6 {
                assert_eq!(m.protect(base + PAGE, PAGE, prot), Err(13));
                continue;
            }
            m.protect(base + PAGE, PAGE, prot).unwrap();
            let expected = m.writable(at, 2).and_then(|_| m.readable(at, 2));
            let mut out = [9, 9];
            assert_eq!(m.copy_out_for_update(at, &mut out), expected);
            assert_eq!(out, if expected.is_ok() { [42, 17] } else { [9, 9] });
        }
        m.release(base + PAGE, PAGE).unwrap();
        assert_eq!(m.copy_out_for_update(at, &mut [0; 2]), Err(EFAULT));
        assert_eq!(m.copy_out_for_update(u64::MAX, &mut [0]), Err(EFAULT));
        assert_eq!(m.copy_out_for_update(u64::MAX, &mut []), Ok(()));
    }

    #[test]
    fn recent_copies_revalidate_after_protection_release_reuse_and_exchange() {
        let mut m = Memory::default();
        let base = MAP_BASE + 16 * PAGE;
        let at = base + PAGE;
        m.map(base, 4 * PAGE, 3).unwrap();
        m.put(at, 41).unwrap();
        let mut old = m.fork(1).unwrap();
        m.protect(at, PAGE, 1).unwrap();
        assert_eq!(m.word(at), Ok(41));
        assert_eq!(m.put(at, 9), Err(EFAULT));
        assert_eq!(m.writable(at - 1, 2), Err(EFAULT));
        m.protect(at, PAGE, 0).unwrap();
        assert_eq!(m.word(at), Err(EFAULT));
        m.release(at, PAGE).unwrap();
        assert_eq!(m.word(at), Err(EFAULT));
        m.map(FIXED_BASE, PAGE, 3).unwrap();
        m.map(at, PAGE, 3).unwrap();
        m.put(at, 92).unwrap();
        m.exchange(&mut old).unwrap();
        assert_eq!(m.word(at), Ok(41));
        assert_eq!(m.word(FIXED_BASE), Err(EFAULT));
        m.exchange(&mut old).unwrap();
        assert_eq!(m.word(at), Ok(92));
        assert_eq!(m.word(FIXED_BASE), Ok(0));
        canonical(&m);
    }

    #[test]
    fn single_area_checks_stop_at_the_exact_end_and_recheck_current_rights() {
        let mut m = Memory::default();
        for limit in [FIXED_END, HIGH] {
            let base = limit - 3 * PAGE;
            let last = limit - PAGE;
            let at = base + PAGE - 1;
            let len = last - at;
            m.map(base, 3 * PAGE, 3).unwrap();
            m.protect(last, PAGE, 0).unwrap();
            for prot in [3, 0, 1, 2, 4, 5, 3] {
                m.protect(base, 2 * PAGE, prot).unwrap();
                for needed in 0..=3 {
                    let allowed = match needed {
                        0 => true,
                        1 => prot != 0,
                        _ => prot & 2 != 0,
                    };
                    let expected = if allowed { Ok(last) } else { Err(EFAULT) };
                    for _ in 0..2 {
                        assert_eq!(m.checked(at, len, needed), expected);
                    }
                    let next = if needed == 0 {
                        Ok(last + 1)
                    } else {
                        Err(EFAULT)
                    };
                    assert_eq!(m.checked(at, len + 1, needed), next);
                }
            }
            m.protect(last, PAGE, 1).unwrap();
            assert_eq!(m.checked(at, len + PAGE, 1), Ok(limit));
            assert_eq!(m.checked(at, len + PAGE, 2), Err(EFAULT));
            assert_eq!(m.checked(at, len + PAGE + 1, 1), Err(EFAULT));
            assert_eq!(m.checked(at, u64::MAX, 1), Err(EFAULT));
            assert_eq!(m.checked(limit, 0, 2), Ok(limit));
            m.release(last, PAGE).unwrap();
            assert_eq!(m.checked(at, len, 2), Ok(last));
            assert_eq!(m.checked(at, len + 1, 0), Err(EFAULT));
        }
    }

    #[test]
    fn stale_hints_are_equivalent_to_search_at_boundaries_holes_and_collisions() {
        let mut m = Memory::default();
        for i in 1..=48 {
            m.map(MAP_BASE + (i * 8) * PAGE, PAGE * 2, 0).unwrap();
        }
        for stale in [0, 7, 47, 48, usize::MAX] {
            for i in 0..=48 {
                let edge = MAP_BASE + (i * 8) * PAGE;
                for at in [edge - 1, edge, edge + 1, edge + 2 * PAGE - 1, edge + 2 * PAGE] {
                    for hint in &m.recent {
                        hint.store(stale, core::sync::atomic::Ordering::Relaxed);
                    }
                    assert_eq!(m.first_for_copy(at), m.first(at));
                    assert_eq!(m.first_for_copy(at), m.first(at));
                }
            }
        }
        assert_eq!(m.writable(u64::MAX - 3, 5), Err(EFAULT));
        assert_eq!(m.readable(MAP_BASE + 8 * PAGE, 1), Err(EFAULT));
    }

    #[test]
    fn first_fit_retains_small_holes_across_alignment_fork_and_release() {
        let mut m = Memory::default();
        let p = MAP_BASE + PAGE;
        m.map(FIXED_BASE, PAGE, 0).unwrap();
        m.map(p + PAGE, 8 * PAGE, 0).unwrap();
        assert_eq!(m.allocate(2 * PAGE, PAGE, 0), Ok(p + 9 * PAGE));
        assert_eq!(m.allocate(1, 16 * PAGE, 0), Ok(MAP_BASE + 16 * PAGE));
        assert_eq!(m.allocate(PAGE, PAGE, 0), Ok(p));
        assert_eq!(m.allocate(PAGE, PAGE, 0), Ok(p + 11 * PAGE));
        let mut child = m.fork(1).unwrap();
        m.release(p + 2 * PAGE, 2 * PAGE).unwrap();
        m.exchange(&mut child).unwrap();
        assert_eq!(m.allocate(PAGE, PAGE, 0), Ok(p + 12 * PAGE));
        m.exchange(&mut child).unwrap();
        assert_eq!(m.allocate(PAGE + 1, PAGE, 0), Ok(p + 2 * PAGE));
        canonical(&m);
    }

    #[test]
    fn local_merging_respects_backing_and_file_boundaries_after_jit_writes() {
        let mut m = Memory::default();
        let p = m.allocate(256 * PAGE, PAGE, 3).unwrap();
        m.anonymous(p + 16 * PAGE, 224 * PAGE).unwrap();
        for i in (0..256).step_by(2) {
            m.protect(p + i * PAGE, PAGE, 5).unwrap();
        }
        assert_eq!(m.areas.len(), 256);
        for i in (0..256).step_by(4) {
            let at = p + i * PAGE;
            m.protect(at, 4 * PAGE, 3).unwrap();
            m.protect(at + PAGE, PAGE, 3).unwrap();
            canonical(&m);
        }
        assert_eq!(m.areas.len(), 3);
        m.protect(p + 17 * PAGE, 3 * PAGE, 0).unwrap();
        m.advise(p + 18 * PAGE, PAGE, 4).unwrap();
        canonical(&m);
        assert_eq!(m.areas.len(), 7);
        m.protect(p, 256 * PAGE, 3).unwrap();
        canonical(&m);
        assert_eq!(m.areas.len(), 3);
        assert_eq!(m.pages.len(), 256);
        assert_eq!(m.advise(p, 17 * PAGE, 4), Err(EINVAL));
    }

    #[test]
    fn allocation_hint_matches_full_first_fit_during_mixed_maps() {
        let mut m = Memory::default();
        let mut seed = 0x9186_3b2du32;
        let p = MAP_BASE + PAGE;
        for _ in 0..2048 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let at = p + u64::from(seed >> 22) * PAGE;
            let span = PAGE * (1 + u64::from(seed >> 12 & 7));
            let align = PAGE << (seed >> 10 & 3);
            match seed >> 7 & 3 {
                0 => {
                    let _ = m.map(at, span, 0);
                }
                1 => m.release(at, span).unwrap(),
                2 => {
                    let _ = m.protect(at, span, 0);
                }
                _ => {
                    let mut candidate = p.next_multiple_of(align);
                    for a in &m.areas {
                        if candidate + span <= a.lo {
                            break;
                        }
                        candidate = candidate.max(a.hi.next_multiple_of(align));
                    }
                    assert_eq!(m.allocate(span - 1, align, 0), Ok(candidate));
                }
            }
            canonical(&m);
        }
    }

    #[test]
    fn mincore_reports_backing_across_protection_and_discard_without_committing() {
        let mut m = Memory::default();
        let base = m.allocate(4101 * PAGE, PAGE, 0).unwrap();
        m.anonymous(base, 4101 * PAGE).unwrap();
        let out = m.allocate(PAGE * 2, PAGE, 3).unwrap();
        m.write(out, &[9; 4102]).unwrap();
        m.protect(base + 4098 * PAGE, 3 * PAGE, 3).unwrap();
        m.protect(base + 4098 * PAGE, 2 * PAGE, 0).unwrap();
        m.advise(base + 4099 * PAGE, PAGE, 4).unwrap();
        let committed = m.pages.len();
        assert_eq!(m.mincore(base, 4100 * PAGE + 1, out), Ok(0));
        assert_eq!(m.read(out, 4098).unwrap(), vec![0; 4098]);
        assert_eq!(m.read(out + 4098, 4).unwrap(), [1, 0, 1, 9]);
        assert_eq!(m.pages.len(), committed);
        assert_eq!(m.mincore(base + 4097 * PAGE, PAGE * 4, base + 4100 * PAGE), Ok(0));
        assert_eq!(m.read(base + 4100 * PAGE, 4).unwrap(), [0, 1, 0, 1]);
    }

    #[test]
    fn mincore_checks_the_entire_range_and_output_before_writing() {
        let mut m = Memory::default();
        let base = m.allocate(3 * PAGE, PAGE, 3).unwrap();
        let out = base + PAGE - 1;
        m.write(out, &[7]).unwrap();
        assert_eq!(m.mincore(0, 0, 0), Ok(0));
        assert_eq!(m.mincore(1, 0, out), Err(EINVAL));
        assert_eq!(m.mincore(0, PAGE, out), Err(ENOMEM));
        assert_eq!(m.mincore(base, u64::MAX, out), Err(ENOMEM));
        assert_eq!(m.mincore(base, PAGE * 2, u64::MAX), Err(EFAULT));
        m.protect(base + PAGE, PAGE, 1).unwrap();
        assert_eq!(m.mincore(base, PAGE + 1, out), Err(EFAULT));
        m.release(base + PAGE, PAGE).unwrap();
        assert_eq!(m.mincore(base, 3 * PAGE, out - 2), Err(ENOMEM));
        assert_eq!(m.read(out - 2, 3).unwrap(), [0, 0, 7]);
    }

    #[test]
    fn reserve_4g_without_using_ram_and_commit_around_a_boundary() {
        let mut m = Memory::default();
        let a = m.allocate(1 << 32, 1 << 32, 0).unwrap();
        assert_eq!(a % (1 << 32), 0);
        assert!(m.pages.is_empty());
        let p = a + (1 << 31);
        m.protect(p - PAGE, 2 * PAGE, 3).unwrap();
        assert_eq!(m.pages.len(), 2);
        m.put(p - 2, 0x1234_5678).unwrap();
        assert_eq!(m.word(p - 2), Ok(0x1234_5678));
        m.protect(p, PAGE, 0).unwrap();
        assert!(m.word(p - 2).is_err());
        m.protect(p, PAGE, 1).unwrap();
        assert_eq!(m.word(p - 2), Ok(0x1234_5678));
        assert!(m.put(p - 2, 1).is_err());
        m.release(a, 1 << 32).unwrap();
        assert!(m.pages.is_empty());
    }
    #[test]
    fn rollback_short_commit_and_split_without_destroying_other_data() {
        let mut m = Memory::default();
        let a = m.allocate(3 * MAP_CHUNK, PAGE, 0).unwrap();
        m.protect(a, 4096, 3).unwrap();
        m.write(a, b"x\0").unwrap();
        m.budget = Some(514);
        assert_eq!(m.protect(a, 3 * MAP_CHUNK, 1), Err(ENOMEM));
        assert_eq!(m.pages.len(), 1);
        m.write(a, b"y").unwrap();
        assert_eq!(m.string(a).unwrap(), "y");
        assert_eq!(m.read(a + 4096, 1), Err(EFAULT));
        assert!(m.map(a, PAGE, 1).is_err());
        m.release(a + PAGE, PAGE).unwrap();
        assert!(m.protect(a, PAGE * 3, 5).is_err());
        m.map(a + PAGE, PAGE, 3).unwrap();
        m.write(a + PAGE * 2 - 2, b"z\0").unwrap();
        assert_eq!(m.string(a + PAGE * 2 - 2).unwrap(), "z");
        assert_eq!(m.areas.len(), 2);
    }
    #[test]
    fn fork_exchanges_only_committed_pages_and_does_not_unmap_the_parent() {
        let mut live = Memory::default();
        let base = live.allocate(1 << 30, PAGE, 0).unwrap();
        live.protect(base, PAGE, 3).unwrap();
        live.put(base, 42).unwrap();
        let mut child = live.fork(1).unwrap();
        assert_eq!(child.pages.len(), 1);
        assert_eq!(child.slot(), 1);
        assert!(child.fork(2).is_err());
        live.exchange(&mut child).unwrap();
        assert_eq!(live.word(base), Ok(42));
        live.put(base, 17).unwrap();
        live.exchange(&mut child).unwrap();
        drop(child);
        assert_eq!(live.word(base), Ok(42));
        assert!(live.fork(0).is_err());
        assert_eq!(live.fork(8).unwrap().slot(), 8);
        let last = crate::context::PARKED_SPACES as u32;
        assert_eq!(live.fork(last).unwrap().slot(), last);
        assert!(live.fork(last + 1).is_err());
    }

    #[test]
    fn discard_clips_writable_edges_without_growing_a_full_area_table() {
        let mut m = Memory::default();
        let p = m.allocate_as(8 * PAGE, PAGE, 3, true).unwrap();
        m.protect(p + 4 * PAGE, 4 * PAGE, 2).unwrap();
        for i in 0..8 {
            m.put(p + i * PAGE, i + 1).unwrap();
        }
        m.areas = core::mem::take(&mut m.areas).into_boxed_slice().into_vec();
        assert_eq!(m.areas.capacity(), 2);
        let resident = m.resident_kib();
        assert_eq!(m.advise(p + PAGE, 4 * PAGE + 1, 4), Ok(0));
        assert_eq!((m.areas.len(), m.areas.capacity()), (2, 2));
        assert_eq!(m.resident_kib(), resident);
        for i in 0..8 {
            let expected = if (1..6).contains(&i) { 0 } else { i + 1 };
            assert_eq!(m.word(p + i * PAGE), Ok(expected));
        }
        canonical(&m);
    }

    #[test]
    fn discard_releases_only_the_requested_part_of_a_hidden_mapping() {
        let mut m = Memory::default();
        let p = m.allocate_as(4 * PAGE, PAGE, 3, true).unwrap();
        for i in 0..4 {
            m.put(p + i * PAGE, i + 1).unwrap();
        }
        m.protect(p, 4 * PAGE, 0).unwrap();
        assert_eq!(m.advise(p + PAGE, PAGE + 1, 4), Ok(0));
        assert_eq!(m.resident_kib(), 2 * PAGE / 1024);
        assert_eq!(m.word(p), Err(EFAULT));
        m.protect(p, 4 * PAGE, 3).unwrap();
        for (i, expected) in [1, 0, 0, 4].into_iter().enumerate() {
            assert_eq!(m.word(p + i as u64 * PAGE), Ok(expected));
        }
        canonical(&m);
    }

    #[test]
    fn private_discard_resets_only_selected_pages_and_preserves_reservations() {
        let mut m = Memory::default();
        let p = m.allocate(PAGE * 4, PAGE, 3).unwrap();
        assert_eq!(m.advise(p, 1, 4), Err(EINVAL));
        m.anonymous(p, PAGE * 3).unwrap();
        for i in 0..4 {
            m.put(p + PAGE * i, 42).unwrap();
        }
        assert_eq!(m.advise(p + 1, 1, 4), Err(EINVAL));
        assert_eq!(m.advise(p + PAGE * 2, PAGE * 2, 4), Err(EINVAL));
        assert_eq!(m.word(p + PAGE * 2), Ok(42));
        m.protect(p + PAGE * 2, PAGE, 0).unwrap();
        m.advise(p + PAGE, PAGE + 1, 4).unwrap();
        assert_eq!(m.pages.len(), 3);
        assert_eq!(m.word(p + PAGE * 2), Err(EFAULT));
        m.protect(p + PAGE * 2, PAGE, 3).unwrap();
        for (index, expected) in [42u64, 0, 0, 42].into_iter().enumerate() {
            assert_eq!(m.word(p + PAGE * index as u64), Ok(expected));
        }
    }

    #[test]
    fn no_wraparound_or_empty_maps() {
        let mut m = Memory::default();
        assert!(m.map(0, PAGE, 3).is_err());
        assert!(m.allocate(u64::MAX, PAGE, 0).is_err());
        assert!(m.map(HIGH - PAGE, PAGE + 1, 3).is_err());
        assert!(m.map(MAP_BASE, 0, 1).is_err());
        assert!(m.map(MAP_BASE, 1, 8).is_err());
        assert!(m.word(u64::MAX - 3).is_err());
        assert!(m.write(0, b"").is_ok());
    }
}

#[cfg(all(test, not(feature = "tools")))]
mod lending_tests {
    use super::*;

    #[test]
    fn only_backed_private_writable_anonymous_mappings_can_be_lent() {
        let a = Area {
            lo: MAP_BASE, hi: MAP_BASE + PAGE, prot: 3, backed: true, anonymous: true,
            name:0, dont_fork:false, wipe_on_fork:false, dont_dump:false, noexec:false, immutable:false,
            file:FileSnapshot::None,shared:None,
            #[cfg(all(feature = "stack-pages", not(any(feature = "tools", target_os = "orbita"))))]
            stack:None,
        };
        assert!(a.can_lend());
        for prot in 0..=7 {
            assert_eq!(Area { prot, ..a }.can_lend(), matches!(prot, 2 | 3));
        }
        for other in [
            Area { lo: MAP_BASE-PAGE, ..a },
            Area { anonymous:false, ..a },
            Area { backed:false, ..a },
            Area { dont_fork:true, ..a },
            Area { wipe_on_fork:true, ..a },
            Area { immutable:true, ..a },
            Area { file:FileSnapshot::Clean, ..a },
            Area { file:FileSnapshot::Inherited, ..a },
        ] {
            assert!(!other.can_lend());
        }
        assert!(!a.private_fork(), "host emulation still copies ordinary pages");
    }
}
