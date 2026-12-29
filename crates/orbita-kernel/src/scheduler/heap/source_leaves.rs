//! One publication for the authenticated console reader. The program
//! image retains its own root and the ordinary source admission path.
use super::*;
use orbita_compat::{Platform, native};

pub(crate) fn install_source_reader(
    owner: &DirectRoot,
    program: &native::Program<'_>,
    stack: &native::Stack,
    stack_bytes: u64,
) -> Option<()> {
    const _: () = assert!(
        native::BASE == sparse::BASE
            && native::PAGE == PAGE_SIZE as u64
            && native::STACK_BASE + native::STACK_SIZE == DirectRoot::READER_TOP
    );
    let root = owner.address();
    let [region] = program.regions() else {
        return None;
    };
    let (prefix, bytes) = region.initial();
    if program.platform() != Platform::Linux
        || program.ia32()
        || !program.imports().is_empty()
        || program.entry() != native::BASE
        || region.address() != native::BASE
        || region.length() != native::PAGE
        || region.rights() != 5
        || prefix != 0
        || program.stack_base() != native::STACK_BASE
        || stack_bytes != 2 * native::PAGE
        || stack.pointer().checked_add(stack.data().len() as u64) != Some(DirectRoot::READER_TOP)
        || root == 0
        || read_cr3() != root
        || !direct_context(root)
        || !owns_context(root)
    {
        return None;
    }

    let mut guard = SCHEDULER.lock();
    let scheduler = guard.as_mut()?;
    if scheduler.root != root
        || scheduler.current != scheduler.leader
        || scheduler.cow.is_some()
        || scheduler.states.len() != 1
        || scheduler.table.slot(scheduler.current)?.pml4 != root
    {
        return None;
    }
    let heap = &mut scheduler.states.first_mut()?.heap;
    let count = DirectRoot::READER_FRAMES;
    let available = available_frames();
    if heap.root != 0
        || heap.pages != 0
        || heap.sparse_frames != 0
        || heap.shared().is_some()
        || heap.fixed.is_some()
        || heap.lease.is_some()
        || !heap.frames.is_empty()
        || heap.parked.iter().any(Option::is_some)
        || Arc::strong_count(&heap.aliases) != 1
        || heap.aliases.try_lock()?.extra() != 0
        || count as u64 > available
        || !heap.script_quota.allows(available, 0, count)
    {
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

    // No scheduled user can replace this owner or lend a frame while the
    // scheduler guard is live. Check CR3 again at the publication boundary.
    heap.buffers
        .as_mut()?
        .addresses(count, DirectRoot::READER_TABLES, |slots| {
            owner.install_reader(&mut CloneFrames::new(), slots, bytes, stack.data(), || {
                !suspended() && !syscall::switch_pending() && read_cr3() == root
            })
        })?;
    heap.sparse_frames = count;
    heap.root = root;
    flush(root);
    Some(())
}
