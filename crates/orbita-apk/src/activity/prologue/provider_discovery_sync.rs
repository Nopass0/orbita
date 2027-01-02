//! Keep the owner alive through its published singleton. size() reads the
//! inherited private field from the actual map allocated by the registry.
//! Later registrations run the original nonempty predicate separately.
use super::*;

#[derive(Default)]
pub(super) struct Synchronization {
    owner: Option<Value>,
    map: Option<Value>,
    count: Option<Value>,
    returned: Option<Value>,
    verified: bool,
    stored: bool,
    pub finished: bool,
}

impl Synchronization {
    fn result(&mut self) -> Result<Value> {
        self.returned.take().ok_or(Bad)
    }
    fn check(&mut self, result: Value) -> Result<()> {
        if self.count != Some(Value::Int(0))
            || result != Value::Int(1)
            || self.verified
            || self.returned.is_some()
        {
            return Err(Bad);
        }
        self.returned = Some(result);
        self.verified = true;
        Ok(())
    }
}

impl Event<'_> {
    pub(super) fn sync_service(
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
        if r.probe.guard_owner.is_some() {
            return self.resume_registered_sync(state, start, slot, op, frame);
        }
        let current = r.probe.current(r.bundle.selected.ok_or(Bad)?);
        let entry = init.eager.iter().find(|b| b.index == current).ok_or(Bad)?;
        let owner = entry.objects.as_ref().ok_or(Bad)?;
        let t = entry
            .activation
            .as_ref()
            .and_then(|a| a.guard.as_ref())
            .and_then(|g| g.transition.as_ref())
            .ok_or(Bad)?;
        let b = t.observers.as_ref().ok_or(Bad)?;
        let registry = r.probe.update.registry.ok_or(Bad)?;
        let step = slot.checked_sub(b.slot).ok_or(Bad)?;
        let sync = &mut r.probe.sync;
        let heap = &mut r.probe.heap;
        if !r.probe.update.busy || sync.finished || !heap.boolean(registry, t.handling)? {
            return Err(Bad);
        }
        match (step, op) {
            (
                0,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if frame.get(receiver)? == registry && field == b.weak => {
                frame.put(dst, heap.value(registry, field)?);
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == b.get as usize && frame.get(args[0])? == heap.value(registry, b.weak)? => {
                let referent = heap.weak(frame.get(args[0])?)?;
                let published = heap.read(*owner.ids.first().ok_or(Bad)?, owner.singleton)?;
                if referent != published || sync.owner.replace(referent).is_some() {
                    return Err(Bad);
                }
                heap.initialized_instance(referent, owner.owner)?;
                frame.result = Some(referent);
            }
            (0, Op::Startup(StartupOp::Cast { object, interface }))
                if interface == b.interface && Some(frame.get(object)?) == sync.owner => {}
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == b.check as usize
                && frame.get(args[0])? == registry
                && sync.owner.is_some() =>
            {
                self.provider_frame(state, start, link.slot + b.slot + 1, &[registry])?;
                frame.result = Some(state.discovery.as_mut().ok_or(Bad)?.probe.sync.result()?);
            }
            (
                1,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if frame.get(receiver)? == registry
                && field == t.observer_map
                && sync.map.is_none() =>
            {
                let map = heap.member(registry, field, t.map)?;
                sync.map = Some(map);
                frame.put(dst, map);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == b.size as usize && Some(frame.get(args[0])?) == sync.map => {
                self.provider_frame(state, start, link.slot + b.slot + 2, &[frame.get(args[0])?])?;
                frame.result = Some(state.discovery.as_mut().ok_or(Bad)?.probe.sync.result()?);
            }
            (
                2,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if Some(frame.get(receiver)?) == sync.map && field == b.field => {
                let value = heap.value(frame.get(receiver)?, field)?;
                if !matches!(value, Value::Int(0..)) || sync.count.replace(value).is_some() {
                    return Err(Bad);
                }
                frame.put(dst, value);
            }
            (2, Op::Return(Some(src)))
                if Some(frame.get(src)?) == sync.count && sync.returned.is_none() =>
            {
                sync.returned = Some(frame.get(src)?);
                return Ok(true);
            }
            (0 | 1, Op::Result(dst)) => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            (1, Op::Return(Some(src))) if frame.ip == 6 => {
                sync.check(frame.get(src)?)?;
                return Ok(true);
            }
            (
                0,
                Op::Field {
                    store: true,
                    register,
                    actor,
                    field,
                },
            ) if field == t.pending
                && frame.get(actor)? == registry
                && sync.verified
                && !sync.stored
                && frame.get(register)? == Value::Int(0) =>
            {
                heap.replace(registry, field, Value::Int(0), frame.get(register)?)?;
                sync.stored = true;
            }
            (0, Op::Return(None)) if sync.stored && sync.returned.is_none() => {
                sync.finished = true;
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(super) fn report_sync(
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
        let g = action.guard.as_ref().ok_or(Bad)?;
        let t = g.transition.as_ref().ok_or(Bad)?;
        let b = t.observers.as_ref().ok_or(Bad)?;
        let sync = &self.probe.sync;
        let update = &self.probe.update;
        let heap = &self.probe.heap;
        let registry = update.registry.ok_or(Bad)?;
        let map = heap.member(registry, t.observer_map, t.map)?;
        let Value::Int(n) = sync.count.ok_or(Bad)? else {
            return Err(Bad);
        };
        let expected = n
            .checked_add(self.probe.deferred.inserted_since_sync(map)?)
            .ok_or(Bad)?;
        if !sync.finished
            || !update.done
            || heap.value(map, b.field)? != Value::Int(expected)
            || update.busy
            || update.waiting.is_some()
            || heap.boolean(registry, t.handling)?
            || heap.boolean(registry, t.pending)?
            || heap.value(registry, t.state)? != self.probe.selection.selected()?
            || self.probe.activation.listener_waiting()
                != Some(if action.registration.is_some() {
                    action.getter
                } else {
                    action.listener
                })
        {
            return Err(Bad);
        }
        let calls = self.calls.get(b.slot..b.slot + 3).ok_or(Bad)?;
        let steps = self.steps.get(b.slot..b.slot + 3).ok_or(Bad)?;
        if calls.contains(&0) || steps.contains(&0) {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider move={}/{} calls={} steps={} state_field={} handling={} counter={} returned=true",
            link.file,g.update,self.calls[t.slot],self.steps[t.slot],t.state,t.handling,t.counter).map_err(|_|Bad)?;
        writeln!(out,"APK prologue provider sync={}/{} calls={} steps={} weak={} check={} calls={} steps={} size={} inherited={} calls={} steps={} initial_observers={}",
            link.file,t.sync,calls[0],steps[0],b.weak,b.check,calls[1],steps[1],b.size,b.declaration,calls[2],steps[2],n).map_err(|_|Bad)?;
        if action.registration.is_some() {
            return self.report_registration(link, current, out);
        }
        writeln!(
            out,
            "APK prologue provider waiting={}/{} {}-><init>{}",
            link.file,
            action.listener,
            action.listener_name.escape_default(),
            action.listener_signature.escape_default()
        )
        .map_err(|_| Bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_observers_must_report_zero_before_the_signed_fast_return() {
        for count in [
            None,
            Some(Value::Int(1)),
            Some(Value::Int(-1)),
            Some(Value::Object(1)),
        ] {
            let mut state = Synchronization {
                count,
                ..Default::default()
            };
            assert!(state.check(Value::Int(1)).is_err());
            assert!(state.result().is_err());
        }
        let mut state = Synchronization {
            count: Some(Value::Int(0)),
            ..Default::default()
        };
        assert!(state.check(Value::Int(0)).is_err());
        state.check(Value::Int(1)).unwrap();
        assert_eq!(state.result(), Ok(Value::Int(1)));
        assert!(state.result().is_err());
        assert!(state.check(Value::Int(1)).is_err());
    }
}
