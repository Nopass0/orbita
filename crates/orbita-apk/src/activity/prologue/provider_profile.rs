//! Synchronous continuation of an indexed lookup into a second class.
//! Objects stay private to this authenticated event. Only the machine
//! code's predicate, count and callback can return these scalar results.
use super::*;
#[path = "provider_profile_fields.rs"]
mod fields;
#[path = "provider_profile_report.rs"]
mod report;
#[cfg(test)]
#[path = "provider_profile_tests.rs"]
mod tests;

const CLASS_LOCK: Value = Value::Class(ClassId::Defined(0));
const FIRST_PROFILE: usize = FIRST_ITEM + 7;
const FIRST_LOCK: usize = FIRST_PROFILE + 7;

#[derive(Default)]
pub(in crate::activity::prologue::provider::next::counter) struct ProfileRun {
    reserved: bool,
    records: Vec<fields::Record>,
    class_lock: bool,
    lock: Option<Value>,
    result: Option<Value>,
    checked: Vec<bool>,
    hits: usize,
    total: Option<i32>,
}

impl ProfileRun {
    fn reserve(&mut self, slots: usize, capacity: &mut usize, fuel: &mut usize) -> Result<()> {
        if self.reserved || !(1..=7).contains(&slots) || *capacity > STEPS || *fuel > *capacity {
            return Err(Error::Budget);
        }
        // The two complete factory methods, constructors and predicate
        // share the event's original charge and cannot exceed STEPS.
        let extra = (slots * 128 + 16).min(STEPS - *capacity);
        *capacity += extra;
        *fuel += extra;
        self.reserved = true;
        Ok(())
    }
    fn idle(&self) -> bool {
        !self.class_lock && self.lock.is_none() && self.result.is_none()
    }
    fn handoff(&mut self, value: Value) -> Result<()> {
        if !self.idle() {
            return Err(Bad);
        }
        self.result = Some(value);
        Ok(())
    }
    fn monitor(&mut self, value: Value, enter: bool) -> Result<()> {
        if value != CLASS_LOCK || self.class_lock == enter || self.lock.is_some() {
            return Err(Bad);
        }
        self.class_lock = enter;
        Ok(())
    }
}

impl Progress {
    pub(in crate::activity::prologue::provider::next::counter) fn accepts_next(
        &self,
        index: usize,
        bound: bool,
    ) -> bool {
        if self.factory.locked || self.factory.result.is_some() || self.factory.waiting.is_some() {
            return false;
        }
        match self.index {
            None => index == 0,
            Some(old) => {
                bound
                    && index == old + 1
                    && self.profile.reserved
                    && self.profile.idle()
                    && self.profile.checked.len() == index
                    && self.profile.records.len() == index
                    && self.profile.total.is_none()
            }
        }
    }

    fn profile_slot(&self, index: usize) -> Result<Value> {
        let value = *self.ready(0)?.array()?.get(index).ok_or(Bad)?;
        match value {
            Some(handle)
                if handle == Value::Object(FIRST_PROFILE + index)
                    && self
                        .profile
                        .records
                        .get(index)
                        .is_some_and(fields::Record::complete) =>
            {
                Ok(handle)
            }
            None => Ok(Value::Int(0)),
            _ => Err(Bad),
        }
    }
}

impl State {
    pub(in crate::activity::prologue::provider) fn iterating(&self) -> bool {
        self.following
            .as_ref()
            .and_then(|f| f.counter.as_deref())
            .is_some_and(|p| {
                p.profile.reserved && p.index.is_some_and(|i| i < 7) && p.profile.total.is_none()
            })
    }
    pub(in crate::activity::prologue::provider::next::counter) fn reserve_iterations(
        &mut self,
        capacity: &mut usize,
        fuel: &mut usize,
    ) -> Result<()> {
        let p = self.progress()?;
        let slots = p.ready(0)?.array()?.len();
        p.profile.reserve(slots, capacity, fuel)
    }
    pub(super) fn take_profile(&mut self) -> Result<Value> {
        let p = self.progress()?;
        let value = p.profile.result.take().ok_or(Bad)?;
        if value == Value::Int(0) || value != p.profile_slot(p.index.ok_or(Bad)?)? {
            return Err(Bad);
        }
        Ok(value)
    }
    pub(super) fn return_profile(&mut self, value: Value) -> Result<()> {
        let p = self.progress()?;
        if value == Value::Int(0) || value != p.profile_slot(p.index.ok_or(Bad)?)? {
            return Err(Bad);
        }
        p.profile.handoff(value)
    }
    pub(super) fn finish_count(&mut self, value: Value) -> Result<()> {
        let p = self.progress()?;
        let Value::Int(count) = value else {
            return Err(Bad);
        };
        let n = p.ready(0)?.array()?.len();
        if !p.profile.idle()
            || p.profile.total.is_some()
            || p.profile.checked.len() != n
            || p.profile.records.len() != n
            || p.profile.hits != n
            || p.index != n.checked_sub(1)
            || usize::try_from(count).ok() != Some(p.profile.checked.iter().filter(|&&v| v).count())
        {
            return Err(Bad);
        }
        p.profile.total = Some(count);
        Ok(())
    }
}

