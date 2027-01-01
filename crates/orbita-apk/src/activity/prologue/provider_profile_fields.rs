//! The constructor and its super call write one object. A bounded set
//! of typed fields is kept for each actual array element.
use super::*;
use alloc::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    New,
    Base,
    Inherited,
    NewLock,
    InitializedLock,
    Complete,
}

pub(super) struct Record {
    fields: BTreeMap<u16, Value>,
    written: BTreeSet<u16>,
    stage: Stage,
}

impl Record {
    pub(super) fn new<'a>(defaults: impl Iterator<Item = (u16, &'a str)>) -> Result<Self> {
        let mut fields = BTreeMap::new();
        for (id, kind) in defaults {
            let initial = match kind {
                "I" | "Z" => Value::Int(0),
                "J" => Value::Long(0),
                k if k.starts_with(['L', '[']) => Value::Int(0),
                _ => return Err(Bad),
            };
            if fields.insert(id, initial).is_some() {
                return Err(Bad);
            }
        }
        Ok(Self {
            fields,
            written: BTreeSet::new(),
            stage: Stage::New,
        })
    }
    pub(super) fn complete(&self) -> bool {
        self.stage == Stage::Complete
    }
    pub(super) fn read(&self, field: u16) -> Result<Value> {
        self.fields.get(&field).copied().ok_or(Bad)
    }
    pub(super) fn write(&mut self, field: u16, value: Value) -> Result<()> {
        let dst = self.fields.get_mut(&field).ok_or(Bad)?;
        if self.stage == Stage::Complete || !self.written.insert(field) {
            return Err(Bad);
        }
        *dst = value;
        Ok(())
    }
}

impl Event<'_> {
    pub(super) fn record_service(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        slot: usize,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let counter = start
            .following
            .as_ref()
            .and_then(|f| f.counter.as_ref())
            .ok_or(Bad)?;
        let profile = counter.profile.as_ref().ok_or(Bad)?;
        let p = state.progress()?;
        let index = p.index.ok_or(Bad)?;
        let item = p.slot(index)?;
        let this = Value::Object(FIRST_PROFILE + index);
        let lock = Value::Object(FIRST_LOCK + index);
        let arg = Value::Int(index as i32);
        if item != Run::handle(index)?
            || p.factory.locked
            || (slot == 21 && (p.profile.class_lock || p.profile_slot(index)? != this))
            || (slot != 21 && (!p.profile.class_lock || p.profile.lock.is_some()))
        {
            return Err(Bad);
        }
        let record = p.profile.records.get_mut(index).ok_or(Bad)?;
        match (slot, op) {
            (
                19,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == usize::from(profile.parent)
                && record.stage == Stage::New
                && frame.get(args[0])? == this
                && frame.get(args[1])? == arg =>
            {
                self.provider_frame(state, start, 20, &[this, arg])?;
            }
            (19, Op::Startup(StartupOp::Allocate { dst, kind }))
                if kind == profile.lock_type && record.stage == Stage::Inherited =>
            {
                record.stage = Stage::NewLock;
                frame.put(dst, lock);
            }
            (
                19,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(profile.object_init)
                && record.stage == Stage::NewLock
                && frame.get(args[0])? == lock =>
            {
                record.stage = Stage::InitializedLock;
            }
            (
                19,
                Op::ProviderField {
                    register,
                    field,
                    store: true,
                },
            ) if record.stage == Stage::InitializedLock => {
                let value = match profile.kind(field)? {
                    "I" => {
                        let value = frame.get(register)?;
                        if !matches!(value, Value::Int(_)) {
                            return Err(Bad);
                        }
                        value
                    }
                    "Z" => {
                        let value = frame.get(register)?;
                        if !matches!(value, Value::Int(0 | 1)) {
                            return Err(Bad);
                        }
                        value
                    }
                    "J" => Value::Long(frame.long(register)?),
                    _ if field == profile.lock && frame.get(register)? == lock => lock,
                    _ => return Err(Bad),
                };
                record.write(field, value)?;
            }
            (19, Op::Return(None))
                if record.stage == Stage::InitializedLock && record.read(profile.lock)? == lock =>
            {
                record.stage = Stage::Complete;
                return Ok(true);
            }
            (
                20,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(profile.object_init)
                && frame.get(args[0])? == this
                && record.stage == Stage::New =>
            {
                record.stage = Stage::Base;
            }
            (
                20,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(counter.reference)
                && frame.get(args[0])? == arg
                && record.stage == Stage::Base
                && p.profile.hits == index
                && p.factory.result.is_none() =>
            {
                // Re-enter the same verified factory. A miss here would
                // contradict the preceding publication in this event.
                self.provider_frame(state, start, 15, &[arg])?;
                let p = state.progress()?;
                let value = p.factory.result.take().ok_or(Bad)?;
                if value != item || p.factory.locked || value != p.slot(index)? {
                    return Err(Bad);
                }
                p.profile.hits += 1;
                frame.result = Some(value);
            }
            (20, Op::Result(dst)) if record.stage == Stage::Base => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            (
                20,
                Op::ProviderField {
                    register,
                    field,
                    store: true,
                },
            ) if record.stage == Stage::Base => {
                let value = frame.get(register)?;
                if !((field == profile.parent_item && value == item)
                    || (field == profile.parent_index && value == arg))
                {
                    return Err(Bad);
                }
                record.write(field, value)?;
            }
            (20, Op::Return(None))
                if record.stage == Stage::Base
                    && p.profile.hits == index + 1
                    && record.read(profile.parent_item)? == item
                    && record.written.contains(&profile.parent_index)
                    && record.read(profile.parent_index)? == arg =>
            {
                record.stage = Stage::Inherited;
                return Ok(true);
            }
            (
                21,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if frame.get(receiver)? == this
                && ((field == profile.lock && p.profile.lock.is_none())
                    || (field == profile.tested && p.profile.lock == Some(lock))) =>
            {
                frame.put(dst, record.read(field)?);
            }
            (21, Op::Monitor { register, enter })
                if frame.get(register)? == lock
                    && record.read(profile.lock)? == lock
                    && p.profile.lock == (!enter).then_some(lock) =>
            {
                p.profile.lock = enter.then_some(lock);
            }
            (21, Op::Return(Some(reg))) if p.profile.lock.is_none() => {
                let value = frame.get(reg)?;
                if !matches!(value, Value::Int(0 | 1)) {
                    return Err(Bad);
                }
                p.profile.handoff(value)?;
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}
