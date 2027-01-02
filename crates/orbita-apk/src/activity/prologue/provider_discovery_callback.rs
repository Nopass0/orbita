//! Read the listener's own signed event switch. Its first static read
//! initializes a separate table, reusing the declared enum values method.
use super::*;

const MAP: Value = Value::Object(usize::MAX - 715);

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Progress {
    #[default]
    Idle,
    Begin,
    Initializing,
    Cloning,
    Allocating,
    Allocated,
    Published,
    Ready,
    Selecting,
    Key,
    Invoking,
    Waiting,
    Forwarding,
    Default,
    Returned,
    Notified,
    Absent,
    Complete,
}

#[derive(Default)]
pub(super) struct Listener {
    step: Progress,
    array: switch::Array,
    key: Option<usize>,
    receiver: Option<Value>,
}
impl Listener {
    // The second callback is optional. A non-null receiver must
    // be linked separately before this path can return.
    fn optional(&mut self, second: Value) -> Result<()> {
        if second != Value::Int(0) {
            return Err(Bad);
        }
        self.advance(Progress::Notified, Progress::Absent)
    }
    pub(super) fn complete(&self) -> bool {
        self.step == Progress::Complete
    }
    fn advance(&mut self, from: Progress, to: Progress) -> Result<()> {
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
        if !(1..=160).contains(&allowance) || *capacity > STEPS || *fuel > *capacity {
            return Err(Bad);
        }
        self.advance(Progress::Idle, Progress::Begin)?;
        let grant = allowance.min(STEPS - *capacity);
        *capacity += grant;
        *fuel += grant;
        Ok(())
    }

    fn select(&mut self, index: Value, expected: usize) -> Result<Value> {
        let Value::Int(i) = index else {
            return Err(Bad);
        };
        if !self.array.complete() || self.key.is_some() {
            return Err(Bad);
        }
        let key = *self
            .array
            .entries
            .get(usize::try_from(i).map_err(|_| Bad)?)
            .ok_or(Bad)?;
        let branch = usize::try_from(key)
            .map_err(|_| Bad)?
            .checked_sub(1)
            .ok_or(Bad)?;
        if branch != expected {
            return Err(Bad);
        }
        self.advance(Progress::Selecting, Progress::Key)?;
        self.key = Some(branch);
        Ok(Value::Int(key))
    }
}

