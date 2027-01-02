//! Registration must pass the registry's own thread guard again. Its
//! executor has already completed class initialization, so the signed
//! volatile getter can now take its warm branch.
use super::*;
#[path = "provider_discovery_map.rs"]
mod append;
#[path = "provider_discovery_calculate.rs"]
mod calculate;
#[path = "provider_discovery_dispatch.rs"]
mod dispatch;
#[path = "provider_discovery_pop.rs"]
mod pop;
#[path = "provider_discovery_push.rs"]
mod push;
#[path = "provider_discovery_scan.rs"]
mod scan;
#[path = "provider_discovery_wrap.rs"]
mod wrap;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Stage {
    #[default]
    Idle,
    Begun,
    Labeled,
    Checking,
    Checked,
    Current,
    Comparing,
    Initial,
    Allocated,
    Constructing,
    Wrapped,
    MapReady,
    Inserting,
    Inserted,
    Missing,
    Weak,
    ReadOwner,
    Owner,
    Counter,
    Handling,
    Calculating,
    Calculated,
    Counting,
    Counted,
    Start,
    Ordered,
    Search,
    Rechecking,
    Contained,
    BeforePush,
    Pushing,
    Pushed,
    Parent,
    Selecting,
    Selected,
    Dispatching,
    Dispatched,
    Popping,
    Popped,
    Synchronizing,
    Synchronized,
    Finishing,
    Restored,
    Returned,
    Pending,
}

#[derive(Default)]
pub(super) struct Registration {
    stage: Stage,
    prior: Option<Value>,
    destroyed: Option<Value>,
    initial: Option<Value>,
    wrapper: Option<(Value, u16)>,
    wrap: wrap::Wrap,
    append: append::Append,
    target: calculate::Target,
    push: push::Push,
    dispatch: dispatch::Dispatch,
    removal: pop::Removal,
    scan: scan::Scan,
    first: Option<calculate::Target>,
}

impl Registration {
    pub(super) fn returned(&self) -> bool {
        self.stage == Stage::Returned
    }

    pub(super) fn start(
        &mut self,
        cost: usize,
        capacity: &mut usize,
        fuel: &mut usize,
    ) -> Result<()> {
        if self.stage != Stage::Idle
            || !(1..=128).contains(&cost)
            || *capacity > STEPS
            || *fuel > *capacity
        {
            return Err(Bad);
        }
        let grant = cost.min(STEPS - *capacity);
        *capacity += grant;
        *fuel += grant;
        self.stage = Stage::Begun;
        Ok(())
    }
    fn advance(&mut self, from: Stage, to: Stage) -> Result<()> {
        if self.stage != from {
            return Err(Bad);
        }
        self.stage = to;
        Ok(())
    }
}

impl Deferred {
    pub(in super::super::super::super) fn pending_wrapper(&self) -> Option<(Value, u16)> {
        let state = &self.delay.observer.registration;
        if state.stage == Stage::Pending {
            state.wrapper
        } else {
            None
        }
    }
}

