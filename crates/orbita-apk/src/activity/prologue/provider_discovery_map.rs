//! The registry's first listener is indexed by its actual identity and
//! linked as both the first and last element of the signed iterable map.
use super::*;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Progress {
    #[default]
    Idle,
    Requested,
    Finding,
    Table,
    LookedUp,
    Missing,
    Known,
    Ready,
    Preparing,
    Allocated,
    Entered,
    Base,
    Key,
    Value,
    Pair,
    Count,
    Counted,
    Empty,
    First,
    Linked,
    Returning,
    Indexed,
    Done,
}

#[derive(Default)]
pub(super) struct Append {
    step: Progress,
    map: Option<Value>,
    table: Option<Value>,
    entry: Option<Value>,
    returned: Option<Value>,
}

impl Append {
    fn advance(&mut self, from: Progress, to: Progress) -> Result<()> {
        if self.step != from {
            return Err(Bad);
        }
        self.step = to;
        Ok(())
    }
    pub(super) fn begin(
        &mut self,
        map: Value,
        allowance: usize,
        capacity: &mut usize,
        fuel: &mut usize,
    ) -> Result<()> {
        if !(1..=64).contains(&allowance)
            || *capacity > STEPS
            || *fuel > *capacity
            || !matches!(map, Value::Object(_))
        {
            return Err(Bad);
        }
        self.advance(Progress::Idle, Progress::Requested)?;
        let grant = allowance.min(STEPS - *capacity);
        *capacity += grant;
        *fuel += grant;
        self.map = Some(map);
        Ok(())
    }
    fn table(&self) -> Result<Value> {
        self.table.ok_or(Bad)
    }
    fn entry(&self) -> Result<Value> {
        self.entry.ok_or(Bad)
    }
    pub(super) fn indexed(&self, map: Value, table: Value) -> Result<Value> {
        if self.result()? != Value::Int(0) || self.map != Some(map) || self.table()? != table {
            return Err(Bad);
        }
        self.entry()
    }
    pub(super) fn result(&self) -> Result<Value> {
        if self.step != Progress::Done {
            return Err(Bad);
        }
        self.returned.ok_or(Bad)
    }
    fn check_pair(
        &self,
        heap: &heap::Heap,
        fields: [u16; 2],
        key: Value,
        value: Value,
    ) -> Result<()> {
        let entry = self.entry()?;
        if heap.value(entry, fields[0])? != key || heap.value(entry, fields[1])? != value {
            return Err(Bad);
        }
        Ok(())
    }
    fn linked(&self, heap: &heap::Heap, fields: [u16; 3], kind: u16) -> Result<()> {
        let map = self.map.ok_or(Bad)?;
        if heap.value(map, fields[0])? != Value::Int(1)
            || heap.member(map, fields[1], kind)? != self.entry()?
            || heap.member(map, fields[2], kind)? != self.entry()?
        {
            return Err(Bad);
        }
        Ok(())
    }
}

impl Deferred {
    pub(in super::super::super::super::super) fn inserted_since_sync(
        &self,
        map: Value,
    ) -> Result<i32> {
        let p = &self.delay.observer.registration.append;
        match p.step {
            Progress::Idle => Ok(0),
            Progress::Done if p.map == Some(map) && p.returned == Some(Value::Int(0)) => Ok(1),
            _ => Err(Bad),
        }
    }
}

