//! Initialize the local log class before forwarding a message. A
//! constructor or static call cannot observe a half-initialized class.
use super::*;
use alloc::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Log {
    pub(super) calls: usize,
    steps: usize,
    cells: BTreeMap<u16, StaticValue>,
    pub(super) lock: core::sync::atomic::AtomicBool,
    writes: Vec<u16>,
    returned: Option<usize>,
}

impl Log {
    pub(super) fn instance(&self, body: &Inherited) -> Result<Value> {
        match self.cells.get(&body.logging.instance) {
            Some(StaticValue::Null) => Ok(Value::Int(0)),
            _ => Err(Bad),
        }
    }
    pub(super) fn validate(&self, body: &Inherited) -> Result<()> {
        let class = &body.logging;
        if self.lock.load(core::sync::atomic::Ordering::Acquire)
            || self.calls == 0
            || self.calls > self.steps
            || self.returned != Some(body.logger()?.ops.len())
            || self.cells.len() != class.fields.len()
            || self.writes != [class.flag, class.instance]
            || !matches!(self.cells.get(&class.flag), Some(StaticValue::Boolean(_)))
            || self.cells.get(&class.instance) != Some(&StaticValue::Null)
        {
            return Err(Bad);
        }
        Ok(())
    }
    pub(super) fn report(&self, body: &Inherited, out: &mut dyn core::fmt::Write) -> Result<()> {
        let log = &body.setup.log;
        let class = &body.logging;
        writeln!(out,"APK prologue logger returned=1/{} units={} ops={} calls={} steps={} fields={} literals={} writes={} flag={} instance={} target=1/{} {}->{}(Ljava/lang/String;)V",
            log.initializer,class.units,body.logger()?.ops.len(),self.calls,self.steps,self.cells.len()+class.literals.len(),class.literals.len(),self.writes.len(),class.flag,class.instance,
            log.level,body.logging_owner()?.escape_default(),class.member.escape_default()).map_err(|_|Bad)
    }
}

impl Event<'_> {
    pub(super) fn initialize_log(&mut self, body: &Inherited, app: usize) -> Result<Log> {
        if self.phase != Phase::SuperCreated || self.opening.is_some() {
            return Err(Bad);
        }
        let method = body.logger()?;
        let class = &body.logging;
        let mut frame = Frame::from_methods(&body.methods, 2, &[])?;
        frame.method = app.checked_add(2).ok_or(Bad)?;
        let registers = usize::from(method.registers);
        let mut prior = vec![None; registers];
        let mut run = Log {
            cells: class.fields.clone(),
            ..Log::default()
        };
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
            if frame.result.is_some()
                || !class.allows(body.setup.log.initializer, from, frame.ip, cost, writes)
            {
                return Err(Bad);
            }
            run.calls += 1;
            run.steps += cost;
            let op = *method.ops.get(frame.ip).ok_or(Bad)?;
            frame.ip += 1;
            match op {
                Op::Startup(StartupOp::Store { field, src, opcode }) => {
                    let cell = run.cells.get_mut(&field).ok_or(Bad)?;
                    let value = frame.get(src)?;
                    // This method links only immediate constant stores.
                    if !matches!(method.ops.get(from),Some(&Op::Const(dst,n)) if dst==src && value==Value::Int(n))
                    {
                        return Err(Bad);
                    }
                    *cell = match (opcode, *cell, value) {
                        (0x6a, StaticValue::Boolean(_), Value::Int(n @ (0 | 1)))
                            if field == class.flag && run.writes.is_empty() =>
                        {
                            StaticValue::Boolean(n != 0)
                        }
                        (0x69, StaticValue::Null, Value::Int(0))
                            if field == class.instance && run.writes == [class.flag] =>
                        {
                            StaticValue::Null
                        }
                        _ => return Err(Bad),
                    };
                    run.writes.push(field);
                }
                Op::Return(None) if frame.ip == method.ops.len() => {
                    run.returned = Some(frame.ip);
                    run.validate(body)?;
                    return Ok(run);
                }
                _ => return Err(Bad),
            }
        }
    }
}
