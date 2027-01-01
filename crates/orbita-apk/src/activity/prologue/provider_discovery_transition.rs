//! Update the concrete registry from its selected enum value. A transition
//! cannot complete while its private observer synchronizer is still active.
use super::*;

#[derive(Default)]
pub(super) struct Update {
    pub registry: Option<Value>,
    pub prior: Option<Value>,
    pub assigned: Option<Value>,
    pub busy: bool,
    pub waiting: Option<u16>,
    pub done: bool,
}

impl Update {
    pub(super) fn enter(
        &mut self,
        receiver: Value,
        capacity: &mut usize,
        fuel: &mut usize,
        allowance: usize,
    ) -> Result<()> {
        if self.registry.is_some()
            || *capacity > STEPS
            || *fuel > *capacity
            || !(1..=128).contains(&allowance)
        {
            return Err(Error::Budget);
        }
        let added = allowance.min(STEPS - *capacity);
        *capacity += added;
        *fuel += added;
        self.registry = Some(receiver);
        Ok(())
    }
}

impl Event<'_> {
    pub(super) fn transition_service(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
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
        let g = init
            .eager
            .iter()
            .find(|b| b.index == current)
            .and_then(|b| b.activation.as_ref())
            .and_then(|a| a.guard.as_ref())
            .ok_or(Bad)?;
        let t = g.transition.as_ref().ok_or(Bad)?;
        let info = g
            .selection
            .as_ref()
            .and_then(|s| s.values.get(1))
            .ok_or(Bad)?;
        let update = &mut r.probe.update;
        let registry = update.registry.ok_or(Bad)?;
        let heap = &mut r.probe.heap;
        match op {
            Op::Startup(StartupOp::ReadMember {
                dst,
                receiver,
                field,
            }) if frame.get(receiver)? == registry => {
                let value = heap.value(registry, field)?;
                if field == t.state && update.prior.is_none() {
                    let initial = heap.constant(info.init, t.initial, info.ty)?.0;
                    if value != initial {
                        return Err(Error::Framework);
                    }
                    update.prior = Some(value);
                } else if field == t.state && r.probe.sync.finished && !update.busy {
                    if update.assigned != Some(value) {
                        return Err(Bad);
                    }
                } else if !(field == t.handling || field == t.counter)
                    || update.assigned.is_none()
                    || !matches!(value, Value::Int(_))
                {
                    return Err(Bad);
                }
                frame.put(dst, value);
            }
            Op::Startup(StartupOp::ReadStatic {
                dst,
                field,
                opcode: 0x62,
            }) if field == t.initial || field == t.destroyed => {
                let object = heap.constant(info.init, field, info.ty)?.0;
                frame.put(dst, object);
            }
            Op::Field {
                store: true,
                register,
                actor,
                field,
            } if frame.get(actor)? == registry => {
                let value = frame.get(register)?;
                if field == t.state && update.assigned.is_none() {
                    let prior = update.prior.ok_or(Bad)?;
                    if value == prior
                        || value == heap.constant(info.init, t.destroyed, info.ty)?.0
                        || value != r.probe.selection.selected()?
                    {
                        return Err(Bad);
                    }
                    heap.replace(registry, field, prior, value)?;
                    update.assigned = Some(value);
                } else if field == t.handling
                    && update.assigned.is_some()
                    && value == Value::Int(1)
                    && !update.busy
                {
                    if heap.value(registry, t.counter)? != Value::Int(0)
                        || heap.boolean(registry, t.pending)?
                    {
                        return Err(Bad);
                    }
                    heap.replace(registry, field, Value::Int(0), value)?;
                    update.busy = true;
                } else if field == t.handling
                    && update.busy
                    && r.probe.sync.finished
                    && value == Value::Int(0)
                {
                    heap.replace(registry, field, Value::Int(1), value)?;
                    update.busy = false;
                } else {
                    return Err(Error::Framework);
                }
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 1,
                args,
            } if id == t.sync as usize
                && frame.get(args[0])? == registry
                && update.busy
                && update.waiting.is_none() =>
            {
                heap.member(registry, t.observer_map, t.map)?;
                if let Some(site) = t.observers.as_ref() {
                    self.provider_frame(state, start, link.slot + site.slot, &[registry])?;
                    if !state.discovery.as_ref().ok_or(Bad)?.probe.sync.finished {
                        return Err(Bad);
                    }
                    return Ok(false);
                }
                update.waiting = Some(t.sync);
                r.waiting = Some(t.sync);
                return Ok(true);
            }
            Op::Return(None)
                if r.probe.sync.finished && !update.busy && !update.done && frame.ip == 37 =>
            {
                if heap.value(registry, t.state)? != r.probe.selection.selected()?
                    || heap.boolean(registry, t.handling)?
                {
                    return Err(Bad);
                }
                update.done = true;
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(super) fn report_transition(
        &self,
        link: &Discovery,
        current: usize,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        let action = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .and_then(|init| init.eager.iter().find(|b| b.index == current))
            .and_then(|b| b.activation.as_ref())
            .ok_or(Bad)?;
        let guard = action.guard.as_ref().ok_or(Bad)?;
        let t = guard.transition.as_ref().ok_or(Bad)?;
        if t.observers.is_some() {
            return self.report_sync(link, current, out);
        }
        let update = &self.probe.update;
        let registry = update.registry.ok_or(Bad)?;
        let heap = &self.probe.heap;
        let state = heap.value(registry, t.state)?;
        if !update.busy
            || !heap.boolean(registry, t.handling)?
            || heap.boolean(registry, t.pending)?
            || update.assigned != Some(state)
            || state != self.probe.selection.selected()?
            || update.waiting != Some(t.sync)
        {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider move={}/{} calls={} steps={} state_field={} handling={} counter={} sync_pending={}",
            link.file,guard.update,self.calls[t.slot],self.steps[t.slot],t.state,t.handling,t.counter,t.sync).map_err(|_|Bad)?;
        writeln!(
            out,
            "APK prologue provider waiting={}/{} {}->{}()V",
            link.file,
            t.sync,
            action.target.escape_default(),
            t.sync_name.escape_default()
        )
        .map_err(|_| Bad)
    }
}
