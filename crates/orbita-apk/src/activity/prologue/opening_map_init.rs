//! The desugared concurrent map uses the process Runtime and builds a
//! private ObjectStreamField[] before its first local helper. Keep the
//! partially initialized class private until <clinit> actually returns.
use super::*;
use crate::activity::processors::service;
use alloc::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cell {
    Initial(StaticValue),
    Reference(Value),
}

struct Record {
    name: String,
    kind: ClassId,
}

pub(super) struct State {
    pub(super) calls: usize,
    steps: usize,
    fields: BTreeMap<u16, Cell>,
    written: BTreeSet<u16>,
    array: Vec<Option<Value>>,
    records: Vec<Option<Record>>,
    runtime: Option<Value>,
    cpus: Option<i32>,
    pending: Option<usize>,
}

impl State {
    fn record(&self, handle: Value) -> Result<&Record> {
        let Value::StreamField(index) = handle else {
            return Err(Bad);
        };
        self.records
            .get(usize::from(index))
            .and_then(Option::as_ref)
            .ok_or(Bad)
    }
    fn assign(&mut self, handle: Value, name: &str, kind: ClassId) -> Result<()> {
        let Value::StreamField(index) = handle else {
            return Err(Bad);
        };
        if self.records.iter().flatten().any(|r| r.name == name) {
            return Err(Bad);
        }
        let slot = self.records.get_mut(usize::from(index)).ok_or(Bad)?;
        if slot.is_some() {
            return Err(Bad);
        }
        *slot = Some(Record {
            name: String::from(name),
            kind,
        });
        Ok(())
    }
    fn write(&mut self, field: u16, value: Cell) -> Result<()> {
        let dst = self.fields.get_mut(&field).ok_or(Bad)?;
        if !self.written.insert(field)
            || !matches!(
                (*dst, value),
                (
                    Cell::Initial(StaticValue::Int(_)),
                    Cell::Initial(StaticValue::Int(_))
                ) | (
                    Cell::Initial(StaticValue::Null),
                    Cell::Reference(Value::StreamArray)
                )
            )
        {
            return Err(Bad);
        }
        *dst = value;
        Ok(())
    }
    pub(super) fn validate(&self, body: &Inherited) -> Result<()> {
        let map = &body.delivery.activation.as_ref().ok_or(Bad)?.map;
        let link = map.init.as_ref().ok_or(Bad)?;
        let cpus = self.cpus.ok_or(Bad)?;
        if self.calls == 0
            || self.steps < self.calls
            || self.pending != Some(link.pending)
            || self.runtime != Some(Value::JavaRuntime)
            || cpus <= 0
            || self.fields.len() != link.initial.len()
            || self.written.len() != 5
            || self.fields.get(&link.cpu_field) != Some(&Cell::Initial(StaticValue::Int(cpus)))
            || self.fields.get(&link.array_field) != Some(&Cell::Reference(Value::StreamArray))
            || self.records.len() != 3
            || self.array.len() != self.records.len()
        {
            return Err(Bad);
        }
        for (i, entry) in self.array.iter().enumerate() {
            let r = self.record(entry.ok_or(Bad)?)?;
            if r.kind != link.serialized_kind(i)?
                || !link.labels.values().any(|n| n == &r.name)
                || self.array[..i].contains(entry)
            {
                return Err(Bad);
            }
        }
        Ok(())
    }
    pub(super) fn report(&self, body: &Inherited, out: &mut dyn core::fmt::Write) -> Result<()> {
        self.validate(body)?;
        let map = &body.delivery.activation.as_ref().ok_or(Bad)?.map;
        let link = map.init.as_ref().ok_or(Bad)?;
        let (file, _, method) = map.definition;
        writeln!(out,"APK prologue map_init entered={}/{} runtime={} processors={} cpus={} field={} ints={} array={} records={} calls={} steps={} waiting={}/{}",
          file,method,link.runtime,link.processors,self.cpus.ok_or(Bad)?,link.cpu_field,self.written.len()-1,link.array_field,
          self.records.len(),self.calls,self.steps,file,self.pending.ok_or(Bad)?).map_err(|_|Bad)
    }
}

