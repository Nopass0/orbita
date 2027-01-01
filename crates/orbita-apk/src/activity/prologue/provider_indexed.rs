//! Synchronized construction of an application-owned indexed object.
//! The array slot remains null until the real constructor returns.
use super::*;
use crate::dex::ClassId;

#[path = "provider_profile.rs"]
mod profile;
pub(super) use profile::ProfileRun;
const FIRST_ITEM: usize = FIRST_ARRAY + 2;
const LOCK: Value = Value::Class(ClassId::Defined(1));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    New,
    Base,
    Stored(i32),
    Ready(i32),
}

#[derive(Default)]
pub(super) struct Run {
    locked: bool,
    items: BTreeMap<usize, Status>,
    result: Option<Value>,
    waiting: Option<u16>,
}

impl Run {
    fn handle(index: usize) -> Result<Value> {
        (index < 7)
            .then_some(Value::Object(FIRST_ITEM + index))
            .ok_or(Bad)
    }
    fn monitor(&mut self, object: Value, enter: bool) -> Result<()> {
        if object != LOCK || self.locked == enter {
            return Err(Bad);
        }
        self.locked = enter;
        Ok(())
    }
    fn allocate(&mut self, index: usize) -> Result<Value> {
        let handle = Self::handle(index)?;
        if !self.locked || self.items.contains_key(&index) {
            return Err(Bad);
        }
        self.items.insert(index, Status::New);
        Ok(handle)
    }
    fn update(&mut self, index: usize, expected: Status, next: Status) -> Result<()> {
        let status = self.items.get_mut(&index).ok_or(Bad)?;
        if !self.locked || *status != expected {
            return Err(Bad);
        }
        *status = next;
        Ok(())
    }
    fn read_field(&self, index: usize, object: Value) -> Result<Value> {
        let Some(Status::Ready(value)) = self.items.get(&index) else {
            return Err(Bad);
        };
        if object != Self::handle(index)? || usize::try_from(*value).ok() != Some(index) {
            return Err(Bad);
        }
        Ok(Value::Int(*value))
    }
    fn publish(
        &mut self,
        class: &mut Class,
        index: usize,
        object: Value,
        array: Value,
    ) -> Result<()> {
        if !self.locked || !class.ready || class.handle != array {
            return Err(Bad);
        }
        self.read_field(index, object)?;
        let slot = class
            .elements
            .as_mut()
            .and_then(|a| a.get_mut(index))
            .ok_or(Bad)?;
        if slot.is_some() {
            return Err(Bad);
        }
        *slot = Some(object);
        Ok(())
    }
}

impl Progress {
    fn slot(&self, index: usize) -> Result<Value> {
        let item = self.ready(1)?.array()?.get(index).ok_or(Bad)?;
        match item {
            Some(handle) => {
                self.factory.read_field(index, *handle)?;
                Ok(*handle)
            }
            None => Ok(Value::Int(0)),
        }
    }
}

