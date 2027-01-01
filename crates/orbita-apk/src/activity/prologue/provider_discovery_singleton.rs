//! A static synchronized factory is bound to a single event and thread.
//! Class initialization creates two distinct lock objects before use.
//! Failed and unsupported nested calls release the owned monitor.
use super::*;
use core::num::NonZeroU64;
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Phase {
    #[default]
    Cold,
    Started,
    Ready,
    FirstRead,
    Selected,
    Held,
    Checked,
    Allocated,
    Calling,
    Built,
    Published,
    Released,
    Returned,
    Suspended,
}
#[derive(Default)]
pub(super) struct Gate {
    phase: Phase,
    owner: AtomicU64,
    instance: AtomicUsize,
    lock: Option<Value>,
    allocated: Option<Value>,
    target: Option<u16>,
}

impl Gate {
    pub(super) fn begin(
        &mut self,
        allowance: usize,
        capacity: &mut usize,
        fuel: &mut usize,
    ) -> Result<()> {
        if self.phase != Phase::Cold
            || !(1..=160).contains(&allowance)
            || *capacity > STEPS
            || *fuel > *capacity
        {
            return Err(Bad);
        }
        let extra = allowance.min(STEPS - *capacity);
        *fuel += extra;
        *capacity += extra;
        self.phase = Phase::Started;
        Ok(())
    }
    fn ready(&mut self, lock: Value, other: Value) -> Result<()> {
        if self.phase != Phase::Started
            || !matches!(lock, Value::Object(_))
            || !matches!(other, Value::Object(_))
            || lock == other
        {
            return Err(Bad);
        }
        self.lock = Some(lock);
        self.phase = Phase::Ready;
        Ok(())
    }
    fn read(&mut self, thread: NonZeroU64) -> Result<Value> {
        self.phase = match self.phase {
            Phase::Ready => Phase::FirstRead,
            Phase::Held if self.owner.load(Ordering::Acquire) == thread.get() => Phase::Checked,
            _ => return Err(Bad),
        };
        Ok(match self.instance.load(Ordering::Acquire) {
            0 => Value::Int(0),
            handle => Value::Object(handle),
        })
    }
    fn select(&mut self, lock: Value) -> Result<Value> {
        if self.phase != Phase::FirstRead || self.lock != Some(lock) {
            return Err(Bad);
        }
        self.phase = Phase::Selected;
        Ok(lock)
    }
    fn enter(&mut self, thread: NonZeroU64, lock: Value) -> Result<()> {
        if self.phase != Phase::Selected || self.lock != Some(lock) {
            return Err(Bad);
        }
        self.owner
            .compare_exchange(0, thread.get(), Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| Bad)?;
        self.phase = Phase::Held;
        Ok(())
    }
    fn allocate(&mut self, thread: NonZeroU64, h: &mut heap::Heap, ty: u16) -> Result<Value> {
        if self.owner.load(Ordering::Acquire) != thread.get()
            || self.phase != Phase::Checked
            || self.instance.load(Ordering::Acquire) != 0
        {
            return Err(Bad);
        }
        let object = h.allocate(ty)?;
        self.allocated = Some(object);
        self.phase = Phase::Allocated;
        Ok(object)
    }
    fn invoke(&mut self, thread: NonZeroU64, object: Value, id: u16) -> Result<()> {
        if self.phase != Phase::Allocated
            || self.allocated != Some(object)
            || self.owner.load(Ordering::Acquire) != thread.get()
        {
            return Err(Bad);
        }
        self.phase = Phase::Calling;
        self.target = Some(id);
        Ok(())
    }
    pub(super) fn invoking(&self, thread: NonZeroU64, object: Value, id: u16) -> bool {
        self.phase == Phase::Calling
            && self.allocated == Some(object)
            && self.target == Some(id)
            && self.owner.load(Ordering::Acquire) == thread.get()
            && self.instance.load(Ordering::Acquire) == 0
    }
    fn built(&mut self, thread: NonZeroU64, id: u16, object: Value) -> Result<()> {
        if !self.invoking(thread, object, id) {
            return Err(Bad);
        }
        self.phase = Phase::Built;
        Ok(())
    }
    fn publish(&mut self, thread: NonZeroU64, object: Value) -> Result<()> {
        let Value::Object(handle) = object else {
            return Err(Bad);
        };
        if self.phase != Phase::Built
            || handle == 0
            || self.allocated != Some(object)
            || self.owner.load(Ordering::Acquire) != thread.get()
        {
            return Err(Bad);
        }
        self.instance
            .compare_exchange(0, handle, Ordering::Release, Ordering::Relaxed)
            .map_err(|_| Bad)?;
        self.phase = Phase::Published;
        Ok(())
    }
    fn release(&mut self, thread: NonZeroU64, lock: Value) -> Result<()> {
        if self.phase != Phase::Published || self.lock != Some(lock) {
            return Err(Bad);
        }
        self.owner
            .compare_exchange(thread.get(), 0, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| Bad)?;
        self.phase = Phase::Released;
        Ok(())
    }
    fn returned(&mut self, object: Value) -> Result<()> {
        if self.phase != Phase::Released
            || self.allocated != Some(object)
            || Value::Object(self.instance.load(Ordering::Acquire)) != object
        {
            return Err(Bad);
        }
        self.phase = Phase::Returned;
        Ok(())
    }
    pub(super) fn completed(&self, id: u16, object: Value) -> Result<()> {
        if self.phase != Phase::Returned
            || self.owner.load(Ordering::Acquire) != 0
            || self.target != Some(id)
            || self.allocated != Some(object)
            || Value::Object(self.instance.load(Ordering::Acquire)) != object
        {
            return Err(Bad);
        }
        Ok(())
    }
    pub(super) fn leave_pending(&mut self, thread: NonZeroU64) -> Result<()> {
        self.owner
            .compare_exchange(thread.get(), 0, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| Bad)?;
        if self.phase != Phase::Calling || self.instance.load(Ordering::Acquire) != 0 {
            return Err(Bad);
        }
        self.phase = Phase::Suspended;
        Ok(())
    }
    pub(super) fn pending(&self, id: u16) -> Result<u16> {
        if self.phase != Phase::Suspended
            || self.owner.load(Ordering::Acquire) != 0
            || self.instance.load(Ordering::Acquire) != 0
            || self.target != Some(id)
            || self.allocated.is_none()
        {
            return Err(Bad);
        }
        Ok(id)
    }
}

