//! Linkage errors are dispatched to the exact typed handler declared by the
//! signed method. The synchronous call cannot return without a real result.
use super::*;
#[path = "provider_discovery_activation.rs"]
mod activation;
#[path = "provider_discovery_affinity.rs"]
mod affinity;
#[path = "provider_discovery_deferred.rs"]
mod deferred;
#[path = "provider_discovery_delegates.rs"]
mod delegates;
#[path = "provider_discovery_eager.rs"]
mod eager;
#[path = "provider_discovery_heap.rs"]
mod heap;
#[path = "provider_discovery_hooks.rs"]
mod hooks;
#[path = "provider_discovery_launch.rs"]
mod launch;
#[path = "provider_discovery_objects.rs"]
mod objects;
#[path = "provider_discovery_pool.rs"]
mod pool;
#[path = "provider_discovery_reflection.rs"]
mod reflection;
#[path = "provider_discovery_revisit.rs"]
mod revisit;
#[path = "provider_discovery_switch.rs"]
mod switch;
#[path = "provider_discovery_sync.rs"]
mod sync;
#[path = "provider_discovery_target.rs"]
mod target;
#[path = "provider_discovery_thread.rs"]
mod thread;
#[path = "provider_discovery_transition.rs"]
mod transition;

const MISSING_METHOD: Value = Value::Object(usize::MAX - 80);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Fault {
    NoSuchMethod { service: u16, handler: usize },
}

