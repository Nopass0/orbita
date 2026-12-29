//! Per-process sparse 4 KiB mappings. A runtime can reserve virtual address
//! ranges without allocating any frames until a subrange is committed.
//! Only the owner of a stopped root may modify or release its tables.
use super::{ADDR_MASK, FrameMemory, HUGE, NO_EXEC, PAGE_SIZE, PRESENT, USER, WRITABLE};

mod aliases;
mod duplicate;
mod runs;
mod private;
#[cfg(any(test, feature = "launch-touch"))]
mod sampling;
#[cfg(any(test, feature = "launch-touch"))]
pub use sampling::observed;
use runs::Runs;
pub use aliases::Aliases;
#[cfg(any(test, feature = "private-fork"))]
pub use private::pending_writes;
pub use duplicate::duplicate_persistent;

/// PML4 slots for anonymous mappings, disjoint from the identity and heap areas.
pub const SLOTS: core::ops::Range<usize> = 80..112;
/// Lowest allowed mapping address.
pub const BASE: u64 = (SLOTS.start as u64) << 39;
/// Exclusive end of the window.
pub const END: u64 = (SLOTS.end as u64) << 39;
/// Limit work during one syscall to a single 2 MiB extent.
pub const LIMIT: u64 = 2 << 20;
const PRIVATE: u64 = 1 << 9;
const COPY_FLAGS: u64 = PRIVATE | PRESENT | USER | WRITABLE | NO_EXEC;
pub(super) const TABLE: u64 = PRIVATE | PRESENT | USER | WRITABLE;
const PAGE: u64 = PAGE_SIZE as u64;
const LEVELS: [u32; 3] = [39, 30, 21];

/// Whether this entry belongs exclusively to the current process.
pub fn private(index: usize, entry: u64) -> bool {
    SLOTS.contains(&index) && table(entry)
}

fn table(entry: u64) -> bool {
    entry & (TABLE | HUGE) == TABLE && entry & ADDR_MASK != 0
}

fn index(at: u64, shift: u32) -> usize {
    ((at >> shift) & 511) as usize
}

fn range(start: u64, len: u64) -> Option<core::iter::StepBy<core::ops::Range<u64>>> {
    if start < BASE || len == 0 || len > LIMIT || (start | len) & (PAGE - 1) != 0 {
        return None;
    }
    let end = start.checked_add(len)?;
    (end <= END).then(|| (start..end).step_by(PAGE_SIZE))
}

/// Leaf rights for a private user root. Existing callers that do not
/// enable EFER.NXE can keep supplying their three ABI permission bits.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Protection {
    rights: u64,
    isolated: bool,
}

impl From<u64> for Protection {
    fn from(rights: u64) -> Self {
        Self { rights, isolated: false }
    }
}

impl Protection {
    /// Require execute-disable and reject simultaneously writable and
    /// executable leaves. The owner must enable EFER.NXE before entry.
    pub fn isolated(rights: u64) -> Self {
        Self { rights, isolated: true }
    }

    pub(super) fn flags(self) -> Option<u64> {
        let prot = self.rights;
        if prot > 7 || (self.isolated && prot & 6 == 6) {
            return None;
        }
        Some(
            PRESENT | PRIVATE
                | if prot != 0 { USER } else { 0 }
                | if prot & 2 != 0 { WRITABLE } else { 0 }
                | if self.isolated && prot & 4 == 0 { NO_EXEC } else { 0 },
        )
    }
}

fn path(mem: &dyn FrameMemory, root: u64, at: u64) -> Option<([u64; 4], usize)> {
    checked_path(mem, root, at, |_| true)
}

fn checked_path<M: FrameMemory + ?Sized>(
    mem: &M,
    root: u64,
    at: u64,
    mut live: impl FnMut(u64) -> bool,
) -> Option<([u64; 4], usize)> {
    let mut frames = [root, 0, 0, 0];
    for (depth, shift) in LEVELS.into_iter().enumerate() {
        let entry = mem.frame(frames[depth])?[index(at, shift)];
        if entry == 0 {
            return Some((frames, depth));
        }
        if !table(entry) || !live(entry & ADDR_MASK) {
            return None;
        }
        frames[depth + 1] = entry & ADDR_MASK;
    }
    Some((frames, 3))
}

// A preceding run of this same request may already supply a missing
// ancestor. Only count a new table at its first covered address.
fn missing_tables(start: u64, at: u64, depth: usize) -> usize {
    LEVELS[depth..]
        .iter()
        .filter(|&&shift| at == start || at & ((1 << shift) - 1) == 0)
        .count()
}

/// Check a complete set of absent leaves before allocating anything.
/// This counts intermediate tables once, including across PML4 boundaries.
pub fn required(mem: &dyn FrameMemory, root: u64, start: u64, len: u64) -> Option<usize> {
    let mut count = 0;
    for (at, slots) in Runs::new(start, len)? {
        let (frames, depth) = path(mem, root, at)?;
        count += slots.len();
        if depth == 3 && mem.frame(frames[3])?[slots].iter().any(|&entry| entry != 0) {
            return None;
        }
        count += missing_tables(start, at, depth);
    }
    Some(count)
}

/// Split one checked, page-aligned image region into consecutive parts.
/// Each part fits in a single leaf table and is a valid input for
/// [prepare_commit] and [CommitPlan::data_frame_start]. The final byte
/// slice may be shorter than its extent. Initialize the remainder to zero
/// before publishing any page. The caller must own the complete destination.
pub fn image_chunks(
    start: u64,
    len: u64,
    mut data: &[u8],
) -> Option<impl Iterator<Item = (u64, u64, &[u8])>> {
    let end = start.checked_add(len)?;
    if start < BASE || start >= end || end > END
        || (start | len) & (PAGE - 1) != 0 || data.len() as u64 > len
    {
        return None;
    }
    Some(Runs::covering(start, end).map(move |(at, slots)| {
        let span = slots.len() * PAGE as usize;
        let (part, rest) = data.split_at(data.len().min(span));
        data = rest;
        (at, span as u64, part)
    }))
}

/// As [image_chunks], but the first initialized byte starts inside its
/// first page. Return the zero prefix of each part separately. Validate
/// the entire source before yielding any part, including empty BSS tails.
pub fn shifted_image_chunks(
    start: u64,
    len: u64,
    offset: u64,
    mut data: &[u8],
) -> Option<impl Iterator<Item = (u64, u64, usize, &[u8])>> {
    if offset >= PAGE || offset.checked_add(data.len() as u64)? > len {
        return None;
    }
    let mut prefix = offset as usize;
    let spans = image_chunks(start, len, &[])?;
    Some(spans.map(move |(at, bytes, _)| {
        // Every span contains at least one whole page. Only the first
        // consumes any prefix, even when separated by a PML4 boundary.
        let skip = core::mem::take(&mut prefix);
        let count = data.len().min(bytes as usize - skip);
        let (part, rest) = data.split_at(count);
        data = rest;
        (at, bytes, skip, part)
    }))
}

