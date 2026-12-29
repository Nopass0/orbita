//! Private extension pages. An active root belongs exclusively to the BSP
//! while changing its mappings. AP submissions resume only after a CR3 load.
use super::*;
use crate::abi::CloneFrames;
use alloc::sync::Arc;
use orbita_arch_x86_64::cpu::read_cr3;
use orbita_linux_abi::kernel::ProgramMapping;
use orbita_mm::{
    PAGE_SIZE,
    paging::{FrameMemory, arena, fixed, immutable::ImagePages, sparse},
};

#[cfg(feature = "v8-runtime")]
mod script;
#[cfg(feature = "v8-runtime")]
pub(crate) use script::ScriptSource;

#[cfg(feature = "test-sparse-tlb")]
mod fresh;

#[cfg(feature = "test-v2-commit-profile")]
mod console_commit;
#[cfg(feature = "test-v2-buffers-profile")]
mod console_buffers;
#[cfg(feature = "test-source-leaves")]
mod source_leaves;
#[cfg(feature = "test-source-leaves")]
pub(crate) use source_leaves::install_source_reader;
#[cfg(feature = "test-v2-commit-profile")]
pub(crate) use console_commit::Seal as ConsoleSeal;

#[derive(Default)]
pub(super) struct PrivateHeap {
    root: u64,
    #[cfg(feature = "test-sparse-tlb")]
    fresh: fresh::Stats,
    #[cfg(feature = "test-v2-buffers-profile")]
    buffers: Option<console_buffers::Stats>,
    #[cfg(all(feature = "test-pinned-rx", not(feature = "parallel-quantum")))]
    pinned: Option<pinned::Mapping>,
    pages: usize,
    sparse_frames: usize,
    script_quota: orbita_compat::native::ScriptQuota,
    #[cfg(feature = "v8-runtime")]
    script_image: script::Mapping,
    // Counts *additional* references across every root in the family.
    // A parked root can be discarded before or after its original owner.
    aliases: Arc<Mutex<sparse::Aliases>>,
    #[cfg(all(feature = "desktop-private-fork", not(feature = "parallel-quantum"),
        any(feature = "test-private-fork", feature = "test-fork-profile")))]
    fork_stats: private::Stats,
    parked: orbita_mm::paging::parked::Slots<Parked, { orbita_abi::context::PARKED_SPACES }>,
    fixed: Option<fixed::Overlay>,
    // The lease outlives every active or parked low mapping in this runtime.
    lease: Option<fixed::Lease>,
    frames: Vec<u64>,
}

#[cfg(all(feature = "test-pinned-rx", not(feature = "parallel-quantum")))]
mod pinned;
#[cfg(all(feature = "test-pinned-rx", not(feature = "parallel-quantum")))]
pub(crate) use pinned::{pin_primary, seal_primary};

/// Install a private document's budget before publishing any of its pages.
/// Only the kernel's resident-worker entry point can supply a quota.
#[cfg(feature = "v8-runtime")]
pub(crate) fn start_script_image(
    root: u64,
    source: &ScriptSource,
    quota: orbita_compat::native::ScriptQuota,
) -> Option<()> {
    if read_cr3() != root || !owns_context(root) {
        return None;
    }
    let mut guard = SCHEDULER.lock();
    let heap = &mut guard.as_mut()?.states.first_mut()?.heap;
    if heap.sparse_frames != 0
        || (heap.root != 0 && heap.root != root)
        || heap.fixed.is_some()
        || heap.lease.is_some()
    {
        return None;
    }
    heap.script_quota = quota;
    heap.script_image = script::Mapping::begin(source);
    Some(())
}

/// Publish a live worker's immutable mappings only after all of its private
/// state and final page protections are installed successfully.
#[cfg(feature = "v8-runtime")]
pub(crate) fn seal_script_image(root: u64) -> Option<()> {
    if read_cr3() != root || !owns_context(root) {
        return None;
    }
    let mut guard = SCHEDULER.lock();
    let heap = &mut guard.as_mut()?.states.first_mut()?.heap;
    if root != heap.root {
        return None;
    }
    heap.script_image.seal()
}

#[cfg(all(feature = "desktop-private-fork", not(feature = "parallel-quantum")))]
mod private;
#[cfg(all(feature = "desktop-private-fork", not(feature = "parallel-quantum")))]
pub(super) use private::private_fault;
#[cfg(all(feature = "desktop-private-fork", not(feature = "parallel-quantum")))]
pub(crate) use private::prepare_private_output;
#[cfg(all(feature = "test-fork-profile", feature = "desktop-private-fork", not(feature = "parallel-quantum")))]
pub(crate) use private::fork_activity;

// A parked root has only sparse runtime slots. Its fixed overlay targets
// the live root's low directory, and is detached until EXCHANGE.
// Keeping it in the process heap makes abnormal exits release all branches.
struct Parked {
    root: u64,
    frames: usize,
    aliases: Arc<Mutex<sparse::Aliases>>,
    fixed: Option<fixed::Overlay>,
}

impl Parked {
    fn empty(aliases: &Arc<Mutex<sparse::Aliases>>) -> Option<Self> {
        if available_frames() == 0 {
            return None;
        }
        Some(Self {
            root: orbita_mm::allocate_persistent_frame()?.start.0,
            frames: 0,
            aliases: aliases.clone(),
            fixed: None,
        })
    }
}

fn release_detached(
    detached: sparse::Detached,
    mem: &CloneFrames,
    aliases: &Mutex<sparse::Aliases>,
    shared: Option<&ImagePages>,
) {
    let mut aliases = aliases.lock();
    let bad = detached.release_checked(mem, orbita_mm::persistent_frame_owned, |frame| {
        if !shared.is_some_and(|pages| pages.owns(frame)) && aliases.release(frame) {
            free_frame(frame);
        }
    });
    if let Some((table, index)) = bad {
        orbita_platform::log_line_fmt(format_args!(
            "paging: skipped invalid sparse link table={table:#x} index={index}"
        ));
    }
}

