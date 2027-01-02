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
    pending: Option<usize>,
    chain: Option<activation::Chain>,
}

impl Progress {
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
            || self.pending != Some(plan.factory)
            || plan.bound.is_none()
        {
            return Err(Bad);
        }
        if self.chain.is_some() != body.delivery.activation.is_some() {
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
            let (op, cost) = active.step(self)?;
            run.calls += 1;
            run.steps += cost;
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
        run.validate(body)?;
        Ok(run)
    }
}