impl Event<'_> {
    pub(in crate::activity::prologue::provider) fn count_service(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        if frame.result.is_some() != matches!(op, Op::Result(_)) {
            return Err(Bad);
        }
        let counter = start
            .following
            .as_ref()
            .and_then(|link| link.counter.as_ref())
            .ok_or(Bad)?;
        match op {
            Op::Invoke {
                target: Call::Local(reference),
                argc: 1,
                args,
            } if reference == usize::from(counter.reference) => {
                self.enter_factory(state, start, op, frame)?;
                if counter.factory.is_none() {
                    return Ok(true);
                }
                let arg = frame.get(args[0])?;
                if let Err(e) = self.provider_frame(state, start, 15, &[arg]) {
                    // A failed process cannot retain a class monitor or
                    // make a partially constructed record visible.
                    state.progress()?.factory.locked = false;
                    return Err(e);
                }
                let slot = &mut state.progress()?.factory;
                if slot.locked {
                    return Err(Bad);
                }
                frame.result = Some(slot.result.take().ok_or(Bad)?);
            }
            Op::Result(dst) => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            Op::Invoke {
                target: Call::Local(reference),
                argc: 1,
                args,
            } => {
                let f = counter.factory.as_ref().ok_or(Bad)?;
                let progress = state.progress()?;
                let index = progress.index.ok_or(Bad)?;
                let item = frame.get(args[0])?;
                if let Some(profile) = &counter.profile
                    && reference == usize::from(profile.query)
                {
                    self.query_profile(state, start, item, frame)?;
                } else {
                    if reference != usize::from(f.config_reference)
                        || progress.slot(index)? != item
                        || item == Value::Int(0)
                    {
                        return Err(Bad);
                    }
                    self.provider_frame(state, start, 17, &[item])?;
                    if counter.profile.is_none() {
                        return Ok(true);
                    }
                    frame.result = Some(state.take_profile()?);
                }
            }
            Op::Return(Some(src)) if counter.profile.is_some() => {
                state.finish_count(frame.get(src)?)?;
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }

    pub(in crate::activity::prologue::provider) fn index_service(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        slot: usize,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        if frame.result.is_some() != (slot == 17 && matches!(op, Op::Result(_))) {
            return Err(Bad);
        }
        let counter = start
            .following
            .as_ref()
            .and_then(|link| link.counter.as_ref())
            .ok_or(Bad)?;
        let layout = &counter.layouts[1];
        let f = counter.factory.as_ref().ok_or(Bad)?;
        let p = state.progress()?;
        let index = p.index.ok_or(Bad)?;
        let arg = Value::Int(i32::try_from(index).map_err(|_| Bad)?);
        let this = Run::handle(index)?;
        match (slot, op) {
            (
                15,
                Op::Startup(StartupOp::ReadStatic {
                    dst,
                    field,
                    opcode: 0x62,
                }),
            ) if layout.field == field => {
                frame.put(dst, p.ready(1)?.handle);
            }
            (15, Op::GetObject(dst, array, reg))
                if frame.get(array)? == p.ready(1)?.handle && frame.get(reg)? == arg =>
            {
                frame.put(dst, p.slot(index)?);
            }
            (15, Op::Class(dst, ClassId::Defined(1))) => frame.put(dst, LOCK),
            (15, Op::Monitor { register, enter }) => {
                p.factory.monitor(frame.get(register)?, enter)?
            }
            (15, Op::Startup(StartupOp::Allocate { dst, kind }))
                if layout.ty == kind && p.slot(index)? == Value::Int(0) =>
            {
                frame.put(dst, p.factory.allocate(index)?);
            }
            (
                15,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == usize::from(f.constructor)
                && frame.get(args[0])? == this
                && frame.get(args[1])? == arg =>
            {
                self.provider_frame(state, start, 16, &[this, arg])?;
            }
            (15, Op::PutObject(src, array, reg)) if frame.get(reg)? == arg => {
                let class = p.classes[1].as_mut().ok_or(Bad)?;
                p.factory
                    .publish(class, index, frame.get(src)?, frame.get(array)?)?;
            }
            (15, Op::Return(Some(src))) if frame.get(src)? == this && p.slot(index)? == this => {
                if p.factory.locked || p.factory.result.is_some() {
                    return Err(Bad);
                }
                p.factory.result = Some(this);
                return Ok(true);
            }
            (
                16,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(f.base_init) && frame.get(args[0])? == this => {
                p.factory.update(index, Status::New, Status::Base)?;
            }
            (
                16,
                Op::ProviderField {
                    register,
                    field,
                    store: true,
                },
            ) if field == f.field && frame.get(register)? == arg => {
                let Value::Int(value) = frame.get(register)? else {
                    return Err(Bad);
                };
                p.factory
                    .update(index, Status::Base, Status::Stored(value))?;
            }
            (16, Op::Return(None)) => {
                let Some(&Status::Stored(value)) = p.factory.items.get(&index) else {
                    return Err(Bad);
                };
                p.factory
                    .update(index, Status::Stored(value), Status::Ready(value))?;
                return Ok(true);
            }
            (
                17,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if field == f.field && !p.factory.locked => {
                frame.put(dst, p.factory.read_field(index, frame.get(receiver)?)?);
            }
            (
                17,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(f.request)
                && frame.get(args[0])? == arg
                && !p.factory.locked
                && p.factory.waiting.is_none() =>
            {
                if counter.profile.is_none() {
                    p.factory.waiting = Some(f.request);
                    return Ok(true);
                }
                self.invoke_profile(state, start, arg, frame)?;
            }
            (17, Op::Result(dst)) if counter.profile.is_some() => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            (17, Op::Return(Some(src))) if counter.profile.is_some() => {
                state.return_profile(frame.get(src)?)?;
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl State {
    pub(super) fn report_index(
        &self,
        link: &Following,
        progress: &Progress,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        let counter = link.counter.as_ref().ok_or(Bad)?;
        let second = &counter.layouts[1];
        let b = progress.ready(1)?;
        let f = counter.factory.as_ref().ok_or(Bad)?;
        let item = progress.index.ok_or(Bad)?;
        if counter.profile.is_some() {
            return self.report_profiles(link, progress, out);
        }
        if self.calls[15..18].contains(&0)
            || progress.factory.locked
            || progress.factory.result.is_some()
            || progress.factory.waiting != Some(f.request)
            || progress.slot(item)? != Run::handle(item)?
        {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider class={}/{} clinit={} calls={} steps={} field={} slots={} integers={} invoking={}/{}",
            link.file,second.ty,second.init,self.calls[14],self.steps[14],b.field,b.array()?.len(),b.values.len()-1,link.file,counter.target).map_err(|_|Bad)?;
        writeln!(out,"APK prologue provider factory={} calls={} steps={} constructor={} calls={} steps={} field={} index={} monitor_held=false",
            counter.target,self.calls[15],self.steps[15],f.constructor,self.calls[16],self.steps[16],f.field,item).map_err(|_|Bad)?;
        writeln!(out,"APK prologue provider invoking=1/{} target={}/{} {} calls={} steps={} waiting={}/{} target=1/{} {}",
            f.config_reference,link.file,f.config,f.name.escape_default(),self.calls[17],self.steps[17],link.file,f.request,f.target,f.target_name.escape_default()).map_err(|_|Bad)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn active() -> Class {
        let mut class = Class::new(1, 3, 4, &[]).unwrap();
        class.elements = Some(vec![None; 4]);
        class.values.insert(class.field, class.handle);
        class.ready = true;
        class
    }

    #[test]
    fn provider_initialization_keeps_new_indexed_items_private_until_constructor_return() {
        let mut class = active();
        let array = class.handle;
        let mut factory = Run::default();
        assert!(factory.allocate(0).is_err());
        assert!(
            factory
                .monitor(Value::Class(ClassId::Defined(0)), true)
                .is_err()
        );
        factory.monitor(LOCK, true).unwrap();
        assert!(factory.monitor(LOCK, true).is_err());
        let item = factory.allocate(0).unwrap();
        assert!(factory.allocate(0).is_err());
        assert!(factory.update(0, Status::Base, Status::Stored(0)).is_err());
        for (old, new) in [
            (Status::New, Status::Base),
            (Status::Base, Status::Stored(0)),
            (Status::Stored(0), Status::Ready(0)),
        ] {
            assert!(factory.read_field(0, item).is_err());
            assert!(factory.publish(&mut class, 0, item, array).is_err());
            factory.update(0, old, new).unwrap();
        }
        assert!(factory.publish(&mut class, 1, item, array).is_err());
        assert!(
            factory
                .publish(&mut class, 0, item, Value::Object(FIRST_ARRAY))
                .is_err()
        );
        assert!(factory.publish(&mut class, 0, array, array).is_err());
        factory.publish(&mut class, 0, item, array).unwrap();
        assert!(factory.publish(&mut class, 0, item, array).is_err());
        assert_eq!(class.array().unwrap(), &[Some(item), None, None, None]);
        factory.monitor(LOCK, false).unwrap();
        assert!(factory.monitor(LOCK, false).is_err());
        assert_eq!(factory.read_field(0, item), Ok(Value::Int(0)));
        assert!(factory.read_field(1, item).is_err());
        assert!(active().array().unwrap().iter().all(Option::is_none));
    }
}
