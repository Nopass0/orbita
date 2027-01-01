//! A dispatcher owns its private volatile flag and listener references in
//! this event. Registration publishes an instance only after both signed
//! constructors have returned. No Activity notification is delivered here.
use super::*;
use core::sync::atomic::{AtomicBool, Ordering};

const FLAG: Value = Value::Object(usize::MAX - 146);
const LISTENER: Value = Value::Object(usize::MAX - 147);

#[derive(Default)]
struct Guard {
    allocated: bool,
    field: Option<AtomicBool>,
    stored: bool,
    ready: bool,
}
fn boolean(value: Value) -> Result<bool> {
    match value {
        Value::Int(0) => Ok(false),
        Value::Int(1) => Ok(true),
        _ => Err(Bad),
    }
}
impl Guard {
    fn allocate(&mut self) -> Result<Value> {
        if self.allocated {
            return Err(Bad);
        }
        self.allocated = true;
        Ok(FLAG)
    }
    fn construct(&mut self, object: Value, initial: Value) -> Result<()> {
        if !self.allocated || object != FLAG || self.field.is_some() {
            return Err(Bad);
        }
        self.field = Some(AtomicBool::new(boolean(initial)?));
        Ok(())
    }
    fn store(&mut self, object: Value) -> Result<()> {
        if object != FLAG || self.field.is_none() || self.stored {
            return Err(Bad);
        }
        self.stored = true;
        Ok(())
    }
    fn finish(&mut self) -> Result<()> {
        if !self.stored || self.ready {
            return Err(Bad);
        }
        self.ready = true;
        Ok(())
    }
    fn load(&self) -> Result<Value> {
        self.ready.then_some(FLAG).ok_or(Bad)
    }
    fn exchange(&self, object: Value, value: Value) -> Result<bool> {
        if self.load()? != object {
            return Err(Bad);
        }
        Ok(self
            .field
            .as_ref()
            .ok_or(Bad)?
            .swap(boolean(value)?, Ordering::SeqCst))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Phase {
    #[default]
    Empty,
    Application,
    Allocated,
    Constructing,
    Base,
    Parent,
    Returned,
}
#[derive(PartialEq)]
struct Listener {
    uid: u32,
    ty: u16,
    object: Value,
    events: [u16; 7],
}
#[derive(Default)]
pub(super) struct Hooks {
    guard: Guard,
    previous: Option<bool>,
    phase: Phase,
    listener: Option<Listener>,
    second: Option<Listener>,
    done: bool,
}

impl Hooks {
    pub(super) fn register_second(
        &mut self,
        uid: u32,
        ty: u16,
        events: [u16; 7],
        app: Value,
        object: Value,
    ) -> Result<()> {
        let first = self.listener.as_ref().ok_or(Bad)?;
        self.completed(uid, first.ty, first.events)?;
        if app != Value::Application
            || object != activation::CHILD_LISTENER
            || first.ty == ty
            || self.second.is_some()
        {
            return Err(Bad);
        }
        self.second = Some(Listener {
            uid,
            ty,
            events,
            object,
        });
        Ok(())
    }
    pub(super) fn verify_second(&self, uid: u32, ty: u16, events: [u16; 7]) -> Result<()> {
        let first = self.listener.as_ref().ok_or(Bad)?;
        self.completed(uid, first.ty, first.events)?;
        if self.second.as_ref()
            != Some(&Listener {
                uid,
                ty,
                object: activation::CHILD_LISTENER,
                events,
            })
        {
            return Err(Bad);
        }
        Ok(())
    }

    fn advance(&mut self, object: Value, from: Phase, to: Phase) -> Result<()> {
        if object != LISTENER || self.phase != from || self.previous != Some(false) || self.done {
            return Err(Bad);
        }
        self.phase = to;
        Ok(())
    }
    fn register(
        &mut self,
        uid: u32,
        ty: u16,
        events: [u16; 7],
        app: Value,
        object: Value,
    ) -> Result<()> {
        if self.previous != Some(false)
            || self.phase != Phase::Returned
            || self.listener.is_some()
            || self.done
            || app != Value::Application
            || object != LISTENER
        {
            return Err(Bad);
        }
        self.listener = Some(Listener {
            uid,
            ty,
            events,
            object,
        });
        Ok(())
    }
    fn check(&self, uid: u32, ty: u16, events: [u16; 7]) -> Result<()> {
        if !self.guard.ready {
            return Err(Bad);
        }
        match self.previous {
            Some(true) if self.phase == Phase::Empty && self.listener.is_none() => Ok(()),
            Some(false)
                if self.phase == Phase::Returned
                    && self.listener.as_ref()
                        == Some(&Listener {
                            uid,
                            ty,
                            object: LISTENER,
                            events,
                        }) =>
            {
                Ok(())
            }
            _ => Err(Bad),
        }
    }
    pub(super) fn completed(&self, uid: u32, ty: u16, events: [u16; 7]) -> Result<()> {
        if !self.done {
            return Err(Bad);
        }
        self.check(uid, ty, events)
    }
}

impl Event<'_> {
    pub(super) fn hook_service(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        slot: usize,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let link = start.discovery.as_ref().ok_or(Bad)?;
        let init = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .ok_or(Bad)?;
        let r = state.discovery.as_mut().ok_or(Bad)?;
        let current = r.probe.current(r.bundle.selected.ok_or(Bad)?);
        let entry = init.eager.iter().find(|b| b.index == current).ok_or(Bad)?;
        let binding = entry.hooks.as_ref().ok_or(Bad)?;
        r.probe.eager.ready(current)?;
        let step = slot.checked_sub(entry.slot + 2).ok_or(Bad)?;
        let h = &mut r.probe.hooks;
        if h.done || (step != 0 && !h.guard.ready) {
            return Err(Bad);
        }
        match (step, op) {
            (0, Op::Startup(StartupOp::Allocate { dst, kind })) if kind == binding.atomic => {
                frame.put(dst, h.guard.allocate()?);
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == usize::from(binding.init) => {
                h.guard
                    .construct(frame.get(args[0])?, frame.get(args[1])?)?;
            }
            (
                0,
                Op::Startup(StartupOp::Store {
                    src,
                    field,
                    opcode: 0x69,
                }),
            ) if field == binding.field => {
                h.guard.store(frame.get(src)?)?;
            }
            (0, Op::Return(None)) => {
                h.guard.finish()?;
                return Ok(true);
            }
            (
                1,
                Op::Startup(StartupOp::ReadStatic {
                    dst,
                    field,
                    opcode: 0x62,
                }),
            ) if field == binding.field => {
                frame.put(dst, h.guard.load()?);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == usize::from(binding.exchange) && h.previous.is_none() => {
                let previous = h.guard.exchange(frame.get(args[0])?, frame.get(args[1])?)?;
                h.previous = Some(previous);
                frame.result = Some(Value::Int(i32::from(previous)));
            }
            (1, Op::Result(dst)) => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(binding.context)
                && binding.context == link.application
                && h.previous == Some(false) =>
            {
                frame.result =
                    Some(r.app_context(frame.get(args[0])?, self.checked_context()?.source.uid)?);
            }
            (1, Op::Startup(StartupOp::Cast { object, interface }))
                if interface == binding.application
                    && frame.get(object)? == Value::Application
                    && h.previous == Some(false)
                    && h.phase == Phase::Empty =>
            {
                h.phase = Phase::Application;
            }
            (1, Op::Startup(StartupOp::Allocate { dst, kind })) if kind == binding.callback => {
                h.advance(LISTENER, Phase::Application, Phase::Allocated)?;
                frame.put(dst, LISTENER);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(binding.construct) => {
                let receiver = frame.get(args[0])?;
                h.advance(receiver, Phase::Allocated, Phase::Constructing)?;
                self.provider_frame(state, start, link.slot + slot + 1, &[receiver])?;
            }
            (
                2,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(binding.parent)
                && h.phase == Phase::Constructing
                && frame.get(args[0])? == LISTENER =>
            {
                self.provider_frame(state, start, link.slot + slot + 1, &[LISTENER])?;
            }
            (
                3,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(binding.base) && binding.base == link.object_init => {
                h.advance(frame.get(args[0])?, Phase::Constructing, Phase::Base)?;
            }
            (3, Op::Return(None)) => {
                h.advance(frame.get(0)?, Phase::Base, Phase::Parent)?;
                return Ok(true);
            }
            (2, Op::Return(None)) => {
                h.advance(frame.get(0)?, Phase::Parent, Phase::Returned)?;
                return Ok(true);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == usize::from(binding.register) => {
                h.register(
                    r.uid,
                    binding.callback,
                    binding.events,
                    frame.get(args[0])?,
                    frame.get(args[1])?,
                )?;
            }
            (1, Op::Return(None)) => {
                h.check(r.uid, binding.callback, binding.events)?;
                h.done = true;
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(super) fn report_hooks(
        &self,
        link: &Discovery,
        current: usize,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        let init = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .ok_or(Bad)?;
        let entry = init.eager.iter().find(|b| b.index == current).ok_or(Bad)?;
        let binding = entry.hooks.as_ref().ok_or(Bad)?;
        let hooks = &self.probe.hooks;
        hooks.completed(self.uid, binding.callback, binding.events)?;
        let offset = entry.slot + 2;
        let calls = self.calls.get(offset..offset + 4).ok_or(Bad)?;
        let steps = self.steps.get(offset..offset + 4).ok_or(Bad)?;
        if calls[..2].contains(&0)
            || calls[2..]
                .iter()
                .any(|&n| (n != 0) != hooks.listener.is_some())
        {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider dispatcher={}/{} {}->{} clinit={} calls={} steps={} field={} getAndSet={} previous={} calls={} steps={}",
            link.file,entry.dispatch,entry.owner.escape_default(),entry.name.escape_default(),binding.clinit,calls[0],steps[0],binding.field,binding.exchange,hooks.previous.ok_or(Bad)?,calls[1],steps[1]).map_err(|_|Bad)?;
        if let Some(listener) = &hooks.listener {
            writeln!(out,"APK prologue provider listener={}/{} constructor={} calls={} steps={} parent={} calls={} steps={} register={} callbacks={} delivered=0",
                link.file,listener.ty,binding.construct,calls[2],steps[2],binding.parent,calls[3],steps[3],binding.register,listener.events.len()).map_err(|_|Bad)?;
        }
        self.report_objects(link, current, out)?;
        if entry.activation.is_some() {
            return self.report_activation(link, current, out);
        }
        writeln!(
            out,
            "APK prologue provider waiting={}/{} {}->{}(Landroid/content/Context;)V",
            link.file,
            binding.next,
            binding.owner.escape_default(),
            binding.name.escape_default()
        )
        .map_err(|_| Bad)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_atomic_flag_is_published_once_and_returns_prior_values() {
        let mut g = Guard::default();
        assert!(g.load().is_err());
        let flag = g.allocate().unwrap();
        assert!(g.store(flag).is_err());
        assert!(g.construct(HELPER, Value::Int(0)).is_err());
        assert!(g.construct(flag, Value::Int(3)).is_err());
        g.construct(flag, Value::Int(0)).unwrap();
        assert!(g.construct(flag, Value::Int(1)).is_err());
        assert!(g.exchange(flag, Value::Int(1)).is_err());
        g.store(flag).unwrap();
        assert!(g.load().is_err());
        g.finish().unwrap();
        assert!(g.finish().is_err());
        assert!(g.exchange(HELPER, Value::Int(1)).is_err());
        assert_eq!(g.exchange(flag, Value::Int(1)), Ok(false));
        assert_eq!(g.exchange(flag, Value::Int(1)), Ok(true));
        assert_eq!(g.exchange(flag, Value::Int(0)), Ok(true));
        assert_eq!(g.exchange(flag, Value::Int(0)), Ok(false));
        assert!(Guard::default().load().is_err());
    }
    #[test]
    fn provider_initialization_callback_needs_both_returns_and_exact_application() {
        let mut h = Hooks::default();
        let events = [2, 7, 4, 5, 6, 1, 8];
        h.guard.ready = true;
        h.previous = Some(false);
        h.phase = Phase::Constructing;
        assert!(
            h.register(9, 10, events, Value::Application, LISTENER)
                .is_err()
        );
        assert!(h.advance(FLAG, Phase::Constructing, Phase::Base).is_err());
        h.advance(LISTENER, Phase::Constructing, Phase::Base)
            .unwrap();
        h.advance(LISTENER, Phase::Base, Phase::Parent).unwrap();
        assert!(
            h.register(9, 10, events, Value::Application, LISTENER)
                .is_err()
        );
        h.advance(LISTENER, Phase::Parent, Phase::Returned).unwrap();
        assert!(
            h.register(9, 10, events, Value::BaseContext, LISTENER)
                .is_err()
        );
        h.register(9, 10, events, Value::Application, LISTENER)
            .unwrap();
        assert!(
            h.register(9, 10, events, Value::Application, LISTENER)
                .is_err()
        );
        assert!(h.completed(9, 10, events).is_err());
        h.done = true;
        h.completed(9, 10, events).unwrap();
        assert!(h.completed(8, 10, events).is_err());
        assert!(h.completed(9, 11, events).is_err());
        assert!(h.completed(9, 10, [0; 7]).is_err());
        assert!(Hooks::default().completed(9, 10, events).is_err());
        let second = activation::CHILD_LISTENER;
        assert!(
            h.register_second(9, 10, events, Value::Application, second)
                .is_err()
        );
        assert!(
            h.register_second(8, 11, events, Value::Application, second)
                .is_err()
        );
        assert!(
            h.register_second(9, 11, events, Value::BaseContext, second)
                .is_err()
        );
        assert!(
            h.register_second(9, 11, events, Value::Application, LISTENER)
                .is_err()
        );
        h.register_second(9, 11, events, Value::Application, second)
            .unwrap();
        h.verify_second(9, 11, events).unwrap();
        h.completed(9, 10, events).unwrap();
        assert!(h.verify_second(8, 11, events).is_err());
        assert!(h.verify_second(9, 11, [0; 7]).is_err());
        assert!(
            h.register_second(9, 11, events, Value::Application, second)
                .is_err()
        );
    }
}
