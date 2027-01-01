//! Use the checked listener type chain to select the real adapter branch.
//! Its two references and the enclosing state become visible only after
//! each corresponding signed constructor has returned.
use super::*;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Step {
    #[default]
    New,
    Base,
    Caches,
    Factory,
    Allocated,
    Building,
    Adapted,
    Returned,
    Stored,
    Initialized,
    Finished,
}

#[derive(Default)]
pub(super) struct Wrap {
    step: Step,
    adapter: Option<Value>,
    caches: [Option<Value>; 2],
    created: usize,
    published: usize,
    tests: usize,
    captures: usize,
}

impl Wrap {
    pub(super) fn adapter(&self) -> Result<Value> {
        self.adapter.ok_or(Bad)
    }
    fn advance(&mut self, from: Step, to: Step) -> Result<()> {
        if self.step != from {
            return Err(Bad);
        }
        self.step = to;
        Ok(())
    }
    pub(super) fn verify(
        &self,
        heap: &heap::Heap,
        object: Value,
        listener: Value,
        state: Value,
        fields: [u16; 2],
        captures: [u16; 2],
    ) -> Result<()> {
        let adapter = self.adapter()?;
        if self.step != Step::Finished
            || self.tests != 2
            || self.captures != 2
            || self.published != 2
            || heap.value(object, fields[0])? != adapter
            || heap.value(object, fields[1])? != state
            || heap.value(adapter, captures[0])? != listener
            || heap.value(adapter, captures[1])? != Value::Int(0)
        {
            return Err(Bad);
        }
        Ok(())
    }
}

