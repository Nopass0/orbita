//! Resolve the registry's requested state from the signed predecessor
//! and parent-list paths, then test its observer against the actual map.
use super::*;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Progress {
    #[default]
    Idle,
    Begun,
    Map,
    Find,
    Check,
    Table,
    Lookup,
    Present,
    Fetch,
    Loaded,
    Typed,
    Previous,
    Missing,
    Parents,
    Empty,
    Current,
    First,
    Lower,
    Second,
    Minimum,
    Returned,
}

#[derive(Default)]
pub(super) struct Target {
    step: Progress,
    parents: Option<Value>,
    result: Option<Value>,
    contains: Option<Value>,
    checks: u8,
    comparison: Option<i32>,
}
impl Target {
    fn advance(&mut self, from: Progress, to: Progress) -> Result<()> {
        if self.step != from {
            return Err(Bad);
        }
        self.step = to;
        Ok(())
    }
    pub(super) fn begin(
        &mut self,
        allowance: usize,
        capacity: &mut usize,
        fuel: &mut usize,
    ) -> Result<()> {
        if !(1..=96).contains(&allowance) || *capacity > STEPS || *fuel > *capacity {
            return Err(Bad);
        }
        self.advance(Progress::Idle, Progress::Begun)?;
        let grant = allowance.min(STEPS - *capacity);
        *capacity += grant;
        *fuel += grant;
        Ok(())
    }
    pub(super) fn returned(&self) -> Result<Value> {
        if self.step != Progress::Returned {
            return Err(Bad);
        }
        self.result.ok_or(Bad)
    }
    pub(super) fn compared(&mut self, difference: i32) -> Result<Value> {
        self.returned()?;
        if self.comparison.is_some() || self.checks != 1 {
            return Err(Bad);
        }
        self.comparison = Some(difference);
        Ok(Value::Int(difference))
    }
    // The second comparison can leave the insertion loop only
    // after the predecessor check and both minimum calls have returned.
    pub(super) fn difference(&self) -> Result<i32> {
        self.comparison.ok_or(Bad)
    }
    pub(super) fn caught_up(&self) -> bool {
        self.step == Progress::Returned
            && self.result.is_some()
            && self.comparison == Some(0)
            && self.checks == 1
            && self.contains.is_none()
    }
    pub(super) fn ask_again(&mut self) -> Result<()> {
        if self.checks != 1
            || !self.comparison.is_some_and(|difference| difference < 0)
            || self.contains.is_some()
        {
            return Err(Bad);
        }
        self.advance(Progress::Returned, Progress::Check)
    }
    pub(super) fn taken(&mut self) -> Result<Value> {
        if self.step != Progress::Present {
            return Err(Bad);
        }
        let found = self.contains.take().ok_or(Bad)?;
        if self.checks == 2 {
            self.step = Progress::Returned;
        }
        Ok(found)
    }
}

