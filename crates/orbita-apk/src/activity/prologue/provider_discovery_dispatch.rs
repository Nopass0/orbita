//! The wrapper invokes the event's original state selector and registry
//! minimum again, then resolves its observer through the stored adapter.
use super::*;
#[path = "provider_discovery_callback.rs"]
mod callback;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Step {
    #[default]
    Idle,
    Ready,
    Reading,
    Target,
    Current,
    Minimum,
    Comparison,
    Smaller,
    Written,
    Callback,
    Pending,
    Notified,
    Committed,
    Returned,
}

#[derive(Default)]
pub(super) struct Dispatch {
    step: Step,
    selected: Option<Value>,
    difference: Option<i32>,
    result: Option<Value>,
    callback: Option<Value>,
    listener: callback::Listener,
}
impl Dispatch {
    pub(super) fn final_state(&self, initial: Value) -> Result<Value> {
        if self.step == Step::Returned {
            if !self.listener.complete() || self.result != Some(initial) {
                return Err(Bad);
            }
            self.selected.ok_or(Bad)
        } else {
            Ok(initial)
        }
    }
    pub(super) fn returned(&self) -> bool {
        self.step == Step::Returned
    }
    fn advance(&mut self, from: Step, to: Step) -> Result<()> {
        if self.step != from {
            return Err(Bad);
        }
        self.step = to;
        Ok(())
    }
    pub(super) fn start(
        &mut self,
        allowance: usize,
        capacity: &mut usize,
        fuel: &mut usize,
    ) -> Result<()> {
        if !(1..=128).contains(&allowance) || *capacity > STEPS || *fuel > *capacity {
            return Err(Bad);
        }
        self.advance(Step::Idle, Step::Ready)?;
        let grant = allowance.min(STEPS - *capacity);
        *capacity += grant;
        *fuel += grant;
        Ok(())
    }
}

