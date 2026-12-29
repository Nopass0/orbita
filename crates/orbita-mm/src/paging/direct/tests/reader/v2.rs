//! Exercise a real private directory, fixed overlay and sparse stack together.
use super::*;
use fixed::Operation::{Commit, Protect};
use sparse::Protection;

const START: u64 = 0x400000;
const PAGES: [u64; 3] = [START, START + PAGE, START + 2 * PAGE];

fn command_source() -> (Source, u64) {
    let (mut src, root) = source();
    for i in 1..=fixed::TABLES {
        src.0[2].0[i] = i as u64 * PAGE_SIZE_2M | SUPERVISOR_2M;
    }
    // Simulate another stopped owner. A new PD must never inherit its PT.
    src.0[2].0[2] = 0x1000 | LINK | (1 << 9);
    (src, root)
}

fn publish(mem: &mut Stopped, root: u64, map: &fixed::Overlay, frames: &[u64]) {
    let tables = frames.len() - PAGES.len();
    let shadow = &frames[tables..];
    for &frame in shadow {
        mem.frame_mut(frame).unwrap().fill(u64::MAX);
    }
    let rw = Protection::isolated(3);
    let wx = Protection::isolated(7);
    for (i, at) in PAGES.into_iter().enumerate() {
        assert!(!fixed::accessible(mem, root, at));
        assert!(map.set(mem, at, PAGE, Commit(wx)).is_none());
        assert_eq!(mem.frame(shadow[i]).unwrap()[0], u64::MAX);
        map.set(mem, at, PAGE, Commit(rw)).unwrap();
        assert!(mem.frame(shadow[i]).unwrap().iter().all(|x| *x == 0));
        assert!(fixed::permits(mem, root, at, PAGE, true));
        assert!(!fixed::executable(mem, root, at));
        let pt = mem.frame(frames[usize::from(tables > 1)]).unwrap();
        assert_ne!(pt[i] & NO_EXEC, 0);
        mem.frame_mut(shadow[i]).unwrap()[0] = 0x1234 + i as u64;
        let rights = if i == 1 { 5 } else { 1 };
        map.set(mem, at, PAGE, Protect(Protection::isolated(rights)))
            .unwrap();
        assert!(map.set(mem, at, PAGE, Protect(wx)).is_none());
        assert!(map.set(mem, at, PAGE, Commit(rw)).is_none());
        assert_eq!(mem.frame(shadow[i]).unwrap()[0], 0x1234 + i as u64);
        assert!(fixed::permits(mem, root, at, PAGE, false));
        assert!(!fixed::permits(mem, root, at, PAGE, true));
        assert_eq!(fixed::executable(mem, root, at), i == 1);
    }
    for addr in [START - 1, START + 3 * PAGE, fixed::END - 1, LAYOUT.base] {
        assert!(!fixed::accessible(mem, root, addr));
    }
}

#[test]
fn fixed_command_returns_overlay_and_partial_stack_before_releasing_root() {
    stopped_command(fixed::TABLES, false);
}

#[cfg(feature = "compact-fixed")]
#[test]
fn one_table_preserves_the_same_code_stack_and_rollback_contract() {
    stopped_command(1, false);
}

#[cfg(feature = "console-image")]
#[test]
fn direct_image_and_stack_shortages_return_all_private_frames() {
    stopped_command(1, true);
}