impl Drop for Parked {
    fn drop(&mut self) {
        if let Some(map) = self.fixed.take() {
            for frame in map.into_frames() {
                free_frame(frame);
            }
        }
        let mut mem = CloneFrames::new();
        let detached = sparse::detach(&mut mem, self.root);
        release_detached(detached, &mem, &self.aliases, None);
        free_frame(self.root);
    }
}

fn replace(root: u64, entry: u64) -> u64 {
    let mut access = CloneFrames::new();
    let table = access.frame_mut(root).expect("owned address space");
    let old = core::mem::replace(&mut table[arena::SLOT], entry);
    if root == read_cr3() {
        // SAFETY: the active root is unchanged outside the private slot.
        unsafe { crate::paging_setup::switch_cr3(root) };
    }
    old
}

impl Drop for PrivateHeap {
    fn drop(&mut self) {
        #[cfg(all(feature = "test-private-fork", not(feature = "parallel-quantum")))]
        self.fork_stats.report();
        if self.pages != 0 {
            replace(self.root, 0);
        }
        if let Some(map) = self.fixed.take() {
            map.show(&mut CloneFrames::new(), false);
            flush(self.root);
            for frame in map.into_frames() {
                free_frame(frame)
            }
        }
        for space in self.parked.iter_mut() {
            drop(space.take());
        }
        drop(self.lease.take());
        if self.sparse_frames != 0 {
            let mut access = CloneFrames::new();
            let detached = sparse::detach(&mut access, self.root);
            flush(self.root);
            release_detached(detached, &access, &self.aliases, self.shared());
        }
        for frame in self.frames.drain(..) {
            free_frame(frame);
        }
    }
}

impl PrivateHeap {
    fn shared(&self) -> Option<&ImagePages> {
        #[cfg(feature = "v8-runtime")]
        { self.script_image.pages() }
        #[cfg(not(feature = "v8-runtime"))]
        { None }
    }

    pub(super) fn releasable(&self) -> u64 {
        let saved = self.parked.iter().flatten().map(|p| 1 + p.frames).sum::<usize>();
        // A shared image can outlive the root and even its original tab.
        // Count only frames guaranteed to return when detaching this heap.
        let unique = self.frames.len() + self.sparse_frames + saved - self.aliases.lock().extra();
        #[cfg(feature = "v8-runtime")]
        let unique = unique - self.script_image.borrowed();
        unique as u64
    }

    fn grow(&mut self, root: u64, bytes: u64, reserved: usize) -> Option<u64> {
        if self.root != 0 && self.root != root {
            return None;
        }
        let new = arena::extend(self.pages, bytes)?;
        let old = self.frames.len();
        let count = arena::footprint(new)?.checked_sub(old)?;
        if count.checked_add(reserved)? as u64 > available_frames() {
            return None;
        }
        self.frames.try_reserve(count).ok()?;
        self.frames.resize(old + count, 0);
        let mut allocated = old;
        for chunk in self.frames[old..].chunks_mut(64) {
            let n = orbita_mm::allocate_persistent_batch(chunk);
            allocated += n;
            if n != chunk.len() {
                break;
            }
        }
        self.frames.truncate(allocated);
        let Some(base) =
            arena::publish(&mut CloneFrames::new(), root, self.pages, new, &self.frames)
        else {
            for f in self.frames.drain(old..) {
                free_frame(f);
            }
            return None;
        };
        self.root = root;
        self.pages = new;
        Some(base)
    }

    pub(super) fn fork(&self, child: u64, reserved: usize) -> Option<Self> {
        // clone_low_chain leaves the private slot empty. Never install a
        // child's heap in a root that already owns a mapping there.
        if self.lease.is_some()
            || self.parked.iter().any(Option::is_some)
            || self.sparse_frames != 0
            || CloneFrames::new().frame(child)?[arena::SLOT] != 0
        {
            return None;
        }
        let mut copy = Self::default();
        if self.pages != 0 {
            copy.grow(child, (self.pages * PAGE_SIZE) as u64, reserved)?;
            for i in 0..self.pages {
                let src = arena::data(&self.frames, i)?;
                let dst = arena::data(&copy.frames, i)?;
                // SAFETY: disjoint identity-mapped frames, stopped parent and child.
                unsafe {
                    core::ptr::copy_nonoverlapping(src as *const u8, dst as *mut u8, PAGE_SIZE)
                };
            }
        }
        Some(copy)
    }
}

// Nested synchronous children temporarily share the low root but must never
// see a parent's upper pages. Detach and restore the whole private subtree.
static NESTED: Mutex<Vec<(u64, PrivateHeap, sparse::Detached)>> = Mutex::new(Vec::new());
fn show_fixed(show: bool) {
    if !NESTED.lock().is_empty() {
        return;
    }
    let guard = SCHEDULER.lock();
    if let Some(overlay) = guard
        .as_ref()
        .and_then(|s| s.states.first())
        .and_then(|s| s.heap.fixed.as_ref())
    {
        overlay.show(&mut CloneFrames::new(), show);
    }
}

pub(super) fn suspend() {
    show_fixed(false);
    let slots = sparse::detach(&mut CloneFrames::new(), read_cr3());
    let entry = replace(read_cr3(), 0);
    NESTED.lock().push((entry, PrivateHeap::default(), slots));
}
pub(super) fn resume() {
    let (entry, heap, slots) = NESTED.lock().pop().expect("paired nested run");
    drop(heap);
    slots.restore(&mut CloneFrames::new(), read_cr3());
    show_fixed(true);
    replace(read_cr3(), entry);
}

pub(crate) fn grow_heap(bytes: u64) -> Option<u64> {
    let root = read_cr3();
    let mut guard = SCHEDULER.lock();
    let sched = guard.as_mut()?;
    let pid = sched.current;
    if sched.table.slot(pid)?.pml4 != root {
        return None;
    }
    let reserved = sched.pending_copies();
    let address = if suspended() {
        NESTED.lock().last_mut()?.1.grow(root, bytes, reserved)?
    } else {
        sched
            .states
            .iter_mut()
            .find(|s| s.pid == pid)?
            .heap
            .grow(root, bytes, reserved)?
    };
    // SAFETY: this is the caller's current root with new user mappings.
    unsafe { crate::paging_setup::switch_cr3(root) };
    Some(address)
}

