//! Enter the instance initializer with the constructor's live receiver.
//! Its flag and Locale.US are independent of the user's display locale.
use super::*;
#[path = "opening_activation.rs"]
mod activation;

#[derive(Default)]
pub(super) struct Progress {
    pub(super) calls: usize,
    steps: usize,
    ready: Option<(u16, Value)>,
    locale: Option<(u16, Value)>,
    pattern: Option<u16>,
    stored: Option<(u16, Value)>,
    file_pattern: Option<u16>,
    file_stored: Option<(u16, Value)>,
    sample: Option<i64>,
    pending: Option<usize>,
    chain: Option<activation::Chain>,
}

impl Progress {
    fn step(&mut self, event: &mut Event<'_>, active: &mut linked::Active<'_>) -> Result<Op> {
        let (op, cost) = active.step(event)?;
        self.calls += 1;
        self.steps += cost;
        Ok(op)
    }
    pub(super) fn completed(&self) -> usize {
        self.chain.as_ref().map_or(0, activation::Chain::completed)
    }
    pub(super) fn extra_entries(&self) -> usize {
        self.chain.as_ref().map_or(0, activation::Chain::entered)
    }
    pub(super) fn total_calls(&self) -> Result<usize> {
        self.calls
            .checked_add(
                self.chain
                    .as_ref()
                    .map_or(0, activation::Chain::total_calls),
            )
            .ok_or(Bad)
    }
    pub(super) fn validate(&self, body: &Inherited) -> Result<usize> {
        let plan = &body.delivery.configure;
        if self.calls == 0
            || self.steps < self.calls
            || self.ready != Some((plan.flag, Value::Int(0)))
            || !matches!(self.locale,Some((field,Value::Instance(_))) if field==plan.locale)
            || self.pattern != Some(plan.pattern)
            || self.pending
                != Some(if self.sample.is_some() {
                    plan.format
                } else {
                    plan.factory
                })
            || plan.bound.is_none()
        {
            return Err(Bad);
        }
        let returned = self
            .chain
            .as_ref()
            .and_then(activation::Chain::format_result);
        if self.chain.is_some() != body.delivery.activation.is_some()
            || self.stored != returned.map(|v| (plan.date_field, v))
            || self.file_pattern != returned.map(|_| plan.file_pattern)
            || self.file_stored
                != self
                    .chain
                    .as_ref()
                    .and_then(activation::Chain::file_result)
                    .map(|v| (plan.file_field, v))
            || self.file_stored.is_some() != self.sample.is_some()
            || self.file_stored.is_some()
                != (returned.is_some()
                    && body
                        .delivery
                        .activation
                        .as_ref()
                        .and_then(|a| a.equality())
                        .is_some())
        {
            return Err(Bad);
        }
        if let Some(chain) = &self.chain {
            chain.validate(body)?
        }
        self.pending.ok_or(Bad)
    }
    pub(super) fn report(&self, body: &Inherited, out: &mut dyn core::fmt::Write) -> Result<()> {
        let plan = &body.delivery.configure;
        let [(dex, _, factory), (_, _, format), (worker, _, queue)] = plan.bound.ok_or(Bad)?;
        writeln!(out,"APK prologue log_init entered=1/{} flag={} ready={} locale={} pattern={} calls={} steps={} waiting=1/{} factory={}/{} format={}/{} queue={}/{}",
            body.delivery.initialize,self.ready.ok_or(Bad)?.0,self.ready.ok_or(Bad)?.1==Value::Int(1),
            self.locale.ok_or(Bad)?.0,self.pattern.ok_or(Bad)?,self.calls,self.steps,self.validate(body)?,dex,factory,dex,format,worker,queue).map_err(|_|Bad)?;
        if let Some(chain) = &self.chain {
            chain.report(body, out)?
        }
        if let Some((field, _)) = self.stored {
            writeln!(
                out,
                "APK prologue log_date stored={} pattern={} next_pattern={} next_field={} {}=1/{}",
                field,
                plan.pattern,
                self.file_pattern.ok_or(Bad)?,
                plan.file_field,
                if self.sample.is_some() {
                    "invoking"
                } else {
                    "waiting"
                },
                plan.factory
            )
            .map_err(|_| Bad)?;
        }
        if let Some((field, _)) = self.file_stored {
            self.chain.as_ref().ok_or(Bad)?.file_report(body, out)?;
            writeln!(
                out,
                "APK prologue log_file_date stored={} clock=1/{} wide=true waiting=1/{}",
                field, plan.clock, plan.format
            )
            .map_err(|_| Bad)?;
        }
        Ok(())
    }
}