impl Event<'_> {
    pub(super) fn start_map(&mut self, body: &Inherited, app: usize) -> Result<State> {
        let map = &body.delivery.activation.as_ref().ok_or(Bad)?.map;
        let link = map.init.as_ref().ok_or(Bad)?;
        let mut active = self.enter_linked(body, app, map.key(), &[])?;
        let mut run = State {
            calls: 0,
            steps: 0,
            fields: link
                .initial
                .iter()
                .map(|(&key, &value)| (key, Cell::Initial(value)))
                .collect(),
            written: BTreeSet::new(),
            array: Vec::new(),
            records: Vec::new(),
            runtime: None,
            cpus: None,
            pending: None,
        };
        loop {
            let (op, cost) = active.step(self)?;
            run.calls += 1;
            run.steps += cost;
            let frame = &mut active.frame;
            match op {
                Op::Startup(StartupOp::Store {
                    src,
                    field,
                    opcode: 0x67,
                }) => {
                    let Value::Int(n) = frame.get(src)? else {
                        return Err(Bad);
                    };
                    if field == link.cpu_field && Some(n) != run.cpus {
                        return Err(Bad);
                    }
                    run.write(field, Cell::Initial(StaticValue::Int(n)))?;
                }
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 0,
                    ..
                } if id == link.runtime && run.runtime.is_none() => {
                    let value = service(Call::GetRuntime, &[], || {
                        self.executor.available_processors()
                    })?;
                    run.runtime = Some(value);
                    frame.result = Some(value);
                }
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                } if id == link.processors && run.cpus.is_none() => {
                    let handle = frame.get(args[0])?;
                    if Some(handle) != run.runtime {
                        return Err(Bad);
                    }
                    let value = service(Call::AvailableProcessors, &[handle], || {
                        self.executor.available_processors()
                    })?;
                    let Value::Int(n) = value else {
                        return Err(Bad);
                    };
                    run.cpus = Some(n);
                    frame.result = Some(value);
                }
                Op::Result(dst) => {
                    let value = frame.result.take().ok_or(Bad)?;
                    frame.put(dst, value)
                }
                Op::NewArray(dst, count) if run.array.is_empty() => {
                    let Value::Int(n) = frame.get(count)? else {
                        return Err(Bad);
                    };
                    if n != 3 {
                        return Err(Bad);
                    }
                    run.array.resize(n as usize, None);
                    frame.put(dst, Value::StreamArray)
                }
                Op::Startup(StartupOp::Allocate { dst, kind })
                    if kind == link.stream && run.records.len() < run.array.len() =>
                {
                    let handle =
                        Value::StreamField(u8::try_from(run.records.len()).map_err(|_| Bad)?);
                    run.records.push(None);
                    frame.put(dst, handle)
                }
                Op::Class(dst, ty) if ty == link.serialized_kind(0)? => {
                    frame.put(dst, Value::Class(ty))
                }
                Op::Startup(StartupOp::ReadStatic {
                    dst,
                    field,
                    opcode: 0x62,
                }) if field == link.primitive => {
                    frame.put(dst, Value::Class(link.serialized_kind(1)?))
                }
                Op::Label(dst, key) if link.labels.contains_key(&key) => {
                    frame.put(dst, Value::String(key))
                }
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 3,
                    args,
                } if id == link.constructor => {
                    let (Value::String(name), Value::Class(kind)) =
                        (frame.get(args[1])?, frame.get(args[2])?)
                    else {
                        return Err(Bad);
                    };
                    run.assign(
                        frame.get(args[0])?,
                        link.labels.get(&name).ok_or(Bad)?,
                        kind,
                    )?;
                }
                Op::PutObject(src, array, index) if frame.get(array)? == Value::StreamArray => {
                    let handle = frame.get(src)?;
                    let Value::Int(index) = frame.get(index)? else {
                        return Err(Bad);
                    };
                    let index = usize::try_from(index).map_err(|_| Bad)?;
                    if run.record(handle)?.kind != link.serialized_kind(index)? {
                        return Err(Bad);
                    }
                    if run
                        .array
                        .get_mut(index)
                        .ok_or(Bad)?
                        .replace(handle)
                        .is_some()
                    {
                        return Err(Bad);
                    }
                }
                Op::Startup(StartupOp::Store {
                    src,
                    field,
                    opcode: 0x69,
                }) if field == link.array_field && !run.array.contains(&None) => {
                    run.write(field, Cell::Reference(frame.get(src)?))?;
                }
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 0,
                    ..
                } if id == link.pending => {
                    run.pending = Some(id);
                    break;
                }
                _ => return Err(Bad),
            }
        }
        run.validate(body)?;
        Ok(run)
    }
}