struct Parent {
    index: usize,
    child: usize,
    receiver: delegates::Receiver,
    launch: launch::Launch,
}
struct Completed {
    index: usize,
    depth: usize,
    receiver: delegates::Receiver,
    launch: launch::Launch,
    value: Value,
}
#[derive(Default)]
pub(super) struct Probe {
    completed: Vec<Completed>,
    root: Option<(usize, Value)>,
    revisits: Vec<revisit::Revisit>,
    parents: Vec<Parent>,
    cached: Option<Value>,
    tag: Option<i64>,
    returns: Option<Value>,
    reflected: reflection::Reflection,
    launch: launch::Launch,
    receiver: delegates::Receiver,
    eager: eager::Eager,
    deferred: deferred::Deferred,
    hooks: hooks::Hooks,
    heap: heap::Heap,
    primary: heap::Heap,
    activation: activation::Active,
    executors: heap::Heap,
    thread: thread::Check,
    guard_owner: Option<usize>,
    factory: pool::Singleton,
    affinity: affinity::Affinity,
    selection: target::Selection,
    update: transition::Update,
    sync: sync::Synchronization,
    raised: Option<Fault>,
    caught: Option<Fault>,
}
impl Probe {
    pub(super) fn borrowing(&self) -> bool {
        self.eager.borrowing() || self.deferred.borrowing()
    }
    fn current(&self, root: usize) -> usize {
        self.parents.last().map_or(root, |p| p.child)
    }
    fn activation(
        &self,
        root: usize,
        depth: usize,
    ) -> Result<(usize, &delegates::Receiver, &launch::Launch)> {
        if let Some(parent) = self.parents.get(depth) {
            Ok((parent.index, &parent.receiver, &parent.launch))
        } else if depth == self.parents.len() {
            Ok((self.current(root), &self.receiver, &self.launch))
        } else {
            let done = self
                .completed
                .iter()
                .find(|entry| entry.depth == depth)
                .ok_or(Bad)?;
            Ok((done.index, &done.receiver, &done.launch))
        }
    }
    fn records(&self) -> usize {
        self.parents.len() + 1 + self.completed.len()
    }
    fn receiver_at(&self, root: usize, current: usize) -> Result<&delegates::Receiver> {
        if self.current(root) == current {
            return Ok(&self.receiver);
        }
        self.completed
            .iter()
            .find(|d| d.index == current)
            .map(|d| &d.receiver)
            .ok_or(Bad)
    }
    fn resume(&mut self, current: usize, value: Value) -> Result<()> {
        if self.parents.is_empty() {
            if self.root.is_some()
                || self.raised.is_some()
                || self.returns.is_some()
                || !self.receiver.inserted()
                || self
                    .receiver
                    .publication
                    .value(delegates::Passed::Inserted)?
                    != value
            {
                return Err(Bad);
            }
            self.root = Some((current, value));
            return Ok(());
        }
        if self.raised.is_some()
            || self.returns.is_some()
            || self
                .completed
                .iter()
                .any(|d| d.index == current || d.depth == self.parents.len())
            || !self.receiver.inserted()
            || self.parents.last().is_none_or(|p| p.child != current)
        {
            return Err(Bad);
        }
        let depth = self.parents.len();
        let caller = self.parents.pop().ok_or(Bad)?;
        self.completed.push(Completed {
            index: current,
            depth,
            value,
            receiver: core::mem::replace(&mut self.receiver, caller.receiver),
            launch: core::mem::replace(&mut self.launch, caller.launch),
        });
        Ok(())
    }
    pub(super) fn visiting(&self, root: usize, active: &BTreeSet<usize>) -> bool {
        let mut next = root;
        for parent in &self.parents {
            if parent.index != next || !active.contains(&next) {
                return false;
            }
            next = parent.child;
        }
        let inserted = self.receiver.inserted();
        active.len() == self.parents.len() + usize::from(!inserted)
            && active.contains(&next) != inserted
    }
    fn descend(&mut self, current: usize, child: usize) -> Result<()> {
        if self.records() >= MAX_ACTIVE {
            return Err(Error::Limit);
        }
        if self.raised.is_some()
            || self.caught.is_none()
            || self.returns.is_some()
            || current == child
            || self.parents.iter().any(|p| p.index == child)
            || self.parents.last().is_some_and(|p| p.child != current)
        {
            return Err(Bad);
        }
        self.reflected.reenter(self.cached, self.tag)?;
        self.parents.push(Parent {
            index: current,
            child,
            receiver: core::mem::take(&mut self.receiver),
            launch: core::mem::take(&mut self.launch),
        });
        Ok(())
    }
    fn return_boolean(&mut self, value: Value) -> Result<()> {
        if !matches!(value, Value::Int(0 | 1)) || self.returns.is_some() {
            return Err(Bad);
        }
        self.returns = Some(value);
        Ok(())
    }
    fn load(&mut self) -> Result<Value> {
        if self.raised.is_some()
            || (self.caught.is_some()
                && ((self.parents.is_empty() && !self.revisiting())
                    || self.cached != Some(reflection::METHOD)))
        {
            return Err(Bad);
        }
        // The linked class has one encoded String and no <clinit>.
        // Its private static Method references start null.
        Ok(*self.cached.get_or_insert(Value::Int(0)))
    }
    fn missing(&mut self, api: i32, service: u16, handler: usize) -> Result<usize> {
        // AOSP Trace.java in android-4.4.4_r2 supplies isTagEnabled(long).
        // The public no-argument overload exists in API 29 and later.
        if !(18..29).contains(&api)
            || self.cached != Some(Value::Int(0))
            || self.raised.is_some()
            || self.caught.is_some()
        {
            return Err(Error::Framework);
        }
        self.raised = Some(Fault::NoSuchMethod { service, handler });
        Ok(handler)
    }
    fn consume(&mut self, service: u16, ip: usize) -> Result<Value> {
        let cause = Fault::NoSuchMethod {
            service,
            handler: ip,
        };
        if self.raised != Some(cause) || self.caught.is_some() {
            return Err(Bad);
        }
        self.caught = self.raised.take();
        Ok(MISSING_METHOD)
    }
    fn handled(&self, service: u16, handler: usize) -> bool {
        self.raised.is_none() && self.caught == Some(Fault::NoSuchMethod { service, handler })
    }
}