/// A checked interval in a stopped root. The exclusive borrow spans frame
/// allocation and publication. Dropping the plan leaves the root unchanged.
pub struct CommitPlan<'a> {
    mem: &'a mut dyn FrameMemory,
    root: u64,
    start: u64,
    len: u64,
    // x86 encodes X and RX identically. Keep the requested rights too.
    rights: u64,
    leaf: u64,
    count: usize,
}

/// Validate the permissions and all destination slots before allocating.
/// The caller must keep the root stopped and exclusively owned until the
/// plan is consumed and the affected translations have been invalidated.
pub fn prepare_commit(
    mem: &mut dyn FrameMemory,
    root: u64,
    start: u64,
    len: u64,
    prot: impl Into<Protection>,
) -> Option<CommitPlan<'_>> {
    let prot = prot.into();
    let leaf = prot.flags()?;
    let count = required(mem, root, start, len)?;
    Some(CommitPlan {
        mem,
        root,
        start,
        len,
        rights: prot.rights,
        leaf,
        count,
    })
}

impl CommitPlan<'_> {
    /// Total number of data frames and missing tables. This includes the
    /// borrowed pages when publishing with [Self::commit_readonly].
    pub fn frame_count(&self) -> usize {
        self.count
    }

    /// For an interval within one leaf table, return the length of the
    /// zeroed table prefix. All remaining frames supply leaf data in
    /// virtual address order. Across a table boundary these frames can
    /// be interleaved, so a caller with initialized data must split first.
    pub fn data_frame_start(&self) -> Option<usize> {
        let mut runs = Runs::new(self.start, self.len)?;
        let (_, slots) = runs.next()?;
        if runs.next().is_some() {
            return None;
        }
        self.count.checked_sub(slots.len())
    }

    /// Publish this mapping once. All frames must be unique and writable.
    /// Supply zeroed frames, except that leaf frames identified by
    /// [Self::data_frame_start] may be fully initialized with page data.
    /// Check the entire allocation before the first edit.
    pub fn commit(self, fresh: &[u64]) -> Option<()> {
        if self.count != fresh.len() || !valid_frames(self.mem, fresh) {
            return None;
        }
        self.publish(fresh.iter().copied())
    }

    /// Publish R or RX mappings within a single leaf table without copying
    /// data. Supply the number of fresh, zeroed tables returned by
    /// [Self::data_frame_start] and one initialized physical frame per page
    /// in virtual address order. Use [Protection::isolated] for NX data.
    ///
    /// The trusted kernel caller owns the tables and must verify the
    /// provenance and permissions of every borrowed data frame. Keep all
    /// frames pinned and accessible, account for each reference through
    /// unmap and TLB invalidation, and detach shared data before any write.
    /// This operation neither acquires references nor modifies leaf bytes.
    pub fn commit_readonly(self, tables: &[u64], borrowed: &[u64]) -> Option<()> {
        let prefix = self.data_frame_start()?;
        // Reject software write-fault modes as well as hardware writes.
        if !matches!(self.rights, 1 | 5)
            || self.leaf & !NO_EXEC != PRESENT | PRIVATE | USER
            || tables.len() != prefix
            || borrowed.len() != self.count - prefix
            || self.root & !ADDR_MASK != 0
        {
            return None;
        }

        // Include existing ancestors in the exclusion set, even when the
        // destination already has a leaf table and no prefix is required.
        let (mut chain, depth) = path(self.mem, self.root, self.start)?;
        if prefix != LEVELS.len() - depth {
            return None;
        }
        for (i, &frame) in tables.iter().enumerate() {
            let next = depth + 1 + i;
            if frame == 0
                || frame & !ADDR_MASK != 0
                || chain[..next].contains(&frame)
                || self.mem.frame(frame)?.iter().any(|&entry| entry != 0)
            {
                return None;
            }
            chain[next] = frame;
        }
        for &frame in borrowed {
            if frame == 0 || frame & !ADDR_MASK != 0 || chain.contains(&frame) {
                return None;
            }
            self.mem.frame(frame)?;
        }
        // Preflight mutable access only to tables, before linking any of them.
        for frame in chain {
            self.mem.frame_mut(frame)?;
        }
        self.publish(tables.iter().chain(borrowed).copied())
    }

    fn publish(self, frames: impl Iterator<Item = u64>) -> Option<()> {
        let runs = Runs::new(self.start, self.len)?;
        publish(self.mem, self.root, runs, frames, self.leaf)
    }
}

fn valid_frames<M: FrameMemory + ?Sized>(mem: &M, frames: &[u64]) -> bool {
    frames
        .iter()
        .all(|&f| f != 0 && f & !ADDR_MASK == 0 && mem.frame(f).is_some())
}

// Each run consumes missing, zeroed tables followed by initialized data.
// Only the fork path supplies per-leaf flags, after validating *raw* frames.
// The caller guarantees stable write access to every table. Once a link
// is visible, losing access to an earlier table would also prevent rollback.
fn publish<M: FrameMemory + ?Sized>(
    mem: &mut M,
    root: u64,
    runs: Runs,
    mut frames: impl Iterator<Item = u64>,
    leaf: u64,
) -> Option<()> {
    for (at, slots) in runs {
        let mut parent = root;
        for shift in LEVELS {
            let slot = &mut mem.frame_mut(parent)?[index(at, shift)];
            if *slot == 0 {
                *slot = frames.next()? | TABLE;
            }
            parent = *slot & ADDR_MASK;
        }
        for entry in &mut mem.frame_mut(parent)?[slots] {
            *entry = frames.next()? | leaf;
        }
    }
    Some(())
}

/// Commit a range after allocating exactly `required` fresh, zeroed frames.
/// A short allocation or conflict leaves the original mapping untouched.
/// All supplied frames must be unique and writable by the backing memory.
pub fn commit(
    mem: &mut dyn FrameMemory,
    root: u64,
    start: u64,
    len: u64,
    prot: impl Into<Protection>,
    fresh: &[u64],
) -> Option<()> {
    prepare_commit(mem, root, start, len, prot)?.commit(fresh)
}

// A committed page needs the leaf table only. Keep the parent chain and
// partial-depth result in path() for allocation, unmapping and reclamation.
// The user-copy path is generic so a direct physical memory implementation
// can inline the three checked loads. No pointer survives a mapping change.
#[inline]
fn committed_table<M: FrameMemory + ?Sized>(mem: &M, root: u64, at: u64) -> Option<u64> {
    let mut frame = root;
    for shift in LEVELS {
        let entry = mem.frame(frame)?[index(at, shift)];
        if !table(entry) {
            return None;
        }
        frame = entry & ADDR_MASK;
    }
    Some(frame)
}

#[inline]
fn leaf<M: FrameMemory + ?Sized>(mem: &M, root: u64, at: u64) -> Option<(u64, u64)> {
    let pt = committed_table(mem, root, at)?;
    let value = mem.frame(pt)?[index(at, 12)];
    runs::valid(value).then_some((pt, value))
}

/// Is this byte in a committed, user-accessible leaf?
pub fn accessible(mem: &dyn FrameMemory, root: u64, at: u64) -> bool {
    (BASE..END).contains(&at) && leaf(mem, root, at).is_some_and(|(_, v)| v & USER != 0)
}

