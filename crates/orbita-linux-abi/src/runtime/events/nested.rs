//! An epoll fd can itself be monitored. Its only public readiness is a
//! readable queue. A parent never receives, latches or disarms child events.
use super::{
    BTreeMap, EpollSet, IN, Key, OUT, RDNORM, Rc, RefCell, Result, Source, WRNORM, delivery,
};
use alloc::boxed::Box;

pub(super) type Id = *const RefCell<delivery::Queue>;
type Snapshot = (u32, (u64, u64));

// An admitted table is acyclic with at most four edges on a path.
// Check the proposed link in both directions before mutating a watch.
// Alias descriptors have one identity. The bounds also apply to disabled
// one-shots, which can be armed again without creating a new link.
pub(super) fn admit(
    sources: &BTreeMap<i32, Source>,
    parent: &EpollSet,
    child: &EpollSet,
) -> Result<()> {
    struct Graph<'a> {
        sources: &'a BTreeMap<i32, Source>,
        parent: &'a EpollSet,
        child: &'a EpollSet,
        heights: BTreeMap<Id, Option<u8>>,
    }
    impl Graph<'_> {
        fn visit(&mut self, node: &EpollSet, remaining: u8) -> Result<u8> {
            let id = Rc::as_ptr(node);
            if let Some(cached) = self.heights.get(&id) {
                // None marks a path still being visited, hence a cycle.
                return cached.filter(|&n| n <= remaining).ok_or(40);
            }
            self.heights.insert(id, None);
            let queue = node.borrow();
            let sources = self.sources;
            let children = queue
                .watches
                .keys()
                .filter_map(|key| match sources.get(&key.live) {
                    Some(Source::Queue(q)) => Some(q),
                    _ => None,
                });
            let extra = Rc::ptr_eq(node, self.parent).then_some(self.child);
            let mut height = 0;
            for lower in children.chain(extra) {
                let budget = remaining.checked_sub(1).ok_or(40)?;
                height = height.max(1 + self.visit(lower, budget)?);
            }
            self.heights.insert(id, Some(height));
            Ok(height)
        }
    }
    let mut graph = Graph {
        sources,
        parent,
        child,
        heights: BTreeMap::new(),
    };
    for source in sources.values() {
        if let Source::Queue(q) = source {
            graph.visit(q, 4)?;
        }
    }
    Ok(())
}

// Only an inner queue needs this state. A second write to an undrained
// eventfd is a new wakeup even while the queue remains readable. Remember
// source generations and bits, never the attached user data.
#[derive(Default, Clone)]
pub(super) struct Signals {
    epoch: u64,
    prior: BTreeMap<Key, Snapshot>,
}

impl Signals {
    pub(super) fn transfer(&mut self, old: Key, new: Key) {
        if let Some(prior) = self.prior.remove(&old) {
            self.prior.insert(new, prior);
        }
    }

    fn observe(&mut self, fd: Key, ready: u32, generation: (u64, u64)) {
        if ready == 0 {
            if let Some(old) = self.prior.get_mut(&fd) {
                old.0 = 0;
            }
            return;
        }
        let (previous, prior) = self
            .prior
            .insert(fd, (ready, generation))
            .unwrap_or_default();
        let fresh = u32::from(prior.0 != generation.0) * (IN | RDNORM)
            | u32::from(prior.1 != generation.1) * (OUT | WRNORM);
        if ready & (!previous | fresh) != 0 {
            self.epoch = self.epoch.wrapping_add(1);
        }
    }
}

impl delivery::Queue {
    pub(super) fn forget(&mut self, fd: Key) {
        if let Some(signals) = &mut self.signals {
            signals.prior.remove(&fd);
        }
    }

    pub(super) fn remove(&mut self, fd: Key) -> Option<super::Watch> {
        self.forget(fd);
        self.watches.remove(&fd)
    }
}

// One scan per distinct inner queue per observation, even for a diamond
// of aliases. The map stays empty for every non-nested event source.
#[derive(Default)]
pub(super) struct Scan {
    checked: BTreeMap<Id, Snapshot>,
}

impl Scan {
    pub(super) fn sample(&mut self, sources: &BTreeMap<i32, Source>, source: &Source) -> Snapshot {
        let Source::Queue(node) = source else {
            let generation = source.generation();
            return (source.ready(), generation);
        };
        let id = Rc::as_ptr(node);
        if let Some(snapshot) = self.checked.get(&id) {
            return *snapshot;
        }
        let mut queue = node.borrow_mut();
        let queue = &mut *queue;
        let signals = queue.signals.get_or_insert_with(Box::default);
        let mut pending = false;
        for (&key, watch) in &queue.watches {
            if watch.mask == 0 {
                continue;
            }
            if let Some(inner) = sources.get(&key.live) {
                let (_, ready, generation) = watch.probe(inner, sources, self);
                signals.observe(key, ready, generation);
                pending |= ready != 0;
            }
        }
        let snapshot = (u32::from(pending) * (IN | RDNORM), (signals.epoch, 0));
        self.checked.insert(id, snapshot);
        snapshot
    }
}
