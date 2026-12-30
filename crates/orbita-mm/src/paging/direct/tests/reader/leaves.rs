use super::*;

const WORDS: usize = DirectRoot::READER_FRAMES;
// The authenticated command file is 4133 bytes. Only its initialized
// region, excluding the 32-byte header and 16-byte descriptor, is RX.
const TEXT: [u8; 4133 - 48] = [0xab; 4133 - 48];
const ARGS: [u8; 240] = [0x57; 240];

struct Check {
    mem: Stopped,
    root: u64,
    attempt: usize,
    fail: usize,
    root_edits: usize,
    conflict: bool,
    break_owner: bool,
}

impl FrameMemory for Check {
    fn alloc_frame(&mut self) -> Option<u64> {
        panic!("single batch only")
    }
    fn frame(&self, at: u64) -> Option<&[u64; ENTRIES]> {
        self.mem.frame(at)
    }
    fn frame_mut(&mut self, at: u64) -> Option<&mut [u64; ENTRIES]> {
        self.attempt += 1;
        if self.attempt == self.fail {
            return None;
        }
        // Every write except the very last one must target an unpublished
        // frame. A late conflict belongs to the other mapping.
        assert_eq!(self.mem.frame(self.root)?[sparse::SLOTS.start], 0);
        if at == self.root {
            self.root_edits += 1;
            if self.conflict {
                self.mem.frame_mut(at)?[sparse::SLOTS.start] = 0x20_0000 | PRESENT;
            }
        }
        if self.break_owner && self.attempt == 6 {
            self.mem.frame_mut(self.root)?[0] ^= USER;
        }
        self.mem.frame_mut(at)
    }
}

fn setup(extra: usize) -> (Check, Pool, DirectRoot) {
    let (src, source) = source();
    let mut mem = Stopped(vec![Page([u64::MAX; ENTRIES]); 3 + extra]);
    let pool = Mutex::new(Some(PersistentFrameAllocator::new(
        &[region(&mut mem.0)],
        0,
        0,
    )));
    let owner = DirectRoot::new_with(&pool, &src, source, LAYOUT).unwrap();
    let check = Check {
        mem,
        root: owner.address(),
        attempt: 0,
        fail: 0,
        root_edits: 0,
        conflict: false,
        break_owner: false,
    };
    (check, pool, owner)
}

fn count(pool: &Pool) -> u64 {
    pool.lock().as_ref().unwrap().stats().1
}

fn release(mut state: Check, pool: &Pool, owner: DirectRoot) {
    let root = owner.address();
    let bad = sparse::detach(&mut state.mem, root).release_checked(
        &state.mem,
        |f| pool.lock().as_mut().unwrap().ledger.owns(f),
        |f| {
            assert!(
                pool.lock()
                    .as_mut()
                    .unwrap()
                    .free_frame(PageFrame { start: PhysAddr(f) })
            )
        },
    );
    assert!(bad.is_none());
    assert_eq!(count(pool), 3);
    assert!(owner.validate(&state.mem));
    owner.release_with(pool);
    assert_eq!(count(pool), 0);
}

fn data(mem: &Stopped, at: u64) -> &[u8] {
    // SAFETY: read back one complete issued page without changing it.
    unsafe { core::slice::from_raw_parts(mem.frame(at).unwrap().as_ptr().cast::<u8>(), PAGE_SIZE) }
}

#[test]
fn single_publication_has_exact_bytes_guard_nx_and_normal_teardown() {
    assert_eq!(TOP, DirectRoot::READER_TOP);
    for (text, args) in [
        (&TEXT[..1], &[7; 16][..]),
        (&TEXT[..], &ARGS[..]),
        (&[0xdd; PAGE_SIZE][..], &[0x77; 3072][..]),
    ] {
        let (mut state, pool, owner) = setup(WORDS);
        let mut slots = [0; WORDS];
        owner
            .reader_with(&pool, &mut state, &mut slots, text, args, || true)
            .unwrap();
        assert_eq!(state.root_edits, 1);
        assert_eq!(count(&pool), 10);
        let root = owner.address();
        assert!(owner.validate(&state));
        assert!(sparse::readable(&state, root, CODE, PAGE));
        assert!(sparse::executable(&state, root, CODE));
        assert!(!sparse::writable(&state, root, CODE, PAGE));
        assert!(sparse::writable(&state, root, STACK, 2 * PAGE));
        for at in [STACK, STACK + PAGE, TOP - 1] {
            assert!(!sparse::executable(&state, root, at));
        }
        for at in [CODE + PAGE, STACK - 1, TOP, TOP + PAGE] {
            assert!(!sparse::accessible(&state, root, at));
        }
        // The allocator supplied dirty recycled frames. All padding and
        // the complete first stack page were scrubbed before publication.
        let code = data(&state.mem, slots[4]);
        assert_eq!(&code[..text.len()], text);
        assert!(code[text.len()..].iter().all(|&x| x == 0));
        assert!(data(&state.mem, slots[5]).iter().all(|&x| x == 0));
        let high = data(&state.mem, slots[6]);
        let start = PAGE_SIZE - args.len();
        assert_eq!(&high[start..], args);
        assert!(high[..start].iter().all(|&x| x == 0));
        assert!(
            owner
                .reader_with(&pool, &mut state, &mut slots, text, args, || true)
                .is_none()
        );
        assert_eq!(state.root_edits, 1);
        release(state, &pool, owner);
    }
}