/// Can this private leaf be used as an instruction pointer? Enforce
/// W^X even when examining a root built with the older permission mode.
#[inline]
pub fn executable<M: FrameMemory + ?Sized>(mem: &M, root: u64, at: u64) -> bool {
    (BASE..END).contains(&at) && leaf(mem, root, at)
        .is_some_and(|(_, flags)| flags & (USER | WRITABLE | NO_EXEC) == USER)
}

/// Check every leaf before copying a user buffer into supervisor memory.
/// The caller keeps this root stopped throughout validation and copying.
pub fn readable<M: FrameMemory + ?Sized>(mem: &M, root: u64, at: u64, len: u64) -> bool {
    accessible_range(mem, root, at, len, USER)
}

/// Copy readable bytes from a stopped, non-current sparse address space.
/// Validate the table chain, the user bit and ownership of every page
/// before copying. Never install the other root or alias the guest pages
/// into the active user process. The caller keeps the space pinned.
pub fn copy_stopped(
    mem: &dyn FrameMemory,
    root: u64,
    at: u64,
    out: &mut [u8],
    mut owned: impl FnMut(u64) -> bool,
) -> Option<()> {
    let len = out.len() as u64;
    if at < BASE || len == 0 || len > LIMIT || at.checked_add(len)? > END
        || root == 0 || root & (PAGE - 1) != 0 || !owned(root)
    {
        return None;
    }
    // An unaligned 2 MiB interval can touch 513 frames. Keep a shared
    // borrow of each page so even a late translation failure cannot
    // expose a partial result. No allocations or second table walk.
    let mut pages = [mem.frame(root)?; (LIMIT / PAGE + 1) as usize];
    let mut count = 0;
    for (page, slots) in Runs::covering(at, at + len) {
        let (chain, depth) = checked_path(mem, root, page, &mut owned)?;
        if depth != 3 {
            return None;
        }
        for &entry in &mem.frame(chain[3])?[slots] {
            let frame = entry & ADDR_MASK;
            if !runs::valid(entry) || entry & USER == 0 || chain.contains(&frame) || !owned(frame) {
                return None;
            }
            pages[count] = mem.frame(frame)?;
            count += 1;
        }
    }
    let mut offset = (at % PAGE) as usize;
    let mut written = 0;
    for &words in &pages[..count] {
        // SAFETY: the complete, initialized [u64; ENTRIES] has PAGE_SIZE
        // bytes and no padding. Only share the borrow for the copy below.
        let bytes = unsafe {
            core::slice::from_raw_parts(words.as_ptr().cast::<u8>(), core::mem::size_of_val(words))
        };
        let n = (PAGE_SIZE - offset).min(out.len() - written);
        out[written..written + n].copy_from_slice(&bytes[offset..offset + n]);
        written += n;
        offset = 0;
    }
    (written == out.len()).then_some(())
}

/// Validate an exact output buffer in the current sparse area. Both
/// endpoints may be unaligned, including a scalar spanning adjacent pages.
/// The caller must prevent mapping changes until the copy completes.
pub fn writable<M: FrameMemory + ?Sized>(mem: &M, root: u64, at: u64, len: u64) -> bool {
    accessible_range(mem, root, at, len, USER | WRITABLE)
}

fn accessible_range<M: FrameMemory + ?Sized>(mem: &M, root: u64, at: u64, len: u64, mask: u64) -> bool {
    if len == 0 || len > LIMIT || at < BASE {
        return false;
    }
    let Some(end) = at.checked_add(len).filter(|end| *end <= END) else {
        return false;
    };
    if (at ^ (end - 1)) < PAGE {
        return leaf(mem, root, at).is_some_and(|(_, flags)| flags & mask == mask);
    }
    Runs::covering(at, end).all(|(page, slots)| {
        runs::checked(mem, root, page, slots, mask).is_some()
    })
}

/// Apply read-only, writable or inaccessible status atomically. This changes
/// no physical ownership. Only a fully committed range can be protected.
pub fn protect(
    mem: &mut dyn FrameMemory,
    root: u64,
    start: u64,
    len: u64,
    prot: impl Into<Protection>,
) -> Option<()> {
    protect_with_flush(mem, root, start, len, prot).map(drop)
}

/// Translations to invalidate after a successful change to private leaves.
/// A root shared with other active processors would also need a shootdown.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[must_use = "invalidate cached permissions before the owner can resume"]
pub enum ProtectionFlush {
    /// One or two validated 4 KiB pages. No parent entry changed.
    Pages(u64, Option<u64>),
    /// Reload the address space for a larger interval.
    Root,
}

/// Apply the same changes as [`protect`], returning the exact translations
/// for a short range. All leaves are validated before the first update.
/// Callers must own the stopped root until invalidation is complete.
pub fn protect_with_flush(
    mem: &mut dyn FrameMemory,
    root: u64,
    start: u64,
    len: u64,
    prot: impl Into<Protection>,
) -> Option<ProtectionFlush> {
    let bits = prot.into().flags()?;
    let runs = Runs::new(start, len)?;
    if len <= PAGE * 2 {
        // JIT compilers repeatedly change these same permissions. Keep
        // both checked entries to avoid walking four levels a second time.
        let (table, value) = leaf(mem, root, start)?;
        let next = if len == PAGE * 2 {
            Some(leaf(mem, root, start + PAGE)?)
        } else {
            None
        };
        mem.frame_mut(table)?[index(start, 12)] = private::permissions(value, bits);
        if let Some((table, value)) = next {
            mem.frame_mut(table)?[index(start + PAGE, 12)] = private::permissions(value, bits);
        }
        return Some(ProtectionFlush::Pages(start, next.map(|_| start + PAGE)));
    }
    // The limit allows at most two leaf tables. Check every slot in
    // both tables before publishing any change, including across PML4 slots.
    let mut tables = [0; 2];
    for (i, (at, slots)) in runs.clone().enumerate() {
        *tables.get_mut(i)? = runs::checked(mem, root, at, slots, 0)?;
    }
    for (table, (_, slots)) in tables.into_iter().zip(runs) {
        for entry in &mut mem.frame_mut(table)?[slots] {
            *entry = private::permissions(*entry, bits);
        }
    }
    Some(ProtectionFlush::Root)
}

/// Unmap any committed parts and reclaim empty paths bottom up. The supplied
/// callback must not reuse a frame before the owner flushes the TLB.
pub fn unmap(
    mem: &mut dyn FrameMemory,
    root: u64,
    start: u64,
    len: u64,
    mut free: impl FnMut(u64),
) -> Option<usize> {
    let mut count = 0;
    for (at, slots) in Runs::new(start, len)? {
        let (frames, depth) = path(mem, root, at)?;
        if depth != 3 {
            continue;
        }
        for entry in &mut mem.frame_mut(frames[3])?[slots] {
            if *entry != 0 {
                let data = core::mem::take(entry) & ADDR_MASK;
                free(data);
                count += 1;
            }
        }
        for depth in (1..=3).rev() {
            if mem.frame(frames[depth])?.iter().any(|&v| v != 0) {
                break;
            }
            mem.frame_mut(frames[depth - 1])?[index(at, LEVELS[depth - 1])] = 0;
            free(frames[depth]);
            count += 1;
        }
    }
    Some(count)
}