impl Event<'_> {
    pub(super) fn configure_log(
        &mut self,
        body: &Inherited,
        app: usize,
        receiver: Value,
    ) -> Result<Progress> {
        let d = &body.delivery;
        let plan = &d.configure;
        let mut active = self.enter_linked(body, app, d.initialize, &[receiver])?;
        let mut run = Progress::default();
        let params = loop {
            let op = run.step(self, &mut active)?;
            let frame = &mut active.frame;
            let runtime = self.early.as_mut().ok_or(Bad)?;
            match op {
                Op::Label(dst, key) => {
                    frame.put(dst, runtime.literal(plan.label(key)?)?);
                }
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver: actor,
                    field,
                }) if field == plan.flag
                    && frame.get(actor)? == receiver
                    && run.ready.is_none() =>
                {
                    let ready = runtime.local_flag(
                        receiver,
                        body.setup.log.owner,
                        field,
                        d.singleton.base,
                    )?;
                    frame.put(dst, ready);
                    run.ready = Some((field, ready));
                }
                Op::Startup(StartupOp::ReadStatic {
                    dst,
                    field,
                    opcode: 0x62,
                }) if field == plan.locale
                    && run.locale.is_none()
                    && run.ready == Some((plan.flag, Value::Int(0))) =>
                {
                    let us = runtime.locale_us()?;
                    run.locale = Some((field, us));
                    frame.put(dst, us);
                }
                Op::Invoke {
                    target: Call::Local(id),
                    args,
                    argc: 2,
                } if id == plan.factory
                    && run.locale == Some((plan.locale, frame.get(args[1])?))
                    && runtime.generated_string(frame.get(args[0])?)?
                        == plan.label(plan.pattern)? =>
                {
                    run.pattern = Some(plan.pattern);
                    run.pending = Some(id);
                    break [frame.get(args[0])?, frame.get(args[1])?];
                }
                _ => return Err(Bad),
            }
        };
        if d.activation.is_some() {
            run.chain = Some(self.activate_format(body, app, params)?);
        }
        if let Some(value) = run
            .chain
            .as_ref()
            .and_then(activation::Chain::format_result)
        {
            // Resume the original DEX caller. The next invocation uses
            // another pattern and must not reuse the first formatter.
            run.pending = None;
            active.frame.result = Some(value);
            let Op::Result(dst) = run.step(self, &mut active)? else {
                return Err(Bad);
            };
            let result = active.frame.result.take().ok_or(Bad)?;
            active.frame.put(dst, result);
            let Op::Field {
                actor,
                register,
                field,
                store: true,
            } = run.step(self, &mut active)?
            else {
                return Err(Bad);
            };
            if active.frame.get(actor)? != receiver
                || active.frame.get(register)? != value
                || field != plan.date_field
                || field == plan.file_field
            {
                return Err(Bad);
            }
            self.early.as_mut().ok_or(Bad)?.store_formatter(
                receiver,
                body.setup.log.owner,
                field,
                d.singleton.base,
                result,
            )?;
            run.stored = Some((field, result));
            let Op::Startup(StartupOp::ReadStatic {
                dst,
                field,
                opcode: 0x62,
            }) = run.step(self, &mut active)?
            else {
                return Err(Bad);
            };
            let us = self.early.as_mut().ok_or(Bad)?.locale_us()?;
            if run.locale != Some((field, us)) {
                return Err(Bad);
            }
            active.frame.put(dst, us);
            let Op::Label(dst, key) = run.step(self, &mut active)? else {
                return Err(Bad);
            };
            if key != plan.file_pattern {
                return Err(Bad);
            }
            let pattern = self.early.as_mut().ok_or(Bad)?.literal(plan.label(key)?)?;
            active.frame.put(dst, pattern);
            let Op::Invoke {
                target: Call::Local(id),
                args,
                argc: 2,
            } = run.step(self, &mut active)?
            else {
                return Err(Bad);
            };
            if id != plan.factory
                || active.frame.get(args[0])? != pattern
                || active.frame.get(args[1])? != us
            {
                return Err(Bad);
            }
            run.pending = Some(id);
            run.file_pattern = Some(key);
            if d.activation.as_ref().and_then(|a| a.equality()).is_some() {
                // No new class initialization. Re-enter the same factory
                // after charging and validating the entire first call.
                let chain = run.chain.as_mut().ok_or(Bad)?;
                chain.validate(body)?;
                self.application_budget
                    .after_formatter(self.capacity, self.fuel)?;
                self.early.as_mut().ok_or(Bad)?.next_formatter()?;
                let value = self.file_formatter(body, app, chain, [pattern, us])?;
                run.pending = None;
                active.frame.result = Some(value);
                let Op::Result(dst) = run.step(self, &mut active)? else {
                    return Err(Bad);
                };
                let result = active.frame.result.take().ok_or(Bad)?;
                active.frame.put(dst, result);
                let Op::Field {
                    actor,
                    register,
                    field,
                    store: true,
                } = run.step(self, &mut active)?
                else {
                    return Err(Bad);
                };
                if active.frame.get(actor)? != receiver
                    || active.frame.get(register)? != value
                    || field != plan.file_field
                {
                    return Err(Bad);
                }
                self.early.as_mut().ok_or(Bad)?.store_formatter(
                    receiver,
                    body.setup.log.owner,
                    field,
                    d.singleton.base,
                    result,
                )?;
                run.file_stored = Some((field, result));

                let Op::Invoke {
                    target: Call::Local(request),
                    argc: 0,
                    ..
                } = run.step(self, &mut active)?
                else {
                    return Err(Bad);
                };
                if request != plan.clock {
                    return Err(Bad);
                }
                let ns = self.executor.clock_ns(crate::dex::Clock::Unix);
                active.frame.result = Some(crate::activity::time::sample(ns, true)?);
                let Op::WideResult(dst) = run.step(self, &mut active)? else {
                    return Err(Bad);
                };
                let Some(Value::Long(sample)) = active.frame.result.take() else {
                    return Err(Bad);
                };
                active.frame.put_long(dst, sample)?;
                let Op::Invoke {
                    target: Call::Local(target),
                    args,
                    argc: 3,
                } = run.step(self, &mut active)?
                else {
                    return Err(Bad);
                };
                let mut input = [Value::Int(0); 3];
                active.frame.arguments(&mut input, &args, 2)?;
                if target != plan.format
                    || input[0] != result
                    || crate::activity::wide::value(&input[1..])? != sample
                {
                    return Err(Bad);
                }
                run.sample = Some(sample);
                run.pending = Some(target);
            }
        }
        run.validate(body)?;
        Ok(run)
    }
}