fn flush(root: u64) {
    if root == read_cr3() {
        // SAFETY: only private slots changed. The current root is still live.
        unsafe { crate::paging_setup::switch_cr3(root) };
    }
}

/// Snapshot this process family before releasing its private root.
#[cfg(feature = "test-sparse-tlb")]
pub(crate) fn fresh_tlb() -> Option<impl core::fmt::Display> {
    let root = read_cr3();
    if !owns_context(root) {
        return None;
    }
    let guard = SCHEDULER.lock();
    let heap = &guard.as_ref()?.states.first()?.heap;
    (heap.root == root).then_some(heap.fresh)
}

#[cfg(feature = "test-sparse-tlb")]
fn flush_fresh(
    heap: &mut PrivateHeap,
    root: u64,
    at: u64,
    len: u64,
    source: fresh::Source,
) {
    const _: () = assert!(fresh::PAGE == PAGE_SIZE as u64 && fresh::CHUNK == sparse::LIMIT);
    if root != read_cr3() {
        // As in flush(), never invalidate translations of an unrelated root.
        return;
    }
    let stamp = || {
        // SAFETY: LFENCE is available on the x86-64 target. Bracket the
        // same calibrated BSP clock in both the CR3 and INVLPG builds.
        unsafe { core::arch::x86_64::_mm_lfence() };
        let ns = crate::gui::between::now_ns();
        unsafe { core::arch::x86_64::_mm_lfence() };
        ns
    };
    heap.fresh.publish(source, at, len, sparse::BASE..sparse::END, stamp, |op| {
        // SAFETY: the stopped BSP owner has just published previously
        // vacant, non-global private leaves. Existing parent entries are
        // unchanged. No AP runs this root in the INVLPG experiment.
        unsafe {
            match op {
                fresh::Invalidate::Root => crate::paging_setup::switch_cr3(root),
                fresh::Invalidate::Leaf(address) => core::arch::asm!(
                    "invlpg [{}]", in(reg) address, options(nostack, preserves_flags)
                ),
            }
        }
    });
}

/// Mutate up to one 2 MiB chunk of a single process. The root and its
/// process state remain pinned on the BSP until the final TLB invalidation.
pub(crate) fn user_pages(req: orbita_abi::SyscallReq) -> Option<()> {
    page_operation(
        req,
        false,
        #[cfg(feature = "test-v2-commit-profile")]
        None,
    )
}

/// Only the BSP while running a desktop application with EFER.NXE enabled.
/// Only a non-relocatable command can request a private low overlay.
pub(crate) fn isolated_pages(req: orbita_abi::SyscallReq, fixed_image: bool) -> Option<()> {
    use orbita_abi::context::{COMMIT, COPY_RANGE, DISCARD, EXCHANGE, PROTECT, RELEASE};
    let fixed = fixed_image
        && matches!(req.a1, COMMIT | PROTECT | RELEASE | COPY_RANGE)
        && (fixed::BASE..fixed::END).contains(&req.a2);
    if !matches!(req.a1, EXCHANGE | DISCARD)
        && !(sparse::BASE..sparse::END).contains(&req.a2)
        && !fixed
    {
        return None;
    }
    page_operation(
        req,
        true,
        #[cfg(feature = "test-v2-commit-profile")]
        None,
    )
}

/// Called only from a Linux console's Heap::syscall for an anonymous
/// commit. Keep the separate path for PROT_NONE, fixed images, all
/// protection transitions, releases, the reader and every other client.
#[cfg(feature = "test-v2-commit-profile")]
pub(crate) fn commit_console_data(root: u64, req: orbita_abi::SyscallReq) -> Option<ConsoleSeal> {
    if root == 0 || root != read_cr3() || !direct_context(root) {
        return Some(ConsoleSeal::Stop);
    }
    console_commit::submit(req, |request, outcome| {
        page_operation(request, true, Some((root, outcome)))
    })
}

/// Populate fresh pages of an isolated, stopped process. Only the internal
/// desktop service holds a borrowed image slice. No user pointer or frame
/// address crosses the syscall interface.
pub(crate) fn commit_image(at: u64, len: u64, prot: u32, bytes: &[u8]) -> Option<()> {
    commit_initialized(at, len, prot, 0, bytes)
}

/// A stopped foreground source command may have an in-page offset.
/// Publish only complete private frames and never alias an image that
/// assumes initialized data starts at the first byte of a page.
#[cfg(feature = "test-source-prefix")]
pub(crate) fn commit_shifted_image(
    at: u64,
    len: u64,
    prot: u32,
    prefix: u64,
    data: &[u8],
) -> Option<()> {
    let chunks = sparse::shifted_image_chunks(at, len, prefix, data)?;
    {
        let guard = SCHEDULER.lock();
        let heap = &guard.as_ref()?.states.first()?.heap;
        if heap.fixed.is_some() || heap.lease.is_some() {
            return None;
        }
        #[cfg(feature = "v8-runtime")]
        if !heap.script_image.private() {
            return None;
        }
        #[cfg(all(feature = "test-pinned-rx", not(feature = "parallel-quantum")))]
        if heap.pinned.is_some() {
            return None;
        }
    }
    for (start, span, offset, part) in chunks {
        // As with commit_image, a later allocation failure aborts entry.
        // Root teardown owns every part that was already installed.
        commit_initialized(start, span, prot, offset, part)?;
    }
    Some(())
}

/// Populate one leaf table's worth of fresh RW + NX stack pages in a
/// stopped root. The initialized suffix ends exactly at `at + len`.
pub(crate) fn commit_stack(at: u64, len: u64, bytes: &[u8]) -> Option<()> {
    let offset = usize::try_from(len).ok()?.checked_sub(bytes.len())?;
    commit_initialized(at, len, 3, offset, bytes)
}