/// Copy a bounded range to an inactive root using private, zeroed frames.
/// The source must be fully committed, including pages with no user access.
/// Verify all source and destination leaves before publishing a mapping.
/// Both roots must be stopped. The caller owns all the supplied frames.
pub fn duplicate(
    mem: &mut dyn FrameMemory,
    active: u64,
    parked: u64,
    start: u64,
    len: u64,
    fresh: &[u64],
) -> Option<()> {
    if active == parked {
        return None;
    }
    let runs = Runs::new(start, len)?;
    // Both roots stay stopped. Retain only the source table addresses,
    // never a borrow across commit. Check even inaccessible source pages.
    let mut sources = [0; 2];
    for (i, (at, slots)) in runs.clone().enumerate() {
        let src = committed_table(mem, active, at)?;
        for &entry in &mem.frame(src)?[slots] {
            if !runs::valid(entry) {
                return None;
            }
            mem.frame(entry & ADDR_MASK)?;
        }
        *sources.get_mut(i)? = src;
    }
    commit(mem, parked, start, len, 0, fresh)?;
    for (src, (at, slots)) in sources.into_iter().zip(runs) {
        let dst = committed_table(mem, parked, at).expect("new private table");
        for slot in slots {
            let old = mem.frame(src).expect("validated source")[slot];
            let new = mem.frame(dst).expect("new private page")[slot] & ADDR_MASK;
            let data = *mem.frame(old & ADDR_MASK).expect("validated source data");
            *mem.frame_mut(new).expect("private data") = data;
            mem.frame_mut(dst).expect("private leaf table")[slot] = new | private::copy_flags(old);
        }
    }
    Some(())
}

/// Swap only the runtime's sparse subtrees, leaving the native caller's code,
/// stack, heap and kernel mappings intact. No root or frame comes from the user.
/// Reload the active CR3 before resuming any potentially affected user code.
pub fn exchange(mem: &mut dyn FrameMemory, active: u64, parked: u64) -> Option<()> {
    if active == parked {
        return None;
    }
    for root in [active, parked] {
        let table = mem.frame(root)?;
        for i in SLOTS {
            if table[i] != 0 && !private(i, table[i]) {
                return None;
            }
        }
    }
    let current = detach(mem, active);
    let target = detach(mem, parked);
    target.restore(mem, active);
    current.restore(mem, parked);
    Some(())
}

/// The top-level entries of one private, temporarily suspended address space.
pub struct Detached([u64; SLOTS.end - SLOTS.start]);

/// Remove only owned slots before lending this root to a nested process.
pub fn detach(mem: &mut dyn FrameMemory, root: u64) -> Detached {
    let mut entries = Detached([0; SLOTS.end - SLOTS.start]);
    let page = mem.frame_mut(root).expect("live root");
    for i in SLOTS {
        if private(i, page[i]) {
            entries.0[i - SLOTS.start] = core::mem::take(&mut page[i]);
        }
    }
    entries
}

impl Detached {
    /// Put back a parent address space once its temporary user has exited.
    pub fn restore(self, mem: &mut dyn FrameMemory, root: u64) {
        let page = mem.frame_mut(root).expect("live root");
        for (i, e) in SLOTS.zip(self.0) {
            if e != 0 {
                assert_eq!(page[i], 0);
                page[i] = e
            }
        }
    }

    /// Release an entire detached address space. No other owner may use it.
    pub fn release(self, mem: &dyn FrameMemory, free: impl FnMut(u64)) {
        self.release_checked(mem, |_| true, free);
    }

    /// Check every table against the allocator before following a link.
    /// A torn or non-private link must never be reinterpreted as an owned
    /// physical pointer. Report the first bad table and index, still draining
    /// the other valid subtrees. The free callback validates data ownership.
    pub fn release_checked(
        self,
        mem: &dyn FrameMemory,
        mut live: impl FnMut(u64) -> bool,
        mut free: impl FnMut(u64),
    ) -> Option<(u64, usize)> {
        fn walk(
            mem: &dyn FrameMemory,
            entries: &[u64],
            parent: u64,
            level: u8,
            live: &mut impl FnMut(u64) -> bool,
            free: &mut impl FnMut(u64),
            bad: &mut Option<(u64, usize)>,
        ) {
            for (i, &entry) in entries.iter().enumerate() {
                if entry == 0 {
                    continue;
                }
                let frame = entry & ADDR_MASK;
                if level == 0 {
                    if frame == 0 || entry & (PRIVATE | PRESENT | HUGE) != PRIVATE | PRESENT {
                        bad.get_or_insert((parent, i));
                        continue;
                    }
                } else {
                    if !table(entry) || !live(frame) {
                        bad.get_or_insert((parent, i));
                        continue;
                    }
                    let Some(children) = mem.frame(frame) else {
                        bad.get_or_insert((parent, i));
                        continue;
                    };
                    walk(mem, children, frame, level - 1, live, free, bad);
                }
                free(frame);
            }
        }
        let mut bad = None;
        walk(mem, &self.0, 0, 3, &mut live, &mut free, &mut bad);
        bad
    }
}

#[cfg(test)]
mod tests {
    use super::super::ENTRIES;
    use super::super::alloc::{vec, vec::Vec};
    use super::*;
    mod batches;
    mod stopped;
    mod readonly;
    mod private_fork;
    mod sampling;

    struct Ram(Vec<[u64; ENTRIES]>);
    impl FrameMemory for Ram {
        fn alloc_frame(&mut self) -> Option<u64> {
            None
        }
        fn frame(&self, f: u64) -> Option<&[u64; ENTRIES]> {
            self.0.get(f as usize / PAGE_SIZE)
        }
        fn frame_mut(&mut self, f: u64) -> Option<&mut [u64; ENTRIES]> {
            self.0.get_mut(f as usize / PAGE_SIZE)
        }
    }
    fn frames(count: u64) -> Vec<u64> {
        (1..=count).map(|n| n * PAGE).collect()
    }

    #[test]
    fn detached_walk_skips_unknown_tables_and_nonprivate_leaves() {
        let mut mem = Ram(vec![[0; ENTRIES]; 12]);
        commit(&mut mem, 0, BASE, 2 * PAGE, 3, &frames(5)).unwrap();
        let mut released = Vec::new();
        mem.frame_mut(3 * PAGE).unwrap()[0] &= !PRIVATE;
        // Reject an aligned table address even when it looks present.
        mem.frame_mut(PAGE).unwrap()[1] = 7 * PAGE | TABLE;
        mem.frame_mut(7 * PAGE).unwrap()[0] = 8 * PAGE | TABLE;
        let bad = detach(&mut mem,0).release_checked(
            &mem, |f| f < 6 * PAGE, |f| released.push(f)
        );
        assert_eq!(bad, Some((3*PAGE, 0)));
        released.sort_unstable();
        assert_eq!(released, vec![PAGE,2*PAGE,3*PAGE,5*PAGE]);
        assert_eq!(mem.frame(0).unwrap()[SLOTS.start], 0);
    }

