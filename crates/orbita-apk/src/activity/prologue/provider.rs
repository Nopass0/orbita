//! A separate DEX register namespace in the existing Application process.
//! Only native service traps can mutate these event-local objects. No path,
//! provider registration or handle is sent to the host filesystem.
use super::*;
use crate::dex::bootstrap::{ProviderService as Service, ProviderStart, ProviderValue as Initial};
use alloc::collections::BTreeMap;

#[path = "provider_attach.rs"]
mod attach;
#[path = "provider_builder.rs"]
mod builder;
#[path = "provider_events.rs"]
mod events;
#[path = "provider_metadata.rs"]
mod metadata;
#[path = "provider_parser.rs"]
mod parser;
#[path = "provider_root.rs"]
mod root;
use crate::dex::bootstrap::ProviderXmlApi as XmlApi;
const MAX_OBJECTS: usize = 32;

enum Object {
    New(Service),
    Strategy(parser::Strategy),
    ResolvedInfo(u32),
    Bundle(u32),
    XmlParser(u32),
    XmlText(String),
    PathParts([Option<Value>; 1]),
    Strings(Vec<u16>),
    File(String),
    Map(BTreeMap<String, Value>),
    Authorities(Vec<String>),
    SecurityException(Option<u16>),
}

#[derive(Default)]
pub(super) struct State {
    fields: BTreeMap<u16, Value>,
    objects: Vec<Object>,
    // The superclass constructor creates an unattached ContentProvider.
    // No Context, authority or permission is available until attachInfo.
    detached: bool,
    writes: usize,
    pull: events::Progress,
    calls: [usize; 10],
    steps: [usize; 10],
    canonical: Option<Value>,
    inserted: usize,
    built: Option<Value>,
    returned: Option<Value>,
    attachment: Option<attach::Attachment>,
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

