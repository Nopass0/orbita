//! new-instance initializes the target class and its ancestors before it
//! may publish the object. All frames use the authenticated application
//! image, the same execution context and the caller's remaining fuel.
use super::*;
use alloc::collections::BTreeMap;

#[path = "opening_cache_ctor.rs"]
mod cache;
#[path = "opening_map_ctor.rs"]
mod constructor;
#[path = "opening_formatter.rs"]
mod formatter;
#[path = "opening_map_init.rs"]
mod map_init;
use map_init::Cell;
type Definition = (u16, u16, u16);

struct Started {
    method: Definition,
    request: u16,
    fields: BTreeMap<u16, Cell>,
    returned: Option<u16>,
}
struct Requested {
    payload: map_init::Payload,
    receiver: Value,
    capacity: i32,
    constructor: Definition,
    build: Option<constructor::Construction>,
}
#[derive(Default)]
pub(super) struct Chain {
    calls: usize,
    steps: usize,
    started: Vec<Started>,
    target: Option<Definition>,
    map: Option<map_init::State>,
    requested: Option<Requested>,
    instance: Option<cache::Instance>,
    call: Option<formatter::Formatting>,
    file: Option<alloc::boxed::Box<formatter::Formatting>>,
}
impl Chain {
    pub(super) fn file_result(&self) -> Option<Value> {
        self.file.as_ref().and_then(|call| call.result())
    }
    pub(super) fn file_report(
        &self,
        body: &Inherited,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        self.file.as_ref().ok_or(Bad)?.repeated_report(body, out)
    }
    pub(super) fn format_result(&self) -> Option<Value> {
        self.call.as_ref().and_then(formatter::Formatting::result)
    }
    fn constructor(&self) -> Option<&constructor::Construction> {
        self.requested.as_ref().and_then(|r| r.build.as_ref())
    }
    pub(super) fn completed(&self) -> usize {
        self.file.as_ref().map_or(0, |f| f.completed())
            + self.map.as_ref().map_or(0, map_init::State::completed)
            + self
                .call
                .as_ref()
                .map_or(0, formatter::Formatting::completed)
            + self.instance.as_ref().map_or(0, cache::Instance::completed)
            + self
                .constructor()
                .map_or(0, constructor::Construction::completed)
            + self.started.iter().filter(|s| s.returned.is_some()).count()
    }
    pub(super) fn entered(&self) -> usize {
        self.started.len()
            + self.file.as_ref().map_or(0, |f| f.entered())
            + self.call.as_ref().map_or(0, formatter::Formatting::entered)
            + self.instance.as_ref().map_or(0, cache::Instance::completed)
            + self.map.as_ref().map_or(0, map_init::State::entered)
            + self
                .constructor()
                .map_or(0, constructor::Construction::completed)
    }
    pub(super) fn total_calls(&self) -> usize {
        self.calls
            + self.call.as_ref().map_or(0, |f| f.calls)
            + self.file.as_ref().map_or(0, |f| f.calls)
            + self.map.as_ref().map_or(0, map_init::State::total_calls)
            + self.constructor().map_or(0, |s| s.calls)
            + self
                .instance
                .as_ref()
                .map_or(0, cache::Instance::total_calls)
    }
    fn step(&mut self, event: &mut Event<'_>, active: &mut linked::Active<'_>) -> Result<Op> {
        let (op, cost) = active.step(event)?;
        self.calls += 1;
        self.steps += cost;
        Ok(op)
    }
    pub(super) fn validate(&self, body: &Inherited) -> Result<()> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        if self.calls == 0
            || self.steps < self.calls
            || self.started.len() != plan.entries.len()
            || self.target != Some(plan.map.definition)
            || self.map.is_some() != plan.map.init.is_some()
        {
            return Err(Bad);
        }
        if let Some(state) = &self.map {
            state.validate(body)?
        }
        match (self.map.as_ref(), &self.requested) {
            (Some(state), Some(request)) => {
                let (file, ty, clinit) = plan.map.definition;
                let link = plan.map.init.as_ref().ok_or(Bad)?;
                if state.returned != Some(clinit)
                    || request.constructor != (file, ty, plan.map.constructor)
                    || Some(request.capacity) != plan.entries[1].capacity()
                    || request.receiver != Value::ConcurrentMap(0)
                    || request.payload.count()? != link.layout.map_fields
                    || request.build.is_some() != link.build.is_some()
                {
                    return Err(Bad);
                }
                if let Some(build) = &request.build {
                    build.validate(body, state, request)?
                } else if !request.payload.empty()? {
                    return Err(Bad);
                }
            }
            (_, None) if self.map.as_ref().is_none_or(|m| m.returned.is_none()) => {}
            _ => return Err(Bad),
        }
        if self.call.is_some() != plan.dispatch.is_some() {
            return Err(Bad);
        }
        if let Some(call) = &self.call {
            call.validate(body, self)?
        }
        if let Some(file) = &self.file {
            if self.format_result().is_none() || file.result().is_none() {
                return Err(Bad);
            }
            file.validate(body, self)?;
        }
        if self.instance.is_some() != plan.cache.is_some() {
            return Err(Bad);
        }
        if let Some(cache) = &self.instance {
            cache.validate(body, self)?
        }
        for (index, (active, link)) in self.started.iter().zip(&plan.entries).enumerate() {
            let completed = if index == 0 {
                self.instance.as_ref().map(|c| c.receiver)
            } else {
                self.requested
                    .as_ref()
                    .filter(|r| r.build.is_some())
                    .map(|r| r.receiver)
            };
            if active.method != link.definition
                || active.request != link.allocation
                || active.fields.len() != link.defaults.len()
                || active.returned != completed.map(|_| link.definition.2)
            {
                return Err(Bad);
            }
            for (&field, &initial) in &link.defaults {
                let value = if field == link.field
                    && let Some(value) = completed
                {
                    Cell::Reference(value)
                } else {
                    Cell::Initial(initial)
                };
                if active.fields.get(&field) != Some(&value) {
                    return Err(Bad);
                }
            }
        }
        Ok(())
    }
    pub(super) fn report(&self, body: &Inherited, out: &mut dyn core::fmt::Write) -> Result<()> {
        self.validate(body)?;
        let [format, cache] = self.started.as_slice() else {
            return Err(Bad);
        };
        let map = self.target.ok_or(Bad)?;
        writeln!(out,"APK prologue format_init entered={}/{} fields={} request={} parent={}/{} fields={} request={} calls={} steps={} target={}/{}",
            format.method.0,format.method.2,format.fields.len(),format.request,cache.method.0,cache.method.2,cache.fields.len(),
            cache.request,self.calls,self.steps,map.0,map.2).map_err(|_|Bad)?;
        if let Some(state) = &self.map {
            state.report(body, out)?
        }
        if let Some(request) = &self.requested {
            if let Some(build) = &request.build {
                build.report(request, out)?;
                let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
                writeln!(
                    out,
                    "APK prologue cache_class returned={}/{} field={} next_allocation={}/{}",
                    cache.method.0,
                    cache.returned.ok_or(Bad)?,
                    plan.entries[1].field,
                    format.method.0,
                    format.request
                )
                .map_err(|_| Bad)?;
                if let Some(instance) = &self.instance {
                    instance.report(body, out)?;
                    writeln!(
                        out,
                        "APK prologue format_class returned={}/{} field={} next_call={}/{}",
                        format.method.0,
                        format.returned.ok_or(Bad)?,
                        plan.entries[0].field,
                        plan.source.0,
                        plan.source.2
                    )
                    .map_err(|_| Bad)?;
                    if let Some(call) = &self.call {
                        call.report(body, out)?
                    }
                }
            } else {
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
        }
        Ok(())
    }
}

