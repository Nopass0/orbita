//! Check the high RX page and guarded stack on a stopped direct root,
//! including failure at each allocation before and after publishing code.
use super::*;

#[cfg(feature = "source-leaves")]
mod leaves;
mod v2;

const PAGE: u64 = PAGE_SIZE as u64;
const CODE: u64 = sparse::BASE;
const TOP: u64 = CODE + (18 << 20);
const STACK: u64 = TOP - 2 * PAGE;

struct Stopped(Vec<Page>);

impl FrameMemory for Stopped {
    fn alloc_frame(&mut self) -> Option<u64> {
        panic!("preallocate the exact batch")
    }
    fn frame(&self, at: u64) -> Option<&[u64; ENTRIES]> {
        let offset = at.checked_sub(self.0.as_ptr() as u64)?;
        Some(&self.0.get(offset as usize / PAGE_SIZE)?.0)
    }
    fn frame_mut(&mut self, at: u64) -> Option<&mut [u64; ENTRIES]> {
        let offset = at.checked_sub(self.0.as_ptr() as u64)?;
        Some(&mut self.0.get_mut(offset as usize / PAGE_SIZE)?.0)
    }
}

fn install(mem: &mut Stopped, root: u64, pool: &Pool, at: u64, len: u64, rights: u64) -> bool {
    let plan =
        sparse::prepare_commit(mem, root, at, len, sparse::Protection::isolated(rights)).unwrap();
    let mut frames = vec![0; plan.frame_count()];
    let mut guard = pool.lock();
    let pool = guard.as_mut().unwrap();
    let n = pool.allocate_batch(&mut frames);
    if n != frames.len() {
        give_back(pool, &frames[..n]);
        return false;
    }
    plan.commit(&frames).unwrap();
    true
}

#[test]
fn stopped_reader_releases_partial_and_complete_sparse_installs_before_the_root() {
    let (src, source) = source();
    let before = src.0.clone();
    // PML4 + two low tables, four frames for high text, three more for
    // the stack. The stack uses the same PDPT and PD as the text.
    for budget in 3..=10 {
        let mut mem = Stopped(vec![Page([u64::MAX; ENTRIES]); budget]);
        let pool = Mutex::new(Some(PersistentFrameAllocator::new(
            &[region(&mut mem.0)],
            0,
            0,
        )));
        let owner = DirectRoot::new_with(&pool, &src, source, LAYOUT).unwrap();
        let root = owner.address();
        assert!(owner.validate(&mem));
        assert!(
            sparse::prepare_commit(&mut mem, root, CODE, PAGE, sparse::Protection::isolated(7))
                .is_none()
        );
        let text = install(&mut mem, root, &pool, CODE, PAGE, 5);
        let stack = text && install(&mut mem, root, &pool, STACK, 2 * PAGE, 3);
        assert_eq!(text, budget >= 7);
        assert_eq!(stack, budget == 10);
        assert_eq!(sparse::executable(&mem, root, CODE), text);
        assert_eq!(sparse::readable(&mem, root, CODE, PAGE), text);
        assert!(!sparse::writable(&mem, root, CODE, PAGE));
        assert_eq!(sparse::writable(&mem, root, STACK, 2 * PAGE), stack);
        for va in [STACK, TOP - 1] {
            assert!(!sparse::executable(&mem, root, va));
        }
        for va in [CODE + PAGE, STACK - 1, TOP] {
            assert!(!sparse::accessible(&mem, root, va));
        }
        assert!(owner.validate(&mem));
        let bad = sparse::detach(&mut mem, root).release_checked(
            &mem,
            |frame| pool.lock().as_mut().unwrap().ledger.owns(frame),
            |frame| {
                assert!(pool.lock().as_mut().unwrap().free_frame(PageFrame {
                    start: PhysAddr(frame)
                }));
            },
        );
        assert!(bad.is_none());
        assert_eq!(
            pool.lock().as_ref().unwrap().stats(),
            (budget as u64 - 3, 3)
        );
        assert!(!sparse::accessible(&mem, root, CODE));
        assert!(!sparse::accessible(&mem, root, STACK));
        assert!(owner.validate(&mem));
        owner.release_with(&pool);
        assert_eq!(pool.lock().as_ref().unwrap().stats(), (budget as u64, 0));
        assert!(src.0 == before);
    }
}
