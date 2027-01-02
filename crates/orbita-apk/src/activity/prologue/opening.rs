//! The callback runs in the same process only after the last verified
//! provider return. It retains its actual receiver and bound context.
//! A read requiring class initialization suspends before any field value
//! is supplied to the caller.
use super::*;
use crate::dex::bootstrap::Inherited;
#[path = "opening_budget.rs"]
mod budget;
pub(super) use budget::ApplicationBudget;
#[path = "opening_frame.rs"]
mod linked;
#[path = "opening_logging.rs"]
mod logging;
#[path = "opening_message.rs"]
mod message;
#[path = "opening_settings.rs"]
mod settings;
#[path = "opening_singleton.rs"]
mod singleton;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum Progress {
    #[default]
    New,
    Receiver,
    GotContext,
    Moved,
    Context,
    Super,
    Initializing,
    Ready,
    Allocated,
    Constructed,
    Loaded,
    Appended,
    Sampled,
    Paired,
    Stored,
    Formatted,
    ReturningText,
    Message,
    Waiting,
}

#[derive(Default)]
pub(super) struct Opening {
    state: Progress,
    calls: usize,
    steps: usize,
    last: Option<usize>,
    waiting: Option<usize>,
    sample: Option<i64>,
    providers: usize,
    settings: Option<settings::Initialization>,
    logger: Option<logging::Log>,
    forwarded: Option<message::Forward>,
    construction: Option<singleton::Construction>,
}