impl Event<'_> {
    pub(super) fn resume_map_service(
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
        let o = init
            .bridges
            .as_ref()
            .and_then(|v| v.get(current))
            .and_then(|v| v.deferred.as_ref())
            .and_then(|b| b.resume.as_ref())
            .and_then(|a| a.observer.as_ref())
            .ok_or(Bad)?;
        let site = o.registration.as_ref().ok_or(Bad)?;
        let w = site.wrap.as_ref().ok_or(Bad)?;
        let a = site.append.as_ref().ok_or(Bad)?;
        let d = &mut r.probe.deferred.delay;
        let heap = &mut r.probe.heap;
        let key = d.observer.listener()?;
        let reg = &mut d.observer.registration;
        if d.phase != Phase::Registering || reg.stage != Stage::Inserting || r.waiting.is_some() {
            return Err(Bad);
        }
        let value = reg.wrapper.ok_or(Bad)?.0;
        let p = &mut reg.append;
        let map = p.map.ok_or(Bad)?;
        let step = slot.checked_sub(a.slot).ok_or(Bad)?;
        match (step, op) {
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == a.lookup as usize
                && frame.get(args[0])? == map
                && frame.get(args[1])? == key =>
            {
                p.advance(Progress::Requested, Progress::Finding)?;
                self.provider_frame(state, start, link.slot + a.slot + 1, &[map, key])?;
                let p = &state
                    .discovery
                    .as_ref()
                    .ok_or(Bad)?
                    .probe
                    .deferred
                    .delay
                    .observer
                    .registration
                    .append;
                if p.step != Progress::Known {
                    return Err(Bad);
                }
                frame.result = Some(p.returned.ok_or(Bad)?);
            }
            (
                1,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if field == a.table && frame.get(receiver)? == map => {
                p.advance(Progress::Finding, Progress::Table)?;
                let table = heap.value(map, field)?;
                p.table = Some(table);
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
                && frame.get(args[0])? == p.table()?
                && frame.get(args[1])? == key =>
            {
                p.advance(Progress::Table, Progress::LookedUp)?;
                frame.result = Some(heap.lookup_key(p.table()?, key)?.unwrap_or(Value::Int(0)));
            }
            (0 | 1, Op::Result(dst)) => {
                let result = frame.result.take().ok_or(Bad)?;
                frame.put(dst, result);
            }
            (1, Op::Startup(StartupOp::Cast { object, interface }))
                if interface == a.entry && frame.get(object)? == Value::Int(0) =>
            {
                p.advance(Progress::LookedUp, Progress::Missing)?;
            }
            (1, Op::Return(Some(src))) if frame.get(src)? == Value::Int(0) => {
                p.advance(Progress::Missing, Progress::Known)?;
                p.returned = Some(frame.get(src)?);
                return Ok(true);
            }
            (
                0,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if field == a.table
                && frame.get(receiver)? == map
                && heap.value(map, field)? == p.table()? =>
            {
                p.advance(Progress::Known, Progress::Ready)?;
                frame.put(dst, p.table()?);
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 3,
                    args,
                },
            ) if id == a.insert as usize
                && frame.get(args[0])? == map
                && frame.get(args[1])? == key
                && frame.get(args[2])? == value =>
            {
                p.advance(Progress::Ready, Progress::Preparing)?;
                self.provider_frame(state, start, link.slot + a.slot + 2, &[map, key, value])?;
                let p = &state
                    .discovery
                    .as_ref()
                    .ok_or(Bad)?
                    .probe
                    .deferred
                    .delay
                    .observer
                    .registration
                    .append;
                if p.step != Progress::Returning {
                    return Err(Bad);
                }
                frame.result = Some(p.entry()?);
            }
            (2, Op::Startup(StartupOp::Allocate { dst, kind })) if kind == a.entry => {
                p.advance(Progress::Preparing, Progress::Allocated)?;
                p.entry = Some(heap.allocate(kind)?);
                frame.put(dst, p.entry()?);
            }
            (
                2,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 3,
                    args,
                },
            ) if id == a.constructor as usize
                && frame.get(args[0])? == p.entry()?
                && frame.get(args[1])? == key
                && frame.get(args[2])? == value =>
            {
                p.advance(Progress::Allocated, Progress::Entered)?;
                let item = p.entry()?;
                heap.enter(a.constructor, Some(item))?;
                self.provider_frame(state, start, link.slot + a.slot + 3, &[item, key, value])?;
            }
            (
                3,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == w.parent as usize
                && frame.get(args[0])? == p.entry()?
                && heap.current(a.constructor)? == Some(p.entry()?) =>
            {
                p.advance(Progress::Entered, Progress::Base)?;
                heap.platform(a.entry, "Ljava/lang/Object;", &[p.entry()?])?;
            }
            (
                3,
                Op::Field {
                    store: true,
                    actor,
                    register,
                    field,
                },
            ) if frame.get(actor)? == p.entry()? => {
                let v = frame.get(register)?;
                if field == a.key && v == key {
                    p.advance(Progress::Base, Progress::Key)?;
                } else if field == a.value && v == value {
                    p.advance(Progress::Key, Progress::Value)?;
                } else {
                    return Err(Bad);
                }
                heap.put(p.entry()?, field, v)?;
            }
            (3, Op::Return(None)) => {
                p.advance(Progress::Value, Progress::Pair)?;
                p.check_pair(heap, [a.key, a.value], key, value)?;
                heap.finish(a.constructor)?;
                return Ok(true);
            }
            (
                2,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if field == a.count && frame.get(receiver)? == map => {
                let count = heap.value(map, field)?;
                if count != Value::Int(0) {
                    return Err(Bad);
                }
                p.advance(Progress::Pair, Progress::Count)?;
                frame.put(dst, count);
            }
            (
                2,
                Op::Field {
                    store: true,
                    actor,
                    register,
                    field,
                },
            ) if field == a.count
                && frame.get(actor)? == map
                && frame.get(register)? == Value::Int(1) =>
            {
                p.advance(Progress::Count, Progress::Counted)?;
                heap.replace(map, field, Value::Int(0), frame.get(register)?)?;
            }
            (
                2,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if field == a.last && frame.get(receiver)? == map => {
                p.advance(Progress::Counted, Progress::Empty)?;
                frame.put(dst, heap.default_zero(map, field)?);
            }
            (
                2,
                Op::Field {
                    store: true,
                    actor,
                    register,
                    field,
                },
            ) if frame.get(actor)? == map && frame.get(register)? == p.entry()? => {
                if field == a.first {
                    p.advance(Progress::Empty, Progress::First)?;
                } else if field == a.last {
                    p.advance(Progress::First, Progress::Linked)?;
                } else {
                    return Err(Bad);
                }
                heap.fresh_link(map, field, p.entry()?)?;
            }
            (2, Op::Return(Some(src))) if frame.get(src)? == p.entry()? => {
                p.advance(Progress::Linked, Progress::Returning)?;
                p.linked(heap, [a.count, a.first, a.last], a.entry)?;
                return Ok(true);
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 3,
                    args,
                },
            ) if id == a.hash_put as usize
                && frame.get(args[0])? == p.table()?
                && frame.get(args[1])? == key
                && frame.get(args[2])? == p.entry()? =>
            {
                p.advance(Progress::Returning, Progress::Indexed)?;
                heap.insert_identity(p.table()?, key, p.entry()?)?;
            }
            (0, Op::Return(Some(src)))
                if frame.get(src)? == Value::Int(0)
                    && heap.lookup_key(p.table()?, key)? == Some(p.entry()?) =>
            {
                p.advance(Progress::Indexed, Progress::Done)?;
                p.returned = Some(frame.get(src)?);
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(super) fn report_observer_map(
        &self,
        link: &Discovery,
        current: usize,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        let o = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .and_then(|i| i.bridges.as_ref())
            .and_then(|v| v.get(current))
            .and_then(|v| v.deferred.as_ref())
            .and_then(|b| b.resume.as_ref())
            .and_then(|a| a.observer.as_ref())
            .ok_or(Bad)?;
        let site = o.registration.as_ref().ok_or(Bad)?;
        let a = site.append.as_ref().ok_or(Bad)?;
        let w = site.wrap.as_ref().ok_or(Bad)?;
        let observer = &self.probe.deferred.delay.observer;
        let p = &observer.registration;
        let m = &p.append;
        let key = observer.listener()?;
        let heap = &self.probe.heap;
        if self.waiting != Some(site.pending())
            || (site.target.is_none() && p.stage != Stage::Calculating)
            || m.result()? != Value::Int(0)
            || heap.lookup_key(m.table()?, key)? != Some(m.entry()?)
        {
            return Err(Bad);
        }
        m.linked(heap, [a.count, a.first, a.last], a.entry)?;
        m.check_pair(heap, [a.key, a.value], key, p.wrapper.ok_or(Bad)?.0)?;
        let calls = self.calls.get(a.slot..a.slot + 4).ok_or(Bad)?;
        let steps = self.steps.get(a.slot..a.slot + 4).ok_or(Bad)?;
        if calls.contains(&0) || steps.contains(&0) {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider observer_map={}/{} calls={} steps={} lookup={} calls={} steps={} table={} hash_get={} hash_put={}",
            link.file,w.put,calls[0],steps[0],a.lookup,calls[1],steps[1],a.table,a.hash_get,a.hash_put).map_err(|_|Bad)?;
        let Value::Int(count) = heap.value(m.map.ok_or(Bad)?, a.count)? else {
            return Err(Bad);
        };
        writeln!(out,"APK prologue provider observer_insert={}/{} inherited={} calls={} steps={} entry={} ctor={} calls={} steps={} fields={},{} links={},{} count={}",
            link.file,a.insert,a.inherited,calls[2],steps[2],a.entry,a.constructor,calls[3],steps[3],a.key,a.value,a.first,a.last,count).map_err(|_|Bad)?;
        if site.target.is_some() {
            return self.report_observer_target(link, current, out);
        }
        writeln!(
            out,
            "APK prologue provider waiting={}/{} {}->{}{}",
            link.file,
            a.calculate,
            a.owner.escape_default(),
            a.name.escape_default(),
            a.signature.escape_default()
        )
        .map_err(|_| Bad)
    }
}
