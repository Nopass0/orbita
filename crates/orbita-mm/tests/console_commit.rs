//! Execute the kernel's handoff with real sparse page tables and a host
//! frame allocator. No privileged instructions are needed in this test.
#[path = "../../orbita-kernel/src/scheduler/heap/console_commit.rs"]
mod console_commit;

use console_commit::{Seal, candidate, exclusive, finish, submit};
use orbita_abi::{SyscallReq, context, nr};
use orbita_mm::{
    PAGE_SIZE,
    paging::{
        ADDR_MASK, ENTRIES, FrameMemory, NO_EXEC, PAGE_SIZE_2M, PRESENT, PageTableMapper, USER,
        Virt, WRITABLE, sparse,
    },
};

const PAGE: u64 = PAGE_SIZE as u64;
const AT: u64 = sparse::BASE + (2 << 30);
const ROOT: u64 = PAGE;

#[derive(Default)]
struct Frames(Vec<Box<[u64; ENTRIES]>>);

impl FrameMemory for Frames {
    fn alloc_frame(&mut self) -> Option<u64> {
        self.0.push(Box::new([0; ENTRIES]));
        Some(self.0.len() as u64 * PAGE)
    }
    fn frame_mut(&mut self, frame: u64) -> Option<&mut [u64; ENTRIES]> {
        self.0
            .get_mut((frame / PAGE).checked_sub(1)? as usize)
            .map(Box::as_mut)
    }
    fn frame(&self, frame: u64) -> Option<&[u64; ENTRIES]> {
        self.0
            .get((frame / PAGE).checked_sub(1)? as usize)
            .map(Box::as_ref)
    }
}

impl Frames {
    fn new() -> Self {
        let mut mem = Self::default();
        assert_eq!(mem.alloc_frame(), Some(ROOT));
        mem
    }
    fn reserve(&mut self, at: u64, len: u64) -> Vec<u64> {
        let n = sparse::required(self, ROOT, at, len).unwrap();
        (0..n).map(|_| self.alloc_frame().unwrap()).collect()
    }
    fn slot(&mut self, at: u64) -> &mut u64 {
        let mut frame = ROOT;
        for shift in [39, 30, 21] {
            frame = self.frame(frame).unwrap()[((at >> shift) & 511) as usize] & ADDR_MASK;
        }
        &mut self.frame_mut(frame).unwrap()[((at >> 12) & 511) as usize]
    }
}

fn request(at: u64, len: u64, prot: u64) -> SyscallReq {
    SyscallReq {
        nr: nr::USER_PAGES,
        a1: context::COMMIT,
        a2: at,
        a3: len,
        a4: prot,
        ret: 0,
    }
}

#[test]
fn excludes_other_operations_unowned_memory_and_invalid_rights_before_allocation() {
    let req = || request(AT, PAGE, 3);
    assert!(candidate(&req()));
    for op in [
        context::RELEASE,
        context::PROTECT,
        context::COPY_RANGE,
        context::ALIAS,
        context::PRIVATE_COPY,
    ] {
        assert!(!candidate(&SyscallReq { a1: op, ..req() }));
    }
    assert!(!candidate(&SyscallReq { nr: 0, ..req() }));
    for (at, len, prot) in [
        (AT, 0, 3),
        (AT, PAGE - 1, 3),
        (AT - 1, PAGE, 3),
        (AT, sparse::LIMIT + PAGE, 3),
        (context::FIXED_BASE, PAGE, 3),
        (sparse::BASE - PAGE, PAGE, 3),
        (sparse::END - PAGE, 2 * PAGE, 3),
        (u64::MAX - PAGE + 1, PAGE, 3),
        (AT, PAGE, 0),
        (AT, PAGE, 4),
        (AT, PAGE, 5),
        (AT, PAGE, 6),
        (AT, PAGE, 7),
    ] {
        assert_eq!(
            submit(request(at, len, prot), |_, _| panic!("issued")),
            None
        );
    }
    assert!(exclusive(false, false, 1, 0));
    assert!(!exclusive(true, false, 1, 0));
    assert!(!exclusive(false, true, 1, 0));
    assert!(!exclusive(false, false, 2, 0));
    assert!(!exclusive(false, false, 1, 1));
}

