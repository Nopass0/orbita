//! The nonempty pass reuses sync, isSynced and size. Each endpoint
//! now calls the signed inherited getter and then the entry override.
use super::*;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Progress {
    #[default]
    Idle,
    Begun,
    Weak,
    Held,
    Owner,
    Checking,
    Map,
    Measuring,
    Count,
    Measured,
    Reading,
    Entry,
    Found,
    Loading,
    Value,
    Loaded,
    Typed,
    Inspected,
    Compared,
    Verified,
    Stored,
    Complete,
}

#[derive(Default)]
pub(super) struct Scan {
    step: Progress,
    returned: Option<Value>,
    count: Option<Value>,
    index: usize,
    states: [Option<Value>; 2],
    current: Option<Value>,
}

impl Scan {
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
        if !(1..=160).contains(&allowance) || *capacity > STEPS || *fuel > *capacity {
            return Err(Bad);
        }
        self.advance(Progress::Idle, Progress::Begun)?;
        let grant = allowance.min(STEPS - *capacity);
        *capacity += grant;
        *fuel += grant;
        Ok(())
    }

    fn inspected(&mut self, state: Value) -> Result<()> {
        if !matches!(state, Value::Object(_)) || self.index >= 2 {
            return Err(Bad);
        }
        self.advance(Progress::Typed, Progress::Inspected)?;
        self.states[self.index] = Some(state);
        self.index += 1;
        Ok(())
    }

    fn compare(&mut self, state: Value) -> Result<()> {
        if self.index != 2 || self.states != [Some(state); 2] || self.count != Some(Value::Int(1)) {
            return Err(Bad);
        }
        self.advance(Progress::Inspected, Progress::Compared)?;
        self.current = Some(state);
        Ok(())
    }

    fn result(&mut self, progress: Progress) -> Result<Value> {
        if self.step != progress {
            return Err(Bad);
        }
        self.returned.take().ok_or(Bad)
    }

    pub(super) fn verified(&self, value: Value) -> Result<i32> {
        if self.step != Progress::Complete
            || self.current != Some(value)
            || self.states != [Some(value); 2]
            || self.index != 2
            || self.returned.is_some()
        {
            return Err(Bad);
        }
        let Value::Int(n) = self.count.ok_or(Bad)? else {
            return Err(Bad);
        };
        Ok(n)
    }
}