impl Event<'_> {
    pub(super) fn resume_registration(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        slot: usize,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let link = start.discovery.as_ref().ok_or(Bad)?;
        let r = state.discovery.as_mut().ok_or(Bad)?;
        let current = r.probe.current(r.bundle.selected.ok_or(Bad)?);
        let init = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .ok_or(Bad)?;
        let a = init
            .bridges
            .as_ref()
            .and_then(|v| v.get(current))
            .and_then(|v| v.deferred.as_ref())
            .and_then(|b| b.resume.as_ref())
            .ok_or(Bad)?;
        let o = a.observer.as_ref().ok_or(Bad)?;
        let site = o.registration.as_ref().ok_or(Bad)?;
        if site
            .cleanup
            .as_ref()
            .and_then(|c| c.scan.as_ref())
            .is_some_and(|s| (s.slot..s.slot + 3).contains(&slot))
        {
            return self.resume_registered_sync(state, start, slot, op, frame);
        }
        if site.cleanup.as_ref().is_some_and(|b| slot == b.slot) {
            return self.resume_pop_service(state, start, slot, op, frame);
        }
        if site.push.is_some()
            && site.dispatch.as_ref().is_some_and(|x| {
                slot == x.slot
                    || x.callback.as_ref().is_some_and(|c| c.owns(slot))
                    || (r.probe.deferred.delay.observer.registration.stage == Stage::Dispatching
                        && site.target.as_ref().is_some_and(|b| slot == b.slot + 3))
            })
        {
            return self.resume_dispatch_service(state, start, slot, op, frame);
        }
        if site
            .push
            .as_ref()
            .is_some_and(|x| (x.slot..x.slot + 2).contains(&slot))
        {
            return self.resume_push_service(state, start, slot, op, frame);
        }
        if site
            .target
            .as_ref()
            .is_some_and(|t| (t.slot..t.slot + 4).contains(&slot))
        {
            return self.resume_target_service(state, start, slot, op, frame);
        }
        if site
            .append
            .as_ref()
            .is_some_and(|a| (a.slot..a.slot + 4).contains(&slot))
        {
            return self.resume_map_service(state, start, slot, op, frame);
        }
        if slot != site.slot && site.owns(slot) {
            return self.resume_wrap_service(state, start, slot, op, frame);
        }
        let guard = init
            .eager
            .iter()
            .find(|v| v.index == a.child)
            .and_then(|v| v.activation.as_ref())
            .and_then(|a| a.guard.as_ref())
            .ok_or(Bad)?;
        let transition = guard.transition.as_ref().ok_or(Bad)?;
        let sync = transition.observers.as_ref().ok_or(Bad)?;
        let info = guard
            .selection
            .as_ref()
            .and_then(|s| s.values.get(1))
            .ok_or(Bad)?;
        let d = &mut r.probe.deferred.delay;
        let heap = &mut r.probe.heap;
        let (registry, listener) = d.observer.verified(
            heap,
            o.fields,
            r.probe.receiver.captured(current)?,
            o.registry,
        )?;
        if slot != site.slot
            || d.phase != Phase::Registering
            || r.probe.guard_owner.is_some()
            || r.waiting.is_some()
        {
            return Err(Bad);
        }
        let p = &mut d.observer.registration;
        match op {
            Op::Label(dst, label) if label == site.label => {
                p.advance(Stage::Begun, Stage::Labeled)?;
                frame.put(dst, Value::String(label));
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 2,
                args,
            } if id == usize::from(guard.check)
                && frame.get(args[0])? == registry
                && frame.get(args[1])? == Value::String(site.label) =>
            {
                p.advance(Stage::Labeled, Stage::Checking)?;
                r.probe.thread.check_again(registry)?;
                r.probe.affinity.resample()?;
                r.probe.guard_owner = Some(a.child);
                let outcome = self.provider_frame(
                    state,
                    start,
                    link.slot + guard.slot + 1,
                    &[registry, frame.get(args[1])?],
                );
                let probe = &mut state.discovery.as_mut().ok_or(Bad)?.probe;
                if probe.guard_owner.take() != Some(a.child) {
                    return Err(Bad);
                }
                outcome?;
                probe.thread.checked_again(registry)?;
                probe.affinity.verify(Value::Int(1))?;
                probe
                    .deferred
                    .delay
                    .observer
                    .registration
                    .advance(Stage::Checking, Stage::Checked)?;
            }
            Op::Startup(StartupOp::ReadMember {
                dst,
                receiver,
                field,
            }) if field == transition.state && frame.get(receiver)? == registry => {
                let prior = heap.value(registry, field)?;
                if prior != r.probe.selection.selected()? || !r.probe.sync.finished {
                    return Err(Bad);
                }
                p.advance(Stage::Checked, Stage::Current)?;
                p.prior = Some(prior);
                frame.put(dst, prior);
            }
            Op::Startup(StartupOp::ReadStatic {
                dst,
                field,
                opcode: 0x62,
            }) if field == transition.destroyed && p.stage == Stage::Current => {
                let destroyed = heap.constant(info.init, field, info.ty)?.0;
                p.destroyed = Some(destroyed);
                p.stage = Stage::Comparing;
                frame.put(dst, destroyed);
            }
            Op::Startup(StartupOp::ReadStatic {
                dst,
                field,
                opcode: 0x62,
            }) if field == transition.initial || field == transition.destroyed => {
                let same = p.prior.ok_or(Bad)? == p.destroyed.ok_or(Bad)?;
                if same != (field == transition.destroyed) {
                    return Err(Bad);
                }
                p.advance(Stage::Comparing, Stage::Initial)?;
                let value = heap.constant(info.init, field, info.ty)?.0;
                p.initial = Some(value);
                frame.put(dst, value);
            }
            Op::Startup(StartupOp::Allocate { dst, kind }) if kind == site.wrapper => {
                p.advance(Stage::Initial, Stage::Allocated)?;
                let object = heap.allocate(kind)?;
                p.wrapper = Some((object, kind));
                frame.put(dst, object);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 3,
                args,
            } if id == usize::from(site.constructor)
                && p.wrapper == Some((frame.get(args[0])?, site.wrapper))
                && frame.get(args[1])? == listener
                && p.initial == Some(frame.get(args[2])?) =>
            {
                if let Some(w) = site.wrap.as_ref() {
                    p.advance(Stage::Allocated, Stage::Constructing)?;
                    if !(1..=128).contains(&w.allowance)
                        || self.capacity > STEPS
                        || self.fuel > self.capacity
                    {
                        return Err(Bad);
                    }
                    let grant = w.allowance.min(STEPS - self.capacity);
                    self.capacity += grant;
                    self.fuel += grant;
                    let object = frame.get(args[0])?;
                    heap.enter(site.constructor, Some(object))?;
                    self.provider_frame(
                        state,
                        start,
                        link.slot + w.slot,
                        &[object, listener, frame.get(args[2])?],
                    )?;
                    if state
                        .discovery
                        .as_ref()
                        .ok_or(Bad)?
                        .probe
                        .deferred
                        .delay
                        .observer
                        .registration
                        .stage
                        != Stage::Wrapped
                    {
                        return Err(Bad);
                    }
                } else {
                    p.advance(Stage::Allocated, Stage::Pending)?;
                    d.phase = Phase::Waiting;
                    r.waiting = Some(site.constructor);
                    return Ok(true);
                }
            }
            Op::Startup(StartupOp::ReadMember {
                dst,
                receiver,
                field,
            }) if field == transition.observer_map && frame.get(receiver)? == registry => {
                p.stage = match p.stage {
                    Stage::Wrapped => Stage::MapReady,
                    Stage::Ordered => Stage::Search,
                    _ => return Err(Bad),
                };
                frame.put(dst, heap.member(registry, field, transition.map)?);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 3,
                args,
            } if p.stage == Stage::MapReady => {
                let w = site.wrap.as_ref().ok_or(Bad)?;
                let object = p.wrapper.ok_or(Bad)?.0;
                if id != usize::from(w.put)
                    || frame.get(args[0])?
                        != heap.member(registry, transition.observer_map, transition.map)?
                    || frame.get(args[1])? != listener
                    || frame.get(args[2])? != object
                {
                    return Err(Bad);
                }
                p.wrap.verify(
                    heap,
                    object,
                    listener,
                    p.initial.ok_or(Bad)?,
                    w.fields,
                    w.captures,
                )?;
                p.stage = Stage::Inserting;
                if let Some(append) = site.append.as_ref() {
                    let map = frame.get(args[0])?;
                    p.append
                        .begin(map, append.allowance, &mut self.capacity, &mut self.fuel)?;
                    self.provider_frame(
                        state,
                        start,
                        link.slot + append.slot,
                        &[map, listener, object],
                    )?;
                    let p = &mut state
                        .discovery
                        .as_mut()
                        .ok_or(Bad)?
                        .probe
                        .deferred
                        .delay
                        .observer
                        .registration;
                    frame.result = Some(p.append.result()?);
                    p.advance(Stage::Inserting, Stage::Inserted)?;
                } else {
                    d.phase = Phase::Waiting;
                    r.waiting = Some(w.put);
                    return Ok(true);
                }
            }
            Op::Result(dst)
                if matches!(
                    p.stage,
                    Stage::Inserted
                        | Stage::ReadOwner
                        | Stage::Calculated
                        | Stage::Ordered
                        | Stage::Contained
                        | Stage::Selected
                ) =>
            {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            Op::Startup(StartupOp::Cast { object, interface })
                if interface == site.wrapper && frame.get(object)? == Value::Int(0) =>
            {
                p.advance(Stage::Inserted, Stage::Missing)?;
            }
            Op::Startup(StartupOp::ReadMember {
                dst,
                receiver,
                field,
            }) if field == sync.weak && frame.get(receiver)? == registry => {
                p.advance(Stage::Missing, Stage::Weak)?;
                frame.put(dst, heap.value(registry, field)?);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 1,
                args,
            } if id == usize::from(sync.get)
                && frame.get(args[0])? == heap.value(registry, sync.weak)? =>
            {
                p.advance(Stage::Weak, Stage::ReadOwner)?;
                let owner = heap.weak(frame.get(args[0])?)?;
                if d.value != Some(owner) {
                    return Err(Bad);
                }
                frame.result = Some(owner);
            }
            Op::Startup(StartupOp::Cast { object, interface })
                if interface == sync.interface && d.value == Some(frame.get(object)?) =>
            {
                p.advance(Stage::ReadOwner, Stage::Owner)?;
            }
            Op::Startup(StartupOp::ReadMember {
                dst,
                receiver,
                field,
            }) if field == transition.counter && frame.get(receiver)? == registry => {
                let count = heap.value(registry, field)?;
                p.stage = match (p.stage, count) {
                    (Stage::Owner, Value::Int(0)) => Stage::Counter,
                    (Stage::Calculated, Value::Int(0)) if p.first.is_none() => Stage::Counting,
                    (Stage::Synchronized, Value::Int(1)) => Stage::Finishing,
                    _ => return Err(Bad),
                };
                frame.put(dst, count);
            }
            Op::Startup(StartupOp::ReadMember {
                dst,
                receiver,
                field,
            }) if field == transition.handling && frame.get(receiver)? == registry => {
                let handling = heap.boolean(registry, field)?;
                if handling {
                    return Err(Bad);
                }
                p.advance(Stage::Counter, Stage::Handling)?;
                frame.put(dst, Value::Int(i32::from(handling)));
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 2,
                args,
            } if frame.get(args[0])? == registry && frame.get(args[1])? == listener => {
                let append = site.append.as_ref().ok_or(Bad)?;
                if id != usize::from(append.calculate) {
                    return Err(Bad);
                }
                if p.stage == Stage::Popped {
                    if p.first.is_some()
                        || p.removal.complete()? != p.initial.ok_or(Bad)?
                        || !p.dispatch.returned()
                    {
                        return Err(Bad);
                    }
                    p.first = Some(core::mem::take(&mut p.target));
                    p.advance(Stage::Popped, Stage::Calculating)?;
                } else {
                    p.advance(Stage::Handling, Stage::Calculating)?;
                }
                if let Some(b) = site.target.as_ref() {
                    p.target
                        .begin(b.allowance, &mut self.capacity, &mut self.fuel)?;
                    self.provider_frame(state, start, link.slot + b.slot, &[registry, listener])?;
                    let p = &mut state
                        .discovery
                        .as_mut()
                        .ok_or(Bad)?
                        .probe
                        .deferred
                        .delay
                        .observer
                        .registration;
                    frame.result = Some(p.target.returned()?);
                    p.advance(Stage::Calculating, Stage::Calculated)?;
                } else {
                    d.phase = Phase::Waiting;
                    r.waiting = Some(append.calculate);
                    return Ok(true);
                }
            }
            Op::Field {
                store: true,
                actor,
                register,
                field,
            } if field == transition.counter
                && frame.get(actor)? == registry
                && frame.get(register)? == Value::Int(1) =>
            {
                p.advance(Stage::Counting, Stage::Counted)?;
                heap.replace(registry, field, Value::Int(0), frame.get(register)?)?;
            }
            Op::Startup(StartupOp::ReadMember {
                dst,
                receiver,
                field,
            }) if site.wrap.as_ref().is_some_and(|w| w.fields[1] == field)
                && frame.get(receiver)? == p.wrapper.ok_or(Bad)?.0 =>
            {
                let initial = heap.value(frame.get(receiver)?, field)?;
                if p.dispatch.final_state(p.initial.ok_or(Bad)?)? != initial {
                    return Err(Bad);
                }
                p.stage = match p.stage {
                    Stage::Counted => Stage::Start,
                    Stage::Calculated if p.first.is_some() => Stage::Start,
                    Stage::Contained => Stage::BeforePush,
                    Stage::Pushed => Stage::Parent,
                    _ => return Err(Bad),
                };
                frame.put(dst, initial);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 2,
                args,
            } if site
                .target
                .as_ref()
                .is_some_and(|b| id == usize::from(b.compare))
                && p.dispatch.final_state(p.initial.ok_or(Bad)?)? == frame.get(args[0])?
                && frame.get(args[1])? == p.target.returned()? =>
            {
                p.advance(Stage::Start, Stage::Ordered)?;
                let difference = r
                    .probe
                    .selection
                    .compare_states(frame.get(args[0])?, frame.get(args[1])?)?;
                frame.result = Some(p.target.compared(difference)?);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 2,
                args,
            } if site
                .target
                .as_ref()
                .is_some_and(|b| id == usize::from(b.contains))
                && frame.get(args[0])?
                    == heap.member(registry, transition.observer_map, transition.map)?
                && frame.get(args[1])? == listener =>
            {
                p.advance(Stage::Search, Stage::Rechecking)?;
                p.target.ask_again()?;
                let b = site.target.as_ref().ok_or(Bad)?;
                self.provider_frame(
                    state,
                    start,
                    link.slot + b.slot + 2,
                    &[frame.get(args[0])?, listener],
                )?;
                let p = &mut state
                    .discovery
                    .as_mut()
                    .ok_or(Bad)?
                    .probe
                    .deferred
                    .delay
                    .observer
                    .registration;
                frame.result = Some(p.target.taken()?);
                p.advance(Stage::Rechecking, Stage::Contained)?;
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 2,
                args,
            } if site
                .target
                .as_ref()
                .is_some_and(|b| id == usize::from(b.push))
                && frame.get(args[0])? == registry
                && p.initial == Some(frame.get(args[1])?) =>
            {
                p.advance(Stage::BeforePush, Stage::Pushing)?;
                if let Some(x) = site.push.as_ref() {
                    p.push
                        .start(x.allowance, &mut self.capacity, &mut self.fuel)?;
                    self.provider_frame(
                        state,
                        start,
                        link.slot + x.slot,
                        &[registry, frame.get(args[1])?],
                    )?;
                    let p = &mut state
                        .discovery
                        .as_mut()
                        .ok_or(Bad)?
                        .probe
                        .deferred
                        .delay
                        .observer
                        .registration;
                    p.advance(Stage::Pushing, Stage::Pushed)?;
                } else {
                    d.phase = Phase::Waiting;
                    r.waiting = Some(site.target.as_ref().ok_or(Bad)?.push);
                    return Ok(true);
                }
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 1,
                args,
            } if site.push.as_ref().is_some_and(|x| id == usize::from(x.up))
                && p.initial == Some(frame.get(args[0])?) =>
            {
                p.advance(Stage::Parent, Stage::Selecting)?;
                p.push.select()?;
                let x = site.push.as_ref().ok_or(Bad)?;
                self.provider_frame(state, start, link.slot + x.slot + 1, &[frame.get(args[0])?])?;
                let p = &mut state
                    .discovery
                    .as_mut()
                    .ok_or(Bad)?
                    .probe
                    .deferred
                    .delay
                    .observer
                    .registration;
                frame.result = Some(p.push.event()?);
                p.advance(Stage::Selecting, Stage::Selected)?;
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 3,
                args,
            } if site
                .push
                .as_ref()
                .is_some_and(|x| id == usize::from(x.dispatch))
                && p.wrapper.ok_or(Bad)?.0 == frame.get(args[0])?
                && d.value == Some(frame.get(args[1])?)
                && p.push.event()? == frame.get(args[2])? =>
            {
                p.advance(Stage::Selected, Stage::Dispatching)?;
                if let Some(x) = site.dispatch.as_ref() {
                    p.dispatch
                        .start(x.allowance, &mut self.capacity, &mut self.fuel)?;
                    self.provider_frame(
                        state,
                        start,
                        link.slot + x.slot,
                        &[
                            frame.get(args[0])?,
                            frame.get(args[1])?,
                            frame.get(args[2])?,
                        ],
                    )?;
                    let r = state.discovery.as_mut().ok_or(Bad)?;
                    if x.callback.as_ref().is_some_and(|c| c.forward.is_some()) {
                        let p = &mut r.probe.deferred.delay.observer.registration;
                        if r.waiting.is_some() || !p.dispatch.returned() {
                            return Err(Bad);
                        }
                        p.advance(Stage::Dispatching, Stage::Dispatched)?;
                        return Ok(false);
                    }
                    if r.waiting != Some(site.pending()) {
                        return Err(Bad);
                    }
                } else {
                    d.phase = Phase::Waiting;
                    r.waiting = Some(site.push.as_ref().ok_or(Bad)?.dispatch);
                }
                return Ok(true);
            }

            Op::Invoke {
                target: Call::Local(id),
                argc: 1,
                args,
            } if id == usize::from(site.pop)
                && frame.get(args[0])? == registry
                && p.stage == Stage::Dispatched =>
            {
                if let Some(c) = site.cleanup.as_ref() {
                    p.advance(Stage::Dispatched, Stage::Popping)?;
                    p.removal
                        .begin(c.allowance, &mut self.capacity, &mut self.fuel)?;
                    self.provider_frame(state, start, link.slot + c.slot, &[registry])?;
                    let p = &mut state
                        .discovery
                        .as_mut()
                        .ok_or(Bad)?
                        .probe
                        .deferred
                        .delay
                        .observer
                        .registration;
                    if p.removal.complete()? != p.initial.ok_or(Bad)? {
                        return Err(Bad);
                    }
                    p.advance(Stage::Popping, Stage::Popped)?;
                } else {
                    d.phase = Phase::Waiting;
                    r.waiting = Some(site.pop);
                    return Ok(true);
                }
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 1,
                args,
            } if id == usize::from(transition.sync)
                && frame.get(args[0])? == registry
                && site
                    .cleanup
                    .as_ref()
                    .is_some_and(|p| p.sync == transition.sync) =>
            {
                let active = heap.value(registry, transition.state)?;
                if p.first.is_none()
                    || p.target.returned()? != active
                    || !p.target.caught_up()
                    || p.dispatch.final_state(p.initial.ok_or(Bad)?)? != active
                    || heap.value(registry, transition.counter)? != Value::Int(1)
                    || heap.boolean(registry, transition.handling)?
                {
                    return Err(Bad);
                }
                p.advance(Stage::Ordered, Stage::Synchronizing)?;
                if let Some(inspection) = site.cleanup.as_ref().and_then(|p| p.scan.as_ref()) {
                    p.scan
                        .begin(inspection.allowance, &mut self.capacity, &mut self.fuel)?;
                    r.probe.guard_owner = Some(a.child);
                    let outcome =
                        self.provider_frame(state, start, link.slot + sync.slot, &[registry]);
                    let r = state.discovery.as_mut().ok_or(Bad)?;
                    if r.probe.guard_owner.take() != Some(a.child) || r.waiting.is_some() {
                        return Err(Bad);
                    }
                    outcome?;
                    let p = &mut r.probe.deferred.delay.observer.registration;
                    p.scan.verified(active)?;
                    p.advance(Stage::Synchronizing, Stage::Synchronized)?;
                } else {
                    d.phase = Phase::Waiting;
                    r.waiting = Some(transition.sync);
                    return Ok(true);
                }
            }
            Op::Field {
                store: true,
                actor,
                register,
                field,
            } if field == transition.counter
                && frame.get(actor)? == registry
                && frame.get(register)? == Value::Int(0) =>
            {
                p.advance(Stage::Finishing, Stage::Restored)?;
                heap.replace(registry, field, Value::Int(1), frame.get(register)?)?;
            }
            Op::Return(None)
                if heap.value(registry, transition.counter)? == Value::Int(0)
                    && !heap.boolean(registry, transition.handling)?
                    && !heap.boolean(registry, transition.pending)? =>
            {
                p.advance(Stage::Restored, Stage::Returned)?;
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(super) fn report_resume_registration(
        &self,
        link: &Discovery,
        current: usize,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        let o = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .and_then(|i| i.bridges.as_ref())
            .and_then(|v| v.get(current))
            .and_then(|v| v.deferred.as_ref())
            .and_then(|b| b.resume.as_ref())
            .and_then(|a| a.observer.as_ref())
            .ok_or(Bad)?;
        let site = o.registration.as_ref().ok_or(Bad)?;
        let p = &self.probe.deferred.delay.observer.registration;
        if p.wrapper.ok_or(Bad)?.1 != site.wrapper
            || self.waiting != Some(site.pending())
            || p.initial.is_none()
            || self.probe.guard_owner.is_some()
        {
            return Err(Bad);
        }
        let calls = *self.calls.get(site.slot).ok_or(Bad)?;
        let steps = *self.steps.get(site.slot).ok_or(Bad)?;
        if calls == 0 || steps == 0 {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider registry_add={}/{} calls={} steps={} label={} destroyed={} observer_state={}",
            link.file,o.implementation,calls,steps,site.label,p.prior.ok_or(Bad)?==p.destroyed.ok_or(Bad)?,site.wrapper).map_err(|_|Bad)?;
        if site.wrap.is_some() {
            return self.report_observer_wrap(link, current, out);
        }
        if self.probe.deferred.pending_wrapper().is_none() {
            return Err(Bad);
        }
        writeln!(
            out,
            "APK prologue provider waiting={}/{} {}-><init>{}",
            link.file,
            site.constructor,
            site.owner.escape_default(),
            site.signature.escape_default()
        )
        .map_err(|_| Bad)
    }
}