impl Event<'_> {
    pub(super) fn resume_wrap_service(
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
        let a = site.wrap.as_ref().ok_or(Bad)?;
        let d = &mut r.probe.deferred.delay;
        let heap = &mut r.probe.heap;
        let (_, listener) = d.observer.verified(
            heap,
            o.fields,
            r.probe.receiver.captured(current)?,
            o.registry,
        )?;
        let reg = &mut d.observer.registration;
        if d.phase != Phase::Registering
            || reg.stage != Stage::Constructing
            || o.object_init != a.parent
            || r.waiting.is_some()
        {
            return Err(Bad);
        }
        let object = reg.wrapper.ok_or(Bad)?.0;
        let initial = reg.initial.ok_or(Bad)?;
        let p = &mut reg.wrap;
        let n = slot.checked_sub(a.slot).ok_or(Bad)?;
        match (n, op) {
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == a.parent as usize
                && frame.get(args[0])? == object
                && heap.current(site.constructor)? == Some(object) =>
            {
                p.advance(Step::New, Step::Base)?;
                heap.platform(site.wrapper, "Ljava/lang/Object;", &[object])?;
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == a.factory as usize && frame.get(args[0])? == listener => {
                p.advance(Step::Base, Step::Caches)?;
                heap.begin_caches(a.clinit, a.constants)?;
                self.provider_frame(state, start, link.slot + a.slot + 1, &[])?;
                let probe = &mut state.discovery.as_mut().ok_or(Bad)?.probe;
                let p = &mut probe.deferred.delay.observer.registration.wrap;
                for (index, field) in a.caches.iter().enumerate() {
                    if Some(probe.heap.read(a.clinit, *field)?) != p.caches[index] {
                        return Err(Bad);
                    }
                }
                p.advance(Step::Caches, Step::Factory)?;
                self.provider_frame(state, start, link.slot + a.slot + 2, &[listener])?;
                let p = &state
                    .discovery
                    .as_ref()
                    .ok_or(Bad)?
                    .probe
                    .deferred
                    .delay
                    .observer
                    .registration
                    .wrap;
                if p.step != Step::Returned {
                    return Err(Bad);
                }
                frame.result = Some(p.adapter()?);
            }
            (1, Op::Startup(StartupOp::Allocate { dst, kind }))
                if kind == a.hashmap && p.step == Step::Caches && p.created == p.published =>
            {
                let cache = p.caches.get_mut(p.created).ok_or(Bad)?;
                if cache.is_some() {
                    return Err(Bad);
                }
                let map = heap.allocate(kind)?;
                *cache = Some(map);
                frame.put(dst, map);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == a.create_map as usize && p.step == Step::Caches => {
                let map = frame.get(args[0])?;
                if *p.caches.get(p.created).ok_or(Bad)? != Some(map) {
                    return Err(Bad);
                }
                heap.platform(a.hashmap, "Ljava/util/HashMap;", &[map])?;
                p.created += 1;
            }
            (
                1,
                Op::Startup(StartupOp::Store {
                    field,
                    src,
                    opcode: 0x69,
                }),
            ) if p.created == p.published + 1 && p.step == Step::Caches => {
                let map = frame.get(src)?;
                if *a.caches.get(p.published).ok_or(Bad)? != field
                    || *p.caches.get(p.published).ok_or(Bad)? != Some(map)
                {
                    return Err(Bad);
                }
                heap.publish(field, map)?;
                p.published += 1;
            }
            (1, Op::Return(None))
                if p.created == 2 && p.published == 2 && p.caches[0] != p.caches[1] =>
            {
                heap.finish(a.clinit)?;
                return Ok(true);
            }
            (
                2,
                Op::Startup(StartupOp::Implements {
                    dst,
                    object,
                    interface,
                }),
            ) if p.step == Step::Factory && frame.get(object)? == listener => {
                if [a.event, a.full].get(p.tests) != Some(&interface) {
                    return Err(Bad);
                }
                frame.put(
                    dst,
                    Value::Int(i32::from(a.interfaces.contains(&interface))),
                );
                p.tests += 1;
            }
            (2, Op::Startup(StartupOp::Allocate { dst, kind }))
                if kind == a.adapter && p.tests == 2 =>
            {
                p.advance(Step::Factory, Step::Allocated)?;
                let adapter = heap.allocate(kind)?;
                p.adapter = Some(adapter);
                frame.put(dst, adapter);
            }
            (2, Op::Startup(StartupOp::Cast { object, interface }))
                if interface == a.full
                    && a.interfaces.contains(&interface)
                    && frame.get(object)? == listener
                    && p.step == Step::Allocated => {}
            (
                2,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 3,
                    args,
                },
            ) if id == a.constructor as usize
                && frame.get(args[0])? == p.adapter()?
                && frame.get(args[1])? == listener
                && frame.get(args[2])? == Value::Int(0) =>
            {
                p.advance(Step::Allocated, Step::Building)?;
                let adapter = p.adapter()?;
                heap.enter(a.constructor, Some(adapter))?;
                self.provider_frame(
                    state,
                    start,
                    link.slot + a.slot + 3,
                    &[adapter, listener, frame.get(args[2])?],
                )?;
            }
            (
                3,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == a.parent as usize
                && p.step == Step::Building
                && frame.get(args[0])? == p.adapter()?
                && heap.current(a.constructor)? == Some(p.adapter()?) =>
            {
                heap.platform(a.adapter, "Ljava/lang/Object;", &[p.adapter()?])?;
            }
            (
                3,
                Op::Field {
                    store: true,
                    register,
                    actor,
                    field,
                },
            ) if p.step == Step::Building && frame.get(actor)? == p.adapter()? => {
                let value = frame.get(register)?;
                if a.captures.get(p.captures) != Some(&field)
                    || [listener, Value::Int(0)].get(p.captures) != Some(&value)
                {
                    return Err(Bad);
                }
                heap.put(p.adapter()?, field, value)?;
                p.captures += 1;
            }
            (3, Op::Return(None)) if p.captures == 2 => {
                p.advance(Step::Building, Step::Adapted)?;
                heap.finish(a.constructor)?;
                return Ok(true);
            }
            (2, Op::Return(Some(src))) if frame.get(src)? == p.adapter()? => {
                p.advance(Step::Adapted, Step::Returned)?;
                return Ok(true);
            }
            (0, Op::Result(dst)) if p.step == Step::Returned => {
                let value = frame.result.take().ok_or(Bad)?;
                if value != p.adapter()? {
                    return Err(Bad);
                }
                frame.put(dst, value);
            }
            (
                0,
                Op::Field {
                    store: true,
                    register,
                    actor,
                    field,
                },
            ) if frame.get(actor)? == object && heap.current(site.constructor)? == Some(object) => {
                let value = frame.get(register)?;
                if field == a.fields[0] && value == p.adapter()? {
                    p.advance(Step::Returned, Step::Stored)?;
                } else if field == a.fields[1] && value == initial {
                    p.advance(Step::Stored, Step::Initialized)?;
                } else {
                    return Err(Bad);
                }
                heap.put(object, field, value)?;
            }
            (0, Op::Return(None)) => {
                p.advance(Step::Initialized, Step::Finished)?;
                heap.finish(site.constructor)?;
                p.verify(heap, object, listener, initial, a.fields, a.captures)?;
                reg.stage = Stage::Wrapped;
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(super) fn report_observer_wrap(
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
        let w = site.wrap.as_ref().ok_or(Bad)?;
        let observer = &self.probe.deferred.delay.observer;
        let p = &observer.registration;
        // Each continuation checks its own terminal stage. A linked
        // insertion also validates the entry, its index and all later calls.
        if self.waiting != Some(site.pending())
            || (site.append.is_none() && p.stage != Stage::Inserting)
        {
            return Err(Bad);
        }
        p.wrap.verify(
            &self.probe.heap,
            p.wrapper.ok_or(Bad)?.0,
            observer.listener()?,
            p.dispatch.final_state(p.initial.ok_or(Bad)?)?,
            w.fields,
            w.captures,
        )?;
        let calls = self.calls.get(w.slot..w.slot + 4).ok_or(Bad)?;
        let steps = self.steps.get(w.slot..w.slot + 4).ok_or(Bad)?;
        if calls.contains(&0) || steps.contains(&0) {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider observer_wrapper={}/{} calls={} steps={} clinit={} calls={} steps={} caches={},{} factory={} calls={} steps={} event={} full={}",
            link.file,site.constructor,calls[0],steps[0],w.clinit,calls[1],steps[1],w.caches[0],w.caches[1],w.factory,calls[2],steps[2],w.event,w.full).map_err(|_|Bad)?;
        writeln!(out,"APK prologue provider observer_adapter={}/{} ctor={} calls={} steps={} captures={},{} fields={},{}",
            link.file,w.adapter,w.constructor,calls[3],steps[3],w.captures[0],w.captures[1],w.fields[0],w.fields[1]).map_err(|_|Bad)?;
        if site.append.is_some() {
            return self.report_observer_map(link, current, out);
        }
        writeln!(
            out,
            "APK prologue provider waiting={}/{} {}->{}{}",
            link.file,
            w.put,
            w.map.escape_default(),
            w.name.escape_default(),
            w.signature.escape_default()
        )
        .map_err(|_| Bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_observer_caches_are_distinct_and_private_until_static_return() {
        let mut heap = heap::Heap::default();
        let constants = [(101, 1), (102, 2)];
        assert!(heap.begin_caches(8, [(101, 1), (101, 2)]).is_err());
        heap.begin_caches(8, constants).unwrap();
        assert!(heap.read(8, 101).is_err());
        let first = heap.allocate(10).unwrap();
        let second = heap.allocate(10).unwrap();
        assert_ne!(first, second);
        assert!(heap.publish(103, first).is_err());
        heap.platform(10, "Ljava/util/HashMap;", &[first]).unwrap();
        heap.platform(10, "Ljava/util/HashMap;", &[second]).unwrap();
        heap.publish(103, first).unwrap();
        assert!(heap.publish(103, second).is_err());
        heap.publish(104, second).unwrap();
        assert!(heap.read(8, 104).is_err());
        heap.finish(8).unwrap();
        assert_eq!(heap.read(8, 101), Ok(Value::Int(1)));
        assert_eq!(heap.read(8, 102), Ok(Value::Int(2)));
        assert_eq!(heap.read(8, 103), Ok(first));
        assert_eq!(heap.read(8, 104), Ok(second));
        assert!(heap.begin_caches(8, constants).is_err());
        assert!(heap.begin_caches(9, constants).is_err());
    }
}