    #[test]
    fn aliases_preserve_rights_drop_in_any_order_and_do_not_own_tables() {
        let mut mem = Ram(vec![[0; ENTRIES]; 12]);
        let mut refs = Aliases::default();
        commit(&mut mem, 0, BASE, PAGE, 3, &frames(4)).unwrap();
        commit(&mut mem, 0, BASE + PAGE, PAGE, 1, &[5 * PAGE]).unwrap();
        commit(&mut mem, 0, BASE + 2 * PAGE, PAGE, 0, &[6 * PAGE]).unwrap();
        let mut freed = refs.share(&mut mem, 0, 0, BASE, BASE + PAGE, PAGE).unwrap();
        assert_eq!(freed, vec![5 * PAGE]);
        freed.extend(
            refs.share(&mut mem, 0, 0, BASE + PAGE, BASE + 2 * PAGE, PAGE)
                .unwrap(),
        );
        assert_eq!(refs.extra(), 2);
        assert_ne!(leaf(&mem, 0, BASE).unwrap().1 & WRITABLE, 0);
        assert_eq!(leaf(&mem, 0, BASE + PAGE).unwrap().1 & WRITABLE, 0);
        assert!(!accessible(&mem, 0, BASE + 2 * PAGE));
        mem.frame_mut(4 * PAGE).unwrap()[7] = 42;
        let other = leaf(&mem, 0, BASE + PAGE).unwrap().1 & ADDR_MASK;
        assert_eq!(mem.frame(other).unwrap()[7], 42);
        unmap(&mut mem, 0, BASE, PAGE, |f| {
            if refs.release(f) {
                freed.push(f)
            }
        })
        .unwrap();
        assert_eq!(freed, vec![5 * PAGE, 6 * PAGE]);
        assert_eq!(refs.extra(), 1);
        detach(&mut mem, 0).release(&mem, |f| {
            if refs.release(f) {
                freed.push(f)
            }
        });
        freed.sort_unstable();
        assert_eq!(freed, frames(6));
        assert_eq!(refs.extra(), 0);
    }

    #[test]
    fn shared_pages_survive_parked_root_exchange_and_child_discard() {
        let mut mem = Ram(vec![[0; ENTRIES]; 11]);
        let mut refs = Aliases::default();
        let parked = 9 * PAGE;
        commit(&mut mem, 0, BASE, PAGE, 3, &frames(4)).unwrap();
        duplicate(&mut mem, 0, parked, BASE, PAGE, &frames(8)[4..]).unwrap();
        let mut freed = refs.share(&mut mem, 0, parked, BASE, BASE, PAGE).unwrap();
        assert_eq!(freed, vec![8 * PAGE]);
        exchange(&mut mem, 0, parked).unwrap();
        let frame = leaf(&mem, 0, BASE).unwrap().1 & ADDR_MASK;
        mem.frame_mut(frame).unwrap()[2] = 73;
        assert_eq!(leaf(&mem, parked, BASE).unwrap().1 & ADDR_MASK, frame);
        detach(&mut mem, parked).release(&mem, |f| {
            if refs.release(f) {
                freed.push(f)
            }
        });
        assert_eq!(refs.extra(), 0);
        assert!(!freed.contains(&frame));
        assert_eq!(mem.frame(frame).unwrap()[2], 73);
        detach(&mut mem, 0).release(&mem, |f| {
            if refs.release(f) {
                freed.push(f)
            }
        });
        freed.sort_unstable();
        assert_eq!(freed, frames(8));
    }

    #[test]
    fn import_from_parked_range_retains_rights_and_survives_source_teardown() {
        let mut mem = Ram(vec![[0; ENTRIES]; 11]);
        let parked = 9 * PAGE;
        let dst = BASE + 13 * PAGE;
        commit(&mut mem, parked, BASE, PAGE, 3, &frames(4)).unwrap();
        commit(&mut mem, 0, dst, PAGE, 1, &frames(8)[4..]).unwrap();
        let mut refs = Aliases::default();
        let mut freed = refs.share_from(&mut mem, parked, 0, BASE, dst, PAGE).unwrap();
        let before = leaf(&mem, parked, BASE).unwrap().1 & ADDR_MASK;
        mem.frame_mut(before).unwrap()[3] = 42;
        let target = leaf(&mem, 0, dst).unwrap().1;
        assert_eq!(target & ADDR_MASK, before);
        assert_eq!(target & WRITABLE, 0);
        assert_eq!(refs.extra(), 1);
        for root in [parked, 0] {
            detach(&mut mem, root).release(&mem, |f| {
                if refs.release(f) {
                    freed.push(f);
                }
            });
            if root == parked {
                assert!(!freed.contains(&before));
                assert_eq!(mem.frame(target & ADDR_MASK).unwrap()[3], 42);
            }
        }
        freed.sort_unstable();
        assert_eq!(freed, frames(8));
        assert_eq!(refs.extra(), 0);
    }

    #[test]
    fn import_rejects_inaccessible_pages_and_cannot_upgrade_a_read_only_source() {
        let mut mem = Ram(vec![[0; ENTRIES]; 12]);
        let mut refs = Aliases::default();
        let parked = 11 * PAGE;
        let dst = BASE + 5 * PAGE;
        commit(&mut mem, parked, BASE, 2 * PAGE, 3, &frames(5)).unwrap();
        commit(&mut mem, 0, dst, 2 * PAGE, 3, &frames(10)[5..]).unwrap();
        for (source, target) in [(1, 3), (0, 1), (3, 0)] {
            protect(&mut mem, parked, BASE + PAGE, PAGE, source).unwrap();
            protect(&mut mem, 0, dst + PAGE, PAGE, target).unwrap();
            let saved = mem.0.clone();
            assert!(refs.share_from(&mut mem, parked, 0, BASE, dst, 2 * PAGE).is_none());
            assert_eq!(mem.0, saved);
            assert_eq!(refs.extra(), 0);
        }
        for (root, source, at, size) in [
            (0, dst, dst, PAGE),
            (parked, BASE - PAGE, dst, PAGE),
            (parked, BASE, dst + 2 * PAGE, PAGE),
            (parked, BASE, dst, LIMIT + PAGE),
            (parked, BASE, dst, 0),
            (parked, BASE, dst + 1, PAGE),
        ] {
            assert!(refs.share_from(&mut mem, root, 0, source, at, size).is_none());
            assert_eq!(refs.extra(), 0);
        }
    }