fn stopped_command(tables: usize, image: bool) {
    let (src, source) = command_source();
    let before = src.0.clone();
    // Selected low PTs, three private replacements for the host's unmapped
    // physical 0x400000..0x403000, then three sparse tables and two leaves.
    let fixed_frames = tables + PAGES.len();
    let ready = DirectRoot::TABLE_COUNT + fixed_frames;
    for budget in [
        3,
        4,
        ready - 1,
        ready,
        ready + 1,
        ready + 2,
        ready + 3,
        ready + 4,
        ready + 5,
    ] {
        let mut mem = Stopped(vec![Page([u64::MAX; ENTRIES]); budget]);
        let pool = Mutex::new(Some(PersistentFrameAllocator::new(
            &[region(&mut mem.0)],
            0,
            0,
        )));
        let owner = DirectRoot::new_with(&pool, &src, source, LAYOUT).unwrap();
        let root = owner.address();
        let dir = owner.tables[2];
        let original = *mem.frame(dir).unwrap();
        assert_eq!(original[2], START | SUPERVISOR_2M);
        assert!(owner.validate(&mem));
        let mut frames = vec![0; fixed_frames];
        let n = pool.lock().as_mut().unwrap().allocate_batch(&mut frames);
        let map = match tables {
            fixed::TABLES => fixed::Overlay::test_build(&mut mem, root, &frames[..n], &PAGES),
            #[cfg(feature = "compact-fixed")]
            1 => {
                // Firmware outside the selected table keeps its original
                // supervisor mapping and never consumes a private frame.
                let gaps = [
                    START - PAGE,
                    PAGES[0],
                    PAGES[1],
                    PAGES[2],
                    START + PAGE_SIZE_2M,
                ];
                let plan = fixed::SingleTable::test_plan(START, &gaps).unwrap();
                assert_eq!(plan.frame_count(), fixed_frames);
                plan.attach(&mut mem, root, &frames[..n])
            }
            _ => unreachable!(),
        };
        assert_eq!(map.is_some(), budget >= ready);
        if let Some(map) = map {
            if image {
                #[cfg(feature = "console-image")]
                {
                    let spans = [
                        fixed::Initial::new(START, PAGE, 1, 0, b"header").unwrap(),
                        fixed::Initial::new(START + PAGE, PAGE, 5, 3, b"code").unwrap(),
                        fixed::Initial::new(START + 2 * PAGE, PAGE, 3, 0, b"rw").unwrap(),
                    ];
                    let keep_root = |m: &dyn FrameMemory| owner.validate(m);
                    assert_eq!(
                        map.install_image(&mut mem, root, &spans, keep_root),
                        Some(3)
                    );
                    for (index, at) in PAGES.into_iter().enumerate() {
                        assert!(fixed::permits(&mem, root, at, PAGE, false));
                        assert_eq!(fixed::permits(&mem, root, at, PAGE, true), index == 2);
                        assert_eq!(fixed::executable(&mem, root, at), index == 1);
                    }
                    assert!(!fixed::accessible(&mem, root, START + 3 * PAGE));
                    assert!(!fixed::accessible(&mem, root, LAYOUT.base));
                }
            } else {
                publish(&mut mem, root, &map, &frames);
            }
            if tables == 1 {
                let active = *mem.frame(dir).unwrap();
                for i in 0..ENTRIES {
                    if i != 2 {
                        assert_eq!(original[i], active[i]);
                    }
                }
                map.show(&mut mem, false);
                assert_eq!(*mem.frame(dir).unwrap(), original);
                assert!(!fixed::accessible(&mem, root, START));
                map.show(&mut mem, true);
                assert_eq!(*mem.frame(dir).unwrap(), active);
                assert!(fixed::executable(&mem, root, START + PAGE));
            }
            assert!(owner.validate(&mem));
            let stack = install(&mut mem, root, &pool, STACK, 2 * PAGE, 3);
            assert_eq!(stack, budget == ready + 5);
            assert_eq!(sparse::writable(&mem, root, STACK, 2 * PAGE), stack);
            for addr in [STACK - 1, STACK, TOP - 1, TOP] {
                assert!(!sparse::executable(&mem, root, addr));
            }
            assert!(owner.validate(&mem));
            map.show(&mut mem, false);
            assert_eq!(map.into_frames().collect::<Vec<_>>(), frames);
        }
        assert_eq!(*mem.frame(dir).unwrap(), original);
        give_back(pool.lock().as_mut().unwrap(), &frames[..n]);
        let bad = sparse::detach(&mut mem, root).release_checked(
            &mem,
            |frame| pool.lock().as_mut().unwrap().ledger.owns(frame),
            |frame| give_back(pool.lock().as_mut().unwrap(), &[frame]),
        );
        assert!(bad.is_none());
        assert!(owner.validate(&mem));
        assert!(!fixed::accessible(&mem, root, START));
        assert!(!sparse::accessible(&mem, root, STACK));
        assert_eq!(
            pool.lock().as_ref().unwrap().stats(),
            (budget as u64 - 3, 3)
        );
        owner.release_with(&pool);
        assert_eq!(pool.lock().as_ref().unwrap().stats(), (budget as u64, 0));
        assert!(src.0 == before);
    }
}
