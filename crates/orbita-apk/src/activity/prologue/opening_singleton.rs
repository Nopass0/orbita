//! Hold the class monitor across the second volatile read and constructor.
//! An unsupported callee unwinds the event and releases the monitor without
//! publishing the unfinished object or manufacturing a Java return.
use super::*;
#[path = "opening_log_init.rs"]
mod initialization;
use core::sync::atomic::{AtomicBool, Ordering};

struct Held<'a>(&'a AtomicBool);
impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release)
    }
}
fn acquire(lock: &AtomicBool, expected: Value, actual: Value) -> Result<Held<'_>> {
    if !matches!(expected, Value::Class(_)) || actual != expected {
        return Err(Bad);
    }
    lock.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
        .map_err(|_| Bad)?;
    Ok(Held(lock))
}

#[derive(Default)]
pub(super) struct Construction {
    pub(super) calls: usize,
    steps: usize,
    reads: usize,
    receiver: Option<Value>,
    constructor: Option<usize>,
    base: Option<usize>,
    writes: Vec<u16>,
    flag: Option<u16>,
    pending: Option<usize>,
    configured: Option<initialization::Progress>,
}
impl Construction {
    pub(super) fn completed(&self) -> usize {
        self.configured
            .as_ref()
            .map_or(0, initialization::Progress::completed)
    }
    pub(super) fn extra_entries(&self) -> usize {
        self.configured
            .as_ref()
            .map_or(0, initialization::Progress::extra_entries)
    }
    pub(super) fn total_calls(&self) -> Result<usize> {
        self.calls
            .checked_add(self.configured.as_ref().ok_or(Bad)?.total_calls()?)
            .ok_or(Bad)
    }
    pub(super) fn validate(&self, body: &Inherited) -> Result<usize> {
        let d = &body.delivery;
        let link = &d.singleton;
        if self.calls == 0
            || self.calls > self.steps
            || self.reads != 2
            || !matches!(self.receiver, Some(Value::Instance(_)))
            || self.base != Some(link.base)
            || self.constructor != Some(link.constructor)
            || self.writes != link.stores
            || self.flag != Some(body.setup.flag)
            || self.pending != Some(d.initialize)
        {
            return Err(Bad);
        }
        self.configured.as_ref().ok_or(Bad)?.validate(body)
    }
    pub(super) fn report(&self, body: &Inherited, out: &mut dyn core::fmt::Write) -> Result<()> {
        writeln!(out,"APK prologue singleton entered=1/{} field={} reads={} ctor=1/{} base={} stores={} flag={} calls={} steps={} target=1/{}",
            body.delivery.getter,body.logging.instance,self.reads,self.constructor.ok_or(Bad)?,self.base.ok_or(Bad)?,self.writes.len(),
            self.flag.ok_or(Bad)?,self.calls,self.steps,self.pending.ok_or(Bad)?).map_err(|_|Bad)?;
        self.configured.as_ref().ok_or(Bad)?.report(body, out)
    }
    fn step(&mut self, event: &mut Event<'_>, active: &mut linked::Active<'_>) -> Result<Op> {
        let (op, cost) = active.step(event)?;
        self.calls += 1;
        self.steps += cost;
        Ok(op)
    }
}