fn commit_initialized(at: u64, len: u64, prot: u32, offset: usize, bytes: &[u8]) -> Option<()> {
    let root = read_cr3();
    if !matches!(prot, 1 | 3 | 5) || bytes.len() as u64 > len || !owns_context(root) {
        return None;
    }
    let mut guard = SCHEDULER.lock();
    let heap = &mut guard.as_mut()?.states.first_mut()?.heap;
    if heap.root != 0 && heap.root != root {
        return None;
    }
    if prot == 3 && heap.shared().is_some_and(|shared| shared.overlaps(at, len)) {
        return None;
    }
    let mut mem = CloneFrames::new();
    let access = sparse::Protection::isolated(u64::from(prot));
    let plan = sparse::prepare_commit(&mut mem, root, at, len, access)?;
    let tables = plan.data_frame_start()?;
    let count = plan.frame_count();
    #[cfg(all(feature = "test-pinned-rx", not(feature = "parallel-quantum")))]
    if let Some(source) = &mut heap.pinned
        && source.loading()
    {
        // While opening the image, require the original frame budget
        // even for leaves that can now borrow the immutable allocation.
        source.check_budget(count)?;
        if source.admits(at, len, prot, bytes) {
            let logical = heap.sparse_frames.checked_add(count)?;
            if !heap.script_quota.allows(available_frames(), heap.sparse_frames, count) {
                return None;
            }
            with_fresh_frames(tables, |fresh| {
                heap.aliases.lock().commit_pinned_rx(plan, fresh, bytes.as_ptr() as u64)
            })?;
            source.mapped(len);
            heap.sparse_frames = logical;
            heap.root = root;
            flush(root);
            return Some(());
        }
    }
    if let Some(shared) = heap.shared().filter(|_| matches!(prot, 1 | 5)) {
        let leaves = shared.lookup(at, len, prot)?;
        // Borrowed leaves count against the logical limit. The only new
        // physical pages in this transaction are the private tables.
        let logical = heap.sparse_frames.checked_add(leaves.len())?;
        if !heap.script_quota.allows(available_frames(), logical, tables) {
            return None;
        }
        with_fresh_frames(tables, |fresh| plan.commit_readonly(fresh, leaves))?;
        #[cfg(feature = "v8-runtime")]
        heap.script_image.mapped(count - tables);
    } else {
        if !heap.script_quota.allows(available_frames(), heap.sparse_frames, count) {
            return None;
        }
        with_image_frames(
            count, tables, offset, bytes,
            #[cfg(feature = "test-v2-buffers-profile")]
            heap.buffers.as_mut().map(|stats| (stats, tables)),
            |frames| {
                plan.commit(frames)?;
                #[cfg(feature = "v8-runtime")]
                heap.script_image.record(at, prot, &frames[tables..]);
                Some(())
            },
        )?;
    }
    heap.sparse_frames += count;
    heap.root = root;
    // prepare_commit validated the full destination as absent.
    #[cfg(feature = "test-sparse-tlb")]
    flush_fresh(heap, root, at, len, fresh::Source::Image);
    #[cfg(not(feature = "test-sparse-tlb"))]
    flush(root);
    Some(())
}

/// Populate vacant sparse leaves in a stopped process family. Fork may
/// create a slot with private zeroed pages or inherit immutable leaves.
/// Exec only borrows immutable leaves from an existing family member.
pub(crate) fn map_program(mapping: ProgramMapping, len: u64, prot: u32) -> Option<()> {
    let root = read_cr3();
    if !owns_context(root) {
        return None;
    }
    let deferred = matches!(&mapping, ProgramMapping::PrivateFork { .. });
    let (slot, source, target, fork) = match mapping {
        ProgramMapping::PrivateFork { slot, at } => (slot, Some(at), at, true),
        ProgramMapping::ZeroFork { slot, at } => (slot, None, at, true),
        ProgramMapping::Fork { slot, at } => (slot, Some(at), at, true),
        ProgramMapping::Exec { slot, source, target } => (slot, Some(source), target, false),
    };
    if deferred {
        if !cfg!(all(feature = "desktop-private-fork", not(feature = "parallel-quantum")))
            || !matches!(prot, 2 | 3) || !direct_context(root)
        {
            return None;
        }
    } else if source.is_some() && !matches!(prot, 1 | 5) {
        return None;
    }
    let mut guard = SCHEDULER.lock();
    let heap = &mut guard.as_mut()?.states.first_mut()?.heap;
    if heap.root != root || heap.shared().is_some() {
        return None;
    }
    let index = slot.checked_sub(1)? as usize;
    if !fork {
        // An exec mapping must already have a stopped source. A read
        // from an empty position must never grow the child table.
        heap.parked.get(index)?.as_ref()?;
    }
    let slot = heap.parked.get_mut(index)?;
    // Keep an empty root unpublished until the first mapping succeeds.
    let mut pending = if fork && slot.is_none() {
        Some(Parked::empty(&heap.aliases)?)
    } else {
        None
    };
    let parked = slot.as_mut().or(pending.as_mut())?;
    if !Arc::ptr_eq(&heap.aliases, &parked.aliases) {
        return None;
    }
    let (from, to, account) = if fork {
        (root, parked.root, &mut parked.frames)
    } else {
        (parked.root, root, &mut heap.sparse_frames)
    };
    let mut mem = CloneFrames::new();
    // releasable() subtracts redundant leaves across the whole family.
    // Each root therefore counts both new tables and all its logical leaves.
    *account = if let Some(source) = source {
        let count = sparse::required(&mem, to, target, len)?;
        let total = account.checked_add(count)?;
        let tables = count.checked_sub(len as usize / PAGE_SIZE)?;
        if deferred && count as u64 > available_frames() {
            return None;
        }
        with_fresh_frames(tables, |fresh| {
            #[cfg(all(feature = "desktop-private-fork", not(feature = "parallel-quantum")))]
            if deferred {
                #[cfg(feature = "desktop-fork-scalar")]
                return heap.aliases.lock().fork_private(
                    &mut mem, root, to, target, len, fresh, orbita_mm::persistent_frame_owned,
                );
                #[cfg(not(feature = "desktop-fork-scalar"))]
                return heap.aliases.lock().fork_private_persistent(
                    &mut mem, root, to, target, len, fresh,
                );
            }
            heap.aliases.lock().map_program(
                &mut mem, (from, source), (to, target), len, prot, fresh,
            )
        })?;
        total
    } else {
        // Never copy sensitive parent bytes, even transiently. Apply the
        // same W^X and address checks as for active sparse mappings.
        let access = sparse::Protection::isolated(u64::from(prot));
        let plan = sparse::prepare_commit(&mut mem, to, target, len, access)?;
        let count = plan.frame_count();
        let total = account.checked_add(count)?;
        with_fresh_frames(count, |fresh| plan.commit(fresh))?;
        total
    };
    if pending.is_some() {
        *slot = pending;
    }
    #[cfg(all(feature = "desktop-private-fork", not(feature = "parallel-quantum"),
        any(feature = "test-private-fork", feature = "test-fork-profile")))]
    if deferred {
        heap.fork_stats.pages += len / PAGE_SIZE as u64;
    }
    if !fork || deferred {
        #[cfg(feature = "test-sparse-tlb")]
        if !fork {
            // Only immutable Exec maps a stopped source into a fresh
            // destination in the active root. The source retains its PTEs.
            flush_fresh(heap, root, target, len, fresh::Source::Exec);
            return Some(());
        }
        // A failed later chunk can discard the child but must not leave a
        // writable parent translation cached for a still-shared frame.
        flush(root);
    }
    Some(())
}

