//! A new-instance must initialize the requested class and its superclass
//! before it may publish an object reference. These activations share the
//! authenticated application image and the caller's remaining fuel.
use super::*;
use alloc::collections::BTreeMap;

#[path = "opening_map_init.rs"]
mod map_init;

type Definition = (u16, u16, u16);

struct Started {
    method: Definition,
    request: u16,
    fields: BTreeMap<u16, StaticValue>,
}
struct Requested {
    payload: map_init::Payload,
    capacity: i32,
    constructor: Definition,
}
#[derive(Default)]
pub(super) struct Chain {
    pub(super) calls: usize,
    steps: usize,
    started: Vec<Started>,
    pending: Option<Definition>,
    map: Option<map_init::State>,
    requested: Option<Requested>,
}
impl Chain {
    pub(super) fn completed(&self) -> usize {
        self.map.as_ref().map_or(0, map_init::State::completed)
    }
    pub(super) fn entered(&self) -> usize {
        self.started.len() + self.map.as_ref().map_or(0, map_init::State::entered)
    }
    pub(super) fn total_calls(&self) -> usize {
        self.calls + self.map.as_ref().map_or(0, map_init::State::total_calls)
    }
    pub(super) fn validate(&self, body: &Inherited) -> Result<()> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        if self.calls == 0
            || self.steps < self.calls
            || self.started.len() != plan.entries.len()
            || self.pending != Some(plan.map.definition)
            || self.map.is_some() != plan.map.init.is_some()
        {
            return Err(Bad);
        }
        if let Some(state) = &self.map {
            state.validate(body)?;
        }
        match (self.map.as_ref().and_then(|m| m.returned), &self.requested) {
            (Some(method), Some(request)) => {
                let (file, ty, clinit) = plan.map.definition;
                if method != clinit
                    || request.constructor != (file, ty, plan.map.constructor)
                    || Some(request.capacity) != plan.entries[1].capacity()
                    || request.payload.count()?
                        != plan.map.init.as_ref().ok_or(Bad)?.layout.map_fields
                    || !request.payload.empty()?
                {
                    return Err(Bad);
                }
            }
            (None, None) => {}
            _ => return Err(Bad),
        }
        for (active, link) in self.started.iter().zip(&plan.entries) {
            if active.method != link.definition
                || active.request != link.allocation
                || active.fields != link.defaults
                || active.fields.get(&link.field) != Some(&StaticValue::Null)
            {
                return Err(Bad);
            }
        }
        Ok(())
    }
    pub(super) fn report(&self, body: &Inherited, out: &mut dyn core::fmt::Write) -> Result<()> {
        self.validate(body)?;
        let [format, cache] = self.started.as_slice() else {
            return Err(Bad);
        };
        let map = self.pending.ok_or(Bad)?;
        writeln!(out,"APK prologue format_init entered={}/{} fields={} request={} parent={}/{} fields={} request={} calls={} steps={} target={}/{}",
            format.method.0,format.method.2,format.fields.len(),format.request,cache.method.0,cache.method.2,cache.fields.len(),
            cache.request,self.calls,self.steps,map.0,map.2).map_err(|_|Bad)?;
        if let Some(state) = &self.map {
            state.report(body, out)?
        }
        if let Some(request) = &self.requested {
            let (file, ty, method) = request.constructor;
            writeln!(
                out,
                "APK prologue map_object allocated={}/{} slots={} capacity={} waiting={}/{}",
                file,
                ty,
                request.payload.count()?,
                request.capacity,
                file,
                method
            )
            .map_err(|_| Bad)?
        }
        Ok(())
    }
}

impl Event<'_> {
    pub(super) fn activate_format(&mut self, body: &Inherited, app: usize) -> Result<Chain> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let mut run = Chain::default();
        for (index, entry) in plan.entries.iter().enumerate() {
            let fields = entry.defaults.clone();
            let mut active = self.enter_linked(body, app, entry.key(), &[])?;
            let (op, cost) = active.step(self)?;
            run.calls += 1;
            run.steps += cost;
            let Op::Startup(StartupOp::Allocate { kind, dst }) = op else {
                return Err(Bad);
            };
            if kind != entry.allocation
                || active.frame.regs[usize::from(dst)].is_some()
                || fields.get(&entry.field) != Some(&StaticValue::Null)
                || run.started.iter().any(|s| s.method == entry.definition)
            {
                return Err(Bad);
            }
            run.started.push(Started {
                method: entry.definition,
                request: kind,
                fields,
            });
            if index == 1 {
                run.pending = Some(plan.map.definition);
                if let Some(link) = &plan.map.init {
                    let state = self.start_map(body, app)?;
                    if state.returned.is_some() {
                        let payload = map_init::Payload::new(link.layout.map_fields)?;
                        active.frame.put(dst, Value::ConcurrentMap);
                        let (op, cost) = active.step(self)?;
                        run.calls += 1;
                        run.steps += cost;
                        let Op::Invoke {
                            target: Call::Local(id),
                            args,
                            argc: 2,
                        } = op
                        else {
                            return Err(Bad);
                        };
                        let Value::Int(capacity) = active.frame.get(args[1])? else {
                            return Err(Bad);
                        };
                        if id != usize::from(entry.constructor)
                            || active.frame.get(args[0])? != Value::ConcurrentMap
                            || Some(capacity) != entry.capacity()
                        {
                            return Err(Bad);
                        }
                        let (file, ty, _) = plan.map.definition;
                        run.requested = Some(Requested {
                            payload,
                            capacity,
                            constructor: (file, ty, plan.map.constructor),
                        });
                    }
                    run.map = Some(state);
                }
            }
        }
        run.validate(body)?;
        Ok(run)
    }
}