impl Event<'_> {
    pub(super) fn resume_target_service(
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
        let a = site.append.as_ref().ok_or(Bad)?;
        let b = site.target.as_ref().ok_or(Bad)?;
        let t = init
            .eager
            .iter()
            .find(|v| v.index == resume.child)
            .and_then(|v| v.activation.as_ref())
            .and_then(|v| v.guard.as_ref())
            .and_then(|v| v.transition.as_ref())
            .ok_or(Bad)?;
        let d = &mut r.probe.deferred.delay;
        let heap = &r.probe.heap;
        let (registry, key) = d.observer.verified(
            heap,
            o.fields,
            r.probe.receiver.captured(current)?,
            o.registry,
        )?;
        let reg = &mut d.observer.registration;
        let step = slot.checked_sub(b.slot).ok_or(Bad)?;
        if d.phase != Phase::Registering
            || !(reg.stage == Stage::Calculating || reg.stage == Stage::Rechecking && step == 2)
            || r.waiting.is_some()
        {
            return Err(Bad);
        }
        let map = heap.member(registry, t.observer_map, t.map)?;
        let table = heap.value(map, a.table)?;
        let item = reg.append.indexed(map, table)?;
        let active = heap.value(registry, t.state)?;
        if active != reg.prior.ok_or(Bad)? || active != r.probe.selection.selected()? {
            return Err(Bad);
        }
        let p = &mut reg.target;
        match (step, op) {
            (
                0,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if field == t.observer_map && frame.get(receiver)? == registry => {
                p.advance(Progress::Begun, Progress::Map)?;
                frame.put(dst, map);
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == b.ceil as usize
                && frame.get(args[0])? == map
                && frame.get(args[1])? == key =>
            {
                p.advance(Progress::Map, Progress::Find)?;
                self.provider_frame(state, start, link.slot + b.slot + 1, &[map, key])?;
                let p = &state
                    .discovery
                    .as_ref()
                    .ok_or(Bad)?
                    .probe
                    .deferred
                    .delay
                    .observer
                    .registration
                    .target;
                if p.step != Progress::Missing {
                    return Err(Bad);
                }
                frame.result = Some(p.result.ok_or(Bad)?);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == b.contains as usize
                && frame.get(args[0])? == map
                && frame.get(args[1])? == key =>
            {
                p.advance(Progress::Find, Progress::Check)?;
                self.provider_frame(state, start, link.slot + b.slot + 2, &[map, key])?;
                let p = &mut state
                    .discovery
                    .as_mut()
                    .ok_or(Bad)?
                    .probe
                    .deferred
                    .delay
                    .observer
                    .registration
                    .target;
                frame.result = Some(p.taken()?);
            }
            (
                2,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if field == a.table && frame.get(receiver)? == map => {
                p.advance(Progress::Check, Progress::Table)?;
                frame.put(dst, table);
            }
            (
                2,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == b.hash_contains as usize
                && frame.get(args[0])? == table
                && frame.get(args[1])? == key =>
            {
                p.advance(Progress::Table, Progress::Lookup)?;
                frame.result = Some(Value::Int(i32::from(
                    heap.lookup_key(table, key)?.is_some(),
                )));
            }
            (2, Op::Return(Some(src)))
                if frame.get(src)? == Value::Int(1)
                    && heap.lookup_key(table, key)? == Some(item)
                    && p.checks < 2 =>
            {
                p.advance(Progress::Lookup, Progress::Present)?;
                p.contains = Some(frame.get(src)?);
                p.checks += 1;
                return Ok(true);
            }
            (
                1,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if field == a.table && frame.get(receiver)? == map => {
                p.advance(Progress::Present, Progress::Fetch)?;
                frame.put(dst, table);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == a.hash_get as usize
                && frame.get(args[0])? == table
                && frame.get(args[1])? == key =>
            {
                p.advance(Progress::Fetch, Progress::Loaded)?;
                frame.result = Some(heap.lookup_key(table, key)?.ok_or(Bad)?);
            }
            (1, Op::Startup(StartupOp::Cast { object, interface }))
                if interface == a.entry && frame.get(object)? == item =>
            {
                p.advance(Progress::Loaded, Progress::Typed)?;
            }
            (
                1,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if field == a.previous && frame.get(receiver)? == item => {
                p.advance(Progress::Typed, Progress::Previous)?;
                frame.put(dst, heap.default_zero(item, field)?);
            }
            (1, Op::Return(Some(src))) if frame.get(src)? == Value::Int(0) => {
                p.advance(Progress::Previous, Progress::Missing)?;
                p.result = Some(frame.get(src)?);
                return Ok(true);
            }
            (
                0,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if field == b.parents && frame.get(receiver)? == registry => {
                p.advance(Progress::Missing, Progress::Parents)?;
                let parents = heap.value(registry, field)?;
                p.parents = Some(parents);
                frame.put(dst, parents);
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == b.empty as usize && p.parents == Some(frame.get(args[0])?) => {
                p.advance(Progress::Parents, Progress::Empty)?;
                frame.result = Some(Value::Int(i32::from(
                    heap.list_is_empty(frame.get(args[0])?)?,
                )));
            }
            (
                0,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if field == t.state && frame.get(receiver)? == registry => {
                p.advance(Progress::Empty, Progress::Current)?;
                frame.put(dst, active);
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == b.lower as usize
                && frame.get(args[0])? == active
                && frame.get(args[1])? == Value::Int(0) =>
            {
                let end = match p.step {
                    Progress::Current => {
                        p.step = Progress::First;
                        Progress::Lower
                    }
                    Progress::Lower => {
                        p.step = Progress::Second;
                        Progress::Minimum
                    }
                    _ => return Err(Bad),
                };
                self.provider_frame(
                    state,
                    start,
                    link.slot + b.slot + 3,
                    &[active, frame.get(args[1])?],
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
                    .target;
                if p.step != end {
                    return Err(Bad);
                }
                frame.result = Some(p.result.ok_or(Bad)?);
            }
            (3, Op::Return(Some(src))) if frame.get(src)? == active => {
                p.step = match p.step {
                    Progress::First => Progress::Lower,
                    Progress::Second => Progress::Minimum,
                    _ => return Err(Bad),
                };
                p.result = Some(frame.get(src)?);
                return Ok(true);
            }
            (0, Op::Return(Some(src))) if frame.get(src)? == active && p.result == Some(active) => {
                p.advance(Progress::Minimum, Progress::Returned)?;
                return Ok(true);
            }
            (0..=2, Op::Result(dst)) => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(super) fn report_observer_target(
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
        let o = resume.observer.as_ref().ok_or(Bad)?;
        let site = o.registration.as_ref().ok_or(Bad)?;
        let a = site.append.as_ref().ok_or(Bad)?;
        let b = site.target.as_ref().ok_or(Bad)?;
        let t = init
            .eager
            .iter()
            .find(|v| v.index == resume.child)
            .and_then(|v| v.activation.as_ref())
            .and_then(|v| v.guard.as_ref())
            .and_then(|v| v.transition.as_ref())
            .ok_or(Bad)?;
        let observer = &self.probe.deferred.delay.observer;
        let p = &observer.registration;
        let heap = &self.probe.heap;
        let registry = observer.registry()?;
        let parents = heap.value(registry, b.parents)?;
        let first = p.first.as_ref().unwrap_or(&p.target);
        let result = first.returned()?;
        let initial = p.initial.ok_or(Bad)?;
        let difference = self.probe.selection.compare_states(initial, result)?;
        if self.waiting != Some(site.pending())
            || (site.push.is_none()
                && (p.stage != Stage::Pushing || !heap.list_is_empty(parents)?))
            || first.parents != Some(parents)
            || first.checks != 2
            || first.comparison != Some(difference)
            || p.first.is_some() != site.cleanup.is_some()
            || (p.first.is_some()
                && (!p.target.caught_up()
                    || p.target.parents != Some(parents)
                    || p.target.returned()? != result))
            || difference >= 0
            || heap.value(registry, t.counter)? != Value::Int(if p.returned() { 0 } else { 1 })
            || result != heap.value(registry, t.state)?
            || heap.value(
                p.wrapper.ok_or(Bad)?.0,
                site.wrap.as_ref().ok_or(Bad)?.fields[1],
            )? != p.dispatch.final_state(initial)?
        {
            return Err(Bad);
        }
        let calls = self.calls.get(b.slot..b.slot + 4).ok_or(Bad)?;
        let steps = self.steps.get(b.slot..b.slot + 4).ok_or(Bad)?;
        if calls.contains(&0) || steps.contains(&0) {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider observer_target={}/{} calls={} steps={} parents={} is_empty={} min={} calls={} steps={}",
            link.file,a.calculate,calls[0],steps[0],b.parents,b.empty,b.lower,calls[3],steps[3]).map_err(|_|Bad)?;
        writeln!(out,"APK prologue provider observer_previous={}/{} calls={} steps={} field={} contains={} calls={} steps={} hash_contains={} compare={} difference={}",
            link.file,b.ceil,calls[1],steps[1],a.previous,b.contains,calls[2],steps[2],b.hash_contains,b.compare,difference).map_err(|_|Bad)?;
        if site.push.is_some() {
            return self.report_observer_push(link, current, out);
        }
        writeln!(
            out,
            "APK prologue provider waiting={}/{} {}->{}{}",
            link.file,
            b.push,
            a.owner.escape_default(),
            b.name.escape_default(),
            b.signature.escape_default()
        )
        .map_err(|_| Bad)
    }
}