// Only a typed in-kernel request may read a parked space. The index is
// relative to this application. No pid or physical frame is supplied by
// an application. Keep the scheduler lock through the bounded copy.
pub(crate) fn read_parked(root: u64, slot: u32, at: u64, out: &mut [u8]) -> Option<()> {
    if root != read_cr3() || !owns_context(root) || !direct_context(root) {
        return None;
    }
    let index = slot.checked_sub(1)? as usize;
    let guard = SCHEDULER.lock();
    let heap = &guard.as_ref()?.states.first()?.heap;
    let peer = heap.parked.get(index)?.as_ref()?;
    if heap.root != root || peer.root == root || !Arc::ptr_eq(&heap.aliases, &peer.aliases) {
        return None;
    }
    sparse::copy_stopped(
        &CloneFrames::new(), peer.root, at, out, orbita_mm::persistent_frame_owned,
    )
}

fn page_operation(
    req: orbita_abi::SyscallReq,
    isolated: bool,
    #[cfg(feature = "test-v2-commit-profile")] mut console: Option<(u64, &mut ConsoleSeal)>,
) -> Option<()> {
    use orbita_abi::context::{
        ALIAS, ALIAS_FROM, COMMIT, COPY_RANGE, DISCARD, EXCHANGE, PRIVATE_COPY, PROTECT, RELEASE,
    };
    const _: () = assert!(
        orbita_abi::context::MAP_BASE == sparse::BASE
            && orbita_abi::context::HIGH == sparse::END
            && orbita_abi::context::MAP_CHUNK == sparse::LIMIT
    );
    let root = read_cr3();
    if !owns_context(root) || !orbita_abi::context::valid_page_argument(req.a1, req.a4) {
        return None;
    }
    let mut guard = SCHEDULER.lock();
    let sched = guard.as_mut()?;
    #[cfg(feature = "test-v2-commit-profile")]
    if let Some((expected, _)) = console.as_ref()
        && (!isolated || *expected != root || sched.root != root || sched.cow.is_some()
            || sched.current != sched.leader || sched.states.len() != 1 || sched.pending_copies() != 0)
    {
        return None;
    }
    let state = sched.states.first_mut()?;
    let heap = &mut state.heap;
    if heap.root != 0 && heap.root != root {
        return None;
    }
    let mut mem = CloneFrames::new();
    #[cfg(feature = "test-v2-commit-profile")]
    if let Some((_, outcome)) = console.as_mut() {
        // From here until publication only, failure is recoverable.
        **outcome = ConsoleSeal::Separate;
    }
    let (addr, len, prot) = (req.a2, req.a3, req.a4);
    #[cfg(feature = "test-v2-fixed")]
    if heap.fixed.as_ref().is_some_and(fixed::Overlay::single)
        && (!isolated || !matches!(req.a1, COMMIT | PROTECT | RELEASE))
    {
        // A single-table console never lends pages to another family.
        return None;
    }
    // Shared executable pages are never handed to the mutable family
    // ledger. In particular no indirect alias, parked root or exchange can
    // turn the pinned code into a writable mapping or retire it early.
    if let Some(shared) = heap.shared()
        && (!matches!(req.a1, COMMIT | PROTECT | RELEASE) || shared.overlaps(addr, len))
    {
        return None;
    }
    #[cfg(all(feature = "test-pinned-rx", not(feature = "parallel-quantum")))]
    if let Some(source) = &heap.pinned
        && (sparse::BASE..sparse::END).contains(&addr)
    {
        // Normal immutable VMAs already detach before NONE or WRITE.
        // Also cover executable-only protection, physical range copies
        // and every alias that could grant the destination write access.
        let from = match req.a1 {
            PROTECT if !matches!(prot, 1 | 5) => Some(addr),
            COPY_RANGE => Some(addr),
            ALIAS => Some(orbita_abi::context::alias_source(prot)?.0),
            _ => None,
        };
        if let Some(from) = from {
            source.detach(&mut mem, &mut heap.aliases.lock(), root, from, len)?;
        }
    }
    let access = if isolated { sparse::Protection::isolated(prot) } else { prot.into() };
    if req.a1 == ALIAS_FROM {
        // A slot is a handle in this loader's private family. No PID,
        // external page table or physical address is accepted from the app.
        let (source, slot) = orbita_abi::context::parked_alias_source(req.a4)?;
        let parked = heap.parked.get(slot as usize - 1)?.as_ref()?;
        if !Arc::ptr_eq(&heap.aliases, &parked.aliases) {
            return None;
        }
        let displaced = heap.aliases.lock().share_from(
            &mut mem, parked.root, root, source, addr, len,
        )?;
        flush(root);
        for frame in displaced {
            free_frame(frame);
        }
        return Some(());
    }
    if req.a1 == ALIAS {
        let (source, slot) = orbita_abi::context::alias_source(req.a4)?;
        let target_root = if slot == 0 {
            root
        } else {
            // Only a copied child range may inherit parent mappings.
            if source != addr {
                return None;
            }
            heap.parked.get(slot as usize - 1)?.as_ref()?.root
        };
        let displaced = heap.aliases.lock().share(
            &mut mem, root, target_root, source, addr, len,
        )?;
        // A parked root has no live translations. Its next exchange always
        // reloads CR3. In the active root flush before frame reuse.
        flush(target_root);
        for frame in displaced {
            free_frame(frame);
        }
        return Some(());
    }
    if matches!(req.a1, COPY_RANGE | EXCHANGE | DISCARD) {
        let position = req.a4.checked_sub(1)? as usize;
        if req.a1 != COPY_RANGE && (addr != 0 || len != 0) {
            return None;
        }
        if req.a1 == DISCARD {
            return heap.parked.discard(position);
        }
        let slot = heap.parked.get_mut(position)?;
        if slot.is_none() {
            *slot = Some(Parked::empty(&heap.aliases)?);
        }
        heap.root = root;
        let parked = slot.as_mut()?;
        if req.a1 == EXCHANGE {
            sparse::exchange(&mut mem, root, parked.root)?;
            core::mem::swap(&mut heap.sparse_frames, &mut parked.frames);
            // Both overlays describe this same private directory. No
            // allocations (and therefore no fallible steps) after exchange.
            if let Some(next) = &parked.fixed {
                next.show(&mut mem, true);
            } else if let Some(prev) = &heap.fixed {
                prev.show(&mut mem, false);
            }
            core::mem::swap(&mut heap.fixed, &mut parked.fixed);
            flush(root);
        } else if (fixed::BASE..fixed::END).contains(&addr) {
            let source = heap.fixed.as_ref()?;
            if parked.fixed.is_none() {
                parked.fixed = Some(new_overlay(&mut mem, root, heap.lease.as_ref()?, Some(source))?);
            }
            let map = parked.fixed.as_mut()?;
            let count = map.branch_count(addr, len)?;
            with_fresh_frames(count, |frames| {
                map.populate(&mut mem, addr, len, frames, 0, Some(source))
            })?;
        } else {
            // Keep the family's COW reserve and the accounting limit intact.
            // Both roots stay stopped until the entire copy is published.
            let budget = (available_frames() as usize).min(usize::MAX - parked.frames);
            let count = sparse::duplicate_persistent(&mut mem, root, parked.root, addr, len, budget)?;
            parked.frames += count;
        }
        return Some(());
    }
    if (fixed::BASE..fixed::END).contains(&addr) {
        const _: () = assert!(
            orbita_abi::context::FIXED_BASE == fixed::BASE
                && orbita_abi::context::FIXED_END == fixed::END
        );
        let op = match req.a1 {
            COMMIT => fixed::Operation::Commit(access),
            PROTECT => fixed::Operation::Protect(access),
            RELEASE if prot == 0 => fixed::Operation::Release,
            _ => return None,
        };
        if heap.fixed.is_none() && let Some(lease) = heap.lease.as_ref() {
            if req.a1 != COMMIT {
                return None;
            }
            let map = new_overlay(&mut mem, root, lease, None)?;
            map.show(&mut mem, true);
            flush(root);
            heap.fixed = Some(map);
        }
        if heap.fixed.is_none() {
            if req.a1 != COMMIT
                || (addr | len) & 0xfff != 0
                || len == 0
                || len > sparse::LIMIT
                || addr + len > fixed::END
            {
                return None;
            }
            let required = (fixed::END - fixed::BASE) / PAGE_SIZE as u64 + fixed::TABLES as u64;
            available_frames().checked_sub(required)?;
            let reserve = u64::from(PARKED_COPIES.load(Ordering::Relaxed))
                + fixed::TABLES as u64;
            let Some(lease) = fixed::Lease::acquire(reserve) else{
                orbita_platform::log_line("fixed: low RAM unavailable");
                return None;
            };
            let mut tables = CloneFrames::new();
            for _ in 0..lease.frame_count() {
                if tables.alloc_frame().is_none() {
                    tables.release();
                    return None;
                }
            }
            let Some(overlay) = fixed::Overlay::attach(&mut mem, root, &tables.frames, &lease) else {
                orbita_platform::log_line("fixed: incompatible identity mapping");
                tables.release();
                return None;
            };
            heap.lease = Some(lease);
            heap.fixed = Some(overlay);
            heap.root = root;
        }
        let map = heap.fixed.as_mut()?;
        if map.is_branch() && req.a1 == COMMIT {
            let count = map.branch_count(addr, len)?;
            with_fresh_frames(count, |frames| {
                map.populate(&mut mem, addr, len, frames, access, None)
            })?;
        } else if map.is_branch() && req.a1 == RELEASE {
            let released = map.reclaim(&mut mem, addr, len)?;
            flush(root);
            for frame in released { free_frame(frame); }
            return Some(());
        } else {
            map.set(&mut mem, addr, len, op)?;
        }
        flush(root);
        return Some(());
    }
    match req.a1 {
        COMMIT => {
            let plan = sparse::prepare_commit(&mut mem, root, addr, len, access)?;
            let count = plan.frame_count();
            #[cfg(all(feature = "test-pinned-rx", not(feature = "parallel-quantum")))]
            if let Some(source) = heap.pinned.as_ref().filter(|p| p.loading()) {
                source.check_budget(count)?;
            }
            if !heap.script_quota.allows(available_frames(), heap.sparse_frames, count) {
                return None;
            }
            with_fresh_frames(count, |frames| plan.commit(frames))?;
            heap.sparse_frames += count;
            heap.root = root;
            #[cfg(feature = "test-v2-commit-profile")]
            if let Some((_, outcome)) = console
                && cfg!(feature = "test-v2-commit")
                && !cfg!(any(feature = "test-sparse-tlb", feature = "parallel-quantum"))
            {
                #[cfg(all(feature = "test-pinned-rx", not(feature = "parallel-quantum")))]
                let pinned = heap.pinned.is_some();
                #[cfg(not(all(feature = "test-pinned-rx", not(feature = "parallel-quantum"))))]
                let pinned = false;
                // Parked roots share this ledger. No borrowed mapping,
                // pinned image or active alias can enter the combined path.
                if console_commit::exclusive(
                    heap.shared().is_some(), pinned,
                    Arc::strong_count(&heap.aliases), heap.aliases.lock().extra(),
                ) {
                    *outcome = console_commit::finish(&mut mem, root, addr, len, |active| {
                        if read_cr3() != active {
                            return false;
                        }
                        // SAFETY: the stopped BSP is still using this exact
                        // direct root. Invalidate even after a failed check.
                        unsafe { crate::paging_setup::switch_cr3(active) };
                        true
                    });
                    return Some(());
                }
            }
            #[cfg(feature = "test-sparse-tlb")]
            if isolated {
                // Only the newly initialized sparse range changed. SDK
                // mappings and every protection transition retain flush().
                flush_fresh(heap, root, addr, len, fresh::Source::Anonymous);
                return Some(());
            }
        }
        PRIVATE_COPY if prot == 0 => {
            // Keep the root and its alias ledger pinned throughout planning,
            // allocation and publication. Leaf count and rights stay fixed.
            let mut ledger = heap.aliases.lock();
            let count = ledger.private_count(&mem, root, addr, len)?;
            if count == 0 {
                return Some(());
            }
            with_fresh_frames(count, |frames| {
                ledger.private_copy(&mut mem, root, addr, len, frames)
            })?;
        }
        PROTECT => {
            let change = sparse::protect_with_flush(&mut mem, root, addr, len, access)?;
            if let sparse::ProtectionFlush::Pages(first, second) = change {
                if root == read_cr3() {
                    for address in [Some(first), second].into_iter().flatten() {
                        // SAFETY: user_pages owns the stopped private root on
                        // the BSP. An AP restores its kernel CR3 before collect,
                        // then reloads the process CR3 on the next submission.
                        // Only the validated, non-global 4 KiB leaves changed.
                        unsafe {
                            core::arch::asm!("invlpg [{}]", in(reg) address, options(nostack, preserves_flags))
                        };
                    }
                }
                return Some(());
            }
        }
        RELEASE if prot == 0 => {
            heap.sparse_frames -= release_sparse(&mut mem, root, addr, len, &heap.aliases)?;
            return Some(());
        }
        _ => return None,
    }
    flush(root);
    Some(())
}

