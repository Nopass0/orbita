//! Attach the singleton published by the owner class. Handler identities
//! use the same main-thread queue as the Activity looper. No notification
//! or callback is published before the event has been handled.
use super::*;
use crate::activity::looper::Queue;

#[path = "provider_discovery_registration.rs"]
mod registration;
use registration::Phase;

pub(super) const CHILD_LISTENER: Value = Value::Object(usize::MAX - 720);

struct Listener {
    ty: u16,
    owner: Value,
    constructor: Option<u16>,
    phase: Phase,
    outer: Option<(u16, Value)>,
}

#[derive(Default)]
pub(super) struct Active {
    owner: Option<Value>,
    attaching: bool,
    pub(super) queue: Queue,
    handler: Option<Value>,
    stored: bool,
    registry: Option<Value>,
    event: Option<Value>,
    dispatched: Option<u16>,
    context: Option<Value>,
    listener: Option<Listener>,
    attached: bool,
    finished: bool,
    pub getter: Option<u16>,
}

impl Active {
    pub(super) fn verify_registry(&self, owner: Value, registry: Value) -> Result<()> {
        if !self.attached
            || !self.finished
            || self.owner != Some(owner)
            || self.registry != Some(registry)
            || self.getter.is_none()
        {
            return Err(Bad);
        }
        Ok(())
    }
    pub(super) fn listener_waiting(&self) -> Option<u16> {
        self.getter.or(self.listener.as_ref()?.constructor)
    }

    fn allocate(&mut self) -> Result<Value> {
        if !self.attaching || self.handler.is_some() || self.stored {
            return Err(Bad);
        }
        let handler = self.queue.allocate()?;
        self.handler = Some(handler);
        Ok(handler)
    }

    fn construct(&mut self, object: Value) -> Result<Value> {
        let Value::NewHandler(id) = object else {
            return Err(Bad);
        };
        if self.handler != Some(object) || !self.queue.contains(id) {
            return Err(Bad);
        }
        let handler = Value::Handler(id);
        self.handler = Some(handler);
        Ok(handler)
    }

    pub(super) fn pending(&self, id: u16) -> Result<u16> {
        let Some(Value::Handler(handler)) = self.handler else {
            return Err(Bad);
        };
        if self.owner.is_none()
            || !self.attaching
            || !self.stored
            || !self.queue.contains(handler)
            || self.registry.is_none()
            || self.event.is_none()
            || self.dispatched != Some(id)
        {
            return Err(Bad);
        }
        Ok(id)
    }
}