impl Event<'_> {
    pub(super) fn initialize_service(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        slot: usize,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let link = start.discovery.as_ref().ok_or(Bad)?;
        let init = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .ok_or(Bad)?;
        let guard = &init.wrapper;
        let r = state.discovery.as_mut().ok_or(Bad)?;
        let current = r.probe.current(r.bundle.selected.ok_or(Bad)?);
        // During a cached lookup the signed doInitialize body already
        // entered the helper monitor. Every other body requires it free.
        let held = r.probe.deferred.query_monitor(current, slot, || {
            let query = init
                .bridges
                .as_ref()?
                .get(current)?
                .deferred
                .as_ref()?
                .resume
                .as_ref()?;
            Some((query.slot, query.child))
        })?;
        if !r.helper.connected_for(link, held)?
            || !r
                .helper
                .discovered
                .as_ref()
                .is_some_and(|d| d.contains(&current))
        {
            return Err(Bad);
        }
        if let Some(at) = link
            .trace
            .as_ref()
            .and_then(|t| t.begin.closing.as_ref())
            .and_then(|c| c.slot)
            && (at..at + 2).contains(&slot)
        {
            return self.close_service(state, start, slot, op, frame);
        }
        match (slot, op) {
            (
                9,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 0,
                    ..
                },
            ) if id == usize::from(init.enabled)
                && frame.ip == 1
                && ((r.calls[9] == 1 && r.calls[10] == 0)
                    || (!r.probe.parents.is_empty()
                        && !r.probe.receiver.started()
                        && r.probe.handled(guard.service, guard.handler))
                    || (r.probe.revisiting() && r.probe.handled(guard.service, guard.handler))) =>
            {
                self.provider_frame(state, start, link.slot + 10, &[])?;
                if init.reflect.is_none() {
                    return Ok(true);
                }
                frame.result = Some(
                    state
                        .discovery
                        .as_mut()
                        .ok_or(Bad)?
                        .probe
                        .returns
                        .take()
                        .ok_or(Bad)?,
                );
            }
            (
                10,
                Op::Startup(StartupOp::ReadStatic {
                    dst,
                    field,
                    opcode: 0x62,
                }),
            ) if field == guard.field => {
                frame.put(dst, r.probe.load()?);
            }
            (
                10,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 0,
                    ..
                },
            ) if id == usize::from(guard.service) && frame.ip == guard.invoke + 1 => {
                frame.ip =
                    r.probe
                        .missing(r.trace.level.ok_or(Bad)?, guard.service, guard.handler)?;
            }
            (10, Op::Startup(StartupOp::Catch(dst))) if frame.ip == guard.handler + 1 => {
                frame.put(dst, r.probe.consume(guard.service, frame.ip - 1)?);
            }
            (
                10,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 0,
                    ..
                },
            ) if id == usize::from(guard.fallback)
                && r.probe.handled(guard.service, guard.handler) =>
            {
                if init.reflect.is_none() {
                    r.waiting = Some(guard.fallback);
                    return Ok(true);
                }
                self.provider_frame(state, start, link.slot + 11, &[])?;
                frame.result = Some(
                    state
                        .discovery
                        .as_mut()
                        .ok_or(Bad)?
                        .probe
                        .returns
                        .take()
                        .ok_or(Bad)?,
                );
            }
            (9 | 10 | 11, Op::Result(dst)) if init.reflect.is_some() => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            (10 | 11, Op::Return(Some(src))) if init.reflect.is_some() => {
                r.probe.return_boolean(frame.get(src)?)?;
                return Ok(true);
            }
            (12.., _) if slot < Discovery::MAX_METHODS => {
                // Resolve the active initializer once per trap. All nested
                // method ranges are assigned by the linker in this event.
                let entry = init
                    .eager
                    .iter()
                    .find(|b| b.index == r.probe.guard_owner.unwrap_or(current));
                let action = entry.and_then(|b| b.activation.as_ref());
                let guard = action.and_then(|a| a.guard.as_ref());
                let pool = guard.and_then(|g| g.pool.as_ref());
                let movement = guard.and_then(|g| g.transition.as_ref());
                let inside = |base: usize, count: usize| (base..base + count).contains(&slot);
                if init
                    .bridges
                    .as_ref()
                    .and_then(|v| v.get(current))
                    .and_then(|b| b.deferred.as_ref())
                    .and_then(|b| b.resume.as_ref())
                    .is_some_and(|a| {
                        inside(a.slot, 3)
                            || a.observer.as_ref().is_some_and(|o| {
                                inside(o.slot, 2)
                                    || o.registration.as_ref().is_some_and(|site| site.owns(slot))
                            })
                    })
                {
                    return self.delay_service(state, start, slot, op, frame);
                }
                if init
                    .bridges
                    .as_ref()
                    .and_then(|v| v.get(current))
                    .and_then(|b| b.deferred.as_ref())
                    .and_then(|b| b.instance.as_ref())
                    .and_then(|i| i.internal.as_ref())
                    .is_some_and(|x| {
                        inside(x.slot, 2) || x.access.as_ref().is_some_and(|a| inside(a.slot, 2))
                    })
                {
                    return self.compat_service(state, start, slot, op, frame);
                }
                if init
                    .bridges
                    .as_ref()
                    .and_then(|v| v.get(current))
                    .and_then(|b| b.deferred.as_ref())
                    .and_then(|b| b.instance.as_ref())
                    .and_then(|i| i.arrays.as_ref())
                    .is_some_and(|a| inside(a.slot, 3))
                {
                    return self.array_service(state, start, slot, op, frame);
                }
                if init
                    .bridges
                    .as_ref()
                    .and_then(|v| v.get(current))
                    .and_then(|b| b.deferred.as_ref())
                    .and_then(|b| b.instance.as_ref())
                    .is_some_and(|i| slot == i.slot)
                {
                    return self.instance_service(state, start, slot, op, frame);
                }
                if init
                    .bridges
                    .as_ref()
                    .and_then(|v| v.get(current))
                    .and_then(|b| b.deferred.as_ref())
                    .and_then(|b| b.factory.as_ref())
                    .is_some_and(|f| inside(f.slot, 2))
                {
                    return self.singleton_service(state, start, slot, op, frame);
                }
                if init
                    .bridges
                    .as_ref()
                    .and_then(|v| v.get(current))
                    .and_then(|b| b.deferred.as_ref())
                    .and_then(|b| b.setup.as_ref())
                    .is_some_and(|g| inside(g.slot, 5))
                {
                    return self.glyph_service(state, start, slot, op, frame);
                }
                if init
                    .bridges
                    .as_ref()
                    .and_then(|b| b.get(current))
                    .and_then(|b| b.deferred.as_ref())
                    .is_some_and(|b| inside(b.slot, 3))
                {
                    return self.deferred_service(state, start, slot, op, frame);
                }
                if entry.is_some_and(|e| inside(e.slot, 2)) {
                    return self.eager_service(state, start, slot, op, frame);
                }
                if action.is_some_and(|a| a.getter_slot == Some(slot)) {
                    return self.owner_result(state, start, op, frame);
                }
                if action
                    .and_then(|a| a.registration.as_ref())
                    .is_some_and(|r| r.slot == slot)
                    || entry.is_some_and(|e| slot == e.slot + 5 && r.probe.activation.parent_call())
                {
                    return self.registration_service(state, start, slot, op, frame);
                }
                if entry.is_some_and(|e| e.hooks.is_some() && inside(e.slot + 2, 4)) {
                    return self.hook_service(state, start, slot, op, frame);
                }
                if [
                    entry.and_then(|b| b.objects.as_ref()),
                    action.and_then(|a| a.event.as_ref()),
                    guard.map(|g| &g.executor),
                    pool.map(|p| &p.graph),
                ]
                .into_iter()
                .flatten()
                .any(|graph| inside(graph.slot, graph.ids.len()))
                {
                    return self.object_service(state, start, slot, op, frame);
                }
                if action.is_some_and(|a| inside(a.slot, 2)) {
                    return self.activation_service(state, start, slot, op, frame);
                }
                if guard.is_some_and(|g| inside(g.slot, 2)) {
                    return self.thread_service(state, start, slot, op, frame);
                }
                if pool.is_some_and(|p| p.slot == slot) {
                    return self.pool_service(state, start, op, frame);
                }
                if pool
                    .and_then(|p| p.affinity.as_ref())
                    .is_some_and(|a| inside(a.slot, 2))
                {
                    return self.affinity_service(state, start, slot, op, frame);
                }
                if guard
                    .and_then(|g| g.selection.as_ref())
                    .is_some_and(|s| inside(s.slot, 4))
                {
                    return self.target_service(state, start, slot, op, frame);
                }
                if movement.is_some_and(|t| t.slot == slot) {
                    return self.transition_service(state, start, op, frame);
                }
                if movement
                    .and_then(|t| t.observers.as_ref())
                    .is_some_and(|s| inside(s.slot, 3))
                {
                    return self.sync_service(state, start, slot, op, frame);
                }
                if slot <= 59 && init.delegates.is_some() {
                    return self.delegate_body(state, start, slot, op, frame);
                }
                return Err(Error::Framework);
            }
            (9, _) if r.probe.revisiting() => return self.revisit_service(state, start, op, frame),
            (9, _) if init.delegates.is_some() && r.probe.receiver.started() => {
                return self.delegate_call(state, start, op, frame);
            }
            (9, _) if init.reflect.is_some() => {
                return self.launch_service(state, start, op, frame);
            }
            (11, _) if init.reflect.is_some() => {
                return self.reflection_service(state, start, op, frame);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(super) fn report_initialize(
        &self,
        link: &Discovery,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        let bundle = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .ok_or(Bad)?;
        let Some(init) = &bundle.initialize else {
            return self.calls[9..]
                .iter()
                .all(|n| *n == 0)
                .then_some(())
                .ok_or(Bad);
        };
        let guard = &init.wrapper;
        if self.calls[9] == 0
            || self.calls[10] == 0
            || !self.probe.handled(guard.service, guard.handler)
        {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider recursive={} calls={} steps={} invoking={}/{} cache_field={} calls={} steps={}",
            bundle.sites.target,self.calls[9],self.steps[9],link.file,init.enabled,guard.field,self.calls[10],self.steps[10]).map_err(|_|Bad)?;
        let action = if init.reflect.is_some() {
            "invoking"
        } else {
            "waiting"
        };
        writeln!(out,"APK prologue provider trace_missing={} NoSuchMethodError caught_op={} {action}={}/{} {}()Z",
            guard.service,guard.handler,link.file,guard.fallback,guard.name.escape_default()).map_err(|_|Bad)?;
        if init.reflect.is_some() {
            self.report_launch(link, out)
        } else {
            (self.calls[11] == 0 && self.calls[9] == 1)
                .then_some(())
                .ok_or(Bad)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_recursive_call_keeps_ancestor_identity_and_bounds() {
        let mut probe = Probe::default();
        assert_eq!(probe.current(3), 3);
        assert!(probe.descend(3, 1).is_err());
        assert!(probe.parents.is_empty());
        let mut active = BTreeSet::new();
        active.insert(3);
        for depth in 0..MAX_ACTIVE - 1 {
            let index = probe.current(3);
            let child = depth + 5;
            probe.parents.push(Parent {
                index,
                child,
                receiver: delegates::Receiver::default(),
                launch: launch::Launch::default(),
            });
            assert_eq!(probe.current(3), child);
            assert!(!probe.visiting(3, &active));
            active.insert(child);
            assert!(probe.visiting(3, &active));
            assert!(!probe.visiting(4, &active));
            assert_eq!(probe.activation(3, depth).unwrap().0, index);
            assert_eq!(probe.activation(3, depth + 1).unwrap().0, child);
            assert!(probe.activation(3, depth + 2).is_err());
        }
        assert_eq!(probe.descend(probe.current(3), 12), Err(Error::Limit));
        assert!(probe.visiting(3, &active));
    }
    #[test]
    fn provider_initialization_trace_linkage_failure_is_owned_by_one_api_method_and_handler() {
        let mut probe = Probe::default();
        assert!(probe.missing(19, 3, 7).is_err());
        assert_eq!(probe.load(), Ok(Value::Int(0)));
        for level in [0, 17, 29, 30] {
            assert!(probe.missing(level, 3, 7).is_err());
        }
        assert_eq!(probe.missing(19, 3, 7), Ok(7));
        assert!(probe.consume(2, 7).is_err());
        assert!(probe.consume(3, 6).is_err());
        assert!(!probe.handled(3, 7));
        assert_eq!(probe.consume(3, 7), Ok(MISSING_METHOD));
        assert!(probe.handled(3, 7));
        assert!(probe.consume(3, 7).is_err());
        assert!(probe.missing(19, 3, 7).is_err());
        assert!(!Probe::default().handled(3, 7));
    }
}
