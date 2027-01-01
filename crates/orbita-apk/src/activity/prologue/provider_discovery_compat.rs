//! Execute the concrete helper constructors, the guarded writer and
//! its nested read-only getter. The manual strategy retains the initial
//! state. No callback is dispatched without an actual metadata loader.
use super::*;
use core::num::NonZeroU64;

#[derive(Default)]
pub(super) struct Progress {
    pub(super) built: Option<Value>,
    held: Option<(Value, bool)>,
    strategy: Option<Value>,
    state: Option<Value>,
    returned: Option<Value>,
    pub(super) done: Option<Value>,
}
impl Progress {
    pub(super) fn release(
        &mut self,
        h: &mut heap::Heap,
        lock: Value,
        thread: NonZeroU64,
    ) -> Result<()> {
        if let Some((view, write)) = self.held {
            h.access(lock, view, thread, write, false)?;
            self.held = None;
        }
        h.unlocked(lock)
    }
}

impl Event<'_> {
    pub(in super::super::super) fn compat_service(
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
        let f = b.factory.as_ref().ok_or(Bad)?;
        let i = b.instance.as_ref().ok_or(Bad)?;
        let x = i.internal.as_ref().ok_or(Bad)?;
        let thread = self.executor.thread_id().ok_or(Error::Framework)?;
        let d = &mut r.probe.deferred;
        let s = &mut d.construction;
        let h = &mut d.heap;
        let actor = s.actor.ok_or(Bad)?;
        let helper = s.helper.ok_or(Bad)?;
        if Some(thread) != r.probe.affinity.owner
            || !d.gate.invoking(thread, actor, f.constructor)
            || s.progress.done.is_some()
        {
            return Err(Bad);
        }
        let step = slot.checked_sub(x.slot).ok_or(Bad)?;
        if step < 2 {
            let id = if step == 0 { i.helper_ctor } else { x.parent };
            if h.current(id)? != Some(helper) || s.progress.built.is_some() {
                return Err(Bad);
            }
            match (step, op) {
                (
                    0,
                    Op::Invoke {
                        target: Call::Local(target),
                        argc: 2,
                        args,
                    },
                ) if target == usize::from(x.parent)
                    && frame.get(args[0])? == helper
                    && frame.get(args[1])? == actor =>
                {
                    h.enter(x.parent, Some(helper))?;
                    self.provider_frame(state, start, link.slot + x.slot + 1, &[helper, actor])?;
                }
                (
                    1,
                    Op::Invoke {
                        target: Call::Local(target),
                        argc: 1,
                        args,
                    },
                ) if target == usize::from(link.object_init) && frame.get(args[0])? == helper => {
                    h.platform(i.helper, "Ljava/lang/Object;", &[helper])?;
                }
                (
                    1,
                    Op::Field {
                        actor: src,
                        register,
                        field,
                        store: true,
                    },
                ) if frame.get(src)? == helper
                    && frame.get(register)? == actor
                    && field == x.owner =>
                {
                    h.put(helper, field, actor)?;
                }
                (0 | 1, Op::Return(None)) if h.value(helper, x.owner)? == actor => {
                    h.finish(id)?;
                    if step == 0 {
                        s.progress.built = Some(helper);
                    }
                    return Ok(true);
                }
                _ => return Err(Error::Framework),
            }
            return Ok(false);
        }
        let a = x.access.as_ref().ok_or(Bad)?;
        let write = slot == a.slot;
        if !write && slot != a.slot + 1
            || h.current(f.constructor)? != Some(actor)
            || s.progress.built != Some(helper)
            || h.value(actor, x.field)? != helper
            || h.value(helper, x.owner)? != actor
        {
            return Err(Bad);
        }
        let lock = s.lock.ok_or(Bad)?;
        let p = &mut s.progress;
        match op {
            Op::Startup(StartupOp::ReadMember {
                dst,
                receiver,
                field,
            }) if frame.get(receiver)? == actor => {
                let value = h.value(actor, field)?;
                if field == i.lock_field {
                    if value != lock {
                        return Err(Bad);
                    }
                } else if write && field == a.strategy && p.strategy.is_none() {
                    h.held(lock, thread, true)?;
                    p.strategy = Some(value);
                } else if !write && field == i.state && p.state.is_none() {
                    h.held(lock, thread, false)?;
                    p.state = Some(value);
                } else {
                    return Err(Error::Framework);
                }
                frame.put(dst, value);
            }
            Op::Invoke {
                target: Call::Local(target),
                argc: 1,
                args,
            } => {
                let id = u16::try_from(target).map_err(|_| Bad)?;
                let receiver = frame.get(args[0])?;
                if id == if write { a.write } else { a.read } {
                    if receiver != lock || frame.result.is_some() {
                        return Err(Bad);
                    }
                    frame.result = Some(h.lock_view(lock, write)?);
                } else if id == a.acquire && p.held.is_none() {
                    h.access(lock, receiver, thread, write, true)?;
                    p.held = Some((receiver, write));
                } else if id == a.release && p.held == Some((receiver, write)) {
                    p.release(h, lock, thread)?;
                } else if write
                    && id == a.reader
                    && receiver == actor
                    && p.strategy == Some(Value::Int(1))
                {
                    h.unlocked(lock)?;
                    self.provider_frame(state, start, link.slot + a.slot + 1, &[actor])?;
                    let p = &state
                        .discovery
                        .as_ref()
                        .ok_or(Bad)?
                        .probe
                        .deferred
                        .construction
                        .progress;
                    frame.result = Some(p.returned.ok_or(Bad)?);
                } else {
                    return Err(Error::Framework);
                }
            }
            Op::Result(dst) => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            Op::Return(Some(src))
                if !write && p.state == Some(frame.get(src)?) && p.held.is_none() =>
            {
                h.unlocked(lock)?;
                p.returned = p.state;
                return Ok(true);
            }
            Op::Return(None)
                if write
                    && p.held.is_none()
                    && p.strategy == Some(Value::Int(1))
                    && p.returned == Some(h.value(actor, i.state)?) =>
            {
                h.unlocked(lock)?;
                p.done = Some(actor);
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(in super::super) fn report_helper(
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
        let g = b.setup.as_ref().ok_or(Bad)?;
        let f = b.factory.as_ref().ok_or(Bad)?;
        let i = b.instance.as_ref().ok_or(Bad)?;
        let x = i.internal.as_ref().ok_or(Bad)?;
        let d = &self.probe.deferred;
        let s = &d.construction;
        let p = &s.progress;
        let actor = s.actor.ok_or(Bad)?;
        let helper = p.built.ok_or(Bad)?;
        if Some(helper) != s.helper
            || d.heap.value(actor, x.field)? != helper
            || d.heap.value(helper, x.owner)? != actor
            || p.held.is_some()
        {
            return Err(Bad);
        }
        let calls = self.calls.get(x.slot..x.slot + 2).ok_or(Bad)?;
        let steps = self.steps.get(x.slot..x.slot + 2).ok_or(Bad)?;
        if calls.contains(&0) || steps.contains(&0) {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider compat={}/{} ctor={} calls={} steps={} parent={} calls={} steps={} backref={} helper={}",
                 link.file,i.helper,i.helper_ctor,calls[0],steps[0],x.parent,calls[1],steps[1],x.owner,x.field).map_err(|_|Bad)?;
        if let Some(a) = &x.access {
            let calls = self.calls.get(a.slot..a.slot + 2).ok_or(Bad)?;
            let steps = self.steps.get(a.slot..a.slot + 2).ok_or(Bad)?;
            let (Some(Value::Int(strategy)), Some(Value::Int(state))) = (p.strategy, p.returned)
            else {
                return Err(Bad);
            };
            if p.done != Some(actor)
                || p.state != p.returned
                || p.returned != Some(d.heap.value(actor, i.state)?)
                || calls.contains(&0)
                || steps.contains(&0)
            {
                return Err(Bad);
            }
            d.gate.completed(f.constructor, actor)?;
            writeln!(out,"APK prologue provider metadata={}/{} calls={} steps={} strategy={} getter={} calls={} steps={} state={} released={}",
                link.file,x.load,calls[0],steps[0],strategy,a.reader,calls[1],steps[1],state,d.heap.unlocked(s.lock.ok_or(Bad)?).is_ok()).map_err(|_|Bad)?;
            if b.resume.is_some() {
                return self.report_delay(link, current, out);
            }
            writeln!(
                out,
                "APK prologue provider waiting={}/{} {}->{}(Landroid/content/Context;)V",
                link.file,
                i.delay,
                b.delay_owner.escape_default(),
                b.delay_name.escape_default()
            )
            .map_err(|_| Bad)
        } else {
            writeln!(
                out,
                "APK prologue provider waiting={}/{} {}->{}()V",
                link.file,
                x.load,
                g.owner.escape_default(),
                x.load_name.escape_default()
            )
            .map_err(|_| Bad)
        }
    }
}