    pub(super) fn report(&self, start: &ProviderStart, out: &mut String) -> Result<&'static str> {
        if self.detached == self.attachment.is_some() || self.calls[..2].contains(&0) {
            return Err(Bad);
        }
        let ([init, ctor], attach) = start.ids();
        let (mut columns, mut files, mut maps) = (0, 0, 0);
        for (index, object) in self.objects.iter().enumerate() {
            match object {
                Object::Strings(items) => columns += items.len(),
                Object::File(path) if !path.is_empty() => {
                    if self.fields.values().any(|v| *v == Value::Object(index)) {
                        files += 1;
                    }
                }
                Object::XmlText(_) | Object::PathParts([Some(_)]) if self.pull.opened() => {}
                Object::Map(map) if !map.is_empty() && self.owns_roots(index, map) => {}
                Object::Map(map) if map.is_empty() => {
                    if self.fields.values().any(|v| *v == Value::Object(index)) {
                        maps += 1;
                    }
                }
                Object::Strategy(strategy) if start.parser.is_some() && strategy.ready() => {}
                Object::ResolvedInfo(_) if start.parser.is_some() => {}
                Object::Bundle(id) | Object::XmlParser(id) if *id == self.resolved()? => {}
                Object::Authorities(names)
                    if self
                        .attachment
                        .as_ref()
                        .is_some_and(|a| names.len() == 1 && names[0] == a.authority) => {}
                _ => return Err(Bad),
            }
        }
        write!(out,"APK prologue provider constructed clinit={init} calls={} steps={} init={ctor} calls={} steps={} writes={} strings={columns} files={files} maps={maps}",
            self.calls[0],self.steps[0],self.calls[1],self.steps[1],self.writes).map_err(|_|Bad)?;
        match (&self.attachment, &start.binding) {
            (Some(a), Some(binding)) if !self.calls[..4].contains(&0) => {
                write!(out,"\nAPK prologue provider attachInfo={attach} calls={} steps={} uid={} super_bound=true onCreate={} calls={} steps={} returned={}",
                    self.calls[3],self.steps[3],a.uid,start.create_id(),self.calls[2],self.steps[2],a.created.ok_or(Bad)?).map_err(|_|Bad)?;
                match &start.cache {
                    Some(cache) if self.calls[4] > 0 && a.miss.is_some() && a.miss == a.monitor => {
                        writeln!(
                            out,
                            " monitor_released=true invoked={} {}",
                            binding.strategy,
                            binding.strategy_name.escape_default()
                        )
                        .map_err(|_| Bad)?;
                        write!(out,"APK prologue provider cache={} calls={} steps={} hit=false monitor_held=true",
                             binding.strategy,self.calls[4],self.steps[4]).map_err(|_|Bad)?;
                        match &start.parser {
                            Some(link)
                                if !self.calls[5..7].contains(&0) && self.returned.is_none() =>
                            {
                                writeln!(
                                    out,
                                    " invoked={} {}",
                                    cache.parse,
                                    cache.parse_name.escape_default()
                                )
                                .map_err(|_| Bad)?;
                                write!(out,"APK prologue provider parser={} calls={} steps={} init={} calls={} steps={} resolved={:#010x}",
                                    cache.parse,self.calls[6],self.steps[6],link.init,self.calls[5],self.steps[5],self.resolved()?).map_err(|_|Bad)?;
                                match &link.xml {
                                    Some(xml) if self.calls[7] > 0 => {
                                        writeln!(
                                            out,
                                            " invoked={} {}",
                                            link.metadata,
                                            link.metadata_name.escape_default()
                                        )
                                        .map_err(|_| Bad)?;
                                        write!(out,"APK prologue provider metadata={} calls={} steps={} parser_returned=true next={} ",
                                            link.metadata,self.calls[7],self.steps[7],xml.next).map_err(|_|Bad)?;
                                        let waiting = a.waiting.ok_or(Bad)?;
                                        self.pull.report(out)?;
                                        match (
                                            &link.builder,
                                            link.bindings.get(&usize::from(waiting)),
                                        ) {
                                            (None, Some(XmlApi::BuildPath(name)))
                                                if self.calls[8] == 0 =>
                                            {
                                                writeln!(
                                                    out,
                                                    " waiting={waiting} {}",
                                                    name.escape_default()
                                                )
                                                .map_err(|_| Bad)?;
                                            }
                                            (Some(b), Some(XmlApi::Directory(cache)))
                                                if self.calls[8] > 0 && self.calls[9] > 0 =>
                                            {
                                                let added = link.root.as_ref().ok_or(Bad)?;
                                                let Some(XmlApi::BuildPath(build_name)) =
                                                    link.bindings.get(&usize::from(b.id))
                                                else {
                                                    return Err(Bad);
                                                };
                                                let Some(XmlApi::AddRoot(add_name)) =
                                                    link.bindings.get(&usize::from(added.id))
                                                else {
                                                    return Err(Bad);
                                                };
                                                if self.canonical.is_some()
                                                    || self.built.is_some()
                                                    || self.inserted == 0
                                                {
                                                    return Err(Bad);
                                                }
                                                writeln!(
                                                    out,
                                                    " invoked={} {}",
                                                    b.id,
                                                    build_name.escape_default()
                                                )
                                                .map_err(|_| Bad)?;
                                                writeln!(out,"APK prologue provider builder={} calls={} steps={} file_returned=true invoked={} {}",
                                                    b.id,self.calls[8],self.steps[8],added.id,add_name.escape_default()).map_err(|_|Bad)?;
                                                let directory = if *cache {
                                                    "getCacheDir"
                                                } else {
                                                    "getFilesDir"
                                                };
                                                writeln!(out,"APK prologue provider addRoot={} calls={} steps={} roots={} waiting={} Context.{}",
                                                    added.id,self.calls[9],self.steps[9],self.inserted,waiting,directory).map_err(|_|Bad)?;
                                            }
                                            (Some(b), Some(XmlApi::AddRoot(name)))
                                                if self.calls[8] > 0 =>
                                            {
                                                self.file(self.built.ok_or(Bad)?)?;
                                                let Some(XmlApi::BuildPath(method)) =
                                                    link.bindings.get(&usize::from(b.id))
                                                else {
                                                    return Err(Bad);
                                                };
                                                writeln!(
                                                    out,
                                                    " invoked={} {}",
                                                    b.id,
                                                    method.escape_default()
                                                )
                                                .map_err(|_| Bad)?;
                                                writeln!(out,"APK prologue provider builder={} calls={} steps={} file_returned=true waiting={} {}",
                                                    b.id,self.calls[8],self.steps[8],waiting,name.escape_default()).map_err(|_|Bad)?;
                                            }
                                            _ => return Err(Bad),
                                        }
                                    }
                                    None if self.calls[7] == 0
                                        && a.waiting == Some(link.metadata) =>
                                    {
                                        writeln!(
                                            out,
                                            " waiting={} {}",
                                            link.metadata,
                                            link.metadata_name.escape_default()
                                        )
                                        .map_err(|_| Bad)?;
                                    }
                                    _ => return Err(Bad),
                                }
                            }
                            None if a.waiting == Some(cache.parse)
                                && self.calls[5..].iter().all(|&n| n == 0) =>
                            {
                                writeln!(
                                    out,
                                    " waiting={} {}",
                                    cache.parse,
                                    cache.parse_name.escape_default()
                                )
                                .map_err(|_| Bad)?;
                            }
                            _ => return Err(Bad),
                        }
                    }
                    None if self.calls[4] == 0
                        && a.waiting == Some(binding.strategy)
                        && a.monitor.is_none() =>
                    {
                        writeln!(
                            out,
                            " monitor_held=false waiting={} {}",
                            binding.strategy,
                            binding.strategy_name.escape_default()
                        )
                        .map_err(|_| Bad)?;
                    }
                    _ => return Err(Bad),
                }
                Ok("inside")
            }
            (None, None) if self.calls[2..].iter().all(|&n| n == 0) => {
                writeln!(out, " detached=true waiting={attach}").map_err(|_| Bad)?;
                Ok("before")
            }
            _ => Err(Bad),
        }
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
        let mut state = State::default();
        state.fields(start, true)?;
        self.provider_frame(&mut state, start, 0, &[])?;
        state.fields(start, false)?;
        self.provider_frame(&mut state, start, 1, &[Value::Provider])?;
        if start.binding.is_some() {
            self.provider_frame(
                &mut state,
                start,
                3,
                &[Value::Provider, Value::Application, Value::ProviderInfo],
            )?;
        }
        self.provider = Some(state);
        Ok(())
    }

    // The class initializer, instance, override and nested callback all
    // consume the same native image and instruction budget as Application.
    fn provider_frame(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        index: usize,
        params: &[Value],
    ) -> Result<()> {
        self.checked_context()?;
        let methods = start.process_methods();
        let mut frame = Frame::from_methods(methods, index, params)?;
        let body = methods[index].as_ref().ok_or(Bad)?;
        if state.calls[index] != 0 {
            return Err(Bad);
        }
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
            let cost = budget - self.fuel;
            let changed = changed_registers(&prior, &frame.regs[..n]);
            if index == 6 {
                let parser = start.parser.as_ref().ok_or(Bad)?;
                let method = start.cache.as_ref().ok_or(Bad)?.parse;
                if !parser.allows(method, from, frame.ip, cost, changed) {
                    return Err(Bad);
                }
            } else if index == 8 {
                let builder = start
                    .parser
                    .as_ref()
                    .and_then(|p| p.builder.as_ref())
                    .ok_or(Bad)?;
                if !builder.allows(from, frame.ip, cost, changed) {
                    return Err(Bad);
                }
            } else if index == 9 {
                let root = start
                    .parser
                    .as_ref()
                    .and_then(|p| p.root.as_ref())
                    .ok_or(Bad)?;
                if !root.allows(from, frame.ip, cost, changed) {
                    return Err(Bad);
                }
            } else if let Some(Op::If {
                condition,
                left,
                right: None,
                target,
            }) = body.ops.get(from)
            {
                // Validate the site already selected by native code,
                // including null checks on opaque metadata references.
                let value = frame.get(*left)?;
                let valid = match index {
                    3 | 4 => {
                        cost == 2 && attach::valid_site(*condition, value, from, *target, frame.ip)
                    }
                    7 => {
                        metadata::site(&body.ops, *condition, value, from, *target, frame.ip, cost)
                    }
                    _ => false,
                };
                if !valid || changed != 0 {
                    return Err(Bad);
                }
            } else {
                let span = body.ops.get(from..frame.ip).ok_or(Bad)?;
                if cost != span.len() + 1
                    || changed & !constant_destinations(span, body.registers)? != 0
                {
                    return Err(Bad);
                }
            }
            let op = *body.ops.get(frame.ip).ok_or(Bad)?;
            frame.ip += 1;
            state.calls[index] += 1;
            state.steps[index] += cost;
            match index {
                0 | 1 => {
                    if !state.service(start, index == 0, op, &mut frame)? {
                        continue;
                    }
                }
                2 => state.created(op, &frame)?,
                5 => {
                    if !state.strategy_constructor(start, op, &mut frame)? {
                        continue;
                    }
                }
                9 => {
                    if self.root_service(state, start, op, &mut frame)? {
                        return Ok(());
                    }
                    continue;
                }
                8 => {
                    if !state.builder_service(start, op, &mut frame)? {
                        continue;
                    }
                }
                7 => {
                    if self.metadata_service(state, start, op, &mut frame)? {
                        return Ok(());
                    }
                    continue;
                }
                6 => {
                    if self.parser_service(state, start, op, &mut frame)? {
                        return Ok(());
                    }
                    continue;
                }
                3 | 4 => {
                    // A suspended private call has no result register.
                    if self.attach_service(state, start, index, op, &mut frame)? {
                        return Ok(());
                    }
                    continue;
                }
                _ => return Err(Bad),
            }
            if frame.ip != body.ops.len() {
                return Err(Bad);
            }
            return Ok(());
        }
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
