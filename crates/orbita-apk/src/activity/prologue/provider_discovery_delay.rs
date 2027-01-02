//! Re-enter AppInitializer through the signed getter. Resolve one prior
//! dependency under its own monitor, without recreating its lifecycle.
use super::*;
use bundle::token;
#[path = "provider_discovery_observer.rs"]
mod observer;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Phase {
    #[default]
    Idle,
    Requested,
    Borrowing,
    Accepted,
    Selected,
    Component,
    Lookup,
    Held,
    Found,
    Released,
    Read,
    Returned,
    Cast,
    Getter,
    Fetched,
    Loaded,
    Allocated,
    Constructing,
    Outer,
    Captured,
    Base,
    Ready,
    Registering,
    Registered,
    Delayed,
    Waiting,
}

#[derive(Default)]
pub(super) struct Delay {
    phase: Phase,
    value: Option<Value>,
    child: Option<usize>,
    observer: observer::Observer,
}

impl Delay {
    pub(super) fn delayed(&self) -> bool {
        self.phase == Phase::Delayed
    }
    pub(super) fn awaiting_box(&mut self) -> Result<()> {
        self.advance(Phase::Delayed, Phase::Waiting)
    }
    pub(super) fn start(
        &mut self,
        child: usize,
        allowance: usize,
        capacity: &mut usize,
        fuel: &mut usize,
    ) -> Result<()> {
        if child >= 16
            || self.phase != Phase::Idle
            || !(1..=64).contains(&allowance)
            || *capacity > STEPS
            || *fuel > *capacity
        {
            return Err(Bad);
        }
        let grant = allowance.min(STEPS - *capacity);
        *capacity += grant;
        *fuel += grant;
        self.child = Some(child);
        self.phase = Phase::Requested;
        Ok(())
    }
    fn advance(&mut self, old: Phase, new: Phase) -> Result<()> {
        if self.phase != old {
            return Err(Bad);
        }
        self.phase = new;
        Ok(())
    }
    fn key(&self, key: Value) -> Result<usize> {
        let index = self.child.ok_or(Bad)?;
        (token(index)? == key).then_some(index).ok_or(Bad)
    }
    fn result(&self, phase: Phase) -> Result<Value> {
        if self.phase != phase {
            return Err(Bad);
        }
        self.value.ok_or(Bad)
    }
    fn find(
        &mut self,
        key: Value,
        map: &BTreeMap<usize, Value>,
        completed: Value,
    ) -> Result<Value> {
        let index = self.key(key)?;
        let value = *map.get(&index).ok_or(Bad)?;
        if self.value.is_some() || !matches!(value, Value::Object(_)) || completed != value {
            return Err(Bad);
        }
        self.advance(Phase::Held, Phase::Found)?;
        self.value = Some(value);
        Ok(value)
    }
}

impl Deferred {
    pub(in super::super) fn query_monitor(
        &self,
        current: usize,
        slot: usize,
        resolve: impl FnOnce() -> Option<(usize, usize)>,
    ) -> Result<bool> {
        if !matches!(self.delay.phase, Phase::Held | Phase::Found) {
            return Ok(false);
        }
        let (base, child) = resolve().ok_or(Bad)?;
        if self.index != Some(current)
            || self.delay.child != Some(child)
            || current == child
            || base.checked_add(2) != Some(slot)
        {
            return Err(Bad);
        }
        Ok(true)
    }
    pub(in super::super) fn borrowing(&self) -> bool {
        self.delay.phase == Phase::Borrowing
    }
    pub(in super::super) fn pending_delay(&self) -> Result<Value> {
        self.delay.result(Phase::Waiting)
    }
}