// A 2 MiB range touches at most 512 leaves and at most two tables at
// each of the three intermediate levels. Reclamation must work even when
// allocating another frame is impossible. Keep this scratch on the release
// path only, and never recycle pages before the active root has been flushed.
#[inline(never)]
fn release_sparse(
    mem: &mut CloneFrames,
    root: u64,
    addr: u64,
    len: u64,
    aliases: &Mutex<sparse::Aliases>,
) -> Option<usize> {
    let mut retired = [0u64; sparse::LIMIT as usize / PAGE_SIZE + 6];
    let mut used = 0;
    let count = sparse::unmap(mem, root, addr, len, |frame| {
        retired[used] = frame;
        used += 1;
    })?;
    if count != 0 {
        flush(root);
        let mut ledger = aliases.lock();
        for &frame in &retired[..used] {
            if ledger.release(frame) {
                free_frame(frame);
            }
        }
    }
    Some(count)
}

/// Scope scratch selection to the stopped, validated private owner. A
/// failed installation drops the counters together with the private heap.
#[cfg(feature = "test-v2-buffers-profile")]
pub(crate) fn begin_console_buffers(owner: &DirectRoot) -> Option<()> {
    let root = owner.address();
    if root != read_cr3() || !direct_context(root) || !owns_context(root) {
        return None;
    }
    let mut guard = SCHEDULER.lock();
    let heap = &mut guard.as_mut()?.states.first_mut()?.heap;
    if heap.root != 0 || heap.buffers.is_some() {
        return None;
    }
    heap.buffers = Some(console_buffers::Stats::new(cfg!(feature = "test-v2-buffers")));
    Some(())
}