impl Opening {
    pub(super) fn total_calls(&self) -> Result<usize> {
        self.calls
            .checked_add(self.settings.as_ref().ok_or(Bad)?.calls)
            .ok_or(Bad)?
            .checked_add(self.logger.as_ref().ok_or(Bad)?.calls)
            .ok_or(Bad)?
            .checked_add(self.forwarded.as_ref().map_or(0, |f| f.calls))
            .ok_or(Bad)?
            .checked_add(
                self.construction
                    .as_ref()
                    .map_or(Ok(0), |s| s.total_calls())?,
            )
            .ok_or(Bad)
    }
    pub(super) fn completed(&self) -> usize {
        usize::from(self.settings.is_some())
            + usize::from(self.logger.is_some())
            + self
                .construction
                .as_ref()
                .map_or(0, singleton::Construction::completed)
    }
    pub(super) fn entered(&self) -> usize {
        3 + 2 * usize::from(self.forwarded.is_some())
            + self
                .construction
                .as_ref()
                .map_or(0, |s| 3 + s.extra_entries())
    }
    fn pending(&self, body: &Inherited) -> Result<usize> {
        match (&self.forwarded, &self.construction, body.delivery.bound) {
            (None, None, None) => Ok(body.setup.log.level),
            (Some(path), Some(factory), Some(_))
                if path.validate(body)? == body.delivery.getter =>
            {
                factory.validate(body)
            }
            _ => Err(Bad),
        }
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
            || self.last != Some(body.setup.log.call_site)
            || self.state != Progress::Waiting
            || self.waiting != Some(self.pending(body)?)
            || self.sample.is_none_or(|n| n < 0)
        {
            return Err(Bad);
        }
        self.settings.as_ref().ok_or(Bad)?.validate(body)?;
        self.logger.as_ref().ok_or(Bad)?.validate(body)
    }
    pub(super) fn report(&self, body: &Inherited, out: &mut dyn core::fmt::Write) -> Result<()> {
        let setup = &body.setup;
        writeln!(out,"APK prologue Application entered=1/{} calls={} steps={} completed=false providers={} receiver={} context={} getter={} super={} field={} unit={} initialized=1/{} {}-><clinit>()V",
            body.method,self.calls,self.steps,self.providers,setup.receiver,setup.context,setup.getter,setup.parent,setup.flag,setup.unit,setup.initializer,body.settings_owner()?.escape_default()).map_err(|_|Bad)?;
        self.settings.as_ref().ok_or(Bad)?.report(body, out)?;
        let log = &body.setup.log;
        writeln!(out,"APK prologue Application resumed=1/{} builder={} ctor={} append={} unit={} clock=1/{} Landroid/os/SystemClock;->elapsedRealtime()J",
            body.method,log.builder,log.constructor,log.append,log.unit,log.clock).map_err(|_|Bad)?;
        writeln!(out,"APK prologue Application clock_ms={} field={} append_long={} text={} invoke=1/{} unit={} initializing=1/{} {}-><clinit>()V",
            self.sample.ok_or(Bad)?,log.start,log.append_time,log.finish,log.level,log.call_unit,log.initializer,body.logging_owner()?.escape_default()).map_err(|_|Bad)?;
        self.logger.as_ref().ok_or(Bad)?.report(body, out)?;
        if let Some(path) = &self.forwarded {
            path.report(body, out)?;
            self.construction.as_ref().ok_or(Bad)?.report(body, out)?;
        }
        Ok(())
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
        let log = &setup.log;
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
        // after_attach has validated the callbacks and the XML cursor.
        // Bind a single checkpoint to this event, irrespective of APK identity.
        self.application_budget.begin(
            &self.phase,
            count,
            self.provider.as_ref().ok_or(Bad)?.completed(),
            self.capacity,
            self.fuel,
        )?;
        self.phase = Phase::Creating;
        let mut prior = vec![None; usize::from(registers)];
        self.application_budget
            .reserve(&mut self.capacity, &mut self.fuel, method)?;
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
            if frame.result.is_some() != matches!(op, Op::Result(_) | Op::WideResult(_)) {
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
                    if run.state == Progress::ReturningText {
                        run.advance(Progress::ReturningText, Progress::Message)?;
                    } else {
                        run.advance(Progress::GotContext, Progress::Moved)?;
                    }
                    let value = frame.result.take().ok_or(Bad)?;
                    frame.put(dst, value);
                }
                Op::Startup(StartupOp::ReadStatic {
                    field,
                    opcode: 0x63,
                    dst,
                }) if field == setup.flag && run.last == Some(setup.site) => {
                    self.checked_context()?
                        .loader
                        .primary_class(body.settings_owner()?, usize::from(setup.owner))?;
                    run.advance(Progress::Super, Progress::Initializing)?;
                    let initialized = self.begin_settings(body, slot, callback.owner_type)?;
                    // Supply the original read only after a checked void
                    // return in the next native frame.
                    frame.put(dst, initialized.flag(body)?);
                    run.settings = Some(initialized);
                    run.advance(Progress::Initializing, Progress::Ready)?;
                }
                Op::Startup(StartupOp::Allocate { dst, kind }) if kind == log.builder => {
                    run.advance(Progress::Ready, Progress::Allocated)?;
                    if run.settings.as_ref().ok_or(Bad)?.flag(body)? != Value::Int(1) {
                        return Err(Bad);
                    }
                    frame.put(dst, self.early.as_mut().ok_or(Bad)?.new_builder()?);
                }
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                } if id == log.constructor => {
                    run.advance(Progress::Allocated, Progress::Constructed)?;
                    self.early
                        .as_mut()
                        .ok_or(Bad)?
                        .initialize_builder(plan.early.as_ref().ok_or(Bad)?, frame.get(args[0])?)?;
                }
                Op::Label(dst, id) if id == log.literal => {
                    run.advance(Progress::Constructed, Progress::Loaded)?;
                    frame.put(dst, Value::String(id));
                }
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                } if id == log.append && frame.get(args[1])? == Value::String(log.literal) => {
                    run.advance(Progress::Loaded, Progress::Appended)?;
                    // No move-result follows this append. Its side effect
                    // on the same builder still has to be performed.
                    let receiver = frame.get(args[0])?;
                    if self
                        .early
                        .as_mut()
                        .ok_or(Bad)?
                        .append(receiver, body.initial_text()?)?
                        != receiver
                    {
                        return Err(Bad);
                    }
                }
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 0,
                    ..
                } if id == log.clock && run.last == Some(log.site) => {
                    run.advance(Progress::Appended, Progress::Sampled)?;
                    let sample = crate::activity::time::sample(
                        self.executor.clock_ns(crate::dex::Clock::Elapsed),
                        true,
                    )?;
                    let Value::Long(ms) = sample else {
                        return Err(Bad);
                    };
                    if run.sample.replace(ms).is_some() {
                        return Err(Bad);
                    }
                    frame.result = Some(sample);
                }
                Op::WideResult(dst) => {
                    run.advance(Progress::Sampled, Progress::Paired)?;
                    let Some(Value::Long(ms)) = frame.result.take() else {
                        return Err(Bad);
                    };
                    if run.sample != Some(ms) {
                        return Err(Bad);
                    }
                    frame.put_long(dst, ms)?;
                }
                Op::Startup(StartupOp::Store {
                    field,
                    src,
                    opcode: 0x68,
                }) if field == log.start => {
                    run.advance(Progress::Paired, Progress::Stored)?;
                    if Some(frame.long(src)?) != run.sample {
                        return Err(Bad);
                    }
                    self.store(callback.owner_type, &frame, src, field, 0x68)?;
                }
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 3,
                    args,
                } if id == log.append_time => {
                    run.advance(Progress::Stored, Progress::Formatted)?;
                    let value = frame.long(args[1])?;
                    if args[1].checked_add(1) != Some(args[2]) || Some(value) != run.sample {
                        return Err(Bad);
                    }
                    let receiver = frame.get(args[0])?;
                    if self
                        .early
                        .as_mut()
                        .ok_or(Bad)?
                        .append(receiver, &alloc::format!("{value}"))?
                        != receiver
                    {
                        return Err(Bad);
                    }
                }
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                } if id == log.finish => {
                    run.advance(Progress::Formatted, Progress::ReturningText)?;
                    frame.result =
                        Some(self.early.as_mut().ok_or(Bad)?.finish_builder(
                            plan.early.as_ref().ok_or(Bad)?,
                            frame.get(args[0])?,
                        )?);
                }
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                } if id == log.level && run.last == Some(log.call_site) => {
                    run.advance(Progress::Message, Progress::Waiting)?;
                    let text = self
                        .early
                        .as_ref()
                        .ok_or(Bad)?
                        .generated_string(frame.get(args[0])?)?;
                    if text.strip_prefix(body.initial_text()?)
                        != Some(alloc::format!("{}", run.sample.ok_or(Bad)?).as_str())
                    {
                        return Err(Bad);
                    }
                    self.checked_context()?
                        .loader
                        .primary_class(body.logging_owner()?, usize::from(log.owner))?;
                    run.logger = Some(self.initialize_log(body, slot)?);
                    if body.delivery.bound.is_some() {
                        run.forwarded =
                            Some(self.forward(body, slot, &run, frame.get(args[0])?)?);
                        run.construction = Some(self.start_singleton(body, slot, &run)?);
                    }
                    let pending = run.pending(body)?;
                    run.waiting = Some(pending);
                    run.validate(body, count)?;
                    if self.phase != Phase::SuperCreated {
                        return Err(Bad);
                    }
                    self.opening = Some(run);
                    return Ok(Some(StreamStop::ApplicationEntered {
                        providers: count,
                        method: body.method,
                        pending,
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
        assert!(run.advance(Progress::Appended, Progress::Waiting).is_err());
        run.advance(Progress::Super, Progress::Initializing)
            .unwrap();
        assert!(run.advance(Progress::Ready, Progress::Allocated).is_err());
        run.advance(Progress::Initializing, Progress::Ready)
            .unwrap();
        assert!(
            run.advance(Progress::Initializing, Progress::Ready)
                .is_err()
        );
        assert!(run.advance(Progress::Context, Progress::Super).is_err());
    }
}
