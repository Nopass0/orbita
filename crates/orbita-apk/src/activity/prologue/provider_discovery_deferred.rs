//! Configuration objects stay private while the superclass is pending.
//! The loader constructor must store the actual event Application.
use super::*;
#[path = "provider_discovery_delay.rs"]
mod delay;
#[path = "provider_discovery_glyph.rs"]
mod glyph;
#[path = "provider_discovery_instance.rs"]
mod instance;
#[path = "provider_discovery_singleton.rs"]
mod singleton;

#[derive(Default)]
pub(super) struct Deferred {
    index: Option<usize>,
    heap: heap::Heap,
    level: Option<i32>,
    config: Option<Value>,
    loader: Option<Value>,
    returned: Option<Value>,
    super_call: Option<u16>,
    glyph: glyph::Outcome,
    gate: singleton::Gate,
    construction: instance::Construction,
    delay: delay::Delay,
}

impl Deferred {
    pub(super) fn begin(
        &mut self,
        index: usize,
        allowance: usize,
        capacity: &mut usize,
        fuel: &mut usize,
    ) -> Result<()> {
        if self.index.is_some()
            || index >= 16
            || !(1..=64).contains(&allowance)
            || *capacity > STEPS
            || *fuel > *capacity
        {
            return Err(Bad);
        }
        let grant = allowance.min(STEPS - *capacity);
        *capacity += grant;
        *fuel += grant;
        self.heap = heap::Heap::for_configuration();
        self.index = Some(index);
        Ok(())
    }
    fn store_context(&mut self, id: u16, actor: Value, field: u16, context: Value) -> Result<()> {
        if self.loader != Some(actor) || self.returned.is_some() {
            return Err(Bad);
        }
        self.heap.bind_application(id, actor, field, context)
    }
    fn forward(
        &mut self,
        constructor: u16,
        parent: u16,
        context: u16,
        actor: Value,
        loader: Value,
    ) -> Result<()> {
        if self.super_call.is_some()
            || self.config != Some(actor)
            || self.loader != Some(loader)
            || self.returned != Some(loader)
            || self.heap.current(constructor)? != Some(actor)
            || self.heap.value(loader, context)? != Value::Application
        {
            return Err(Bad);
        }
        self.super_call = Some(parent);
        Ok(())
    }
    pub(super) fn waiting(
        &self,
        current: usize,
        constructor: u16,
        parent: u16,
        context: u16,
    ) -> Result<u16> {
        let actor = self.config.ok_or(Bad)?;
        let loader = self.loader.ok_or(Bad)?;
        if self.index != Some(current)
            || self.level.is_none_or(|n| n < 19)
            || actor == loader
            || self.returned != Some(loader)
            || self.heap.current(constructor)? != Some(actor)
            || self.heap.value(loader, context)? != Value::Application
            || self.super_call != Some(parent)
        {
            return Err(Bad);
        }
        Ok(parent)
    }
}

