//! A first read suspends its caller in Application.onCreate. Only the
//! linked holder can write these cells. The Context read always resolves
//! through this event's previously published Application field.
use super::*;
use crate::dex::{Access, SettingsField};
use alloc::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Initialization {
    pub(super) calls: usize,
    steps: usize,
    reads: usize,
    writes: usize,
    cells: BTreeMap<u16, Value>,
    last: Option<usize>,
    request: Option<u16>,
}

impl Initialization {
    pub(super) fn validate(&self, body: &Inherited) -> Result<()> {
        let settings = &body.settings;
        if self.calls == 0
            || self.steps < self.calls
            || self.last != Some(settings.open_site)
            || self.reads == 0
            || self.writes < self.cells.len()
            || !self.cells.contains_key(&body.setup.flag)
            || !self
                .request
                .and_then(|key| settings.text.get(&key))
                .is_some_and(|name| preferences::key(name))
        {
            return Err(Bad);
        }
        Ok(())
    }

    pub(super) fn report(&self, body: &Inherited, out: &mut dyn core::fmt::Write) -> Result<()> {
        let setup = &body.setup;
        let settings = &body.settings;
        writeln!(out,"APK prologue settings entered=1/{} units={} ops={} calls={} steps={} completed=false stores={} cells={} context={} reads={} mode=0 waiting=1/{} Landroid/content/Context;->getSharedPreferences(Ljava/lang/String;I)Landroid/content/SharedPreferences;",
            setup.initializer,settings.units,body.holder()?.ops.len(),self.calls,self.steps,self.writes,self.cells.len(),setup.context,self.reads,settings.open).map_err(|_|Bad)
    }

    fn access(
        &mut self,
        body: &Inherited,
        field: u16,
        register: u8,
        store: bool,
        frame: &mut Frame,
    ) -> Result<()> {
        let settings = &body.settings;
        let kind = settings.fields.get(&field).ok_or(Bad)?;
        if store {
            let value = frame.get(register)?;
            match (kind, value) {
                (SettingsField::Int, Value::Int(_))
                | (SettingsField::Boolean, Value::Int(0 | 1)) => {}
                (SettingsField::Text, Value::String(id)) if settings.text.contains_key(&id) => {}
                _ => return Err(Bad),
            }
            self.cells.insert(field, value);
            self.writes += 1;
        } else {
            frame.put(register, *self.cells.get(&field).ok_or(Bad)?);
        }
        Ok(())
    }
}

impl Event<'_> {
    pub(super) fn begin_settings(
        &mut self,
        body: &Inherited,
        app: usize,
        owner: usize,
    ) -> Result<Initialization> {
        if self.phase != Phase::SuperCreated || self.opening.is_some() {
            return Err(Bad);
        }
        let setup = &body.setup;
        let index = self
            .plan
            .fields
            .iter()
            .position(|s| s.owner == owner && s.field == setup.context)
            .ok_or(Bad)?;
        let settings = &body.settings;
        let method = body.holder()?;
        let mut frame = Frame::from_methods(&body.methods, 1, &[])?;
        frame.method = app.checked_add(1).ok_or(Bad)?;
        let registers = usize::from(method.registers);
        let mut prior = vec![None; registers];
        let mut run = Initialization::default();
        let grant = method
            .ops
            .len()
            .min(STEPS.checked_sub(self.capacity).ok_or(Bad)?);
        self.capacity += grant;
        self.fuel += grant;
        loop {
            if self.fuel == 0 {
                return Err(Error::Budget);
            }
            let from = frame.ip;
            let before = self.fuel;
            prior.copy_from_slice(&frame.regs[..registers]);
            frame.service(self.image, self.executor, method.registers, &mut self.fuel)?;
            self.checked_context()?;
            let writes = changed_registers(&prior, &frame.regs[..registers]);
            let cost = before.checked_sub(self.fuel).ok_or(Bad)?;
            if !settings.allows(setup.initializer, from, frame.ip, cost, writes)
                || frame.result.is_some()
            {
                return Err(Bad);
            }
            let op = *method.ops.get(frame.ip).ok_or(Bad)?;
            run.last = Some(frame.ip);
            run.steps += cost;
            run.calls += 1;
            frame.ip += 1;
            match op {
                Op::SettingsField {
                    field,
                    register,
                    store,
                } => run.access(body, field, register, store, &mut frame)?,
                Op::Label(register, id) if settings.text.contains_key(&id) => {
                    frame.put(register, Value::String(id))
                }
                Op::SettingsContext { field, register } if field == setup.context => {
                    if self.fields.get(index) != Some(&StaticValue::Application) {
                        return Err(Bad);
                    }
                    frame.put(register, Value::Application);
                    run.reads += 1;
                }
                Op::Invoke {
                    target: Call::Preferences(Access::Open),
                    argc: 3,
                    args,
                } if run.last == Some(settings.open_site) => {
                    let (Value::Application, Value::String(name), Value::Int(0)) = (
                        frame.get(args[0])?,
                        frame.get(args[1])?,
                        frame.get(args[2])?,
                    ) else {
                        return Err(Bad);
                    };
                    run.request = Some(name);
                    run.validate(body)?;
                    // Keep the actual request pending. Neither an empty
                    // store nor a successful lookup may be inferred here.
                    return Ok(run);
                }
                _ => return Err(Error::Framework),
            }
        }
    }
}