    #[test]
    fn private_copy_preserves_bytes_and_rights_then_isolates_writes_and_teardown() {
        let mut mem = Ram(vec![[0; ENTRIES]; 12]);
        let parked = 11 * PAGE;
        let dst = BASE + 7 * PAGE;
        commit(&mut mem, parked, BASE, PAGE, 5, &frames(4)).unwrap();
        commit(&mut mem, 0, dst, 2 * PAGE, 1, &frames(9)[4..]).unwrap();
        let mut refs = Aliases::default();
        assert_eq!(refs.private_count(&mem, 0, dst, 2 * PAGE), Some(0));
        let mut freed = refs
            .share_from(&mut mem, parked, 0, BASE, dst, PAGE)
            .unwrap();
        let from = leaf(&mem, parked, BASE).unwrap().1 & ADDR_MASK;
        mem.frame_mut(from).unwrap()[ENTRIES - 1] = 42;
        let before = leaf(&mem, 0, dst).unwrap().1;
        let unshared = leaf(&mem, 0, dst + PAGE).unwrap().1;
        assert_eq!(refs.private_count(&mem, 0, dst, 2 * PAGE), Some(1));
        refs.private_copy(&mut mem, 0, dst, 2 * PAGE, &[10 * PAGE])
            .unwrap();
        assert_eq!(refs.extra(), 0);
        assert_eq!(leaf(&mem, 0, dst + PAGE).unwrap().1, unshared);
        let after = leaf(&mem, 0, dst).unwrap().1;
        assert_eq!(before & !ADDR_MASK, after & !ADDR_MASK);
        assert_eq!(after & ADDR_MASK, 10 * PAGE);
        assert_eq!(mem.frame(from), mem.frame(10 * PAGE));
        protect(&mut mem, 0, dst, PAGE, 3).unwrap();
        mem.frame_mut(10 * PAGE).unwrap()[ENTRIES - 1] = 99;
        assert_eq!(mem.frame(from).unwrap()[ENTRIES - 1], 42);
        for root in [0, parked] {
            detach(&mut mem, root).release(&mem, |f| {
                if refs.release(f) {
                    freed.push(f);
                }
            });
        }
        freed.sort_unstable();
        assert_eq!(freed, frames(10));
    }

    #[test]
    fn private_copy_requires_all_fresh_frames_and_every_leaf_read_only() {
        let mut mem = Ram(vec![[0; ENTRIES]; 12]);
        let mut refs = Aliases::default();
        commit(&mut mem, 0, BASE, 4 * PAGE, 1, &frames(7)).unwrap();
        let dst = BASE + 2 * PAGE;
        refs.share(&mut mem, 0, 0, BASE, dst, 2 * PAGE).unwrap();
        assert_eq!(refs.private_count(&mem, 0, dst, 2 * PAGE), Some(2));
        let before = mem.0.clone();
        for bad in [
            &[][..],
            &[8 * PAGE],
            &[8 * PAGE, 0],
            &[8 * PAGE, 8 * PAGE],
            &[8 * PAGE, 9 * PAGE + 1],
            &[8 * PAGE, 4 * PAGE],
            &[8 * PAGE, 12 * PAGE],
            &[8 * PAGE, 9 * PAGE, 10 * PAGE],
        ] {
            assert!(refs.private_copy(&mut mem, 0, dst, 2 * PAGE, bad).is_none());
            assert_eq!(mem.0, before);
            assert_eq!(refs.extra(), 2);
        }
        for (start, len) in [
            (BASE - PAGE, PAGE),
            (dst, 3 * PAGE),
            (dst, LIMIT + PAGE),
            (dst, 0),
            (dst + 1, PAGE),
            (dst, PAGE + 1),
        ] {
            assert!(refs.private_count(&mem, 0, start, len).is_none());
        }
        for prot in [0, 3] {
            protect(&mut mem, 0, dst + PAGE, PAGE, prot).unwrap();
            let before = mem.0.clone();
            assert!(refs.private_count(&mem, 0, dst, 2 * PAGE).is_none());
            assert!(
                refs.private_copy(&mut mem, 0, dst, 2 * PAGE, &[8 * PAGE, 9 * PAGE])
                    .is_none()
            );
            assert_eq!(mem.0, before);
            assert_eq!(refs.extra(), 2);
        }
    }

    #[test]
    fn private_copy_of_repeated_local_aliases_retains_one_original() {
        let mut mem = Ram(vec![[0; ENTRIES]; 9]);
        let mut refs = Aliases::default();
        commit(&mut mem, 0, BASE, 3 * PAGE, 1, &frames(6)).unwrap();
        mem.frame_mut(4 * PAGE).unwrap()[0] = 77;
        for n in 1..3 {
            refs.share(&mut mem, 0, 0, BASE, BASE + n * PAGE, PAGE)
                .unwrap();
        }
        assert_eq!(refs.private_count(&mem, 0, BASE, 3 * PAGE), Some(2));
        refs.private_copy(&mut mem, 0, BASE, 3 * PAGE, &[7 * PAGE, 8 * PAGE])
            .unwrap();
        let mut backing = [0; 3];
        for (n, frame) in backing.iter_mut().enumerate() {
            *frame = leaf(&mem, 0, BASE + n as u64 * PAGE).unwrap().1 & ADDR_MASK;
            assert_eq!(mem.frame(*frame).unwrap()[0], 77);
        }
        backing.sort_unstable();
        assert_eq!(backing, [4 * PAGE, 7 * PAGE, 8 * PAGE]);
        assert_eq!(refs.extra(), 0);
    }

    #[test]
    fn alias_ledger_reclaims_multiple_banks_and_unshared_neighbours() {
        let mut mem = Ram(vec![[0; ENTRIES]; 1029]);
        let mut refs = Aliases::default();
        commit(&mut mem, 0, BASE, LIMIT, 1, &frames(515)).unwrap();
        commit(&mut mem, 0, BASE + LIMIT, LIMIT, 1, &frames(1028)[515..]).unwrap();
        let mut freed = refs
            .share(&mut mem, 0, 0, BASE, BASE + LIMIT, LIMIT)
            .unwrap();
        assert_eq!(refs.extra(), 512);
        for at in [BASE, BASE + LIMIT] {
            unmap(&mut mem, 0, at, LIMIT, |f| {
                if refs.release(f) {
                    freed.push(f);
                }
            })
            .unwrap();
            assert_eq!(refs.extra(), 0);
        }
        freed.sort_unstable();
        assert_eq!(freed, frames(1028));
    }

    #[test]
    fn alias_validation_never_partially_replaces_a_destination() {
        let mut mem = Ram(vec![[0; ENTRIES]; 12]);
        let mut refs = Aliases::default();
        commit(&mut mem, 0, BASE, 4 * PAGE, 3, &frames(7)).unwrap();
        for (from, to, len) in [
            (0, BASE, PAGE),
            (BASE, END, PAGE),
            (BASE + 1, BASE, PAGE),
            (BASE, BASE + 1, PAGE),
            (BASE, BASE + PAGE, 0),
            (BASE, BASE + PAGE, LIMIT + PAGE),
            (BASE, BASE + PAGE, 2 * PAGE),
            (BASE, BASE + 3 * PAGE, 2 * PAGE),
            (BASE + 3 * PAGE, BASE, 2 * PAGE),
        ] {
            let before = mem.0.clone();
            assert!(refs.share(&mut mem, 0, 0, from, to, len).is_none());
            assert_eq!(before, mem.0);
            assert_eq!(refs.extra(), 0);
        }
        refs.share(&mut mem, 0, 0, BASE, BASE + 3 * PAGE, PAGE)
            .unwrap();
        let before = mem.0.clone();
        assert!(
            refs.share(&mut mem, 0, 0, BASE, BASE + 2 * PAGE, 2 * PAGE)
                .is_none()
        );
        assert_eq!(before, mem.0);
        assert_eq!(refs.extra(), 1);
        mem.0[3][0] &= !PRIVATE;
        assert!(
            refs.share(&mut mem, 0, 0, BASE, BASE + PAGE, PAGE)
                .is_none()
        );
        assert_eq!(refs.extra(), 1);
    }