impl Event<'_> {
    pub(super) fn deferred_service(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        slot: usize,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let link = start.discovery.as_ref().ok_or(Bad)?;
        let trace = link.trace.as_ref().ok_or(Bad)?;
        let r = state.discovery.as_mut().ok_or(Bad)?;
        let current = r.probe.current(r.bundle.selected.ok_or(Bad)?);
        let b = trace
            .bundle
            .as_ref()
            .and_then(|b| b.initialize.as_ref())
            .and_then(|i| i.bridges.as_ref())
            .and_then(|v| v.get(current))
            .and_then(|v| v.deferred.as_ref())
            .ok_or(Bad)?;
        let d = &mut r.probe.deferred;
        if d.index != Some(current) {
            return Err(Bad);
        }
        if d.glyph.requested.is_some() {
            let i = b.instance.as_ref().ok_or(Bad)?;
            let f = b.factory.as_ref().ok_or(Bad)?;
            if d.delay.delayed() {
                if slot != b.slot
                    || b.resume.as_ref().map(|a| a.pending()) != Some(b.boxed)
                    || r.waiting.is_some()
                {
                    return Err(Bad);
                }
                match op {
                    Op::Invoke {
                        target: Call::Local(id),
                        argc: 1,
                        args,
                    } if id == usize::from(b.boxed) && r.boxed.is_none() => {
                        let value = reflection::value_of(frame.get(args[0])?)?;
                        r.boxed = Some((b.boxed, value));
                        frame.result = Some(value);
                    }
                    Op::Result(dst) => {
                        let value = frame.result.take().ok_or(Bad)?;
                        if r.boxed != Some((b.boxed, value)) {
                            return Err(Bad);
                        }
                        frame.put(dst, value);
                    }
                    Op::Return(Some(src)) if r.boxed == Some((b.boxed, frame.get(src)?)) => {
                        r.probe
                            .receiver
                            .publication
                            .typed_boolean(frame.get(src)?)?;
                        return Ok(true);
                    }
                    _ => return Err(Bad),
                }
                return Ok(false);
            }
            let Op::Invoke {
                target: Call::Local(id),
                argc: 2,
                args,
            } = op
            else {
                return Err(Bad);
            };
            if !i.publishes()
                || slot != b.slot
                || id != usize::from(i.delay)
                || frame.get(args[0])? != r.probe.receiver.object()
                || frame.get(args[1])? != Value::Application
                || r.waiting.is_some()
            {
                return Err(Bad);
            }
            d.gate
                .completed(f.constructor, d.construction.finished.ok_or(Bad)?)?;
            if let Some(a) = b.resume.as_ref() {
                d.delay
                    .start(a.child, a.allowance, &mut self.capacity, &mut self.fuel)?;
                self.provider_frame(
                    state,
                    start,
                    link.slot + a.slot,
                    &[frame.get(args[0])?, frame.get(args[1])?],
                )?;
                let r = state.discovery.as_ref().ok_or(Bad)?;
                if r.probe.deferred.delay.delayed() {
                    if r.waiting.is_some() {
                        return Err(Bad);
                    }
                    return Ok(false);
                }
                if r.waiting != Some(a.pending()) {
                    return Err(Bad);
                }
            } else {
                r.waiting = Some(i.delay);
            }
            return Ok(true);
        }
        match (slot.checked_sub(b.slot).ok_or(Bad)?, op) {
            (
                0,
                Op::Startup(StartupOp::ReadStatic {
                    dst,
                    field,
                    opcode: 0x60,
                }),
            ) if field == b.sdk && d.level.is_none() => {
                let result = self
                    .early
                    .as_mut()
                    .ok_or(Bad)?
                    .sdk_level(self.plan.early.as_ref().ok_or(Bad)?)?;
                let Value::Int(level) = result else {
                    return Err(Bad);
                };
                if Some(level) != r.trace.level {
                    return Err(Bad);
                }
                d.level = Some(level);
                frame.put(dst, result);
            }
            (0, Op::Startup(StartupOp::Allocate { dst, kind }))
                if kind == b.config && d.level.is_some_and(|n| n >= 19) && d.config.is_none() =>
            {
                let object = d.heap.allocate(kind)?;
                d.config = Some(object);
                frame.put(dst, object);
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == usize::from(b.constructor)
                && d.config == Some(frame.get(args[0])?)
                && frame.get(args[1])? == Value::Application =>
            {
                let actor = d.config.ok_or(Bad)?;
                d.heap.enter(b.constructor, Some(actor))?;
                self.provider_frame(
                    state,
                    start,
                    link.slot + b.slot + 1,
                    &[actor, Value::Application],
                )?;
                return Ok(state.discovery.as_ref().ok_or(Bad)?.waiting.is_some());
            }
            (1, Op::Startup(StartupOp::Allocate { dst, kind }))
                if kind == b.loader
                    && d.loader.is_none()
                    && d.heap.current(b.constructor)? == d.config =>
            {
                let object = d.heap.allocate(kind)?;
                d.loader = Some(object);
                frame.put(dst, object);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == usize::from(b.create)
                && d.loader == Some(frame.get(args[0])?)
                && frame.get(args[1])? == Value::Application =>
            {
                let actor = d.loader.ok_or(Bad)?;
                d.heap.enter(b.create, Some(actor))?;
                self.provider_frame(
                    state,
                    start,
                    link.slot + b.slot + 2,
                    &[actor, Value::Application],
                )?;
            }
            (
                2,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(b.object_init)
                && b.object_init == link.object_init
                && d.heap.current(b.create)? == Some(frame.get(args[0])?) =>
            {
                d.heap
                    .platform(b.loader, "Ljava/lang/Object;", &[frame.get(args[0])?])?;
            }
            (
                2,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(b.application)
                && b.application == link.application
                && d.heap.current(b.create)? == d.loader =>
            {
                frame.result =
                    Some(r.app_context(frame.get(args[0])?, self.checked_context()?.source.uid)?);
            }
            (2, Op::Result(dst)) => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            (
                2,
                Op::Field {
                    store: true,
                    actor,
                    field,
                    register,
                },
            ) if field == b.context => {
                d.store_context(b.create, frame.get(actor)?, field, frame.get(register)?)?;
            }
            (2, Op::Return(None)) => {
                let object = d.loader.ok_or(Bad)?;
                if d.heap.value(object, b.context)? != Value::Application || d.returned.is_some() {
                    return Err(Bad);
                }
                d.heap.finish(b.create)?;
                d.returned = Some(object);
                return Ok(true);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == usize::from(b.parent) => {
                d.forward(
                    b.constructor,
                    b.parent,
                    b.context,
                    frame.get(args[0])?,
                    frame.get(args[1])?,
                )?;
                if let Some(g) = &b.setup {
                    let actor = d.config.ok_or(Bad)?;
                    let loader = d.loader.ok_or(Bad)?;
                    d.heap.enter(b.parent, Some(actor))?;
                    self.provider_frame(state, start, link.slot + g.slot, &[actor, loader])?;
                } else {
                    r.waiting = Some(b.parent);
                    return Ok(true);
                }
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if b
                .setup
                .as_ref()
                .is_some_and(|g| id == usize::from(g.setter_ref)) =>
            {
                let g = b.setup.as_ref().ok_or(Bad)?;
                let actor = d.config.ok_or(Bad)?;
                let flag = frame.get(args[1])?;
                if frame.get(args[0])? != actor
                    || flag != Value::Int(1)
                    || d.heap.current(b.constructor)? != Some(actor)
                {
                    return Err(Bad);
                }
                self.provider_frame(state, start, link.slot + g.slot + 4, &[actor, flag])?;
            }
            (1, Op::Return(None))
                if b.setup.is_some()
                    && d.glyph.reference == d.config
                    && d.glyph.built.is_none() =>
            {
                let actor = d.config.ok_or(Bad)?;
                d.heap.finish(b.constructor)?;
                d.glyph.built = Some(actor);
                return Ok(true);
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if b
                .setup
                .as_ref()
                .is_some_and(|g| id == usize::from(g.initialize))
                && d.glyph.built == Some(frame.get(args[0])?) =>
            {
                let g = b.setup.as_ref().ok_or(Bad)?;
                d.glyph.requested = Some(g.initialize);
                let initialize = d.configured(current, g.initialize, b.context)?;
                if let Some(f) = &b.factory {
                    let actor = d.config.ok_or(Bad)?;
                    let thread = self.executor.thread_id().ok_or(Error::Framework)?;
                    d.gate
                        .begin(f.allowance, &mut self.capacity, &mut self.fuel)?;
                    d.heap.enter(f.clinit, None)?;
                    self.provider_frame(state, start, link.slot + f.slot, &[])?;
                    let outcome =
                        self.provider_frame(state, start, link.slot + f.slot + 1, &[actor]);
                    let r = state.discovery.as_mut().ok_or(Bad)?;
                    if outcome.is_ok()
                        && r.waiting.is_none()
                        && b.instance.as_ref().is_some_and(|i| i.publishes())
                    {
                        let d = &r.probe.deferred;
                        d.gate
                            .completed(f.constructor, d.construction.finished.ok_or(Bad)?)?;
                        return Ok(false);
                    }
                    let released = r.probe.deferred.gate.leave_pending(thread);
                    outcome?;
                    released?;
                    if r.waiting != Some(b.instance.as_ref().map_or(f.constructor, |i| i.pending()))
                    {
                        return Err(Bad);
                    }
                } else {
                    r.waiting = Some(initialize);
                }
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(super) fn report_deferred(
        &self,
        link: &Discovery,
        current: usize,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        let target = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .and_then(|i| i.bridges.as_ref())
            .and_then(|v| v.get(current))
            .ok_or(Bad)?;
        let b = target.deferred.as_ref().ok_or(Bad)?;
        let d = &self.probe.deferred;
        if b.setup.is_none() {
            d.waiting(current, b.constructor, b.parent, b.context)?;
        }
        let calls = self.calls.get(b.slot..b.slot + 3).ok_or(Bad)?;
        let steps = self.steps.get(b.slot..b.slot + 3).ok_or(Bad)?;
        if calls.contains(&0) || steps.contains(&0) {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider deferred={}/{} calls={} steps={} sdk={} config={} constructor={} calls={} steps={}",link.file,target.target,calls[0],steps[0],d.level.ok_or(Bad)?,b.config,b.constructor,calls[1],steps[1]).map_err(|_|Bad)?;
        writeln!(out,"APK prologue provider loader={}/{} constructor={} calls={} steps={} getApplicationContext={} field={} returned=true",
            link.file,b.loader,b.create,calls[2],steps[2],b.application,b.context).map_err(|_|Bad)?;
        if b.setup.is_some() {
            return self.report_glyph(link, current, out);
        }
        writeln!(
            out,
            "APK prologue provider waiting={}/{} {}-><init>{}",
            link.file,
            b.parent,
            b.parent_type.escape_default(),
            b.signature.escape_default()
        )
        .map_err(|_| Bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_config_requires_completed_loader_and_actual_application() {
        let mut d = Deferred::default();
        let (mut capacity, mut fuel) = (500, 47);
        d.begin(1, 26, &mut capacity, &mut fuel).unwrap();
        assert!(d.begin(1, 26, &mut capacity, &mut fuel).is_err());
        assert_eq!((capacity, fuel), (526, 73));
        d.level = Some(19);
        let actor = d.heap.allocate(7).unwrap();
        d.heap.enter(9, Some(actor)).unwrap();
        d.config = Some(actor);
        let loader = d.heap.allocate(8).unwrap();
        d.loader = Some(loader);
        d.heap.enter(10, Some(loader)).unwrap();
        assert!(d.store_context(10, loader, 12, Value::Application).is_err());
        d.heap.platform(8, "Ljava/lang/Object;", &[loader]).unwrap();
        assert!(d.store_context(10, loader, 12, Value::BaseContext).is_err());
        assert!(d.store_context(10, actor, 12, Value::Application).is_err());
        d.store_context(10, loader, 12, Value::Application).unwrap();
        assert!(d.store_context(10, loader, 12, Value::Application).is_err());
        assert!(d.forward(9, 13, 12, actor, loader).is_err());
        d.heap.finish(10).unwrap();
        assert!(d.forward(9, 13, 12, actor, loader).is_err());
        d.returned = Some(loader);
        assert!(d.forward(9, 13, 11, actor, loader).is_err());
        assert!(d.forward(9, 13, 12, loader, actor).is_err());
        d.forward(9, 13, 12, actor, loader).unwrap();
        assert!(d.forward(9, 13, 12, actor, loader).is_err());
        assert_eq!(d.waiting(1, 9, 13, 12), Ok(13));
        assert!(d.waiting(1, 9, 10, 12).is_err());
    }
}