impl Event<'_> {
    pub(in super::super::super::super::super) fn resume_registered_sync(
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
        let scan = site
            .cleanup
            .as_ref()
            .and_then(|c| c.scan.as_ref())
            .ok_or(Bad)?;
        let a = site.append.as_ref().ok_or(Bad)?;
        let w = site.wrap.as_ref().ok_or(Bad)?;
        let t = init
            .eager
            .iter()
            .find(|v| v.index == resume.child)
            .and_then(|v| v.activation.as_ref())
            .and_then(|v| v.guard.as_ref())
            .and_then(|v| v.transition.as_ref())
            .ok_or(Bad)?;
        let b = t.observers.as_ref().ok_or(Bad)?;
        let step = if (b.slot..b.slot + 3).contains(&slot) {
            slot - b.slot
        } else if (scan.slot..scan.slot + 3).contains(&slot) {
            slot - scan.slot + 3
        } else {
            return Err(Bad);
        };
        let d = &mut r.probe.deferred.delay;
        let heap = &mut r.probe.heap;
        let (registry, key) = d.observer.verified(
            heap,
            o.fields,
            r.probe.receiver.captured(current)?,
            o.registry,
        )?;
        let reg = &mut d.observer.registration;
        let owner = d.value.ok_or(Bad)?;
        let active = heap.value(registry, t.state)?;
        if d.phase != Phase::Registering
            || reg.stage != Stage::Synchronizing
            || r.probe.guard_owner != Some(resume.child)
            || r.waiting.is_some()
            || !r.probe.sync.finished
            || heap.boolean(registry, t.handling)?
            || heap.boolean(registry, t.pending)?
            || heap.value(registry, t.counter)? != Value::Int(1)
            || reg.target.returned()? != active
        {
            return Err(Bad);
        }
        let map = heap.member(registry, t.observer_map, t.map)?;
        let table = heap.value(map, a.table)?;
        let item = reg.append.indexed(map, table)?;
        let wrapper = reg.wrapper.ok_or(Bad)?.0;
        if heap.lookup_key(table, key)? != Some(item)
            || heap.value(item, a.key)? != key
            || heap.value(item, a.value)? != wrapper
        {
            return Err(Bad);
        }
        let p = &mut reg.scan;
        match (step, op) {
            (
                0,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if field == b.weak && frame.get(receiver)? == registry => {
                p.advance(Progress::Begun, Progress::Weak)?;
                frame.put(dst, heap.value(registry, field)?);
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(b.get)
                && frame.get(args[0])? == heap.value(registry, b.weak)? =>
            {
                let value = heap.weak(frame.get(args[0])?)?;
                r.probe.activation.verify_registry(value, registry)?;
                if value != owner {
                    return Err(Bad);
                }
                p.advance(Progress::Weak, Progress::Held)?;
                frame.result = Some(value);
            }
            (0, Op::Startup(StartupOp::Cast { object, interface }))
                if interface == b.interface && frame.get(object)? == owner =>
            {
                p.advance(Progress::Held, Progress::Owner)?;
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(b.check) && frame.get(args[0])? == registry => {
                p.advance(Progress::Owner, Progress::Checking)?;
                self.provider_frame(state, start, link.slot + b.slot + 1, &[registry])?;
                frame.result = Some(
                    state
                        .discovery
                        .as_mut()
                        .ok_or(Bad)?
                        .probe
                        .deferred
                        .delay
                        .observer
                        .registration
                        .scan
                        .result(Progress::Verified)?,
                );
            }
            (
                1,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if field == t.observer_map && frame.get(receiver)? == registry => {
                let prior = match (p.count, p.index) {
                    (None, 0) => Progress::Checking,
                    (Some(Value::Int(1)), 0) => Progress::Measured,
                    (Some(Value::Int(1)), 1) => Progress::Inspected,
                    _ => return Err(Bad),
                };
                p.advance(prior, Progress::Map)?;
                frame.put(dst, map);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(b.size) && frame.get(args[0])? == map && p.count.is_none() => {
                p.advance(Progress::Map, Progress::Measuring)?;
                self.provider_frame(state, start, link.slot + b.slot + 2, &[map])?;
                frame.result = Some(
                    state
                        .discovery
                        .as_mut()
                        .ok_or(Bad)?
                        .probe
                        .deferred
                        .delay
                        .observer
                        .registration
                        .scan
                        .result(Progress::Measured)?,
                );
            }
            (
                2,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if field == b.field && field == a.count && frame.get(receiver)? == map => {
                let count = heap.value(map, field)?;
                if count != Value::Int(1) {
                    return Err(Bad);
                }
                p.advance(Progress::Measuring, Progress::Count)?;
                p.count = Some(count);
                frame.put(dst, count);
            }
            (2, Op::Return(Some(src))) if Some(frame.get(src)?) == p.count => {
                p.advance(Progress::Count, Progress::Measured)?;
                p.returned = Some(frame.get(src)?);
                return Ok(true);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if frame.get(args[0])? == map
                && p.index < 2
                && id == usize::from(scan.sites[p.index]) =>
            {
                let index = p.index;
                p.advance(Progress::Map, Progress::Reading)?;
                self.provider_frame(state, start, link.slot + scan.slot + index, &[map])?;
                frame.result = Some(
                    state
                        .discovery
                        .as_mut()
                        .ok_or(Bad)?
                        .probe
                        .deferred
                        .delay
                        .observer
                        .registration
                        .scan
                        .result(Progress::Found)?,
                );
            }
            (
                3 | 4,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if frame.get(receiver)? == map
                && p.index == step - 3
                && field == [a.first, a.last][step - 3] =>
            {
                let entry = heap.value(map, field)?;
                if entry != item {
                    return Err(Bad);
                }
                p.advance(Progress::Reading, Progress::Entry)?;
                frame.put(dst, entry);
            }
            (3 | 4, Op::Return(Some(src))) if p.index == step - 3 && frame.get(src)? == item => {
                p.advance(Progress::Entry, Progress::Found)?;
                p.returned = Some(frame.get(src)?);
                return Ok(true);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(scan.sites[2]) && frame.get(args[0])? == item => {
                p.advance(Progress::Found, Progress::Loading)?;
                self.provider_frame(state, start, link.slot + scan.slot + 2, &[item])?;
                frame.result = Some(
                    state
                        .discovery
                        .as_mut()
                        .ok_or(Bad)?
                        .probe
                        .deferred
                        .delay
                        .observer
                        .registration
                        .scan
                        .result(Progress::Loaded)?,
                );
            }
            (
                5,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if frame.get(receiver)? == item && field == a.value => {
                p.advance(Progress::Loading, Progress::Value)?;
                frame.put(dst, heap.member(item, field, site.wrapper)?);
            }
            (5, Op::Return(Some(src))) if frame.get(src)? == wrapper => {
                p.advance(Progress::Value, Progress::Loaded)?;
                p.returned = Some(frame.get(src)?);
                return Ok(true);
            }
            (1, Op::Startup(StartupOp::Cast { object, interface }))
                if frame.get(object)? == wrapper && interface == site.wrapper =>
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
            ) if frame.get(receiver)? == wrapper && field == w.fields[1] => {
                let value = heap.value(wrapper, field)?;
                p.inspected(value)?;
                frame.put(dst, value);
            }
            (
                1,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if frame.get(receiver)? == registry && field == t.state => {
                p.compare(active)?;
                frame.put(dst, active);
            }
            (1, Op::Return(Some(src))) if frame.get(src)? == Value::Int(1) => {
                p.advance(Progress::Compared, Progress::Verified)?;
                p.returned = Some(frame.get(src)?);
                return Ok(true);
            }
            (0 | 1, Op::Result(dst)) => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            (
                0,
                Op::Field {
                    store: true,
                    actor,
                    register,
                    field,
                },
            ) if field == t.pending
                && frame.get(actor)? == registry
                && frame.get(register)? == Value::Int(0) =>
            {
                p.advance(Progress::Verified, Progress::Stored)?;
                heap.replace(registry, field, Value::Int(0), frame.get(register)?)?;
            }
            (0, Op::Return(None)) => {
                p.advance(Progress::Stored, Progress::Complete)?;
                p.verified(active)?;
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_sync_needs_both_endpoints_and_the_registry_state() {
        let a = Value::Object(3);
        let b = Value::Object(4);
        let mut scan = Scan {
            step: Progress::Typed,
            count: Some(Value::Int(1)),
            ..Default::default()
        };
        scan.inspected(a).unwrap();
        assert!(scan.compare(a).is_err());
        scan.step = Progress::Typed;
        scan.inspected(b).unwrap();
        assert!(scan.compare(a).is_err());
        assert!(scan.compare(b).is_err());
        scan.states[1] = Some(a);
        assert!(scan.compare(b).is_err());
        scan.compare(a).unwrap();
        assert!(scan.verified(a).is_err());
        scan.step = Progress::Complete;
        assert!(scan.verified(b).is_err());
        assert_eq!(scan.verified(a), Ok(1));
    }
}