#[test]
fn rejects_short_budget_fault_on_every_store_and_last_moment_revocation() {
    for (budget, fail, live) in (0..WORDS)
        .map(|n| (n, 0, true))
        .chain((1..=7).map(|n| (WORDS, n, true)))
        .chain([(WORDS, 0, false)])
    {
        let (mut state, pool, owner) = setup(budget);
        let before = state.mem.0[..3].to_vec();
        state.fail = fail;
        assert!(
            owner
                .reader_with(&pool, &mut state, &mut [0; WORDS], &TEXT, &ARGS, || live)
                .is_none()
        );
        let attempts = if budget != WORDS { 0 } else if live { fail } else { 6 };
        assert_eq!(state.attempt, attempts);
        assert_eq!(state.root_edits, 0);
        assert!(state.mem.0[..3] == before);
        assert_eq!(count(&pool), 3);
        assert!(!sparse::accessible(&state, owner.address(), CODE));
        assert!(!sparse::accessible(&state, owner.address(), STACK));
        if budget == WORDS {
            // Every unpublished table and leaf, even a partially written
            // one, must be available and completely zeroed on re-issue.
            let mut again = [0; WORDS];
            let mut guard = pool.lock();
            let p = guard.as_mut().unwrap();
            assert_eq!(p.allocate_batch(&mut again), WORDS);
            for addr in again {
                assert_eq!(*state.mem.frame(addr).unwrap(), [0; ENTRIES]);
            }
            give_back(p, &again);
        }
        release(state, &pool, owner);
    }
}

#[test]
fn refuses_foreign_slot_and_changed_low_chain_without_clobbering_either() {
    for late in [false, true] {
        let (mut state, pool, owner) = setup(WORDS);
        let i = sparse::SLOTS.start;
        if late {
            state.conflict = true;
        } else {
            state.mem.0[0].0[i] = 0x20_0000 | PRESENT;
        }
        assert!(
            owner
                .reader_with(&pool, &mut state, &mut [0; WORDS], &TEXT, &ARGS, || true)
                .is_none()
        );
        assert_eq!(count(&pool), 3);
        assert_eq!(state.mem.0[0].0[i], 0x20_0000 | PRESENT);
        state.mem.0[0].0[i] = 0;
        release(state, &pool, owner);
    }
    let (mut state, pool, owner) = setup(WORDS);
    state.break_owner = true;
    assert!(
        owner
            .reader_with(&pool, &mut state, &mut [0; WORDS], &TEXT, &ARGS, || true)
            .is_none()
    );
    assert_eq!(state.root_edits, 0);
    assert_eq!(count(&pool), 3);
    assert!(!owner.validate(&state));
    state.mem.0[0].0[0] ^= USER;
    release(state, &pool, owner);
}

#[test]
fn shape_errors_stop_before_allocation() {
    let (mut state, pool, owner) = setup(WORDS);
    for (text, args, scratch) in [
        (&[][..], &ARGS[..], WORDS),
        (&[1; PAGE_SIZE + 1][..], &ARGS, WORDS),
        (&[1; TEXT.len() + 48][..], &ARGS, WORDS),
        (&TEXT, &[], WORDS),
        (&TEXT, &[1; 3073], WORDS),
        (&TEXT, &[1; 3088], WORDS),
        (&TEXT, &ARGS[..239], WORDS),
        (&TEXT, &ARGS, WORDS - 1),
        (&TEXT, &ARGS, WORDS + 1),
    ] {
        let mut addresses = [u64::MAX; WORDS + 1];
        assert!(
            owner
                .reader_with(
                    &pool,
                    &mut state,
                    &mut addresses[..scratch],
                    text,
                    args,
                    || true
                )
                .is_none()
        );
        assert_eq!(addresses, [u64::MAX; WORDS + 1]);
    }
    assert_eq!(state.attempt, 0);
    assert_eq!(pool.lock().as_ref().unwrap().stats(), (0, 3));
    release(state, &pool, owner);
}