impl Event<'_> {
    pub(super) fn activation_service(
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
        let r = state.discovery.as_mut().ok_or(Bad)?;
        let current = r.probe.current(r.bundle.selected.ok_or(Bad)?);
        let entry = init.eager.iter().find(|b| b.index == current).ok_or(Bad)?;
        let graph = entry.objects.as_ref().ok_or(Bad)?;
        let action = entry.activation.as_ref().ok_or(Bad)?;
        let event = action.event.as_ref().ok_or(Bad)?;
        let active = &mut r.probe.activation;
        let step = slot.checked_sub(action.slot).ok_or(Bad)?;
        match (step, op) {
            (
                0,
                Op::Startup(StartupOp::ReadStatic {
                    dst,
                    field,
                    opcode: 0x62,
                }),
            ) if field == graph.singleton && active.owner.is_none() => {
                let owner = r.probe.heap.read(*graph.ids.first().ok_or(Bad)?, field)?;
                active.owner = Some(owner);
                frame.put(dst, owner);
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == action.attach as usize
                && !active.attaching
                && frame.get(args[1])? == Value::Application
                && active.owner == Some(frame.get(args[0])?) =>
            {
                active.attaching = true;
                self.provider_frame(
                    state,
                    start,
                    link.slot + action.slot + 1,
                    &[frame.get(args[0])?, Value::Application],
                )?;
                return Ok(state.discovery.as_ref().ok_or(Bad)?.waiting.is_some());
            }
            (1, Op::Startup(StartupOp::Allocate { dst, kind })) if kind == action.handler => {
                frame.put(dst, active.allocate()?);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == action.new_handler as usize => {
                let handler = active.construct(frame.get(args[0])?)?;
                r.probe.affinity.owner = self.executor.thread_id();
                frame.put(args[0], handler);
            }
            (
                1,
                Op::Field {
                    store: true,
                    actor,
                    register,
                    field,
                },
            ) if field == action.handler_field
                && !active.stored
                && active.owner == Some(frame.get(actor)?)
                && active.handler == Some(frame.get(register)?) =>
            {
                r.probe
                    .heap
                    .set_handler(frame.get(actor)?, field, frame.get(register)?)?;
                active.stored = true;
            }
            (
                1,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if field == action.registry_field
                && active.stored
                && active.registry.is_none()
                && active.owner == Some(frame.get(receiver)?) =>
            {
                let registry = r
                    .probe
                    .heap
                    .member(frame.get(receiver)?, field, action.registry)?;
                active.registry = Some(registry);
                frame.put(dst, registry);
            }
            (
                1,
                Op::Startup(StartupOp::ReadStatic {
                    dst,
                    field,
                    opcode: 0x62,
                }),
            ) if field == action.event_reference
                && active.registry.is_some()
                && active.event.is_none() =>
            {
                let id = *event.ids.first().ok_or(Bad)?;
                r.probe.primary.begin_primary(id)?;
                self.provider_frame(state, start, link.slot + event.slot, &[])?;
                let probe = &mut state.discovery.as_mut().ok_or(Bad)?.probe;
                let (value, _, _) = probe
                    .primary
                    .constant(id, action.event_field, event.owner)?;
                probe.activation.event = Some(value);
                frame.put(dst, value);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == action.dispatch as usize
                && active.registry == Some(frame.get(args[0])?)
                && active.event == Some(frame.get(args[1])?) =>
            {
                active.dispatched = Some(action.dispatch);
                if let Some(guard) = action.guard.as_ref() {
                    let registry = frame.get(args[0])?;
                    let event = frame.get(args[1])?;
                    r.probe.thread.start(
                        registry,
                        event,
                        &mut self.capacity,
                        &mut self.fuel,
                        guard.allowance,
                    )?;
                    self.provider_frame(state, start, link.slot + guard.slot, &[registry, event])?;
                    return Ok(state.discovery.as_ref().ok_or(Bad)?.waiting.is_some());
                }
                r.waiting = Some(active.pending(action.dispatch)?);
                return Ok(true);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == action.context as usize
                && r.probe.update.done
                && frame.get(args[0])? == Value::Application =>
            {
                frame.result = Some(frame.get(args[0])?);
            }
            (1, Op::Result(dst)) if r.probe.update.done && active.context.is_none() => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            (1, Op::Startup(StartupOp::Cast { object, interface }))
                if interface == action.application
                    && frame.get(object)? == Value::Application
                    && active.context.is_none() =>
            {
                active.context = Some(frame.get(object)?);
            }
            (1, Op::Startup(StartupOp::Allocate { dst, kind }))
                if kind == action.listener_type
                    && active.context == Some(Value::Application)
                    && active.listener.is_none() =>
            {
                active.listener = Some(Listener {
                    ty: kind,
                    owner: active.owner.ok_or(Bad)?,
                    constructor: None,
                    phase: Phase::New,
                    outer: None,
                });
                frame.put(dst, CHILD_LISTENER);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == action.listener as usize && frame.get(args[0])? == CHILD_LISTENER => {
                let listener = active.listener.as_mut().ok_or(Bad)?;
                if listener.ty != action.listener_type
                    || frame.get(args[1])? != listener.owner
                    || listener.constructor.is_some()
                {
                    return Err(Bad);
                }
                if let Some(reg) = &action.registration {
                    let owner = listener.owner;
                    self.provider_frame(
                        state,
                        start,
                        link.slot + reg.slot,
                        &[CHILD_LISTENER, owner],
                    )?;
                    return Ok(false);
                }
                listener.constructor = Some(action.listener);
                r.waiting = listener.constructor;
                return Ok(true);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if action
                .registration
                .as_ref()
                .is_some_and(|reg| id == reg.register as usize) =>
            {
                let reg = action.registration.as_ref().ok_or(Bad)?;
                let listener = active.listener.as_mut().ok_or(Bad)?;
                let app = frame.get(args[0])?;
                let object = frame.get(args[1])?;
                if listener.outer != Some((reg.field, listener.owner))
                    || listener.phase != Phase::Returned
                    || active.context != Some(app)
                {
                    return Err(Bad);
                }
                r.probe.hooks.register_second(
                    r.uid,
                    action.listener_type,
                    reg.events,
                    app,
                    object,
                )?;
                listener.advance(object, Phase::Returned, Phase::Registered)?;
            }
            (1, Op::Return(None))
                if !active.attached
                    && active
                        .listener
                        .as_ref()
                        .is_some_and(|l| l.phase == Phase::Registered) =>
            {
                let reg = action.registration.as_ref().ok_or(Bad)?;
                r.probe
                    .hooks
                    .verify_second(r.uid, action.listener_type, reg.events)?;
                active.attached = true;
                return Ok(true);
            }
            (0, Op::Return(None)) if active.attached && !active.finished => {
                active.finished = true;
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(super) fn report_activation(
        &self,
        link: &Discovery,
        current: usize,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        let init = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .ok_or(Bad)?;
        let entry = init.eager.iter().find(|b| b.index == current).ok_or(Bad)?;
        let action = entry.activation.as_ref().ok_or(Bad)?;
        let event = action.event.as_ref().ok_or(Bad)?;
        let id = *event.ids.first().ok_or(Bad)?;
        let active = &self.probe.activation;
        active.pending(action.dispatch)?;
        let (value, label, ordinal) =
            self.probe
                .primary
                .constant(id, action.event_field, event.owner)?;
        if active.event != Some(value) {
            return Err(Bad);
        }
        let name = &event
            .labels
            .get(ordinal)
            .filter(|(n, _)| *n == label)
            .ok_or(Bad)?
            .1;
        let calls = self.calls.get(action.slot..action.slot + 2).ok_or(Bad)?;
        let steps = self.steps.get(action.slot..action.slot + 2).ok_or(Bad)?;
        let inits = self.calls.get(event.slot..event.slot + 2).ok_or(Bad)?;
        let costs = self.steps.get(event.slot..event.slot + 2).ok_or(Bad)?;
        if calls.contains(&0) || inits.contains(&0) {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider owner_init={}/{} calls={} steps={} attach={} calls={} steps={} handler={} registry={}",
            link.file,action.entry,calls[0],steps[0],action.attach,calls[1],steps[1],action.handler_field,action.registry_field).map_err(|_|Bad)?;
        writeln!(out,"APK prologue provider enum_ref={}/{} class=1/{} field={} clinit={} calls={} steps={} constructor={} calls={} steps={} count={} name={} ordinal={}",
            link.file,action.event_reference,event.owner,action.event_field,id,inits[0],costs[0],event.ids[1],inits[1],costs[1],event.labels.len(),name.escape_default(),ordinal).map_err(|_|Bad)?;
        if action.guard.is_some() {
            return self.report_thread(link, current, out);
        }
        writeln!(
            out,
            "APK prologue provider waiting={}/{} {}->{}({})V",
            link.file,
            action.dispatch,
            action.target.escape_default(),
            action.name.escape_default(),
            action.event_class.escape_default()
        )
        .map_err(|_| Bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_handler_cannot_be_forged_or_published_twice() {
        let mut active = Active::default();
        assert!(active.allocate().is_err());
        active.attaching = true;
        let handler = active.allocate().unwrap();
        assert!(active.construct(Value::NewHandler(2)).is_err());
        assert!(active.construct(Value::Handler(1)).is_err());
        assert_eq!(active.construct(handler), Ok(Value::Handler(1)));
        assert!(active.construct(handler).is_err());
        assert!(active.allocate().is_err());
        assert!(active.pending(1).is_err());
    }
}