impl Deferred {
    pub(in super::super) fn pending_factory(
        &self,
        current: usize,
        id: u16,
        context: u16,
        target: u16,
        nested: Option<u16>,
        published: bool,
    ) -> Result<u16> {
        self.configured(current, id, context)?;
        if published {
            self.gate
                .completed(target, self.construction.actor.ok_or(Bad)?)?;
        } else {
            self.gate.pending(target)?;
        }
        if self.construction.actor.is_some() != nested.is_some()
            || nested.is_some() && self.construction.actor != self.gate.allocated
        {
            return Err(Bad);
        }
        Ok(nested.unwrap_or(target))
    }
}

impl Event<'_> {
    pub(in super::super) fn singleton_service(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        slot: usize,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let link = start.discovery.as_ref().ok_or(Bad)?;
        let r = state.discovery.as_mut().ok_or(Bad)?;
        let current = r.probe.current(r.bundle.selected.ok_or(Bad)?);
        let b = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .and_then(|i| i.bridges.as_ref())
            .and_then(|v| v.get(current))
            .and_then(|v| v.deferred.as_ref())
            .ok_or(Bad)?;
        let g = b.setup.as_ref().ok_or(Bad)?;
        let f = b.factory.as_ref().ok_or(Bad)?;
        let thread = self.executor.thread_id().ok_or(Error::Framework)?;
        if Some(thread) != r.probe.affinity.owner {
            return Err(Bad);
        }
        let d = &mut r.probe.deferred;
        d.configured(current, g.initialize, b.context)?;
        let h = &mut d.heap;
        let gate = &mut d.gate;
        match (slot.checked_sub(f.slot).ok_or(Bad)?, op) {
            (0, Op::Startup(StartupOp::Allocate { kind, dst }))
                if kind == f.object && h.current(f.clinit)?.is_none() =>
            {
                frame.put(dst, h.allocate(kind)?);
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(link.object_init) => {
                h.platform(f.object, "Ljava/lang/Object;", &[frame.get(args[0])?])?;
            }
            (
                0,
                Op::Startup(StartupOp::Store {
                    src,
                    field,
                    opcode: 0x69,
                }),
            ) if f.locks.contains(&field) => {
                h.publish(field, frame.get(src)?)?;
            }
            (0, Op::Return(None)) => {
                h.finish(f.clinit)?;
                h.wrappers(f.clinit, f.locks)?;
                gate.ready(h.read(f.clinit, f.locks[0])?, h.read(f.clinit, f.locks[1])?)?;
                return Ok(true);
            }
            (
                1,
                Op::Startup(StartupOp::ReadStatic {
                    dst,
                    field,
                    opcode: 0x62,
                }),
            ) if field == f.instance => {
                frame.put(dst, gate.read(thread)?);
            }
            (
                1,
                Op::Startup(StartupOp::ReadStatic {
                    dst,
                    field,
                    opcode: 0x62,
                }),
            ) if field == f.locks[0] => {
                frame.put(dst, gate.select(h.read(f.clinit, field)?)?);
            }
            (
                1,
                Op::Monitor {
                    register,
                    enter: true,
                },
            ) => gate.enter(thread, frame.get(register)?)?,
            (1, Op::Startup(StartupOp::Allocate { kind, dst })) if kind == f.owner => {
                frame.put(dst, gate.allocate(thread, h, kind)?);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == usize::from(f.constructor) && d.config == Some(frame.get(args[1])?) => {
                gate.invoke(thread, frame.get(args[0])?, f.constructor)?;
                if let Some(i) = b.instance.as_ref() {
                    let actor = frame.get(args[0])?;
                    let config = frame.get(args[1])?;
                    if d.construction.actor.replace(actor).is_some() {
                        return Err(Bad);
                    }
                    h.enter(f.constructor, Some(actor))?;
                    self.provider_frame(state, start, link.slot + i.slot, &[actor, config])?;
                    let r = state.discovery.as_mut().ok_or(Bad)?;
                    if i.publishes() {
                        let d = &mut r.probe.deferred;
                        if r.waiting.is_some() || d.construction.finished != Some(actor) {
                            return Err(Bad);
                        }
                        d.gate.built(thread, f.constructor, actor)?;
                        return Ok(false);
                    }
                    if r.waiting != Some(i.pending()) {
                        return Err(Bad);
                    }
                } else {
                    r.waiting = Some(f.constructor);
                }
                return Ok(true);
            }
            (
                1,
                Op::Startup(StartupOp::Store {
                    field,
                    src,
                    opcode: 0x69,
                }),
            ) if field == f.instance => {
                let object = frame.get(src)?;
                if d.construction.finished != Some(object) {
                    return Err(Bad);
                }
                h.wrappers(f.clinit, f.locks)?;
                gate.publish(thread, object)?;
            }
            (
                1,
                Op::Monitor {
                    register,
                    enter: false,
                },
            ) => gate.release(thread, frame.get(register)?)?,
            (1, Op::Return(Some(src))) => {
                gate.returned(frame.get(src)?)?;
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(in super::super) fn report_factory(
        &self,
        link: &Discovery,
        current: usize,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        let b = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .and_then(|i| i.bridges.as_ref())
            .and_then(|v| v.get(current))
            .and_then(|v| v.deferred.as_ref())
            .ok_or(Bad)?;
        let g = b.setup.as_ref().ok_or(Bad)?;
        let f = b.factory.as_ref().ok_or(Bad)?;
        let d = &self.probe.deferred;
        if b.instance.as_ref().is_some_and(|i| i.publishes()) {
            d.gate
                .completed(f.constructor, d.construction.finished.ok_or(Bad)?)?;
        } else {
            d.gate.pending(f.constructor)?;
        }
        d.heap.wrappers(f.clinit, f.locks)?;
        let calls = self.calls.get(f.slot..f.slot + 2).ok_or(Bad)?;
        let steps = self.steps.get(f.slot..f.slot + 2).ok_or(Bad)?;
        if calls.contains(&0) || steps.contains(&0) {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider static_factory={}/{} clinit={} calls={} steps={} locks={},{} invoke={} calls={} steps={} volatile={} monitor_released={} published={}",
            link.file,f.owner,f.clinit,calls[0],steps[0],f.locks[0],f.locks[1],g.initialize,calls[1],steps[1],f.instance,d.gate.owner.load(Ordering::Acquire)==0,d.gate.instance.load(Ordering::Acquire)!=0).map_err(|_|Bad)?;
        if b.instance.is_some() {
            return self.report_instance(link, current, out);
        }
        writeln!(
            out,
            "APK prologue provider waiting={}/{} {}-><init>{}",
            link.file,
            f.constructor,
            g.owner.escape_default(),
            f.signature.escape_default()
        )
        .map_err(|_| Bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_volatile_publication_is_after_construction_before_monitor_exit() {
        let mut gate = Gate::default();
        let mut heap = heap::Heap::for_configuration();
        let owner = NonZeroU64::new(8).unwrap();
        let other = NonZeroU64::new(9).unwrap();
        let lock = Value::Object(23);
        let wrong = Value::Object(24);
        gate.begin(139, &mut 700, &mut 50).unwrap();
        gate.ready(lock, wrong).unwrap();
        gate.read(owner).unwrap();
        gate.select(lock).unwrap();
        gate.enter(owner, lock).unwrap();
        gate.read(owner).unwrap();
        let object = gate.allocate(owner, &mut heap, 5).unwrap();
        gate.invoke(owner, object, 32).unwrap();
        assert!(gate.publish(owner, object).is_err());
        assert!(gate.built(other, 32, object).is_err());
        gate.built(owner, 32, object).unwrap();
        assert!(gate.publish(other, object).is_err());
        assert!(gate.publish(owner, wrong).is_err());
        assert!(gate.release(owner, lock).is_err());
        gate.publish(owner, object).unwrap();
        assert!(gate.publish(owner, object).is_err());
        assert!(gate.returned(object).is_err());
        assert!(gate.release(other, lock).is_err());
        assert!(gate.release(owner, wrong).is_err());
        gate.release(owner, lock).unwrap();
        assert!(gate.returned(wrong).is_err());
        gate.returned(object).unwrap();
        gate.completed(32, object).unwrap();
        assert!(gate.pending(32).is_err());
        assert!(gate.completed(33, object).is_err());
    }
    #[test]
    fn provider_initialization_volatile_factory_requires_checked_thread_and_releases_on_suspend() {
        let mut gate = Gate::default();
        let mut heap = heap::Heap::for_configuration();
        let first = Value::Object(7);
        let second = Value::Object(8);
        let thread = NonZeroU64::new(3).unwrap();
        let other = NonZeroU64::new(4).unwrap();
        let (mut capacity, mut fuel) = (400, 48);
        gate.begin(24, &mut capacity, &mut fuel).unwrap();
        assert_eq!((capacity, fuel), (424, 72));
        assert!(gate.begin(24, &mut capacity, &mut fuel).is_err());
        assert!(gate.ready(first, first).is_err());
        gate.ready(first, second).unwrap();
        assert!(gate.select(first).is_err());
        assert_eq!(gate.read(thread), Ok(Value::Int(0)));
        assert!(gate.select(second).is_err());
        gate.select(first).unwrap();
        assert!(gate.enter(thread, second).is_err());
        gate.enter(thread, first).unwrap();
        assert!(gate.enter(thread, first).is_err());
        assert!(gate.read(other).is_err());
        assert!(gate.allocate(thread, &mut heap, 11).is_err());
        assert_eq!(gate.read(thread), Ok(Value::Int(0)));
        assert!(gate.allocate(other, &mut heap, 11).is_err());
        let object = gate.allocate(thread, &mut heap, 11).unwrap();
        assert!(gate.invoke(thread, first, 15).is_err());
        gate.invoke(thread, object, 15).unwrap();
        assert!(gate.pending(15).is_err());
        assert!(gate.leave_pending(other).is_err());
        gate.leave_pending(thread).unwrap();
        assert_eq!(gate.pending(15), Ok(15));
        assert!(gate.pending(16).is_err());
        assert!(gate.leave_pending(thread).is_err());
    }
}