impl Event<'_> {
    pub(in super::super) fn delay_service(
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
        let bridges = init.bridges.as_ref().ok_or(Bad)?;
        let b = bridges
            .get(current)
            .and_then(|v| v.deferred.as_ref())
            .ok_or(Bad)?;
        let f = b.factory.as_ref().ok_or(Bad)?;
        let a = b.resume.as_ref().ok_or(Bad)?;
        let child = init
            .delegates
            .as_ref()
            .and_then(|v| v.get(current))
            .and_then(|v| v.child)
            .ok_or(Bad)?;
        let completed = r
            .probe
            .completed
            .iter()
            .find(|done| done.index == child)
            .ok_or(Bad)?;
        let value = completed.value;
        if child != a.child
            || child == current
            || !completed.receiver.inserted()
            || bridges.get(child).ok_or(Bad)?.result != a.owner
            || self.executor.thread_id() != r.probe.affinity.owner
            || r.probe.affinity.owner.is_none()
        {
            return Err(Bad);
        }
        let d = &mut r.probe.deferred;
        d.gate
            .completed(f.constructor, d.construction.finished.ok_or(Bad)?)?;
        let progress = &mut d.delay;
        if a.observer.is_some()
            && (slot >= a.slot + 3
                || slot == a.slot
                    && matches!(
                        progress.phase,
                        Phase::Cast
                            | Phase::Loaded
                            | Phase::Allocated
                            | Phase::Ready
                            | Phase::Registered
                    ))
        {
            return self.deferred_observer_service(state, start, slot, op, frame);
        }
        match (slot.checked_sub(a.slot).ok_or(Bad)?, op) {
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(a.factory)
                && a.factory == link.factory
                && frame.get(args[0])? == Value::Application
                && r.helper.connected(link)? =>
            {
                progress.advance(Phase::Requested, Phase::Borrowing)?;
                self.provider_frame(state, start, link.slot + 3, &[frame.get(args[0])?])?;
                let r = state.discovery.as_mut().ok_or(Bad)?;
                let object = r.helper.take_result()?;
                if object != HELPER || !r.helper.connected(link)? {
                    return Err(Bad);
                }
                r.probe
                    .deferred
                    .delay
                    .advance(Phase::Borrowing, Phase::Accepted)?;
                frame.result = Some(object);
            }
            (0, Op::Class(dst, class)) => {
                let key = Value::Class(class);
                progress.key(key)?;
                progress.advance(Phase::Accepted, Phase::Selected)?;
                frame.put(dst, key);
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == usize::from(a.component) && frame.get(args[0])? == HELPER => {
                progress.key(frame.get(args[1])?)?;
                progress.advance(Phase::Selected, Phase::Component)?;
                self.provider_frame(
                    state,
                    start,
                    link.slot + a.slot + 1,
                    &[frame.get(args[0])?, frame.get(args[1])?],
                )?;
                frame.result = Some(
                    state
                        .discovery
                        .as_ref()
                        .ok_or(Bad)?
                        .probe
                        .deferred
                        .delay
                        .result(Phase::Returned)?,
                );
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == usize::from(a.query) && frame.get(args[0])? == HELPER => {
                progress.key(frame.get(args[1])?)?;
                progress.advance(Phase::Component, Phase::Lookup)?;
                let outcome = self.provider_frame(
                    state,
                    start,
                    link.slot + a.slot + 2,
                    &[frame.get(args[0])?, frame.get(args[1])?],
                );
                let r = state.discovery.as_mut().ok_or(Bad)?;
                if matches!(r.probe.deferred.delay.phase, Phase::Held | Phase::Found) {
                    r.helper.monitor(LOCK, false)?;
                    return Err(outcome.err().unwrap_or(Bad));
                }
                outcome?;
                frame.result = Some(r.probe.deferred.delay.result(Phase::Read)?);
            }
            (
                2,
                Op::Startup(StartupOp::ReadStatic {
                    field,
                    dst,
                    opcode: 0x62,
                }),
            ) if field == link.lock && progress.phase == Phase::Lookup => {
                frame.put(dst, r.helper.read(field)?);
            }
            (
                2,
                Op::Monitor {
                    register,
                    enter: true,
                },
            ) if progress.phase == Phase::Lookup && r.helper.connected(link)? => {
                r.helper.monitor(frame.get(register)?, true)?;
                progress.phase = Phase::Held;
            }
            (
                2,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if field == link.collections[1].2
                && frame.get(receiver)? == HELPER
                && progress.phase == Phase::Held =>
            {
                frame.put(dst, r.helper.read(field)?);
            }
            (
                2,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == usize::from(a.get) && frame.get(args[0])? == MAP => {
                frame.result = Some(progress.find(
                    frame.get(args[1])?,
                    r.helper.resolved.as_ref().ok_or(Bad)?,
                    value,
                )?);
            }
            (
                2,
                Op::Monitor {
                    register,
                    enter: false,
                },
            ) if progress.phase == Phase::Found => {
                r.helper.monitor(frame.get(register)?, false)?;
                progress.phase = Phase::Released;
            }
            (2, Op::Return(Some(src)))
                if frame.get(src)? == progress.result(Phase::Released)? =>
            {
                progress.phase = Phase::Read;
                return Ok(true);
            }
            (1, Op::Return(Some(src))) if frame.get(src)? == progress.result(Phase::Read)? => {
                progress.phase = Phase::Returned;
                return Ok(true);
            }
            (0..=2, Op::Result(dst)) => {
                let result = frame.result.take().ok_or(Bad)?;
                frame.put(dst, result);
            }
            (0, Op::Startup(StartupOp::Cast { object, interface }))
                if interface == a.interface
                    && frame.get(object)? == progress.result(Phase::Returned)?
                    && value == frame.get(object)? =>
            {
                progress.phase = Phase::Cast;
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(a.getter)
                && frame.get(args[0])? == progress.result(Phase::Cast)? =>
            {
                progress.phase = Phase::Waiting;
                r.waiting = Some(a.getter);
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(super) fn report_delay(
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
        let i = b.instance.as_ref().ok_or(Bad)?;
        let a = b.resume.as_ref().ok_or(Bad)?;
        let value = self.probe.deferred.pending_delay()?;
        if self.waiting != Some(a.pending())
            || !self.helper.connected(link)?
            || self.helper.resolved.as_ref().and_then(|m| m.get(&a.child)) != Some(&value)
        {
            return Err(Bad);
        }
        let calls = self.calls.get(a.slot..a.slot + 3).ok_or(Bad)?;
        let steps = self.steps.get(a.slot..a.slot + 3).ok_or(Bad)?;
        if calls.contains(&0) || steps.contains(&0) {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider defer_resume={}/{} calls={} steps={} component={} calls={} steps={} query={} calls={} steps={} map_get={} dependency={} interface={}",
                 link.file,i.delay,calls[0],steps[0],a.component,calls[1],steps[1],a.query,calls[2],steps[2],a.get,a.child,a.interface).map_err(|_|Bad)?;
        if a.observer.is_some() {
            return self.report_observer(link, current, out);
        }
        writeln!(
            out,
            "APK prologue provider waiting={}/{} {}->{}{}",
            link.file,
            a.getter,
            a.owner.escape_default(),
            a.name.escape_default(),
            a.signature.escape_default()
        )
        .map_err(|_| Bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_query_holds_the_monitor_between_enter_and_exit_only() {
        let mut d = Deferred::default();
        d.index = Some(0);
        d.delay.start(1, 31, &mut 200, &mut 120).unwrap();
        let binding = || Some((81, 1));
        d.delay.phase = Phase::Lookup;
        assert_eq!(d.query_monitor(0, 83, binding), Ok(false));
        d.delay.advance(Phase::Lookup, Phase::Held).unwrap();
        assert_eq!(d.query_monitor(0, 83, binding), Ok(true));
        assert!(d.query_monitor(0, 82, binding).is_err());
        assert!(d.query_monitor(1, 83, binding).is_err());
        assert!(d.query_monitor(0, 83, || None).is_err());
        assert!(d.query_monitor(0, 83, || Some((81, 2))).is_err());
        let object = Value::Object(15);
        let map = BTreeMap::from([(1, object)]);
        assert_eq!(d.delay.find(token(1).unwrap(), &map, object), Ok(object));
        assert_eq!(d.query_monitor(0, 83, binding), Ok(true));
        d.delay.advance(Phase::Found, Phase::Released).unwrap();
        assert_eq!(d.query_monitor(0, 83, binding), Ok(false));
    }
    #[test]
    fn provider_initialization_cached_dependency_needs_monitor_class_and_same_published_owner() {
        let mut p = Delay::default();
        p.start(1, 32, &mut 200, &mut 120).unwrap();
        let object = Value::Object(15);
        let key = token(1).unwrap();
        let map = BTreeMap::from([(1, object)]);
        assert!(p.find(key, &map, object).is_err());
        p.phase = Phase::Held;
        assert!(p.find(token(0).unwrap(), &map, object).is_err());
        assert!(p.find(key, &map, Value::Object(16)).is_err());
        assert!(p.find(key, &BTreeMap::new(), object).is_err());
        assert_eq!(p.find(key, &map, object), Ok(object));
        assert!(p.find(key, &map, object).is_err());
        assert!(p.result(Phase::Read).is_err());
    }
}