/// End the observation before any user instruction, fault or syscall.
#[cfg(feature = "test-v2-buffers-profile")]
pub(crate) fn finish_console_buffers(
    owner: &DirectRoot,
) -> Option<impl core::fmt::Display + use<>> {
    let root = owner.address();
    if root != read_cr3() || !direct_context(root) || !owns_context(root) {
        return None;
    }
    let mut guard = SCHEDULER.lock();
    let heap = &mut guard.as_mut()?.states.first_mut()?.heap;
    if heap.root != root {
        return None;
    }
    heap.buffers.take()
}

/// Install one overlay before publishing a single user page. The same low
/// lease, COW reserve and ordinary heap owner outlive every installed leaf.
#[cfg(feature = "test-v2-fixed")]
pub(crate) fn prepare_console_table(owner: &DirectRoot, base: u64) -> Option<usize> {
    let root = owner.address();
    let mut mem = CloneFrames::new();
    if read_cr3() != root || !direct_context(root) || !owns_context(root) || !owner.validate(&mem) {
        return None;
    }
    let mut guard = SCHEDULER.lock();
    let heap = &mut guard.as_mut()?.states.first_mut()?.heap;
    if heap.root != 0
        || heap.pages != 0
        || heap.sparse_frames != 0
        || heap.shared().is_some()
        || heap.fixed.is_some()
        || heap.lease.is_some()
        || !heap.frames.is_empty()
        || heap.parked.iter().any(Option::is_some)
    {
        return None;
    }
    // Admission and the complete physical lease match the general overlay.
    // Only table and shadow allocations for untouched slots are elided.
    let required = (fixed::END - fixed::BASE) / PAGE_SIZE as u64 + fixed::TABLES as u64;
    available_frames().checked_sub(required)?;
    let reserve = u64::from(PARKED_COPIES.load(Ordering::Relaxed)) + fixed::TABLES as u64;
    let lease = fixed::Lease::acquire(reserve)?;
    available_frames().checked_sub(lease.frame_count() as u64)?;
    let plan = lease.single_table(base)?;
    let count = plan.frame_count();
    // Only the first zeroed frame is a table. All others are shadows.
    with_image_frames(
        count, count, 0, &[],
        #[cfg(feature = "test-v2-buffers-profile")]
        heap.buffers.as_mut().map(|stats| (stats, 1)),
        |frames| {
            heap.fixed = Some(plan.attach(&mut mem, root, frames)?);
            Some(())
        },
    )?;
    heap.lease = Some(lease);
    heap.root = root;
    flush(root);
    Some(count - 1)
}

