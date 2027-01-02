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
#[derive(Default)]
pub(super) struct Chain {
    pub(super) calls: usize,
    steps: usize,
    started: Vec<Started>,
    pending: Option<Definition>,
    map: Option<map_init::State>,
}
impl Chain {
    pub(super) fn completed(&self) -> usize {
        self.map.as_ref().map_or(0, map_init::State::completed)
    }
    pub(super) fn entered(&self) -> usize {
        self.started.len() + usize::from(self.map.is_some()) + self.completed()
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
            state.validate(body)?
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
        Ok(())
    }
}

impl Event<'_> {
    pub(super) fn activate_format(&mut self, body: &Inherited, app: usize) -> Result<Chain> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let mut run = Chain::default();
        for entry in &plan.entries {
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
        }
        run.pending = Some(plan.map.definition);
        if plan.map.init.is_some() {
            run.map = Some(self.start_map(body, app)?)
        }
        run.validate(body)?;
        Ok(run)
    }
}