#[test]
fn verifies_private_nx_on_both_sides_of_a_boundary_then_invalidates_once() {
    for (at, len) in [
        (AT, PAGE),
        (AT, 16 * PAGE),
        (AT - PAGE, PAGE_SIZE_2M),
        (sparse::BASE + (1 << 39) - PAGE, 2 * PAGE),
        (sparse::END - PAGE, PAGE),
    ] {
        for rights in 1..=3 {
            let mut mem = Frames::new();
            let frames = mem.reserve(at, len);
            let mut flushes = 0;
            let result = submit(request(at, len, rights), |req, seal| {
                *seal = Seal::Separate;
                sparse::commit(
                    &mut mem,
                    ROOT,
                    req.a2,
                    req.a3,
                    sparse::Protection::isolated(req.a4),
                    &frames,
                )?;
                // Writable data must have been NX at publication itself.
                for addr in (at..at + len).step_by(PAGE_SIZE) {
                    assert!(!sparse::executable(&mem, ROOT, addr));
                    assert_eq!(*mem.slot(addr) & NO_EXEC, NO_EXEC);
                }
                *seal = finish(&mut mem, ROOT, at, len, |root| {
                    assert_eq!(root, ROOT);
                    flushes += 1;
                    true
                });
                Some(())
            });
            assert_eq!(result, Some(Seal::Complete));
            assert_eq!(flushes, 1);
            assert!(sparse::readable(&mem, ROOT, at, len));
            assert_eq!(sparse::writable(&mem, ROOT, at, len), rights & 2 != 0);
            for addr in (at..at + len).step_by(PAGE_SIZE) {
                let (phys, flags) = PageTableMapper::new(ROOT)
                    .translate(&mem, Virt(addr))
                    .unwrap();
                assert_eq!(
                    flags & (PRESENT | USER | WRITABLE | NO_EXEC),
                    PRESENT | USER | NO_EXEC | if rights & 2 != 0 { WRITABLE } else { 0 }
                );
                assert!(mem.frame(phys.0).unwrap().iter().all(|&word| word == 0));
            }
            let mut freed = Vec::new();
            let n = sparse::unmap(&mut mem, ROOT, at, len, |f| freed.push(f)).unwrap();
            assert_eq!(n, frames.len());
            freed.sort_unstable();
            assert_eq!(freed, frames);
            assert_eq!(sparse::required(&mem, ROOT, at, len), Some(n));
        }
    }
}

#[test]
fn late_failure_invalidates_every_published_page_but_never_resumes() {
    let at = AT - PAGE;
    let len = PAGE * 2;
    for missing in [USER, PRESENT] {
        let mut mem = Frames::new();
        let frames = mem.reserve(at, len);
        let mut attempts = 0;
        let result = submit(request(at, len, 3), |_, seal| {
            *seal = Seal::Separate;
            sparse::commit(
                &mut mem,
                ROOT,
                at,
                len,
                sparse::Protection::isolated(3),
                &frames,
            )?;
            *mem.slot(AT) &= !missing;
            *seal = finish(&mut mem, ROOT, at, len, |active| {
                assert_eq!(active, ROOT);
                attempts += 1;
                true
            });
            Some(())
        });
        assert_eq!(result, Some(Seal::Stop));
        assert_eq!(attempts, 1);
        assert!(sparse::required(&mem, ROOT, at, len).is_none());
        assert_eq!(*mem.slot(at) & NO_EXEC, NO_EXEC);
        assert_eq!(*mem.slot(AT) & NO_EXEC, NO_EXEC);
        // Previously published frames stay accounted for until teardown.
        let mut retired = Vec::new();
        sparse::unmap(&mut mem, ROOT, at, len, |f| retired.push(f)).unwrap();
        retired.sort_unstable();
        assert_eq!(retired, frames);
    }
}

#[test]
fn revocation_or_lost_invalidation_is_fatal_but_capacity_failure_is_recoverable() {
    let req = || request(AT, PAGE, 3);
    assert_eq!(submit(req(), |_, _| None), Some(Seal::Stop));
    assert_eq!(
        submit(req(), |_, state| {
            *state = Seal::Complete;
            None
        }),
        Some(Seal::Stop)
    );
    assert_eq!(
        submit(req(), |_, state| {
            *state = Seal::Separate;
            Some(())
        }),
        Some(Seal::Separate)
    );
    let mut mem = Frames::new();
    let frames = mem.reserve(AT, PAGE);
    assert_eq!(
        submit(req(), |_, seal| {
            *seal = Seal::Separate;
            sparse::commit(
                &mut mem,
                ROOT,
                AT,
                PAGE,
                sparse::Protection::isolated(3),
                &frames[..frames.len() - 1],
            )
        }),
        None
    );
    assert!(mem.frame(ROOT).unwrap().iter().all(|&e| e == 0));
    assert_eq!(
        submit(req(), |_, seal| {
            *seal = Seal::Separate;
            sparse::commit(
                &mut mem,
                ROOT,
                AT,
                PAGE,
                sparse::Protection::isolated(3),
                &frames,
            )?;
            *seal = finish(&mut mem, ROOT, AT, PAGE, |_| false);
            Some(())
        }),
        Some(Seal::Stop)
    );
    assert_eq!(*mem.slot(AT) & NO_EXEC, NO_EXEC);
    // An overlap cannot republish a page left for teardown.
    let before = *mem.slot(AT);
    assert!(
        sparse::prepare_commit(&mut mem, ROOT, AT, PAGE, sparse::Protection::isolated(1)).is_none()
    );
    assert_eq!(*mem.slot(AT), before);
}