impl Event<'_> {
    pub(super) fn resume_dispatch_service(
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
        let resume = init
            .bridges
            .as_ref()
            .and_then(|v| v.get(current))
            .and_then(|v| v.deferred.as_ref())
            .and_then(|b| b.resume.as_ref())
            .ok_or(Bad)?;
        let o = resume.observer.as_ref().ok_or(Bad)?;
        let site = o.registration.as_ref().ok_or(Bad)?;
        let w = site.wrap.as_ref().ok_or(Bad)?;
        let b = site.target.as_ref().ok_or(Bad)?;
        let x = site.dispatch.as_ref().ok_or(Bad)?;
        if x.callback.as_ref().is_some_and(|c| c.owns(slot)) {
            return self.resume_callback_service(state, start, slot, op, frame);
        }
        let guard = init
            .eager
            .iter()
            .find(|v| v.index == resume.child)
            .and_then(|v| v.activation.as_ref())
            .and_then(|v| v.guard.as_ref())
            .ok_or(Bad)?;
        let selector = guard.selection.as_ref().ok_or(Bad)?;
        let d = &mut r.probe.deferred.delay;
        let heap = &mut r.probe.heap;
        let reg = &mut d.observer.registration;
        if reg.stage != Stage::Dispatching
            || d.phase != Phase::Registering
            || r.probe.guard_owner.is_some()
            || r.waiting.is_some()
        {
            return Err(Bad);
        }
        let wrapper = reg.wrapper.ok_or(Bad)?.0;
        let initial = reg.initial.ok_or(Bad)?;
        let event = reg.push.event()?;
        let p = &mut reg.dispatch;
        if slot == b.slot + 3 {
            match op {
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                } if id == usize::from(b.compare)
                    && p.selected == Some(frame.get(args[0])?)
                    && frame.get(args[1])? == initial =>
                {
                    p.advance(Step::Minimum, Step::Comparison)?;
                    let difference = r
                        .probe
                        .selection
                        .compare_states(frame.get(args[0])?, initial)?;
                    p.difference = Some(difference);
                    frame.result = Some(Value::Int(difference));
                }
                Op::Result(dst) if p.step == Step::Comparison => {
                    let value = frame.result.take().ok_or(Bad)?;
                    frame.put(dst, value);
                }
                Op::Return(Some(src))
                    if frame.get(src)? == initial && p.difference.is_some_and(|n| n >= 0) =>
                {
                    p.advance(Step::Comparison, Step::Smaller)?;
                    p.result = Some(frame.get(src)?);
                    return Ok(true);
                }
                _ => return Err(Error::Framework),
            }
            return Ok(false);
        }
        if slot != x.slot {
            return Err(Bad);
        }
        match op {
            Op::Invoke {
                target: Call::Local(id),
                argc: 1,
                args,
            } if id == usize::from(guard.getter) && frame.get(args[0])? == event => {
                p.advance(Step::Ready, Step::Reading)?;
                r.probe.selection.begin_dispatch(event)?;
                r.probe.guard_owner = Some(resume.child);
                let outcome =
                    self.provider_frame(state, start, link.slot + selector.slot, &[event]);
                let probe = &mut state.discovery.as_mut().ok_or(Bad)?.probe;
                if probe.guard_owner.take() != Some(resume.child) {
                    return Err(Bad);
                }
                outcome?;
                let value = probe.selection.finish_dispatch(event)?;
                let p = &mut probe.deferred.delay.observer.registration.dispatch;
                p.advance(Step::Reading, Step::Target)?;
                p.selected = Some(value);
                frame.result = Some(value);
            }
            Op::Result(dst) if matches!(p.step, Step::Target | Step::Smaller) => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            Op::Startup(StartupOp::ReadMember {
                dst,
                receiver,
                field,
            }) if frame.get(receiver)? == wrapper && field == w.fields[1] => {
                p.advance(Step::Target, Step::Current)?;
                frame.put(dst, heap.value(wrapper, field)?);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 2,
                args,
            } if id == usize::from(b.lower)
                && frame.get(args[0])? == initial
                && p.selected == Some(frame.get(args[1])?) =>
            {
                p.advance(Step::Current, Step::Minimum)?;
                self.provider_frame(
                    state,
                    start,
                    link.slot + b.slot + 3,
                    &[initial, frame.get(args[1])?],
                )?;
                let p = &state
                    .discovery
                    .as_ref()
                    .ok_or(Bad)?
                    .probe
                    .deferred
                    .delay
                    .observer
                    .registration
                    .dispatch;
                if p.step != Step::Smaller {
                    return Err(Bad);
                }
                frame.result = Some(p.result.ok_or(Bad)?);
            }
            Op::Field {
                store: true,
                actor,
                register,
                field,
            } if frame.get(actor)? == wrapper
                && field == w.fields[1]
                && p.result == Some(frame.get(register)?) =>
            {
                p.advance(Step::Smaller, Step::Written)?;
                heap.replace(wrapper, field, initial, frame.get(register)?)?;
            }
            Op::Startup(StartupOp::ReadMember {
                dst,
                receiver,
                field,
            }) if frame.get(receiver)? == wrapper && field == w.fields[0] => {
                p.advance(Step::Written, Step::Callback)?;
                let actor = heap.member(wrapper, field, w.adapter)?;
                if actor != reg.wrap.adapter()? {
                    return Err(Bad);
                }
                p.callback = Some(actor);
                frame.put(dst, actor);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 3,
                args,
            } if id == usize::from(x.notify)
                && p.callback == Some(frame.get(args[0])?)
                && d.value == Some(frame.get(args[1])?)
                && frame.get(args[2])? == event =>
            {
                p.advance(Step::Callback, Step::Pending)?;
                if let Some(c) = x.callback.as_ref() {
                    p.listener
                        .start(c.allowance, &mut self.capacity, &mut self.fuel)?;
                    self.provider_frame(
                        state,
                        start,
                        link.slot + c.slot,
                        &[
                            frame.get(args[0])?,
                            frame.get(args[1])?,
                            frame.get(args[2])?,
                        ],
                    )?;
                    let r = state.discovery.as_mut().ok_or(Bad)?;
                    if c.forward.is_some() {
                        let p = &mut r.probe.deferred.delay.observer.registration.dispatch;
                        if r.waiting.is_some() || !p.listener.complete() {
                            return Err(Bad);
                        }
                        p.advance(Step::Pending, Step::Notified)?;
                        return Ok(false);
                    }
                    if r.waiting != Some(site.pending()) {
                        return Err(Bad);
                    }
                } else {
                    d.phase = Phase::Waiting;
                    r.waiting = Some(x.target);
                }
                return Ok(true);
            }
            Op::Field {
                store: true,
                actor,
                register,
                field,
            } if frame.get(actor)? == wrapper
                && field == w.fields[1]
                && p.selected == Some(frame.get(register)?) =>
            {
                p.advance(Step::Notified, Step::Committed)?;
                heap.replace(wrapper, field, p.result.ok_or(Bad)?, frame.get(register)?)?;
            }
            Op::Return(None) if p.selected == Some(heap.value(wrapper, w.fields[1])?) => {
                p.advance(Step::Committed, Step::Returned)?;
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(super) fn report_observer_dispatch(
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
        let resume = init
            .bridges
            .as_ref()
            .and_then(|v| v.get(current))
            .and_then(|v| v.deferred.as_ref())
            .and_then(|b| b.resume.as_ref())
            .ok_or(Bad)?;
        let site = resume
            .observer
            .as_ref()
            .and_then(|o| o.registration.as_ref())
            .ok_or(Bad)?;
        let x = site.dispatch.as_ref().ok_or(Bad)?;
        let reg = &self.probe.deferred.delay.observer.registration;
        let p = &reg.dispatch;
        let selected = p.selected.ok_or(Bad)?;
        let difference = self
            .probe
            .selection
            .compare_states(selected, reg.initial.ok_or(Bad)?)?;
        let guard = init
            .eager
            .iter()
            .find(|v| v.index == resume.child)
            .and_then(|v| v.activation.as_ref())
            .and_then(|v| v.guard.as_ref())
            .ok_or(Bad)?;
        let selector = guard.selection.as_ref().ok_or(Bad)?;
        let calls = *self.calls.get(x.slot).ok_or(Bad)?;
        let steps = *self.steps.get(x.slot).ok_or(Bad)?;
        if self.waiting != Some(site.pending())
            || calls == 0
            || steps == 0
            || p.step
                != if x.callback.as_ref().is_some_and(|c| c.forward.is_some()) {
                    Step::Returned
                } else {
                    Step::Pending
                }
            || p.callback != Some(reg.wrap.adapter()?)
            || p.difference != Some(difference)
            || difference < 0
            || p.result != reg.initial
            || self.probe.guard_owner.is_some()
        {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider observer_dispatch={}/{} calls={} steps={} target_ref={}/{} selector=1/{} difference={} interface={}",
            link.file,site.push.as_ref().ok_or(Bad)?.dispatch,calls,steps,link.file,guard.getter,selector.getter,difference,x.notify).map_err(|_|Bad)?;
        if x.callback.is_some() {
            return self.report_observer_callback(link, current, out);
        }
        writeln!(
            out,
            "APK prologue provider waiting={}/{} {}->{}{}",
            link.file,
            x.target,
            x.owner.escape_default(),
            x.name.escape_default(),
            x.signature.escape_default()
        )
        .map_err(|_| Bad)
    }
}
