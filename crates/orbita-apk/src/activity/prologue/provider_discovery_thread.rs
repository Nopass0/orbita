//! The registry's signed boolean controls the branch. A disabled guard
//! returns directly to the caller. An enabled guard must run the executor
//! class initializer before its singleton factory can be entered.
use super::*;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Phase {
    #[default]
    Idle,
    Started,
    Labeled,
    Checking,
    Enabled,
    Disabled,
    Returned,
    AwaitingFactory,
    FactoryReturned,
    FactoryLoaded,
    AwaitingPredicate,
    PredicateReturned,
    PredicateLoaded,
    AwaitingTarget,
    TargetReturned,
    TargetLoaded,
    AwaitingTransition,
    Synchronizing,
    Dispatched,
}

#[derive(Default)]
pub(super) struct Check {
    phase: Phase,
    enabled: Option<bool>,
    registry: Option<Value>,
    event: Option<Value>,
}

impl Check {
    pub(super) fn check_again(&mut self, registry: Value) -> Result<()> {
        if self.phase != Phase::Dispatched
            || self.registry != Some(registry)
            || self.event.is_none()
            || self.enabled != Some(true)
        {
            return Err(Bad);
        }
        self.phase = Phase::Checking;
        Ok(())
    }
    pub(super) fn checked_again(&mut self, registry: Value) -> Result<()> {
        if self.phase != Phase::Returned
            || self.registry != Some(registry)
            || self.enabled != Some(true)
        {
            return Err(Bad);
        }
        self.phase = Phase::Dispatched;
        Ok(())
    }
    pub(super) fn start(
        &mut self,
        registry: Value,
        event: Value,
        capacity: &mut usize,
        fuel: &mut usize,
        allowance: usize,
    ) -> Result<()> {
        if self.phase != Phase::Idle
            || registry == event
            || *capacity > STEPS
            || *fuel > *capacity
            || !(1..=256).contains(&allowance)
        {
            return Err(Error::Budget);
        }
        let extra = allowance.min(STEPS - *capacity);
        *capacity += extra;
        *fuel += extra;
        self.phase = Phase::Started;
        self.registry = Some(registry);
        self.event = Some(event);
        Ok(())
    }
    pub(super) fn pending(
        &self,
        factory: u16,
        getter: u16,
        predicate: u16,
        transition: u16,
        sync: Option<u16>,
        listener: Option<u16>,
    ) -> Result<u16> {
        match self.phase {
            Phase::AwaitingFactory => Ok(factory),
            Phase::AwaitingPredicate => Ok(predicate),
            Phase::AwaitingTarget => Ok(getter),
            Phase::AwaitingTransition => Ok(transition),
            Phase::Synchronizing => sync.ok_or(Bad),
            Phase::Dispatched => listener.ok_or(Bad),
            _ => Err(Bad),
        }
    }
}