    #[test]
    fn rejects_foreign_roots_overflows_and_double_commit() {
        let mut mem = Ram(vec![[0; ENTRIES]; 9]);
        for (addr, len) in [
            (0, PAGE),
            (BASE - 1, PAGE),
            (BASE, 0),
            (END, PAGE),
            (BASE, PAGE + 1),
            (BASE, LIMIT + PAGE),
            (u64::MAX - PAGE + 1, PAGE),
        ] {
            assert_eq!(required(&mem, 0, addr, len), None);
        }
        mem.0[0][SLOTS.start] = PAGE | PRESENT | WRITABLE | USER;
        assert_eq!(required(&mem, 0, BASE, PAGE), None);
        assert!(detach(&mut mem, 0).0.iter().all(|&v| v == 0));
        mem.0[0][SLOTS.start] = 0;
        assert_eq!(required(&mem, 0, BASE, PAGE), Some(4));
        for f in [frames(3), vec![PAGE, 2 * PAGE, 3 * PAGE, 9 * PAGE]] {
            assert_eq!(commit(&mut mem, 0, BASE, PAGE, 3, &f), None);
            assert_eq!(mem.0[0][SLOTS.start], 0);
        }
        commit(&mut mem, 0, BASE, PAGE, 3, &frames(4)).unwrap();
        assert_eq!(required(&mem, 0, BASE, PAGE), None);
        assert_eq!(required(&mem, 0, BASE + PAGE, PAGE), Some(1));
    }

    #[test]
    fn parked_root_copies_data_rights_and_stays_private_across_switches() {
        let mut mem = Ram(vec![[0; ENTRIES]; 14]);
        let other = PAGE * 6;
        let fresh = frames(5);
        let copy_frames = (7..12).map(|f| f * PAGE).collect::<Vec<_>>();
        mem.0[0][1] = 0x123;
        commit(&mut mem, 0, BASE, PAGE * 2, 3, &fresh).unwrap();
        mem.0[4][42] = 6;
        mem.0[5][0] = 99;
        protect(&mut mem, 0, BASE + PAGE, PAGE, 0).unwrap();
        assert!(duplicate(&mut mem, 0, other, BASE, PAGE * 3, &copy_frames).is_none());
        assert!(duplicate(&mut mem, 0, other, BASE, PAGE * 2, &copy_frames[..4]).is_none());
        assert_eq!(mem.0[6][SLOTS.start], 0);
        duplicate(&mut mem, 0, other, BASE, PAGE * 2, &copy_frames).unwrap();
        assert!(accessible(&mem, other, BASE));
        assert!(!accessible(&mem, other, BASE + PAGE));
        assert_eq!(mem.0[10][42], 6);
        assert_eq!(mem.0[11][0], 99);
        mem.0[10][42] = 42;
        exchange(&mut mem, 0, other).unwrap();
        assert_eq!(leaf(&mem, 0, BASE).unwrap().1 & ADDR_MASK, 10 * PAGE);
        assert_eq!(mem.0[0][1], 0x123);
        exchange(&mut mem, 0, other).unwrap();
        assert_eq!(mem.0[4][42], 6);
        let mut freed = Vec::new();
        detach(&mut mem, other).release(&mem, |p| freed.push(p));
        freed.sort();
        assert_eq!(freed, copy_frames);
        assert!(accessible(&mem, 0, BASE));
    }

    #[test]
    fn foreign_mappings_do_not_move_even_when_the_other_side_is_valid() {
        let mut mem = Ram(vec![[0; ENTRIES]; 7]);
        commit(&mut mem, 0, BASE, PAGE, 3, &frames(4)).unwrap();
        mem.0[5][SLOTS.end - 1] = PAGE | PRESENT;
        let before = mem.0.clone();
        assert!(exchange(&mut mem, 0, 5 * PAGE).is_none());
        assert!(exchange(&mut mem, 0, 0).is_none());
        assert_eq!(mem.0, before);
    }

    #[test]
    fn counts_tables_across_boundaries_and_releases_just_owned_frames() {
        for (shift, n) in [(12, 5), (21, 6), (30, 7), (39, 8)] {
            let mut mem = Ram(vec![[0; ENTRIES]; 10]);
            let addr = BASE + (1 << shift) - PAGE;
            assert_eq!(required(&mem, 0, addr, PAGE * 2), Some(n));
            let fresh = frames(n as u64);
            commit(&mut mem, 0, addr, PAGE * 2, 5, &fresh).unwrap();
            let mut freed = Vec::new();
            let one = unmap(&mut mem, 0, addr, PAGE, |f| freed.push(f)).unwrap();
            assert!(!accessible(&mem, 0, addr));
            assert!(accessible(&mem, 0, addr + PAGE));
            let rest = unmap(&mut mem, 0, addr, 2 * PAGE, |f| freed.push(f)).unwrap();
            assert_eq!(one + rest, n);
            freed.sort();
            assert_eq!(freed, fresh);
            assert_eq!(mem.0[0], [0; ENTRIES]);
        }
    }

    #[test]
    fn short_protection_returns_only_the_modified_pages_across_boundaries() {
        for shift in [12, 21, 30, 39] {
            let mut mem = Ram(vec![[0; ENTRIES]; 12]);
            let first = BASE + (1 << shift) - PAGE;
            let second = first + PAGE;
            let count = required(&mem, 0, first, 3 * PAGE).unwrap();
            commit(&mut mem, 0, first, 3 * PAGE, 3, &frames(count as u64)).unwrap();
            assert_eq!(
                protect_with_flush(&mut mem, 0, first, 2 * PAGE, 0),
                Some(ProtectionFlush::Pages(first, Some(second)))
            );
            assert!(!accessible(&mem, 0, first));
            assert!(!accessible(&mem, 0, second));
            assert!(accessible(&mem, 0, second + PAGE));
            assert_eq!(
                protect_with_flush(&mut mem, 0, second, PAGE, 5),
                Some(ProtectionFlush::Pages(second, None))
            );
            assert_eq!(leaf(&mem, 0, second).unwrap().1 & (USER | WRITABLE), USER);
            assert_eq!(
                protect_with_flush(&mut mem, 0, first, 3 * PAGE, 3),
                Some(ProtectionFlush::Root)
            );
            for at in [first, second, second + PAGE] {
                assert_ne!(leaf(&mem, 0, at).unwrap().1 & WRITABLE, 0);
            }
        }
    }

