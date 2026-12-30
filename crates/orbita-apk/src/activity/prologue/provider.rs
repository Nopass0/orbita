//! A separate DEX register namespace in the existing Application process.
//! Only native service traps can mutate these event-local objects. No path,
//! provider registration or handle is sent to the host filesystem.
use super::*;
use crate::dex::bootstrap::{ProviderService as Service, ProviderStart, ProviderValue as Initial};
use alloc::collections::BTreeMap;

const MAX_OBJECTS: usize = 32;

enum Object {
    New(Service),
    Strings(Vec<u16>),
    File(String),
    Map(BTreeMap<String, Value>),
}

#[derive(Default)]
pub(super) struct State {
    fields: BTreeMap<u16, Value>,
    objects: Vec<Object>,
    // The superclass constructor creates an unattached ContentProvider.
    // No Context, authority or permission is available until attachInfo.
    detached: bool,
    writes: usize,
    calls: [usize; 2],
    steps: [usize; 2],
}

impl State {
    pub(super) fn calls(&self) -> usize {
        self.calls.iter().sum()
    }

    fn allocate(&mut self, object: Object) -> Result<Value> {
        if self.objects.len() >= MAX_OBJECTS {
            return Err(Error::Budget);
        }
        let handle = self.objects.len();
        self.objects.push(object);
        Ok(Value::Object(handle))
    }

    fn fields(&mut self, start: &ProviderStart, shared: bool) -> Result<()> {
        for (id, default) in start.defaults(shared) {
            let value = match default {
                Initial::Null => Value::Int(0),
                Initial::Int(n) => Value::Int(n),
                Initial::Text(id) => {
                    start.text(id)?;
                    Value::String(id)
                }
            };
            if self.fields.insert(id, value).is_some() {
                return Err(Bad);
            }
        }
        Ok(())
    }

    fn write(
        &mut self,
        start: &ProviderStart,
        field: u16,
        shared: bool,
        value: Value,
    ) -> Result<()> {
        let kind = start.kind(field, shared)?;
        let valid = match value {
            Value::Int(_) => !shared && self.detached && kind == "I",
            Value::String(id) => shared && kind == "Ljava/lang/String;" && start.text(id).is_ok(),
            Value::Object(index) if shared => match self.objects.get(index) {
                Some(Object::File(_)) => kind == Service::File.owner(),
                Some(Object::Map(_)) => kind == Service::Map.owner(),
                Some(Object::Strings(_)) => kind == "[Ljava/lang/String;",
                _ => false,
            },
            _ => false,
        };
        if !valid {
            return Err(Bad);
        }
        *self.fields.get_mut(&field).ok_or(Bad)? = value;
        self.writes += 1;
        Ok(())
    }

    fn initialize(
        &mut self,
        start: &ProviderStart,
        service: Service,
        args: &[Value],
    ) -> Result<()> {
        let Some(&Value::Object(i)) = args.first() else {
            return Err(Bad);
        };
        let object = self.objects.get_mut(i).ok_or(Bad)?;
        if !matches!(object,Object::New(kind) if *kind==service) {
            return Err(Bad);
        }
        *object = match (service, args) {
            (Service::File, [_, Value::String(id)]) => {
                // Android java.io.File(String) holds a lexical name. No
                // open, normalization against a host root or URI grant.
                let raw = start.text(*id)?;
                let mut path = String::new();
                for c in raw.chars() {
                    if c != '/' || !path.ends_with('/') {
                        path.push(c);
                    }
                }
                if path.len() > 1 && path.ends_with('/') {
                    path.pop();
                }
                Object::File(path)
            }
            (Service::Map, [_]) => Object::Map(BTreeMap::new()),
            _ => return Err(Error::Framework),
        };
        Ok(())
    }

    fn invoke(
        &mut self,
        start: &ProviderStart,
        shared: bool,
        call: Call,
        params: &[Value],
    ) -> Result<Option<Value>> {
        match call {
            Call::ProviderInit if !shared && !self.detached && params == [Value::Provider] => {
                self.detached = true;
            }
            Call::FilledArray if shared && !params.is_empty() => {
                let mut items = Vec::with_capacity(params.len());
                for &value in params {
                    let Value::String(id) = value else {
                        return Err(Bad);
                    };
                    start.text(id)?;
                    items.push(id);
                }
                return Ok(Some(self.allocate(Object::Strings(items))?));
            }
            Call::Local(method) if shared => {
                self.initialize(start, start.service(method)?, params)?
            }
            _ => return Err(Error::Framework),
        }
        Ok(None)
    }