impl Event<'_> {
    pub(in crate::activity::prologue::provider) fn observer_service(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let link = start.following.as_ref().ok_or(Bad)?;
        let receiver = state.following.as_mut().ok_or(Bad)?;
        if receiver.finished.is_some() || frame.result.is_some() != matches!(op, Op::Result(_)) {
            return Err(Bad);
        }
        match op {
            Op::Invoke { .. } => {
                receiver.callback(link, op, frame, self.checked_context()?.source.uid)?;
                let Some(counter) = link.counter.as_ref() else {
                    return Ok(true);
                };
                self.enter_counter(state, start)?;
                if counter.profile.is_none() {
                    return Ok(true);
                }
                let count = state.progress()?.profile.total.ok_or(Bad)?;
                frame.result = Some(Value::Int(count));
            }
            Op::Result(dst) => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            Op::Return(Some(src)) if receiver.waiting == Some(link.reference) => {
                let result = match frame.get(src)? {
                    Value::Int(0) => false,
                    Value::Int(1) => true,
                    _ => return Err(Bad),
                };
                receiver.finished = Some(result);
                receiver.waiting = None;
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }

    pub(super) fn invoke_profile(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        arg: Value,
        frame: &mut Frame,
    ) -> Result<()> {
        if let Err(error) = self.provider_frame(state, start, 18, &[arg]) {
            state.progress()?.profile.class_lock = false;
            return Err(error);
        }
        frame.result = Some(state.take_profile()?);
        Ok(())
    }

    pub(super) fn query_profile(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        item: Value,
        frame: &mut Frame,
    ) -> Result<()> {
        let p = state.progress()?;
        let index = p.index.ok_or(Bad)?;
        if !p.profile.idle()
            || p.profile.checked.len() != index
            || item == Value::Int(0)
            || item != p.profile_slot(index)?
        {
            return Err(Bad);
        }
        if let Err(error) = self.provider_frame(state, start, 21, &[item]) {
            state.progress()?.profile.lock = None;
            return Err(error);
        }
        let p = state.progress()?;
        let value = p.profile.result.take().ok_or(Bad)?;
        p.profile.checked.push(match value {
            Value::Int(0) => false,
            Value::Int(1) => true,
            _ => return Err(Bad),
        });
        frame.result = Some(value);
        Ok(())
    }

    pub(in crate::activity::prologue::provider) fn profile_service(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        slot: usize,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let link = start.following.as_ref().ok_or(Bad)?;
        let counter = link.counter.as_ref().ok_or(Bad)?;
        let profile = counter.profile.as_ref().ok_or(Bad)?;
        let p = state.progress()?;
        let index = p.index.ok_or(Bad)?;
        if !p.profile.reserved
            || p.profile.total.is_some()
            || index >= p.ready(0)?.array()?.len()
            || frame.result.is_some() != (slot == 20 && matches!(op, Op::Result(_)))
        {
            return Err(Bad);
        }
        if slot != 18 {
            return self.record_service(state, start, slot, op, frame);
        }
        let layout = &counter.layouts[0];
        let arg = Value::Int(index as i32);
        let this = Value::Object(FIRST_PROFILE + index);
        match op {
            Op::Startup(StartupOp::ReadStatic {
                dst,
                field,
                opcode: 0x62,
            }) if field == layout.field => {
                frame.put(dst, p.ready(0)?.handle);
            }
            Op::GetObject(dst, array, reg)
                if frame.get(array)? == p.ready(0)?.handle && frame.get(reg)? == arg =>
            {
                frame.put(dst, p.profile_slot(index)?);
            }
            Op::Class(dst, ClassId::Defined(0)) => frame.put(dst, CLASS_LOCK),
            Op::Monitor { register, enter } => p.profile.monitor(frame.get(register)?, enter)?,
            Op::Startup(StartupOp::Allocate { dst, kind })
                if kind == layout.ty
                    && p.profile.class_lock
                    && p.profile_slot(index)? == Value::Int(0)
                    && p.profile.records.len() == index =>
            {
                let record = fields::Record::new(profile.defaults())?;
                p.profile.records.push(record);
                frame.put(dst, this);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 2,
                args,
            } if id == usize::from(profile.constructor)
                && p.profile.class_lock
                && frame.get(args[0])? == this
                && frame.get(args[1])? == arg =>
            {
                self.provider_frame(state, start, 19, &[this, arg])?;
            }
            Op::PutObject(src, array, reg)
                if p.profile.class_lock
                    && p.profile
                        .records
                        .get(index)
                        .is_some_and(fields::Record::complete)
                    && frame.get(array)? == p.ready(0)?.handle
                    && frame.get(reg)? == arg
                    && frame.get(src)? == this =>
            {
                let cell = p.classes[0]
                    .as_mut()
                    .and_then(|c| c.elements.as_mut())
                    .and_then(|a| a.get_mut(index))
                    .ok_or(Bad)?;
                if cell.is_some() {
                    return Err(Bad);
                }
                *cell = Some(this);
            }
            Op::Return(Some(reg)) if frame.get(reg)? == this && p.profile_slot(index)? == this => {
                p.profile.handoff(this)?;
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}
