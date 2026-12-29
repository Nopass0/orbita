//! One full invalidation can cover both the fresh anonymous mapping and
//! its final execute restriction. The caller holds the scheduler guard
//! continuously from the empty-slot check through publication.
use orbita_abi::{SyscallReq, context, nr};
use orbita_mm::{
    PAGE_SIZE,
    paging::{FrameMemory, PageTableMapper, Virt, sparse},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Seal {
    /// The scheduler has invalidated its mapping. The caller must still
    /// enforce NX and invalidate again using the ordinary console path.
    Separate,
    /// Every leaf passed the same NX check, followed by a full CR3 reload.
    Complete,
    /// A published range could not be sealed. Do not resume this root.
    Stop,
}

pub(super) fn candidate(req: &SyscallReq) -> bool {
    req.nr == nr::USER_PAGES
        && req.a1 == context::COMMIT
        && (1..=3).contains(&req.a4)
        && (1..=sparse::LIMIT).contains(&req.a3)
        && (req.a2 | req.a3) % PAGE_SIZE as u64 == 0
        && req.a2 >= sparse::BASE
        && req
            .a2
            .checked_add(req.a3)
            .is_some_and(|end| end <= sparse::END)
}

pub(super) fn exclusive(shared: bool, pinned: bool, owners: usize, aliases: usize) -> bool {
    !shared && !pinned && owners == 1 && aliases == 0
}

pub(super) fn finish(
    memory: &mut dyn FrameMemory,
    root: u64,
    at: u64,
    len: u64,
    invalidate: impl FnOnce(u64) -> bool,
) -> Seal {
    // Do not fold this into the empty-slot preflight. Check the actually
    // published range, including both page tables at a boundary.
    let checked = PageTableMapper::new(root)
        .deny_execute(memory, Virt(at), len)
        .is_some();
    // The new frames are already owned by the heap on failure too. Never
    // return an allocation error that would recycle them while still mapped.
    let flushed = invalidate(root);
    if checked && flushed {
        Seal::Complete
    } else {
        Seal::Stop
    }
}

pub(super) fn submit(
    req: SyscallReq,
    operation: impl FnOnce(SyscallReq, &mut Seal) -> Option<()>,
) -> Option<Seal> {
    if !candidate(&req) {
        return None;
    }
    // Only failure *after* the scheduler has verified the root and
    // *before* publication can be returned as a recoverable allocation error.
    let mut seal = Seal::Stop;
    let result = operation(req, &mut seal);
    match (seal, result) {
        (Seal::Stop, _) | (Seal::Complete, None) => Some(Seal::Stop),
        (Seal::Separate, None) => None,
        (_, Some(())) => Some(seal),
    }
}