#[test]
fn rollback_of_prior_chunk_keeps_failed_chunk_owned_and_nx_for_teardown() {
    let mut mem = Frames::new();
    let mut allocated = Vec::new();
    let first = AT;
    let second = first + sparse::LIMIT;
    let mut flushes = Vec::new();
    for (at, len, expected) in [
        (first, sparse::LIMIT, Seal::Complete),
        (second, PAGE, Seal::Stop),
    ] {
        let frames = mem.reserve(at, len);
        allocated.extend_from_slice(&frames);
        let receipt = submit(request(at, len, 3), |_, seal| {
            *seal = Seal::Separate;
            sparse::commit(
                &mut mem,
                ROOT,
                at,
                len,
                sparse::Protection::isolated(3),
                &frames,
            )?;
            if at == second {
                *mem.slot(second) &= !USER;
            }
            *seal = finish(&mut mem, ROOT, at, len, |root| {
                flushes.push(root);
                true
            });
            Some(())
        });
        assert_eq!(receipt, Some(expected));
    }
    assert_eq!(flushes, [ROOT, ROOT]);
    let mut retired = Vec::new();
    sparse::unmap(&mut mem, ROOT, first, sparse::LIMIT, |frame| {
        retired.push(frame)
    })
    .unwrap();
    assert!(
        PageTableMapper::new(ROOT)
            .translate(&mem, Virt(first))
            .is_none()
    );
    assert_eq!(
        *mem.slot(second) & (PRESENT | USER | NO_EXEC),
        PRESENT | NO_EXEC
    );
    let detached = sparse::detach(&mut mem, ROOT);
    assert_eq!(
        detached.release_checked(&mem, |f| allocated.contains(&f), |f| retired.push(f)),
        None
    );
    retired.sort_unstable();
    assert_eq!(retired, allocated);
    assert!(mem.frame(ROOT).unwrap().iter().all(|&word| word == 0));
}

#[test]
fn sharing_requires_the_separate_path_and_unmap_retains_the_other_reference() {
    let mut mem = Frames::new();
    let frames = mem.reserve(AT, PAGE * 2);
    sparse::commit(
        &mut mem,
        ROOT,
        AT,
        2 * PAGE,
        sparse::Protection::isolated(1),
        &frames,
    )
    .unwrap();
    let original = *mem.slot(AT);
    let mut aliases = sparse::Aliases::default();
    let displaced = aliases
        .share(&mut mem, ROOT, ROOT, AT, AT + PAGE, PAGE)
        .unwrap();
    assert_eq!(displaced, [*frames.last().unwrap()]);
    assert_eq!(aliases.extra(), 1);
    assert!(!exclusive(false, false, 1, aliases.extra()));
    assert_eq!(*mem.slot(AT + PAGE), original);
    let mut retired = Vec::new();
    sparse::unmap(&mut mem, ROOT, AT + PAGE, PAGE, |frame| {
        if aliases.release(frame) {
            retired.push(frame);
        }
    })
    .unwrap();
    assert!(retired.is_empty());
    assert_eq!(*mem.slot(AT), original);
    assert_eq!(
        original & (PRESENT | USER | NO_EXEC | WRITABLE),
        PRESENT | USER | NO_EXEC
    );
    assert!(exclusive(false, false, 1, aliases.extra()));
    sparse::unmap(&mut mem, ROOT, AT, PAGE, |frame| {
        if aliases.release(frame) {
            retired.push(frame);
        }
    })
    .unwrap();
    retired.extend(displaced);
    retired.sort_unstable();
    assert_eq!(retired, frames);
}