impl Event<'_> {
    pub(super) fn resume_callback_service(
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
        let c = site
            .dispatch
            .as_ref()
            .and_then(|x| x.callback.as_ref())
            .ok_or(Bad)?;
        let selector = init
            .eager
            .iter()
            .find(|v| v.index == resume.child)
            .and_then(|v| v.activation.as_ref())
            .and_then(|v| v.guard.as_ref())
            .and_then(|v| v.selection.as_ref())
            .ok_or(Bad)?;
        let d = &mut r.probe.deferred.delay;
        let listener = d.observer.listener()?;
        let reg = &mut d.observer.registration;
        if d.phase != Phase::Registering
            || reg.stage != Stage::Dispatching
            || reg.dispatch.step != Step::Pending
            || r.probe.guard_owner.is_some()
            || r.waiting.is_some()
        {
            return Err(Bad);
        }
        let adapter = reg.dispatch.callback.ok_or(Bad)?;
        let event = reg.push.event()?;
        let p = &mut reg.dispatch.listener;
        let step = slot.checked_sub(c.slot).ok_or(Bad)?;
        match (step, op) {
            (
                0,
                Op::Startup(StartupOp::ReadStatic {
                    dst,
                    field,
                    opcode: 0x62,
                }),
            ) if field == c.table.field => {
                p.advance(Progress::Begin, Progress::Initializing)?;
                self.provider_frame(state, start, link.slot + c.slot + 1, &[])?;
                let p = &mut state
                    .discovery
                    .as_mut()
                    .ok_or(Bad)?
                    .probe
                    .deferred
                    .delay
                    .observer
                    .registration
                    .dispatch
                    .listener;
                p.advance(Progress::Ready, Progress::Selecting)?;
                frame.put(dst, MAP);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 0,
                    ..
                },
            ) if id == usize::from(c.table.call) => {
                p.advance(Progress::Initializing, Progress::Cloning)?;
                r.probe.selection.begin_listener_values()?;
                r.probe.guard_owner = Some(resume.child);
                let outcome = self.provider_frame(state, start, link.slot + selector.slot + 2, &[]);
                let probe = &mut state.discovery.as_mut().ok_or(Bad)?.probe;
                if probe.guard_owner.take() != Some(resume.child) {
                    return Err(Bad);
                }
                outcome?;
                let values = probe.selection.finish_listener_values()?;
                let p = &mut probe.deferred.delay.observer.registration.dispatch.listener;
                p.array.values = values;
                frame.result = Some(target::LISTENER_CLONE);
            }
            (1, Op::ArrayLength(dst, src)) if frame.get(src)? == target::LISTENER_CLONE => {
                p.advance(Progress::Cloning, Progress::Allocating)?;
                frame.put(dst, Value::Int(p.array.values.len() as i32));
            }
            (1, Op::NewIntArray(dst, src)) => {
                p.advance(Progress::Allocating, Progress::Allocated)?;
                p.array.allocate(frame.get(src)?)?;
                frame.put(dst, MAP);
            }
            (
                1,
                Op::Startup(StartupOp::Store {
                    src,
                    field,
                    opcode: 0x69,
                }),
            ) if field == c.table.field && frame.get(src)? == MAP => {
                p.advance(Progress::Allocated, Progress::Published)?;
                p.array.publish()?;
            }
            (
                1,
                Op::Startup(StartupOp::ReadStatic {
                    dst,
                    field,
                    opcode: 0x62,
                }),
            ) if p.step == Progress::Published && p.array.published() => {
                let value = if field == c.table.field {
                    MAP
                } else {
                    let (_, _, name) = c
                        .table
                        .reads
                        .iter()
                        .find(|(reference, _, _)| *reference == field)
                        .ok_or(Bad)?;
                    let alias = selector.tables[0]
                        .reads
                        .iter()
                        .find(|a| a.reference == field && a.name == *name)
                        .ok_or(Bad)?;
                    let info = selector.values.first().ok_or(Bad)?;
                    r.probe.primary.constant(info.init, alias.field, info.ty)?.0
                };
                frame.put(dst, value);
            }
            (
                0 | 1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(c.table.ordinal) => {
                let value = frame.get(args[0])?;
                if !matches!(
                    (step, p.step),
                    (1, Progress::Published) | (0, Progress::Selecting)
                ) || step == 0 && value != event
                {
                    return Err(Bad);
                }
                frame.result = Some(r.probe.selection.ordinal(0, value)?);
            }
            (0 | 1, Op::Result(dst)) => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            (1, Op::PutArrayInt(src, array, index))
                if frame.get(array)? == MAP && p.step == Progress::Published =>
            {
                p.array.put(frame.get(index)?, frame.get(src)?)?;
            }
            (1, Op::Return(None)) if p.array.complete() => {
                p.advance(Progress::Published, Progress::Ready)?;
                return Ok(true);
            }
            (0, Op::GetInt(dst, array, index)) if frame.get(array)? == MAP => {
                let key = p.select(frame.get(index)?, c.expected)?;
                frame.put(dst, key);
            }
            (
                0,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if frame.get(receiver)? == adapter && field == w.captures[0] => {
                p.advance(Progress::Key, Progress::Invoking)?;
                let actor = r.probe.heap.member(adapter, field, o.listener)?;
                if actor != listener {
                    return Err(Bad);
                }
                p.receiver = Some(actor);
                frame.put(dst, actor);
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if p.receiver == Some(frame.get(args[0])?)
                && d.value == Some(frame.get(args[1])?) =>
            {
                let arm = c
                    .branches
                    .get(p.key.ok_or(Bad)?)
                    .and_then(|a| a.as_ref())
                    .ok_or(Bad)?;
                if usize::from(arm.interface) != id
                    || arm.target != c.target
                    || p.receiver != Some(listener)
                {
                    return Err(Bad);
                }
                if let Some(f) = c.forward.as_ref() {
                    p.advance(Progress::Invoking, Progress::Forwarding)?;
                    self.provider_frame(
                        state,
                        start,
                        link.slot + f.slot,
                        &[frame.get(args[0])?, frame.get(args[1])?],
                    )?;
                } else {
                    p.advance(Progress::Invoking, Progress::Waiting)?;
                    d.phase = Phase::Waiting;
                    r.waiting = Some(arm.target);
                    return Ok(true);
                }
            }
            (
                2,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if frame.get(args[0])? == listener
                && p.receiver == Some(listener)
                && d.value == Some(frame.get(args[1])?) =>
            {
                let f = c.forward.as_ref().ok_or(Bad)?;
                if id != usize::from(f.entry) || slot != f.slot {
                    return Err(Bad);
                }
                p.advance(Progress::Forwarding, Progress::Default)?;
                self.provider_frame(
                    state,
                    start,
                    link.slot + f.slot + 1,
                    &[frame.get(args[0])?, frame.get(args[1])?],
                )?;
            }
            (3, Op::Return(None))
                if c.forward.as_ref().is_some_and(|f| slot == f.slot + 1)
                    && frame.get(0)? == listener
                    && d.value == Some(frame.get(1)?) =>
            {
                p.advance(Progress::Default, Progress::Returned)?;
                return Ok(true);
            }
            (2, Op::Return(None))
                if c.forward.as_ref().is_some_and(|f| slot == f.slot)
                    && frame.get(0)? == listener
                    && d.value == Some(frame.get(1)?) =>
            {
                p.advance(Progress::Returned, Progress::Notified)?;
                return Ok(true);
            }
            (
                0,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if frame.get(receiver)? == adapter && field == w.captures[1] => {
                let second = r.probe.heap.value(adapter, field)?;
                p.optional(second)?;
                frame.put(dst, second);
            }
            (0, Op::Return(None)) if p.receiver == Some(listener) => {
                p.advance(Progress::Absent, Progress::Complete)?;
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(super) fn report_observer_callback(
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
        let o = init
            .bridges
            .as_ref()
            .and_then(|v| v.get(current))
            .and_then(|v| v.deferred.as_ref())
            .and_then(|b| b.resume.as_ref())
            .and_then(|a| a.observer.as_ref())
            .ok_or(Bad)?;
        let site = o.registration.as_ref().ok_or(Bad)?;
        let x = site.dispatch.as_ref().ok_or(Bad)?;
        let c = x.callback.as_ref().ok_or(Bad)?;
        let observer = &self.probe.deferred.delay.observer;
        let p = &observer.registration.dispatch.listener;
        let key = p.key.ok_or(Bad)?;
        let arm = c.branches.get(key).and_then(|a| a.as_ref()).ok_or(Bad)?;
        let calls = self.calls.get(c.slot..c.slot + 2).ok_or(Bad)?;
        let steps = self.steps.get(c.slot..c.slot + 2).ok_or(Bad)?;
        if !self.boundary(site.pending())
            || arm.target != c.target
            || key != c.expected
            || p.step
                != if c.forward.is_some() {
                    Progress::Complete
                } else {
                    Progress::Waiting
                }
            || p.receiver != Some(observer.listener()?)
            || !p.array.complete()
            || calls.contains(&0)
            || steps.contains(&0)
        {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider observer_callback={}/{} calls={} steps={} table={} clinit={} calls={} steps={} field={} key={} interface={}",link.file,x.target,calls[0],steps[0],c.table.ty,c.table.init,calls[1],steps[1],c.table.field,key+1,arm.interface).map_err(|_|Bad)?;
        if let Some(f) = c.forward.as_ref() {
            let reg = &observer.registration;
            let value = reg.dispatch.final_state(reg.initial.ok_or(Bad)?)?;
            let Value::Int(ordinal) = self.probe.selection.ordinal(1, value)? else {
                return Err(Bad);
            };
            let w = site.wrap.as_ref().ok_or(Bad)?;
            let field = w.fields[1];
            let heap = &self.probe.heap;
            if !self.boundary(site.pending())
                || reg.stage
                    != if site
                        .cleanup
                        .as_ref()
                        .and_then(|c| c.scan.as_ref())
                        .is_some()
                    {
                        Stage::Returned
                    } else if site.cleanup.is_some() {
                        Stage::Synchronizing
                    } else {
                        Stage::Dispatched
                    }
                || heap.value(reg.wrapper.ok_or(Bad)?.0, field)? != value
                || heap.value(reg.wrap.adapter()?, w.captures[1])? != Value::Int(0)
            {
                return Err(Bad);
            }
            let calls = self.calls.get(f.slot..f.slot + 2).ok_or(Bad)?;
            let steps = self.steps.get(f.slot..f.slot + 2).ok_or(Bad)?;
            if calls.contains(&0) || steps.contains(&0) {
                return Err(Bad);
            }
            writeln!(out,"APK prologue provider observer_listener={}/{} calls={} steps={} companion={} method={} calls={} steps={} field={} ordinal={}",
                link.file,arm.target,calls[0],steps[0],f.ty,f.entry,calls[1],steps[1],field,ordinal).map_err(|_|Bad)?;
            if let Some(cleanup) = site.cleanup.as_ref() {
                let b = site.target.as_ref().ok_or(Bad)?;
                let calls = *self.calls.get(cleanup.slot).ok_or(Bad)?;
                let steps = *self.steps.get(cleanup.slot).ok_or(Bad)?;
                let Value::Int(parent) =
                    self.probe.selection.ordinal(1, reg.removal.complete()?)?
                else {
                    return Err(Bad);
                };
                if calls == 0
                    || steps == 0
                    || reg.first.is_none()
                    || !reg.target.caught_up()
                    || reg.target.returned()? != value
                    || !self.boundary(site.pending())
                {
                    return Err(Bad);
                }
                writeln!(out,"APK prologue provider observer_pop={}/{} calls={} steps={} size={} remove={} parent={} compare={} difference={}",
                    link.file,site.pop,calls,steps,cleanup.size,cleanup.remove,parent,b.compare,reg.target.difference()?).map_err(|_|Bad)?;
                if let Some(scan) = cleanup.scan.as_ref() {
                    let count = reg.scan.verified(value)?;
                    let calls = self.calls.get(scan.slot..scan.slot + 3).ok_or(Bad)?;
                    let steps = self.steps.get(scan.slot..scan.slot + 3).ok_or(Bad)?;
                    if !reg.returned()
                        || !self.boundary(scan.boxed)
                        || calls.contains(&0)
                        || steps.contains(&0)
                    {
                        return Err(Bad);
                    }
                    writeln!(out,"APK prologue provider observer_sync={}/{} observers={} eldest={} inherited={} calls={} steps={} newest={} inherited={} calls={} steps={} get_value={} target={} calls={} steps={}",
                        link.file,cleanup.sync,count,scan.sites[0],scan.declared[0],calls[0],steps[0],scan.sites[1],scan.declared[1],calls[1],steps[1],scan.sites[2],scan.declared[2],calls[2],steps[2]).map_err(|_|Bad)?;
                    let (method, value) = self.boxed.ok_or(Bad)?;
                    if method != scan.boxed
                        || ![reflection::boolean(true), reflection::boolean(false)].contains(&value)
                    {
                        return Err(Bad);
                    }
                    return writeln!(out,"APK prologue provider boxed={}/{} Ljava/lang/Boolean;->valueOf(Z)Ljava/lang/Boolean; result={}",link.file,method,value==reflection::boolean(true)).map_err(|_|Bad);
                }
                return writeln!(
                    out,
                    "APK prologue provider waiting={}/{} {}->{}()V",
                    link.file,
                    cleanup.sync,
                    o.target.escape_default(),
                    cleanup.name.escape_default()
                )
                .map_err(|_| Bad);
            }
            return writeln!(
                out,
                "APK prologue provider waiting={}/{} {}->{}()V",
                link.file,
                site.pop,
                o.target.escape_default(),
                site.pop_name.escape_default()
            )
            .map_err(|_| Bad);
        }
        writeln!(
            out,
            "APK prologue provider waiting={}/{} {}->{}{}",
            link.file,
            arm.target,
            c.owner.escape_default(),
            arm.name.escape_default(),
            arm.signature.escape_default()
        )
        .map_err(|_| Bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_listener_must_return_before_publishing_the_state() {
        let mut d = Dispatch::default();
        let initial = Value::Object(1);
        let selected = Value::Object(2);
        d.selected = Some(selected);
        d.result = Some(initial);
        d.listener.step = Progress::Default;
        assert!(d.listener.optional(Value::Int(0)).is_err());
        d.listener
            .advance(Progress::Default, Progress::Returned)
            .unwrap();
        assert!(d.listener.optional(Value::Int(0)).is_err());
        d.listener
            .advance(Progress::Returned, Progress::Notified)
            .unwrap();
        assert!(d.listener.optional(Value::Object(3)).is_err());
        assert!(d.final_state(initial).unwrap() == initial);
        d.listener.optional(Value::Int(0)).unwrap();
        d.step = Step::Returned;
        assert!(d.final_state(initial).is_err());
        d.listener
            .advance(Progress::Absent, Progress::Complete)
            .unwrap();
        assert!(d.final_state(initial).unwrap() == selected);
        assert!(d.final_state(selected).is_err());
    }

    #[test]
    fn provider_initialization_listener_switch_uses_a_complete_distinct_mapping() {
        let mut p = Listener::default();
        p.step = Progress::Selecting;
        p.array.values = vec![Value::Object(5), Value::Object(7)];
        assert!(p.array.publish().is_err());
        assert!(p.array.allocate(Value::Int(1)).is_err());
        p.array.allocate(Value::Int(2)).unwrap();
        assert!(p.array.put(Value::Int(1), Value::Int(1)).is_err());
        p.array.publish().unwrap();
        assert!(p.array.publish().is_err());
        p.array.put(Value::Int(1), Value::Int(1)).unwrap();
        assert!(p.array.put(Value::Int(0), Value::Int(1)).is_err());
        assert!(p.select(Value::Int(1), 0).is_err());
        p.array.put(Value::Int(0), Value::Int(2)).unwrap();
        assert!(p.select(Value::Int(0), 0).is_err());
        assert!(p.select(Value::Int(-1), 0).is_err());
        assert!(p.select(Value::Int(1), 0).unwrap() == Value::Int(1));
        assert!(p.select(Value::Int(1), 0).is_err());
    }
}
