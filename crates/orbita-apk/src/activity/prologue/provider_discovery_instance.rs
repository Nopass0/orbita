//! A constructor may reach another class initializer before publishing its
//! receiver. Keep the partial graph event-local and the handler on the
//! same main queue as the lifecycle owner.
use super::*;
#[path = "provider_discovery_arrays.rs"]
mod arrays;
#[path = "provider_discovery_compat.rs"]
mod helper;

#[derive(Default)]
pub(super) struct Construction {
    pub(super) actor: Option<Value>,
    lock: Option<Value>,
    pair: Option<(u16, Value)>,
    copied: usize,
    handler: Option<Value>,
    set: Option<Value>,
    initialized: Option<Value>,
    level: Option<i32>,
    helper: Option<Value>,
    progress: helper::Progress,
    pub(super) finished: Option<Value>,
}

impl Construction {
    fn source(
        &mut self,
        h: &heap::Heap,
        config: Value,
        field: u16,
        pairs: &[(u16, u16)],
    ) -> Result<Value> {
        let &(expected, to) = pairs.get(self.copied).ok_or(Bad)?;
        if self.pair.is_some() || field != expected {
            return Err(Bad);
        }
        let value = if self.copied < 4 {
            h.default_zero(config, field)?
        } else {
            h.value(config, field)?
        };
        self.pair = Some((to, value));
        Ok(value)
    }
    fn store(&mut self, h: &mut heap::Heap, object: Value, field: u16, value: Value) -> Result<()> {
        if self.actor != Some(object) || self.pair != Some((field, value)) {
            return Err(Bad);
        }
        h.put(object, field, value)?;
        self.pair = None;
        self.copied += 1;
        Ok(())
    }
    fn verified(
        &self,
        h: &heap::Heap,
        config: Value,
        pairs: &[(u16, u16)],
        fields: [u16; 3],
    ) -> Result<(i32, u32)> {
        let [lock, state, handler] = fields;
        let actor = self.actor.ok_or(Bad)?;
        if self.copied != pairs.len()
            || self.pair.is_some()
            || h.value(actor, lock)? != self.lock.ok_or(Bad)?
            || h.value(actor, handler)? != self.handler.ok_or(Bad)?
        {
            return Err(Bad);
        }
        h.unlocked(h.value(actor, lock)?)?;
        for (i, &(from, to)) in pairs.iter().enumerate() {
            let value = if i < 4 {
                h.default_zero(config, from)?
            } else {
                h.value(config, from)?
            };
            if h.value(actor, to)? != value {
                return Err(Bad);
            }
        }
        match (h.value(actor, state)?, h.value(actor, handler)?) {
            (Value::Int(n @ 3), Value::Handler(id)) => Ok((n, id)),
            _ => Err(Bad),
        }
    }
}