impl Event<'_> {
    pub(super) fn thread_service(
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
        let current = r
            .probe
            .guard_owner
            .unwrap_or(r.probe.current(r.bundle.selected.ok_or(Bad)?));
        let guard = init
            .eager
            .iter()
            .find(|b| b.index == current)
            .and_then(|b| b.activation.as_ref())
            .and_then(|a| a.guard.as_ref())
            .ok_or(Bad)?;
        let step = slot.checked_sub(guard.slot).ok_or(Bad)?;
        let check = &mut r.probe.thread;
        match (step, check.phase, op) {
            (0, Phase::Started, Op::Label(dst, label)) if label == guard.label => {
                frame.put(dst, Value::String(label));
                check.phase = Phase::Labeled;
            }
            (
                0,
                Phase::Labeled,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == guard.check as usize
                && check.registry == Some(frame.get(args[0])?)
                && frame.get(args[1])? == Value::String(guard.label) =>
            {
                check.phase = Phase::Checking;
                self.provider_frame(
                    state,
                    start,
                    link.slot + guard.slot + 1,
                    &[frame.get(args[0])?, frame.get(args[1])?],
                )?;
                return Ok(state.discovery.as_ref().ok_or(Bad)?.waiting.is_some());
            }
            (
                1,
                Phase::Checking,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if field == guard.flag && check.registry == Some(frame.get(receiver)?) => {
                let enabled = r.probe.heap.boolean(frame.get(receiver)?, field)?;
                check.enabled = Some(enabled);
                check.phase = if enabled {
                    Phase::Enabled
                } else {
                    Phase::Disabled
                };
                frame.put(dst, Value::Int(i32::from(enabled)));
            }
            (1, Phase::Disabled, Op::Return(None)) => {
                check.phase = Phase::Returned;
                return Ok(true);
            }
            (
                1,
                Phase::Enabled,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 0,
                    ..
                },
            ) if id == guard.factory as usize => {
                let graph = &guard.executor;
                let clinit = *graph.ids.first().ok_or(Bad)?;
                if r.probe.guard_owner.is_some() {
                    if !r.probe.executors.ready(clinit) {
                        return Err(Bad);
                    }
                    r.probe.factory.checked()?;
                } else {
                    r.probe.executors.begin_executors(clinit)?;
                    self.provider_frame(state, start, link.slot + graph.slot, &[])?;
                }
                let r = state.discovery.as_mut().ok_or(Bad)?;
                r.probe.executors.wrappers(clinit, guard.fields)?;
                if let Some(pool) = &guard.pool {
                    self.provider_frame(state, start, link.slot + pool.slot, &[])?;
                    let probe = &mut state.discovery.as_mut().ok_or(Bad)?.probe;
                    frame.result = Some(probe.factory.result()?);
                    probe.thread.phase = Phase::FactoryReturned;
                    return Ok(false);
                }
                r.probe.thread.phase = Phase::AwaitingFactory;
                r.waiting = Some(guard.factory);
                return Ok(true);
            }
            (1, Phase::FactoryReturned, Op::Result(dst)) => {
                let value = frame.result.take().ok_or(Bad)?;
                if value != r.probe.factory.checked()? {
                    return Err(Bad);
                }
                frame.put(dst, value);
                check.phase = Phase::FactoryLoaded;
            }
            (
                1,
                Phase::FactoryLoaded,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == guard.predicate as usize
                && frame.get(args[0])? == r.probe.factory.checked()? =>
            {
                if let Some(site) = guard.pool.as_ref().and_then(|p| p.affinity.as_ref()) {
                    self.provider_frame(
                        state,
                        start,
                        link.slot + site.slot,
                        &[frame.get(args[0])?],
                    )?;
                    let probe = &mut state.discovery.as_mut().ok_or(Bad)?.probe;
                    frame.result = Some(probe.affinity.result()?);
                    probe.thread.phase = Phase::PredicateReturned;
                    return Ok(false);
                }
                check.phase = Phase::AwaitingPredicate;
                r.waiting = Some(guard.predicate);
                return Ok(true);
            }
            (1, Phase::PredicateReturned, Op::Result(dst)) => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
                check.phase = Phase::PredicateLoaded;
            }
            (1, Phase::PredicateLoaded, Op::Return(None)) => {
                r.probe.affinity.verify(Value::Int(1))?;
                check.phase = Phase::Returned;
                return Ok(true);
            }
            (
                0,
                Phase::Returned,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == guard.getter as usize && check.event == Some(frame.get(args[0])?) => {
                if let Some(site) = guard.selection.as_ref() {
                    let event = frame.get(args[0])?;
                    r.probe.selection.event = Some(event);
                    self.provider_frame(state, start, link.slot + site.slot, &[event])?;
                    let probe = &mut state.discovery.as_mut().ok_or(Bad)?.probe;
                    frame.result = Some(probe.selection.result()?);
                    probe.thread.phase = Phase::TargetReturned;
                    return Ok(false);
                }
                check.phase = Phase::AwaitingTarget;
                r.waiting = Some(guard.getter);
                return Ok(true);
            }
            (0, Phase::TargetReturned, Op::Result(dst)) => {
                let value = frame.result.take().ok_or(Bad)?;
                if value != r.probe.selection.selected()? {
                    return Err(Bad);
                }
                frame.put(dst, value);
                check.phase = Phase::TargetLoaded;
            }
            (
                0,
                Phase::TargetLoaded,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == guard.update as usize
                && Some(frame.get(args[0])?) == check.registry
                && frame.get(args[1])? == r.probe.selection.selected()? =>
            {
                if let Some(t) = guard.transition.as_ref() {
                    let registry = frame.get(args[0])?;
                    r.probe.update.enter(
                        registry,
                        &mut self.capacity,
                        &mut self.fuel,
                        t.allowance,
                    )?;
                    check.phase = Phase::Synchronizing;
                    self.provider_frame(
                        state,
                        start,
                        link.slot + t.slot,
                        &[registry, frame.get(args[1])?],
                    )?;
                    return Ok(state.discovery.as_ref().ok_or(Bad)?.waiting.is_some());
                }
                check.phase = Phase::AwaitingTransition;
                r.waiting = Some(guard.update);
                return Ok(true);
            }
            (0, Phase::Synchronizing, Op::Return(None))
                if r.probe.update.done && r.probe.sync.finished =>
            {
                check.phase = Phase::Dispatched;
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(super) fn report_thread(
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
        let action = init
            .eager
            .iter()
            .find(|b| b.index == current)
            .and_then(|b| b.activation.as_ref())
            .ok_or(Bad)?;
        let g = action.guard.as_ref().ok_or(Bad)?;
        let enabled = self.probe.thread.enabled.ok_or(Bad)?;
        let pending = self.probe.thread.pending(
            g.factory,
            g.getter,
            g.predicate,
            g.update,
            self.probe.update.waiting,
            self.probe.activation.listener_waiting(),
        )?;
        let calls = self.calls.get(g.slot..g.slot + 2).ok_or(Bad)?;
        let steps = self.steps.get(g.slot..g.slot + 2).ok_or(Bad)?;
        writeln!(out,"APK prologue provider event={}/{} {}->{} calls={} steps={} guard={} calls={} steps={} field={} enabled={}",
            link.file,action.dispatch,action.target.escape_default(),action.name.escape_default(),
            calls[0],steps[0],g.check,calls[1],steps[1],g.flag,enabled).map_err(|_|Bad)?;
        if !enabled && g.selection.is_some() {
            return self.report_target(link, current, out);
        }
        if !enabled {
            return writeln!(
                out,
                "APK prologue provider waiting={}/{} {}->{}{}",
                link.file,
                pending,
                action.event_class.escape_default(),
                g.getter_name.escape_default(),
                g.getter_signature.escape_default()
            )
            .map_err(|_| Bad);
        }
        let graph = &g.executor;
        let clinit = *graph.ids.first().ok_or(Bad)?;
        self.probe.executors.wrappers(clinit, g.fields)?;
        let range = graph.slot..graph.slot + graph.ids.len();
        let exec = self.calls.get(range.clone()).ok_or(Bad)?;
        let cost = self.steps.get(range).ok_or(Bad)?;
        if exec.contains(&0) || cost.contains(&0) {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider executors={}/{} clinit={} calls={} steps={} fields={},{} predicate={}",link.file,graph.owner,clinit,exec.iter().sum::<usize>(),cost.iter().sum::<usize>(),g.fields[0],g.fields[1],g.predicate).map_err(|_|Bad)?;
        if g.pool.is_some() {
            return self.report_pool(link, current, out);
        }
        writeln!(
            out,
            "APK prologue provider waiting={}/{} {}->{}(){}",
            link.file,
            pending,
            g.target.escape_default(),
            g.name.escape_default(),
            g.target.escape_default()
        )
        .map_err(|_| Bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_repeated_thread_guard_requires_prior_dispatch_and_the_same_registry()
    {
        let owner = Value::Object(20);
        let other = Value::Object(21);
        let mut check = Check::default();
        assert!(check.check_again(owner).is_err());
        check.registry = Some(owner);
        check.event = Some(other);
        check.phase = Phase::Dispatched;
        assert!(check.check_again(owner).is_err());
        check.enabled = Some(true);
        assert!(check.check_again(other).is_err());
        check.check_again(owner).unwrap();
        assert!(check.checked_again(owner).is_err());
        check.phase = Phase::Returned;
        assert!(check.checked_again(other).is_err());
        check.checked_again(owner).unwrap();
        assert!(check.checked_again(owner).is_err());
    }
    #[test]
    fn provider_initialization_thread_reserves_once_and_preserves_fuel_spent() {
        let mut c = Check::default();
        let (mut capacity, mut fuel) = (STEPS - 12, 3);
        let owner = Value::Object(5);
        let event = Value::Object(6);
        assert!(c.start(owner, owner, &mut capacity, &mut fuel, 15).is_err());
        assert!(
            c.start(owner, event, &mut capacity, &mut fuel, 257)
                .is_err()
        );
        assert_eq!((capacity, fuel), (STEPS - 12, 3));
        c.start(owner, event, &mut capacity, &mut fuel, 20).unwrap();
        assert_eq!((capacity, fuel), (STEPS, 15));
        assert!(c.start(owner, event, &mut capacity, &mut fuel, 20).is_err());
        assert!(c.pending(10, 11, 12, 13, None, None).is_err());
    }
}
