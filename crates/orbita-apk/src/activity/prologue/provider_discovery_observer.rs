//! Bind the shared lifecycle owner to its registry and build the capturing
//! listener. Its references are not observable until Object.<init> returns.
use super::*;
#[path = "provider_discovery_register.rs"]
mod register;

#[derive(Default)]
pub(super) struct Observer {
    registry: Option<Value>,
    listener: Option<Value>,
    registration: register::Registration,
}

impl Observer {
    fn registry(&self) -> Result<Value> {
        self.registry.ok_or(Bad)
    }
    fn listener(&self) -> Result<Value> {
        self.listener.ok_or(Bad)
    }
    fn verified(
        &self,
        heap: &heap::Heap,
        fields: [u16; 2],
        outer: Value,
        kind: u16,
    ) -> Result<(Value, Value)> {
        let listener = self.listener()?;
        let registry = self.registry()?;
        if heap.value(listener, fields[0])? != outer
            || heap.member(listener, fields[1], kind)? != registry
        {
            return Err(Bad);
        }
        Ok((registry, listener))
    }
}

impl Event<'_> {
    pub(super) fn deferred_observer_service(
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
        let b = init
            .bridges
            .as_ref()
            .and_then(|v| v.get(current))
            .and_then(|b| b.deferred.as_ref())
            .ok_or(Bad)?;
        let a = b.resume.as_ref().ok_or(Bad)?;
        let o = a.observer.as_ref().ok_or(Bad)?;
        if o.registration.as_ref().is_some_and(|site| site.owns(slot)) {
            return self.resume_registration(state, start, slot, op, frame);
        }
        let binding = init.eager.iter().find(|v| v.index == a.child).ok_or(Bad)?;
        let graph = binding.objects.as_ref().ok_or(Bad)?;
        let action = binding.activation.as_ref().ok_or(Bad)?;
        let outer = r.probe.receiver.captured(current)?;
        let progress = &mut r.probe.deferred.delay;
        let owner = progress.value.ok_or(Bad)?;
        let heap = &mut r.probe.heap;
        if graph.owner != o.owner
            || action.registry != o.registry
            || action.registry_field != o.field
            || b.object_init != o.object_init
            || r.probe.activation.getter != Some(action.getter)
            || heap.read(*graph.ids.first().ok_or(Bad)?, graph.singleton)? != owner
        {
            return Err(Bad);
        }
        let status = &mut progress.observer;
        let step = slot.checked_sub(a.slot).ok_or(Bad)?;
        match (step, op) {
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(a.getter)
                && frame.get(args[0])? == owner
                && progress.phase == Phase::Cast =>
            {
                progress.phase = Phase::Getter;
                self.provider_frame(state, start, link.slot + o.slot, &[owner])?;
                let progress = &state.discovery.as_ref().ok_or(Bad)?.probe.deferred.delay;
                if progress.phase != Phase::Loaded {
                    return Err(Bad);
                }
                frame.result = Some(progress.observer.registry()?);
            }
            (
                3,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if field == o.field
                && frame.get(receiver)? == owner
                && progress.phase == Phase::Getter =>
            {
                let registry = heap.member(owner, field, o.registry)?;
                r.probe.activation.verify_registry(owner, registry)?;
                status.registry = Some(registry);
                progress.phase = Phase::Fetched;
                frame.put(dst, registry);
            }
            (3, Op::Return(Some(src)))
                if frame.get(src)? == status.registry()? && progress.phase == Phase::Fetched =>
            {
                progress.phase = Phase::Loaded;
                return Ok(true);
            }
            (0, Op::Result(dst)) if progress.phase == Phase::Loaded => {
                let value = frame.result.take().ok_or(Bad)?;
                if value != status.registry()? {
                    return Err(Bad);
                }
                frame.put(dst, value);
            }
            (0, Op::Startup(StartupOp::Allocate { dst, kind }))
                if kind == o.listener
                    && progress.phase == Phase::Loaded
                    && frame.result.is_none() =>
            {
                let object = heap.allocate(kind)?;
                status.listener = Some(object);
                progress.phase = Phase::Allocated;
                frame.put(dst, object);
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 3,
                    args,
                },
            ) if id == usize::from(o.constructor) && progress.phase == Phase::Allocated => {
                let object = status.listener()?;
                let registry = status.registry()?;
                if frame.get(args[0])? != object
                    || frame.get(args[1])? != outer
                    || frame.get(args[2])? != registry
                {
                    return Err(Bad);
                }
                heap.enter(o.constructor, Some(object))?;
                progress.phase = Phase::Constructing;
                self.provider_frame(
                    state,
                    start,
                    link.slot + o.slot + 1,
                    &[object, outer, registry],
                )?;
                if state
                    .discovery
                    .as_ref()
                    .ok_or(Bad)?
                    .probe
                    .deferred
                    .delay
                    .phase
                    != Phase::Ready
                {
                    return Err(Bad);
                }
            }
            (
                4,
                Op::Field {
                    store: true,
                    actor,
                    field,
                    register,
                },
            ) if frame.get(actor)? == status.listener()?
                && heap.current(o.constructor)? == Some(status.listener()?) =>
            {
                let object = status.listener()?;
                let value = frame.get(register)?;
                if field == o.fields[0] && progress.phase == Phase::Constructing && value == outer {
                    heap.capture_initializer(object, field, &r.probe.receiver, current)?;
                    progress.phase = Phase::Outer;
                } else if field == o.fields[1]
                    && progress.phase == Phase::Outer
                    && value == status.registry()?
                {
                    heap.put(object, field, value)?;
                    progress.phase = Phase::Captured;
                } else {
                    return Err(Bad);
                }
            }
            (
                4,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(o.object_init)
                && progress.phase == Phase::Captured
                && frame.get(args[0])? == status.listener()? =>
            {
                heap.platform(o.listener, "Ljava/lang/Object;", &[status.listener()?])?;
                progress.phase = Phase::Base;
            }
            (4, Op::Return(None)) if progress.phase == Phase::Base => {
                status.verified(heap, o.fields, outer, o.registry)?;
                heap.finish(o.constructor)?;
                progress.phase = Phase::Ready;
                return Ok(true);
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == usize::from(o.add) && progress.phase == Phase::Ready => {
                if status.verified(heap, o.fields, outer, o.registry)?
                    != (frame.get(args[0])?, frame.get(args[1])?)
                {
                    return Err(Bad);
                }
                if let Some(site) = o.registration.as_ref() {
                    status.registration.start(
                        site.allowance,
                        &mut self.capacity,
                        &mut self.fuel,
                    )?;
                    progress.phase = Phase::Registering;
                    self.provider_frame(
                        state,
                        start,
                        link.slot + site.slot,
                        &[frame.get(args[0])?, frame.get(args[1])?],
                    )?;
                    let r = state.discovery.as_mut().ok_or(Bad)?;
                    if site
                        .cleanup
                        .as_ref()
                        .and_then(|p| p.scan.as_ref())
                        .is_some()
                    {
                        let d = &mut r.probe.deferred.delay;
                        if r.waiting.is_some() || !d.observer.registration.returned() {
                            return Err(Bad);
                        }
                        d.advance(Phase::Registering, Phase::Registered)?;
                        return Ok(false);
                    }
                    if r.waiting != Some(a.pending()) {
                        return Err(Bad);
                    }
                } else {
                    progress.phase = Phase::Waiting;
                    r.waiting = Some(o.implementation);
                }
                return Ok(true);
            }
            (0, Op::Return(None)) if status.registration.returned() => {
                progress.advance(Phase::Registered, Phase::Delayed)?;
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(super) fn report_observer(
        &self,
        link: &Discovery,
        current: usize,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        let a = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .and_then(|i| i.bridges.as_ref())
            .and_then(|v| v.get(current))
            .and_then(|v| v.deferred.as_ref())
            .and_then(|b| b.resume.as_ref())
            .ok_or(Bad)?;
        let o = a.observer.as_ref().ok_or(Bad)?;
        let outer = self.probe.receiver.captured(current)?;
        let (registry, _) = self.probe.deferred.delay.observer.verified(
            &self.probe.heap,
            o.fields,
            outer,
            o.registry,
        )?;
        self.probe
            .activation
            .verify_registry(self.probe.deferred.pending_delay()?, registry)?;
        let calls = self.calls.get(o.slot..o.slot + 2).ok_or(Bad)?;
        let steps = self.steps.get(o.slot..o.slot + 2).ok_or(Bad)?;
        if calls.contains(&0) || steps.contains(&0) || self.waiting != Some(a.pending()) {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider registry_get={}/{} target={} calls={} steps={} field={} listener={} ctor={} calls={} steps={} captures={},{} add={}",
            link.file,a.getter,o.getter,calls[0],steps[0],o.field,o.listener,o.constructor,calls[1],steps[1],o.fields[0],o.fields[1],o.add).map_err(|_|Bad)?;
        if o.registration.is_some() {
            return self.report_resume_registration(link, current, out);
        }
        writeln!(
            out,
            "APK prologue provider waiting={}/{} {}->{}{}",
            link.file,
            o.implementation,
            o.target.escape_default(),
            o.name.escape_default(),
            o.signature.escape_default()
        )
        .map_err(|_| Bad)
    }
}