impl Event<'_> {
    pub(in super::super) fn instance_service(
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
        let b = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .and_then(|i| i.bridges.as_ref())
            .and_then(|v| v.get(current))
            .and_then(|v| v.deferred.as_ref())
            .ok_or(Bad)?;
        let g = b.setup.as_ref().ok_or(Bad)?;
        let f = b.factory.as_ref().ok_or(Bad)?;
        let i = b.instance.as_ref().ok_or(Bad)?;
        let thread = self.executor.thread_id().ok_or(Error::Framework)?;
        let d = &mut r.probe.deferred;
        d.configured(current, g.initialize, b.context)?;
        let config = d.config.ok_or(Bad)?;
        let h = &mut d.heap;
        let result = &mut d.construction;
        let object = result.actor.ok_or(Bad)?;
        if slot != i.slot
            || Some(thread) != r.probe.affinity.owner
            || h.current(f.constructor)? != Some(object)
            || !d.gate.invoking(thread, object, f.constructor)
        {
            return Err(Bad);
        }
        let queue = &mut r.probe.activation.queue;
        match op {
            Op::Invoke {
                target: Call::Local(id),
                argc: 1,
                args,
            } if id == usize::from(link.object_init) && frame.get(args[0])? == object => {
                h.platform(f.owner, "Ljava/lang/Object;", &[object])?;
            }
            Op::Startup(StartupOp::Allocate { kind, dst })
                if kind == i.lock && result.lock.is_none() =>
            {
                let lock = h.allocate(kind)?;
                result.lock = Some(lock);
                frame.put(dst, lock);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 1,
                args,
            } if id == usize::from(i.lock_init) && Some(frame.get(args[0])?) == result.lock => {
                h.platform(
                    i.lock,
                    "Ljava/util/concurrent/locks/ReentrantReadWriteLock;",
                    &[frame.get(args[0])?],
                )?;
            }
            Op::Field {
                store: true,
                actor,
                register,
                field,
            } if frame.get(actor)? == object => {
                let value = frame.get(register)?;
                if field == i.lock_field && Some(value) == result.lock {
                    h.unlocked(value)?;
                    h.put(object, field, value)?;
                } else if field == i.state && value == Value::Int(3) {
                    h.put(object, field, value)?;
                } else if field == i.handler_field && Some(value) == result.handler {
                    h.set_handler(object, field, value)?;
                } else if i.internal.as_ref().is_some_and(|x| field == x.field)
                    && Some(value) == result.progress.built
                {
                    h.put(object, field, value)?;
                } else if field == i.callbacks && Some(value) == result.initialized {
                    h.put(object, field, value)?;
                } else {
                    result.store(h, object, field, value)?;
                }
            }
            Op::Field {
                store: false,
                actor,
                register,
                field,
            } if frame.get(actor)? == config => {
                if field == i.source && result.initialized.is_some() {
                    frame.put(register, h.default_zero(config, field)?);
                } else {
                    frame.put(register, result.source(h, config, field, &i.pairs)?);
                }
            }
            Op::Startup(StartupOp::Allocate { kind, dst })
                if kind == i.handler && result.handler.is_none() =>
            {
                let handler = queue.allocate()?;
                result.handler = Some(handler);
                frame.put(dst, handler);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 0,
                ..
            } if id == usize::from(i.main) && frame.result.is_none() => {
                frame.result = Some(Value::MainLooper);
            }
            Op::Result(dst) if frame.result == Some(Value::MainLooper) => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 2,
                args,
            } if id == usize::from(i.handler_init) && frame.get(args[1])? == Value::MainLooper => {
                let receiver = frame.get(args[0])?;
                let Value::NewHandler(handle) = receiver else {
                    return Err(Bad);
                };
                if Some(receiver) != result.handler || !queue.contains(handle) {
                    return Err(Bad);
                }
                let value = Value::Handler(handle);
                result.handler = Some(value);
                frame.put(args[0], value);
            }
            Op::Startup(StartupOp::Allocate { kind, dst }) if kind == i.collection => {
                let (_, handle) = result.verified(
                    h,
                    config,
                    &i.pairs,
                    [i.lock_field, i.state, i.handler_field],
                )?;
                if !queue.contains(handle) || r.waiting.is_some() {
                    return Err(Bad);
                }
                if let Some(a) = i.arrays.as_ref() {
                    h.enter(i.clinit, None)?;
                    self.provider_frame(state, start, link.slot + a.slot, &[])?;
                    let d = &mut state.discovery.as_mut().ok_or(Bad)?.probe.deferred;
                    if !d.heap.ready(i.clinit) || d.construction.set.is_some() {
                        return Err(Bad);
                    }
                    let set = d.heap.allocate(kind)?;
                    d.construction.set = Some(set);
                    frame.put(dst, set);
                } else {
                    h.suspend(f.constructor, object)?;
                    r.waiting = Some(i.clinit);
                    return Ok(true);
                }
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 1,
                args,
            } if i.arrays.as_ref().is_some_and(|a| id == usize::from(a.init))
                && Some(frame.get(args[0])?) == result.set =>
            {
                let a = i.arrays.as_ref().ok_or(Bad)?;
                h.enter(a.init, result.set)?;
                self.provider_frame(state, start, link.slot + a.slot + 1, &[frame.get(args[0])?])?;
            }
            Op::Startup(StartupOp::ReadStatic {
                field,
                dst,
                opcode: 0x60,
            }) if field == b.sdk
                && result.level.is_none()
                && h.value(object, i.callbacks)? == result.initialized.ok_or(Bad)? =>
            {
                let sdk = self
                    .early
                    .as_mut()
                    .ok_or(Bad)?
                    .sdk_level(self.plan.early.as_ref().ok_or(Bad)?)?;
                let Value::Int(level) = sdk else {
                    return Err(Bad);
                };
                if Some(level) != d.level || level < 19 {
                    return Err(Bad);
                }
                result.level = Some(level);
                frame.put(dst, sdk);
            }
            Op::Startup(StartupOp::Allocate { kind, dst })
                if kind == i.helper && result.helper.is_none() && result.level.is_some() =>
            {
                let helper = h.allocate(kind)?;
                result.helper = Some(helper);
                frame.put(dst, helper);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 2,
                args,
            } if id == usize::from(i.helper_ctor)
                && Some(frame.get(args[0])?) == result.helper
                && frame.get(args[1])? == object =>
            {
                if let Some(x) = i.internal.as_ref() {
                    h.enter(i.helper_ctor, result.helper)?;
                    self.provider_frame(
                        state,
                        start,
                        link.slot + x.slot,
                        &[frame.get(args[0])?, object],
                    )?;
                } else {
                    h.suspend(f.constructor, object)?;
                    r.waiting = Some(i.helper_ctor);
                    return Ok(true);
                }
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 1,
                args,
            } if i
                .internal
                .as_ref()
                .is_some_and(|x| id == usize::from(x.load))
                && frame.get(args[0])? == object =>
            {
                let x = i.internal.as_ref().ok_or(Bad)?;
                if let Some(a) = &x.access {
                    let lock = result.lock.ok_or(Bad)?;
                    let outcome = self.provider_frame(state, start, link.slot + a.slot, &[object]);
                    let d = &mut state.discovery.as_mut().ok_or(Bad)?.probe.deferred;
                    if let Err(error) = outcome {
                        d.construction.progress.release(&mut d.heap, lock, thread)?;
                        return Err(error);
                    }
                    d.heap.unlocked(lock)?;
                } else {
                    h.suspend(f.constructor, object)?;
                    r.waiting = Some(x.load);
                    return Ok(true);
                }
            }
            Op::Return(None)
                if result.progress.done == Some(object) && result.finished.is_none() =>
            {
                result.verified(
                    h,
                    config,
                    &i.pairs,
                    [i.lock_field, i.state, i.handler_field],
                )?;
                h.finish(f.constructor)?;
                result.finished = Some(object);
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(in super::super) fn report_instance(
        &self,
        link: &Discovery,
        current: usize,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        let b = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .and_then(|i| i.bridges.as_ref())
            .and_then(|v| v.get(current))
            .and_then(|v| v.deferred.as_ref())
            .ok_or(Bad)?;
        let f = b.factory.as_ref().ok_or(Bad)?;
        let i = b.instance.as_ref().ok_or(Bad)?;
        let d = &self.probe.deferred;
        let result = &d.construction;
        let (state, handler) = result.verified(
            &d.heap,
            d.config.ok_or(Bad)?,
            &i.pairs,
            [i.lock_field, i.state, i.handler_field],
        )?;
        let calls = self.calls.get(i.slot).ok_or(Bad)?;
        let steps = self.steps.get(i.slot).ok_or(Bad)?;
        if !self.probe.activation.queue.contains(handler)
            || *calls == 0
            || *steps == 0
            || self.waiting != Some(b.resume.as_ref().map_or(i.pending(), |a| a.pending()))
        {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider instance={}/{} calls={} steps={} lock={} state={} value={} copied={} handler={} queue={}",
                 link.file,f.constructor,calls,steps,i.lock_field,i.state,state,result.copied,i.handler_field,handler).map_err(|_|Bad)?;
        if i.arrays.is_some() {
            return self.report_arrays(link, current, out);
        }
        writeln!(
            out,
            "APK prologue provider waiting={}/{} {}-><clinit>()V",
            link.file,
            i.clinit,
            i.owner.escape_default()
        )
        .map_err(|_| Bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_configuration_copy_rejects_aliases_and_missing_writes() {
        let mut h = heap::Heap::for_configuration();
        let config = h.allocate(2).unwrap();
        h.enter(9, Some(config)).unwrap();
        h.platform(2, "Ljava/lang/Object;", &[config]).unwrap();
        h.put(config, 8, Value::Int(17)).unwrap();
        h.finish(9).unwrap();
        let actor = h.allocate(3).unwrap();
        h.enter(10, Some(actor)).unwrap();
        h.platform(3, "Ljava/lang/Object;", &[actor]).unwrap();
        let mut r = Construction {
            actor: Some(actor),
            ..Default::default()
        };
        let pairs = [(7, 11), (8, 12)];
        assert!(r.source(&h, config, 8, &pairs).is_err());
        let result = r.source(&h, config, 7, &pairs).unwrap();
        assert_eq!(result, Value::Int(0));
        assert!(r.source(&h, config, 7, &pairs).is_err());
        assert!(r.store(&mut h, config, 11, result).is_err());
        assert!(r.store(&mut h, actor, 12, result).is_err());
        assert!(r.store(&mut h, actor, 11, Value::Int(1)).is_err());
        r.store(&mut h, actor, 11, result).unwrap();
        assert!(r.source(&h, config, 8, &pairs).is_err());
        assert!(h.suspend(10, config).is_err());
        h.suspend(10, actor).unwrap();
        assert!(h.finish(10).is_err());
        assert!(!h.ready(10));
    }
}