    fn service(
        &mut self,
        start: &ProviderStart,
        shared: bool,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        if frame.result.is_some() != matches!(op, Op::Result(_)) {
            return Err(Bad);
        }
        match op {
            Op::Label(dst, id) if shared => {
                start.text(id)?;
                frame.put(dst, Value::String(id));
            }
            Op::Startup(StartupOp::Allocate { dst, kind }) if shared => {
                let kind = start.object(kind)?;
                if kind == Service::Base {
                    return Err(Bad);
                }
                frame.put(dst, self.allocate(Object::New(kind))?);
            }
            Op::Invoke { target, argc, args } => {
                let mut values = [Value::Empty; 5];
                let count = usize::from(argc);
                for (i, &r) in args.get(..count).ok_or(Bad)?.iter().enumerate() {
                    values[i] = frame.get(r)?;
                }
                frame.result = self.invoke(start, shared, target, &values[..count])?;
            }
            Op::Result(dst) if shared => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            Op::Startup(StartupOp::Store {
                src,
                field,
                opcode: 0x69,
            }) if shared => {
                self.write(start, field, true, frame.get(src)?)?;
            }
            Op::ProviderField {
                register,
                field,
                store: true,
            } if !shared => {
                self.write(start, field, false, frame.get(register)?)?;
            }
            Op::Return(None) if shared != self.detached => {
                if self.objects.iter().any(|v| matches!(v, Object::New(_))) {
                    return Err(Bad);
                }
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }

    pub(super) fn report(&self, start: &ProviderStart, out: &mut String) -> Result<()> {
        if !self.detached || self.calls.contains(&0) {
            return Err(Bad);
        }
        let ([init, ctor], attach) = start.ids();
        let (mut columns, mut files, mut maps) = (0, 0, 0);
        for object in &self.objects {
            match object {
                Object::Strings(items) => columns += items.len(),
                Object::File(path) if !path.is_empty() => files += 1,
                Object::Map(map) if map.is_empty() => maps += 1,
                _ => return Err(Bad),
            }
        }
        writeln!(out,"APK prologue provider constructed clinit={init} calls={} steps={} init={ctor} calls={} steps={} writes={} strings={columns} files={files} maps={maps} detached=true waiting={attach}",
            self.calls[0],self.steps[0],self.calls[1],self.steps[1],self.writes).map_err(|_|Bad)
    }
}

impl Event<'_> {
    pub(super) fn construct_provider(&mut self, start: &ProviderStart) -> Result<()> {
        if self.phase != Phase::Attached
            || self.provider.is_some()
            || !core::ptr::eq(start, self.plan.provider_target()?.ok_or(Bad)?)
        {
            return Err(Bad);
        }
        let methods = start.construction();
        if methods.len() != 2 {
            return Err(Bad);
        }
        let mut state = State::default();
        for (index, method) in methods.iter().enumerate() {
            self.checked_context()?;
            let body = method.as_ref().ok_or(Bad)?;
            let shared = index == 0;
            state.fields(start, shared)?;
            let params: &[Value] = if shared { &[] } else { &[Value::Provider] };
            let mut frame = Frame::from_methods(methods, index, params)?;
            frame.method = self.plan.methods.len().checked_add(index).ok_or(Bad)?;
            let n = body.registers as usize;
            let mut prior = vec![None; n];
            loop {
                if self.fuel == 0 {
                    return Err(Error::Budget);
                }
                let from = frame.ip;
                let budget = self.fuel;
                prior.copy_from_slice(&frame.regs[..n]);
                frame.service(self.image, self.executor, body.registers, &mut self.fuel)?;
                self.checked_context()?;
                let span = body.ops.get(from..frame.ip).ok_or(Bad)?;
                let cost = budget - self.fuel;
                let changed = changed_registers(&prior, &frame.regs[..n]);
                if cost != span.len() + 1
                    || changed & !constant_destinations(span, body.registers)? != 0
                {
                    return Err(Bad);
                }
                let op = *body.ops.get(frame.ip).ok_or(Bad)?;
                frame.ip += 1;
                state.calls[index] += 1;
                state.steps[index] += cost;
                if state.service(start, shared, op, &mut frame)? {
                    if frame.ip != body.ops.len() {
                        return Err(Bad);
                    }
                    break;
                }
            }
        }
        self.provider = Some(state);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_initialization_keeps_virtual_file_map_and_string_array_separate() {
        let start = ProviderStart::test_bindings();
        let mut state = State::default();
        state.fields(&start, true).unwrap();
        assert_eq!(state.fields.len(), 4);
        assert_eq!(state.fields.get(&5), Some(&Value::String(1)));
        let file = state.allocate(Object::New(Service::File)).unwrap();
        assert!(state.write(&start, 2, true, file).is_err());
        assert!(
            state
                .invoke(&start, true, Call::Local(11), &[file])
                .is_err()
        );
        assert!(
            state
                .invoke(&start, true, Call::Local(10), &[file, Value::String(2)])
                .is_err()
        );
        let args = [file, Value::String(0)];
        assert_eq!(state.invoke(&start, true, Call::Local(10), &args), Ok(None));
        assert!(state.invoke(&start, true, Call::Local(10), &args).is_err());
        assert!(matches!(&state.objects[0],Object::File(s) if s=="/"));
        state.write(&start, 2, true, file).unwrap();
        assert!(state.write(&start, 1, true, file).is_err());
        let map = state.allocate(Object::New(Service::Map)).unwrap();
        assert_eq!(
            state.invoke(&start, true, Call::Local(11), &[map]),
            Ok(None)
        );
        state.write(&start, 1, true, map).unwrap();
        assert!(matches!(&state.objects[1],Object::Map(m) if m.is_empty()));
        assert!(
            state
                .invoke(&start, true, Call::FilledArray, &[map])
                .is_err()
        );
        let columns = state
            .invoke(
                &start,
                true,
                Call::FilledArray,
                &[Value::String(1), Value::String(0)],
            )
            .unwrap()
            .unwrap();
        state.write(&start, 3, true, columns).unwrap();
        assert!(matches!(&state.objects[2],Object::Strings(items) if items==&[1,0]));
        assert_eq!(state.writes, 3);
        let mut next = State::default();
        next.fields(&start, true).unwrap();
        assert!(next.objects.is_empty());
        assert_eq!(next.fields.get(&1), Some(&Value::Int(0)));
        assert!(next.write(&start, 3, true, columns).is_err());
    }

    #[test]
    fn provider_initialization_requires_detached_super_before_instance_store() {
        let start = ProviderStart::test_bindings();
        let mut state = State::default();
        state.fields(&start, false).unwrap();
        assert!(state.write(&start, 4, false, Value::Int(7)).is_err());
        for (shared, receiver) in [
            (true, Value::Provider),
            (false, Value::Application),
            (false, Value::ProviderInfo),
        ] {
            assert!(
                state
                    .invoke(&start, shared, Call::ProviderInit, &[receiver])
                    .is_err()
            );
        }
        assert_eq!(
            state.invoke(&start, false, Call::ProviderInit, &[Value::Provider]),
            Ok(None)
        );
        assert!(state.detached);
        assert!(
            state
                .invoke(&start, false, Call::ProviderInit, &[Value::Provider])
                .is_err()
        );
        assert!(
            state
                .invoke(&start, false, Call::ProviderAttach, &[Value::Provider])
                .is_err()
        );
        assert!(state.write(&start, 4, false, Value::String(0)).is_err());
        state.write(&start, 4, false, Value::Int(7)).unwrap();
        assert_eq!(state.fields.get(&4), Some(&Value::Int(7)));
        assert!(state.report(&start, &mut String::new()).is_err());
        for _ in 0..MAX_OBJECTS {
            state.allocate(Object::New(Service::File)).unwrap();
        }
        assert_eq!(
            state.allocate(Object::New(Service::File)),
            Err(Error::Budget)
        );
    }
}
