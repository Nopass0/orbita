//! Forward the actual String register only after the class initializer
//! returned. Neither of the two suspended frames has returned to its caller.
use super::*;

#[derive(Default)]
pub(super) struct Forward {
    pub(super) calls: usize,
    steps: usize,
    read: Option<u16>,
    delegate: Option<usize>,
    pending: Option<usize>,
}

impl Forward {
    pub(super) fn validate(&self, body: &Inherited) -> Result<usize> {
        let d = &body.delivery;
        if d.bound.is_none()
            || self.read != Some(body.setup.flag)
            || self.delegate != Some(d.ensure)
            || self.pending != Some(d.getter)
            || self.calls == 0
            || self.steps < self.calls
        {
            return Err(Bad);
        }
        self.pending.ok_or(Bad)
    }
    pub(super) fn report(&self, body: &Inherited, out: &mut dyn core::fmt::Write) -> Result<()> {
        let d = &body.delivery;
        let [(task, _, ctor), (queue, _, post)] = d.bound.ok_or(Bad)?;
        writeln!(out,"APK prologue message entered=1/{} delegate=1/{} calls={} steps={} flag={} task={}/{} post={}/{} waiting=1/{}",
            body.setup.log.level,self.delegate.ok_or(Bad)?,self.calls,self.steps,self.read.ok_or(Bad)?,task,ctor,queue,post,self.validate(body)?).map_err(|_|Bad)
    }
}

impl Event<'_> {
    pub(super) fn forward(
        &mut self,
        body: &Inherited,
        app: usize,
        run: &Opening,
        text: Value,
    ) -> Result<Forward> {
        if self.phase != Phase::SuperCreated
            || self.opening.is_some()
            || run.forwarded.is_some()
            || run.state != Progress::Waiting
            || body.delivery.bound.is_none()
            || !matches!(text, Value::NewString(_))
        {
            return Err(Bad);
        }
        run.logger.as_ref().ok_or(Bad)?.validate(body)?;
        let mut path = Forward::default();
        let d = &body.delivery;
        for (slot, id, args) in [
            (3usize, body.setup.log.level, &[text][..]),
            (4, d.ensure, &[][..]),
        ] {
            let method = body.methods.get(slot).and_then(Option::as_ref).ok_or(Bad)?;
            let mut frame = Frame::from_methods(&body.methods, slot, args)?;
            frame.method = app.checked_add(slot).ok_or(Bad)?;
            let registers = usize::from(method.registers);
            let mut prior = vec![None; registers];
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
                let before = self.fuel;
                let from = frame.ip;
                prior.copy_from_slice(&frame.regs[..registers]);
                frame.service(self.image, self.executor, method.registers, &mut self.fuel)?;
                self.checked_context()?;
                let writes = changed_registers(&prior, &frame.regs[..registers]);
                let cost = before.checked_sub(self.fuel).ok_or(Bad)?;
                if frame.result.is_some() || !d.allows(id, from, frame.ip, cost, writes) {
                    return Err(Bad);
                }
                let op = *method.ops.get(frame.ip).ok_or(Bad)?;
                path.steps += cost;
                path.calls += 1;
                frame.ip += 1;
                match op {
                    Op::Startup(StartupOp::ReadStatic {
                        opcode: 0x63,
                        field,
                        dst,
                    }) if id == body.setup.log.level
                        && field == body.setup.flag
                        && path.read.is_none() =>
                    {
                        let flag = run.settings.as_ref().ok_or(Bad)?.flag(body)?;
                        frame.put(dst, flag);
                        path.read = Some(field);
                    }
                    Op::Invoke {
                        target: Call::Local(target),
                        argc: 0,
                        ..
                    } if id == body.setup.log.level
                        && path.read == Some(body.setup.flag)
                        && path.delegate.is_none()
                        && target == d.ensure =>
                    {
                        path.delegate = Some(target);
                        break;
                    }
                    Op::Invoke {
                        target: Call::Local(target),
                        argc: 0,
                        ..
                    } if id == d.ensure && path.delegate == Some(id) && target == d.getter => {
                        path.pending = Some(target);
                        break;
                    }
                    _ => return Err(Bad),
                }
            }
        }
        path.validate(body)?;
        Ok(path)
    }
}