impl Event<'_> {
    pub(super) fn start_singleton(
        &mut self,
        body: &Inherited,
        app: usize,
        run: &Opening,
    ) -> Result<Construction> {
        let d = &body.delivery;
        let link = &d.singleton;
        let log = run.logger.as_ref().ok_or(Bad)?;
        log.validate(body)?;
        if run.construction.is_some()
            || run.forwarded.as_ref().ok_or(Bad)?.validate(body)? != d.getter
        {
            return Err(Bad);
        }
        let mut active = self.enter_linked(body, app, d.getter, &[])?;
        let mut result = Construction::default();
        let token = Value::Class(link.token());
        let mut held = None;
        let receiver = loop {
            let op = result.step(self, &mut active)?;
            let frame = &mut active.frame;
            match op {
                Op::Startup(StartupOp::ReadStatic {
                    field,
                    dst,
                    opcode: 0x62,
                }) if field == body.logging.instance
                    && matches!((result.reads, held.is_some()), (0, false) | (1, true)) =>
                {
                    frame.put(dst, log.instance(body)?);
                    result.reads += 1;
                }
                Op::Class(dst, class)
                    if class == link.token() && result.reads == 1 && held.is_none() =>
                {
                    frame.put(dst, token)
                }
                Op::Monitor {
                    enter: true,
                    register,
                } if result.reads == 1 && held.is_none() => {
                    held = Some(acquire(&log.lock, token, frame.get(register)?)?);
                }
                Op::Startup(StartupOp::Allocate { dst, kind })
                    if kind == body.setup.log.owner
                        && result.reads == 2
                        && held.is_some()
                        && result.receiver.is_none() =>
                {
                    let object = self
                        .early
                        .as_mut()
                        .ok_or(Bad)?
                        .local_object(kind, &link.defaults)?;
                    frame.put(dst, object);
                    result.receiver = Some(object);
                }
                Op::Invoke {
                    target: Call::Local(id),
                    args,
                    argc: 1,
                } if id == link.constructor
                    && held.is_some()
                    && result.receiver == Some(frame.get(args[0])?) =>
                {
                    result.constructor = Some(id);
                    break frame.get(args[0])?;
                }
                _ => return Err(Bad),
            }
        };
        let mut build = self.enter_linked(body, app, link.constructor, &[receiver])?;
        loop {
            let op = result.step(self, &mut build)?;
            let frame = &mut build.frame;
            let owner = body.setup.log.owner;
            match op {
                Op::Invoke {
                    target: Call::Local(id),
                    args,
                    argc: 1,
                } if id == link.base
                    && frame.get(args[0])? == receiver
                    && result.base.is_none() =>
                {
                    self.early
                        .as_mut()
                        .ok_or(Bad)?
                        .initialize_base(receiver, owner, id)?;
                    result.base = Some(id);
                }
                Op::Field {
                    actor,
                    field,
                    register,
                    store: true,
                } if result.base == Some(link.base)
                    && frame.get(actor)? == receiver
                    && frame.get(register)? == Value::Int(0)
                    && link.stores.get(result.writes.len()) == Some(&field) =>
                {
                    self.early
                        .as_mut()
                        .ok_or(Bad)?
                        .clear_reference(receiver, owner, field, link.base)?;
                    result.writes.push(field);
                }
                Op::Startup(StartupOp::ReadStatic {
                    field,
                    dst,
                    opcode: 0x63,
                }) if result.writes == link.stores
                    && field == body.setup.flag
                    && result.flag.is_none() =>
                {
                    frame.put(dst, run.settings.as_ref().ok_or(Bad)?.flag(body)?);
                    result.flag = Some(field);
                }
                Op::Invoke {
                    target: Call::Local(id),
                    args,
                    argc: 1,
                } if id == d.initialize
                    && result.flag == Some(body.setup.flag)
                    && frame.get(args[0])? == receiver =>
                {
                    result.pending = Some(id);
                    break;
                }
                _ => return Err(Bad),
            }
        }
        if held.is_none() || !log.lock.load(Ordering::Acquire) {
            return Err(Bad);
        }
        result.configured = Some(self.configure_log(body, app, receiver)?);
        result.validate(body)?;
        drop(held.ok_or(Bad)?);
        log.validate(body)?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inherited_singleton_only_the_exact_class_can_enter_and_failed_frames_unlock() {
        let lock = AtomicBool::new(false);
        let token = Value::Class(ClassId::Defined(7));
        assert!(acquire(&lock, token, Value::Class(ClassId::Defined(8))).is_err());
        assert!(acquire(&lock, Value::Int(0), Value::Int(0)).is_err());
        let fail = || -> Result<()> {
            let _held = acquire(&lock, token, token)?;
            assert!(acquire(&lock, token, token).is_err());
            Err(Error::Budget)
        };
        assert_eq!(fail(), Err(Error::Budget));
        assert!(!lock.load(Ordering::Acquire));
        assert!(acquire(&lock, token, token).is_ok());
    }
}