impl Event<'_> {
    fn activate_map(
        &mut self,
        body: &Inherited,
        app: usize,
        run: &mut Chain,
        active: &mut linked::Active<'_>,
        dst: u8,
    ) -> Result<()> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let entry = &plan.entries[1];
        run.target = Some(plan.map.definition);
        let Some(link) = &plan.map.init else {
            return Ok(());
        };
        let state = self.start_map(body, app)?;
        if state.returned.is_some() {
            let payload = map_init::Payload::new(link.layout.map_fields)?;
            let receiver = Value::ConcurrentMap(0);
            active.frame.put(dst, receiver);
            let Op::Invoke {
                target: Call::Local(id),
                args,
                argc: 2,
            } = run.step(self, active)?
            else {
                return Err(Bad);
            };
            let Value::Int(capacity) = active.frame.get(args[1])? else {
                return Err(Bad);
            };
            if id != usize::from(entry.constructor)
                || active.frame.get(args[0])? != receiver
                || Some(capacity) != entry.capacity()
            {
                return Err(Bad);
            }
            let (file, ty, _) = plan.map.definition;
            let mut request = Requested {
                payload,
                receiver,
                capacity,
                constructor: (file, ty, plan.map.constructor),
                build: None,
            };
            if link.build.is_some() {
                request.build = Some(self.construct_map(body, app, &state, &request)?);
                let Op::Startup(StartupOp::Store {
                    src,
                    field,
                    opcode: 0x69,
                }) = run.step(self, active)?
                else {
                    return Err(Bad);
                };
                let slot = run
                    .started
                    .get_mut(1)
                    .and_then(|s| s.fields.get_mut(&field))
                    .ok_or(Bad)?;
                if field != entry.field
                    || *slot != Cell::Initial(StaticValue::Null)
                    || active.frame.get(src)? != receiver
                {
                    return Err(Bad);
                }
                *slot = Cell::Reference(receiver);
                if !matches!(run.step(self, active)?, Op::Return(None)) {
                    return Err(Bad);
                }
                run.started[1].returned = Some(entry.definition.2);
            }
            run.requested = Some(request);
        }
        run.map = Some(state);
        Ok(())
    }
    pub(super) fn activate_format(
        &mut self,
        body: &Inherited,
        app: usize,
        params: [Value; 2],
    ) -> Result<Chain> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let mut run = Chain::default();
        let mut outer = None;
        for (index, entry) in plan.entries.iter().enumerate() {
            let mut active = self.enter_linked(body, app, entry.key(), &[])?;
            let Op::Startup(StartupOp::Allocate { kind, dst }) = run.step(self, &mut active)?
            else {
                return Err(Bad);
            };
            if kind != entry.allocation
                || active.frame.regs[usize::from(dst)].is_some()
                || entry.defaults.get(&entry.field) != Some(&StaticValue::Null)
                || run.started.iter().any(|s| s.method == entry.definition)
            {
                return Err(Bad);
            }
            run.started.push(Started {
                method: entry.definition,
                request: kind,
                fields: entry
                    .defaults
                    .iter()
                    .map(|(&field, &value)| (field, Cell::Initial(value)))
                    .collect(),
                returned: None,
            });
            if index == 1 {
                self.activate_map(body, app, &mut run, &mut active, dst)?
            } else {
                outer = Some((active, dst))
            }
        }
        if plan.cache.is_some() {
            let (mut active, dst) = outer.ok_or(Bad)?;
            self.create_cache(body, app, &mut run, &mut active, dst)?
        }
        if plan.dispatch.is_some() {
            run.call = Some(self.call_formatter(body, app, &run, params)?)
        }
        run.validate(body)?;
        Ok(run)
    }
}

impl Event<'_> {
    pub(super) fn file_formatter(
        &mut self,
        body: &Inherited,
        app: usize,
        chain: &mut Chain,
        params: [Value; 2],
    ) -> Result<Value> {
        if chain.file.is_some() || chain.format_result().is_none() {
            return Err(Bad);
        }
        chain.validate(body)?;
        let next = self.call_formatter(body, app, chain, params)?;
        let value = next.result().ok_or(Bad)?;
        chain.file = Some(alloc::boxed::Box::new(next));
        chain.validate(body)?;
        Ok(value)
    }
}
