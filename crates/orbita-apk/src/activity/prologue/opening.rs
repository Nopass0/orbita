//! The callback runs in the same process only after the last verified
//! provider return. It retains its actual receiver and bound context.
//! A read requiring class initialization suspends before any field value
//! is supplied to the caller.
use super::*;
use crate::dex::bootstrap::Inherited;
#[path = "opening_settings.rs"]
mod settings;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum Progress {
    #[default]
    New,
    Receiver,
    GotContext,
    Moved,
    Context,
    Super,
    Waiting,
}

#[derive(Default)]
pub(super) struct Opening {
    state: Progress,
    calls: usize,
    steps: usize,
    last: Option<usize>,
    waiting: Option<u16>,
    providers: usize,
    settings: Option<settings::Initialization>,
}

impl Opening {
    pub(super) fn total_calls(&self) -> Result<usize> {
        self.calls
            .checked_add(self.settings.as_ref().ok_or(Bad)?.calls)
            .ok_or(Bad)
    }
    fn advance(&mut self, from: Progress, to: Progress) -> Result<()> {
        if self.state != from {
            return Err(Bad);
        }
        self.state = to;
        Ok(())
    }

    pub(super) fn validate(&self, body: &Inherited, providers: usize) -> Result<()> {
        if providers == 0
            || self.providers != providers
            || self.calls == 0
            || self.calls > self.steps
            || self.last != Some(body.setup.site)
            || self.state != Progress::Waiting
            || self.waiting != Some(body.setup.initializer)
        {
            return Err(Bad);
        }
        self.settings.as_ref().ok_or(Bad)?.validate(body)
    }
    pub(super) fn report(&self, body: &Inherited, out: &mut dyn core::fmt::Write) -> Result<()> {
        let setup = &body.setup;
        writeln!(out,"APK prologue Application entered=1/{} calls={} steps={} completed=false providers={} receiver={} context={} getter={} super={} field={} unit={} initializing=1/{} {}-><clinit>()V",
            body.method,self.calls,self.steps,self.providers,setup.receiver,setup.context,setup.getter,setup.parent,setup.flag,setup.unit,self.waiting.ok_or(Bad)?,body.settings_owner()?.escape_default()).map_err(|_|Bad)?;
        self.settings.as_ref().ok_or(Bad)?.report(body, out)
    }
}

