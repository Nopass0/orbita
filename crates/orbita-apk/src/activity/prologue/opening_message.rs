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
        writeln!(out,"APK prologue message entered=1/{} delegate=1/{} calls={} steps={} flag={} task={}/{} post={}/{} target=1/{}",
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
        for (id, args) in [(body.setup.log.level, &[text][..]), (d.ensure, &[][..])] {
            let mut active = self.enter_linked(body, app, id, args)?;
            loop {
                let (op, cost) = active.step(self)?;
                path.steps += cost;
                path.calls += 1;
                let frame = &mut active.frame;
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