    #[test]
    fn short_protection_checks_the_complete_range_before_publishing_changes() {
        let mut mem = Ram(vec![[0; ENTRIES]; 6]);
        let p = END - 2 * PAGE;
        commit(&mut mem, 0, p, PAGE, 3, &frames(4)).unwrap();
        let before = mem.0.clone();
        for (start, len, prot) in [
            (p, 2 * PAGE, 0),
            (p, PAGE, 8),
            (p, 0, 3),
            (p, PAGE + 1, 0),
            (p + 1, PAGE, 0),
            (END - PAGE, PAGE * 2, 0),
        ] {
            assert_eq!(protect_with_flush(&mut mem, 0, start, len, prot), None);
            assert_eq!(mem.0, before);
        }
    }

    #[test]
    fn executable_rechecks_permissions_and_parent_tables() {
        let mut mem = Ram(vec![[0; ENTRIES]; 5]);
        let rx = Protection::isolated(5);
        let check = |mem: &Ram, expected| {
            let ip = BASE + PAGE - 1;
            assert_eq!(executable::<Ram>(mem, 0, ip), expected);
            assert_eq!(executable::<dyn FrameMemory>(mem, 0, ip), expected);
        };
        commit(&mut mem, 0, BASE, PAGE, rx, &frames(4)).unwrap();
        check(&mem, true);
        // Legacy mappings can lack USER or allow writes without setting NX.
        for denied in [Protection::isolated(1), Protection::from(0), Protection::from(7)] {
            protect(&mut mem, 0, BASE, PAGE, denied).unwrap();
            check(&mem, false);
            protect(&mut mem, 0, BASE, PAGE, rx).unwrap();
            check(&mem, true);
        }
        let saved = detach(&mut mem, 0);
        check(&mem, false);
        saved.restore(&mut mem, 0);
        check(&mem, true);
    }

    #[test]
    fn protected_data_stays_non_executable_after_copy_exchange_and_short_updates() {
        let mut mem = Ram(vec![[0; ENTRIES]; 12]);
        let parked = 11 * PAGE;
        let rights = Protection::isolated;
        for invalid in [6, 7, 8, u64::MAX] {
            let before = mem.0.clone();
            assert!(commit(&mut mem, 0, BASE, PAGE, rights(invalid), &frames(4)).is_none());
            assert_eq!(mem.0, before);
        }
        commit(&mut mem, 0, BASE, 2 * PAGE, rights(3), &frames(5)).unwrap();
        assert!(writable(&mem, 0, BASE, 2 * PAGE));
        assert!(!executable(&mem, 0, BASE));
        protect(&mut mem, 0, BASE, 2 * PAGE, rights(1)).unwrap();
        protect(&mut mem, 0, BASE, PAGE, rights(5)).unwrap();
        assert!(!writable(&mem, 0, BASE, 2 * PAGE));
        assert!(readable(&mem, 0, BASE + PAGE - 1, 2));
        duplicate(&mut mem, 0, parked, BASE, 2 * PAGE, &frames(10)[5..]).unwrap();
        exchange(&mut mem, 0, parked).unwrap();
        assert!(executable(&mem, 0, BASE + PAGE - 1));
        assert!(!executable(&mem, 0, BASE + PAGE));
        let before = mem.0.clone();
        assert!(protect(&mut mem, 0, BASE, 2 * PAGE, rights(7)).is_none());
        assert_eq!(mem.0, before);
        protect(&mut mem, 0, BASE, PAGE, rights(0)).unwrap();
        assert!(!executable(&mem, 0, BASE));
        assert!(!readable(&mem, 0, BASE + PAGE - 1, 2));
        assert!(readable(&mem, 0, BASE + PAGE, PAGE));
        for (start, len) in [(0, 1), (BASE, 0), (u64::MAX, 2), (END - 1, 2), (BASE, LIMIT + 1)] {
            assert!(!readable(&mem, 0, start, len));
        }
    }

    #[test]
    fn long_protection_switches_all_leaves_together_without_leaking_execute() {
        let mut mem = Ram(vec![[0; ENTRIES]; 8]);
        let rights = Protection::isolated;
        commit(&mut mem, 0, BASE, 3 * PAGE, rights(1), &frames(6)).unwrap();
        for prot in [5, 3, 5, 1, 0] {
            protect(&mut mem, 0, BASE, 3 * PAGE, rights(prot)).unwrap();
            assert_eq!(readable(&mem, 0, BASE, 3 * PAGE), prot != 0);
            assert_eq!(writable(&mem, 0, BASE, 3 * PAGE), prot == 3);
            for at in [BASE, BASE + PAGE, BASE + 3 * PAGE - 1] {
                assert_eq!(executable(&mem, 0, at), prot == 5);
            }
        }
        assert!(!executable(&mem, 0, END));
        assert!(!executable(&mem, 0, u64::MAX));
    }

    #[test]
    fn unaligned_kernel_outputs_check_every_user_page_before_writing() {
        let mut mem = Ram(vec![[0; ENTRIES]; 8]);
        commit(&mut mem, 0, BASE, 3 * PAGE, 3, &frames(6)).unwrap();
        let start = BASE + PAGE - 1;
        assert!(writable(&mem, 0, start, PAGE + 2));
        for (start, len) in [
            (BASE, 0), (BASE - 1, 2), (END - 1, 2), (u64::MAX - 1, 4),
            (BASE, LIMIT + 1), (BASE + 3 * PAGE - 1, 2),
        ] {
            assert!(!writable(&mem, 0, start, len));
        }
        for rights in [1, 5, 0] {
            protect(&mut mem, 0, BASE + PAGE, PAGE, rights).unwrap();
            assert!(writable(&mem, 0, start, 1));
            assert!(!writable(&mem, 0, start, 2));
            assert!(!writable(&mem, 0, start, PAGE + 2));
            assert!(writable(&mem, 0, BASE + 2 * PAGE, 1));
        }
        protect(&mut mem, 0, BASE + PAGE, PAGE, 3).unwrap();
        assert!(writable(&mem, 0, start, 16));
    }

    #[test]
    fn holes_and_no_access_do_not_expose_or_lose_pages() {
        let mut mem = Ram(vec![[0; ENTRIES]; 7]);
        commit(&mut mem, 0, BASE, PAGE, 3, &frames(4)).unwrap();
        assert_eq!(protect(&mut mem, 0, BASE, 2 * PAGE, 0), None);
        assert!(accessible(&mem, 0, BASE + 86));
        protect(&mut mem, 0, BASE, PAGE, 0).unwrap();
        assert!(!accessible(&mem, 0, BASE));
        protect(&mut mem, 0, BASE, PAGE, 1).unwrap();
        assert_eq!(leaf(&mem, 0, BASE).unwrap().1 & WRITABLE, 0);
        let saved = detach(&mut mem, 0);
        assert!(!accessible(&mem, 0, BASE));
        saved.restore(&mut mem, 0);
        assert!(accessible(&mem, 0, BASE));
        let mut freed = Vec::new();
        detach(&mut mem, 0).release(&mem, |f| freed.push(f));
        freed.sort();
        assert_eq!(freed, frames(4));
    }
}