impl Event<'_> {
    fn store_receiver(&mut self, owner: usize, field: u16, value: Value) -> Result<()> {
        let index = self
            .plan
            .fields
            .iter()
            .position(|s| s.owner == owner && s.field == field)
            .ok_or(Bad)?;
        let slot = self.fields.get_mut(index).ok_or(Bad)?;
        if *slot != StaticValue::Null
            || value != Value::Application
            || self.plan.fields[index].value != StaticValue::Null
        {
            return Err(Bad);
        }
        *slot = StaticValue::Application;
        self.stores.push((index, *slot));
        Ok(())
    }
    pub(super) fn start_application(&mut self) -> Result<Option<StreamStop>> {
        let plan = self.plan;
        let attach = plan.attach.as_ref().ok_or(Bad)?;
        let lifecycle = attach.lifecycle.as_ref().ok_or(Bad)?;
        let count = lifecycle.providers.len();
        if self.phase != Phase::ProvidersChecked
            || self.opening.is_some()
            || count == 0
            || !self
                .installed_contract
                .or(attach.contract)
                .is_some_and(|c| c.construct_provider)
            || self.provider.as_ref().ok_or(Bad)?.completed() != count
        {
            return Err(Bad);
        }
        self.checked_context()?;
        let providers = plan.provider_target()?.ok_or(Bad)?;
        let Some(body) = plan.inherited_target(providers)? else {
            return Ok(None);
        };
        let callback = lifecycle.callback.as_ref().ok_or(Bad)?;
        let setup = &body.setup;
        let method = body.body()?;
        let registers = method.registers;
        let slot = plan
            .methods
            .len()
            .checked_add(providers.process_methods().len())
            .ok_or(Bad)?;
        let mut frame = Frame::from_methods(&body.methods, 0, &[Value::Application])?;
        frame.method = slot;
        let mut run = Opening {
            providers: count,
            ..Opening::default()
        };
        self.phase = Phase::Creating;
        let mut prior = vec![None; usize::from(registers)];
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
            prior.copy_from_slice(&frame.regs[..usize::from(registers)]);
            frame.service(self.image, self.executor, registers, &mut self.fuel)?;
            self.checked_context()?;
            let writes = changed_registers(&prior, &frame.regs[..usize::from(registers)]);
            let cost = before.checked_sub(self.fuel).ok_or(Bad)?;
            if !body.allows(from, frame.ip, cost, writes) {
                return Err(Bad);
            }
            let op = *method.ops.get(frame.ip).ok_or(Bad)?;
            run.last = Some(frame.ip);
            run.calls += 1;
            run.steps += cost;
            frame.ip += 1;
            if frame.result.is_some() != matches!(op, Op::Result(_)) {
                return Err(Bad);
            }
            match op {
                Op::Startup(StartupOp::Store {
                    field,
                    src,
                    opcode: 0x69,
                }) => {
                    if field == setup.receiver {
                        run.advance(Progress::New, Progress::Receiver)?;
                    } else if field == setup.context {
                        run.advance(Progress::Moved, Progress::Context)?;
                    } else {
                        return Err(Bad);
                    }
                    self.store_receiver(callback.owner_type, field, frame.get(src)?)?;
                }
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                } if frame.get(args[0])? == Value::Application => {
                    if id == usize::from(setup.getter) {
                        run.advance(Progress::Receiver, Progress::GotContext)?;
                        frame.result = self
                            .framework_creation(Call::ApplicationContext, &[frame.get(args[0])?])?;
                    } else if id == usize::from(setup.parent) {
                        run.advance(Progress::Context, Progress::Super)?;
                        if self
                            .framework_creation(Call::AppCreate, &[frame.get(args[0])?])?
                            .is_some()
                        {
                            return Err(Bad);
                        }
                    } else {
                        return Err(Bad);
                    }
                }
                Op::Result(dst) => {
                    run.advance(Progress::GotContext, Progress::Moved)?;
                    let value = frame.result.take().ok_or(Bad)?;
                    frame.put(dst, value);
                }
                Op::Startup(StartupOp::ReadStatic {
                    field,
                    opcode: 0x63,
                    ..
                }) if field == setup.flag && run.last == Some(setup.site) => {
                    self.checked_context()?
                        .loader
                        .primary_class(body.settings_owner()?, usize::from(setup.owner))?;
                    run.advance(Progress::Super, Progress::Waiting)?;
                    run.waiting = Some(setup.initializer);
                    run.settings = Some(self.begin_settings(body, slot, callback.owner_type)?);
                    run.validate(body, count)?;
                    if self.phase != Phase::SuperCreated {
                        return Err(Bad);
                    }
                    self.opening = Some(run);
                    return Ok(Some(StreamStop::ApplicationEntered {
                        providers: count,
                        method: body.method,
                        pending: usize::from(body.settings.open),
                    }));
                }
                _ => return Err(Error::Framework),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inherited_application_callback_cannot_skip_super_or_report_a_second_entry() {
        let mut run = Opening::default();
        assert!(run.advance(Progress::Context, Progress::Super).is_err());
        run.advance(Progress::New, Progress::Receiver).unwrap();
        assert!(run.advance(Progress::New, Progress::Receiver).is_err());
        run.advance(Progress::Receiver, Progress::GotContext)
            .unwrap();
        assert!(run.advance(Progress::Moved, Progress::Context).is_err());
        run.advance(Progress::GotContext, Progress::Moved).unwrap();
        run.advance(Progress::Moved, Progress::Context).unwrap();
        assert!(run.advance(Progress::Super, Progress::Waiting).is_err());
        run.advance(Progress::Context, Progress::Super).unwrap();
        run.advance(Progress::Super, Progress::Waiting).unwrap();
        assert!(run.advance(Progress::Context, Progress::Super).is_err());
    }
}