/// Final rights for a fresh single-table console. No system call exposes
/// this operation. Only the private root selected by the launcher may use it.
#[cfg(feature = "test-v2-image")]
pub(crate) fn install_console_image(
    owner: &DirectRoot,
    program: &orbita_compat::native::Program<'_>,
) -> Option<usize> {
    let root = owner.address();
    if program.platform() != orbita_compat::Platform::Linux
        || program.ia32()
        || !program.imports().is_empty()
        || !(1..=orbita_mm::paging::ENTRIES).contains(&program.regions().len())
        || read_cr3() != root
        || !direct_context(root)
        || !owns_context(root)
    {
        return None;
    }
    let region = |i: usize| {
        let r = &program.regions()[i];
        let (offset, data) = r.initial();
        fixed::Initial::new(r.address(), r.length(), r.rights().into(), offset, data)
    };
    // Nothing can replace this process or lend a frame during publication.
    // Reject stale ownership again before the first leaf becomes accessible.
    let mut guard = SCHEDULER.lock();
    let heap = &mut guard.as_mut()?.states.first_mut()?.heap;
    if heap.root != root
        || heap.pages != 0
        || heap.sparse_frames != 0
        || heap.shared().is_some()
        || heap.lease.is_none()
        || !heap.frames.is_empty()
        || heap.parked.iter().any(Option::is_some)
    {
        return None;
    }
    let overlay = heap.fixed.as_ref()?;
    let publish = |spans: &[fixed::Initial<'_>]| {
        let pages = overlay.install_image(
            &mut CloneFrames::new(), root, spans,
            |mem| !suspended() && read_cr3() == root && owner.validate(mem),
        )?;
        flush(root);
        (read_cr3() == root && !suspended()).then_some(pages)
    };
    let count = program.regions().len();
    #[cfg(feature = "test-v2-buffers-profile")]
    if let Some(stats) = heap.buffers.as_mut() {
        const _: () = assert!(core::mem::size_of::<fixed::Initial<'static>>() <= 48);
        return stats.image(count, region, publish);
    }
    let mut spans = Vec::new();
    spans.try_reserve_exact(count).ok()?;
    for i in 0..count {
        spans.push(region(i)?);
    }
    publish(&spans)
}

fn new_overlay(
    mem: &mut dyn FrameMemory,
    root: u64,
    lease: &fixed::Lease,
    active: Option<&fixed::Overlay>,
) -> Option<fixed::Overlay> {
    let mut next = None;
    with_fresh_frames(fixed::TABLES, |frames| {
        next = Some(fixed::Overlay::branch(mem, root, lease, frames, active)?);
        Some(())
    })?;
    next
}

/// Supply exactly one validated chunk, or release every unpublished frame.
fn with_fresh_frames(count: usize, publish: impl FnOnce(&[u64]) -> Option<()>) -> Option<()> {
    with_image_frames(
        count, count, 0, &[],
        #[cfg(feature = "test-v2-buffers-profile")]
        None,
        publish,
    )
}

// Split table and data batches even when the split falls inside a batch.
// Neither a table nor an uninitialized tail is ever visible to a user root.
fn with_image_frames(
    count: usize,
    tables: usize,
    offset: usize,
    bytes: &[u8],
    #[cfg(feature = "test-v2-buffers-profile")] buffers: Option<(&mut console_buffers::Stats, usize)>,
    publish: impl FnOnce(&[u64]) -> Option<()>,
) -> Option<()> {
    let image = orbita_mm::FrameImage::new(count.checked_sub(tables)?, offset, bytes)?;
    if count as u64 > available_frames() {
        return None;
    }
    #[cfg(feature = "test-v2-buffers-profile")]
    if let Some((stats, page_tables)) = buffers {
        return stats.addresses(count, page_tables, |frames| {
            initialize_frames(frames, tables, image, publish)
        });
    }
    let mut frames = Vec::new();
    frames.try_reserve_exact(count).ok()?;
    frames.resize(count, 0);
    initialize_frames(&mut frames, tables, image, publish)
}

// One allocator, one checked publication and one rollback for either storage.
fn initialize_frames(
    frames: &mut [u64],
    tables: usize,
    mut image: orbita_mm::FrameImage<'_>,
    publish: impl FnOnce(&[u64]) -> Option<()>,
) -> Option<()> {
    let mut allocated = 0;
    let (prefix, leaves) = frames.split_at_mut(tables);
    for chunk in prefix.chunks_mut(64).chain(leaves.chunks_mut(64)) {
        let n = if allocated < tables {
            orbita_mm::allocate_persistent_batch(chunk)
        } else {
            image.allocate(chunk)
        };
        allocated += n;
        if n != chunk.len() {
            break;
        }
    }
    if allocated != frames.len() || publish(frames).is_none() {
        for &f in &frames[..allocated] {
            free_frame(f)
        }
        return None;
    }
    Some(())
}
