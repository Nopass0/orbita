//! Event-private data for a checked static initializer. Object references
//! are opaque native slots. No application path or environment is queried.
use super::*;
use crate::dex::bootstrap::{Cell, Early, ObjectKind, Service};
use alloc::collections::BTreeSet;

const MAX_TEXT: usize = 512;
const DYNAMIC: u16 = 0x8000;
const MAX_OBJECTS: usize = 16;

// A native process has no Java VM. Only properties actually supplied by
// Orbita exist. Missing names produce Java null. Never consult EFI, the
// invoking terminal, a host JVM or the user's environment.
pub(super) fn property(name: &str) -> Result<Option<&'static str>> {
    if name.is_empty() || name.len() > 128 || name.chars().any(char::is_control) {
        return Err(Error::Framework);
    }
    Ok(match name {
        "file.separator" => Some("/"),
        "file.encoding" => Some("UTF-8"),
        "line.separator" => Some("\n"),
        "path.separator" => Some(":"),
        "os.name" => Some("Orbita"),
        #[cfg(target_arch = "x86_64")]
        "os.arch" => Some("x86_64"),
        #[cfg(target_arch = "aarch64")]
        "os.arch" => Some("aarch64"),
        _ => None,
    })
}

struct Tokens {
    text: String,
    separators: String,
    offset: usize,
}

impl Tokens {
    fn next(&self) -> Option<&str> {
        self.text
            .get(self.offset..)?
            .split(|ch| self.separators.contains(ch))
            .find(|s| !s.is_empty())
    }
    fn take(&mut self) -> Result<String> {
        let value = self.next().ok_or(Error::Framework)?.to_string();
        self.offset += self.text[self.offset..].find(value.as_str()).ok_or(Bad)? + value.len();
        Ok(value)
    }
}

enum Object {
    New(ObjectKind),
    Failure(String),
    Set(BTreeSet<String>),
    Tokens(Tokens),
    Builder(String),
}

enum Output {
    Value(Option<Value>),
    InvalidDecimal,
}

pub(super) enum Flow {
    Continue,
    Return(Option<Value>),
}

pub(super) struct Runtime {
    objects: Vec<Object>,
    strings: Vec<String>,
    fields: Vec<Cell>,
    writes: Vec<usize>,
    properties: Vec<(String, bool)>,
    log: Vec<(String, String)>,
    sdk_reads: usize,
    thrown: Option<(u16, String)>,
}
impl Runtime {
    pub(super) fn new(early: &Early) -> Self {
        Self {
            objects: Vec::new(),
            strings: Vec::new(),
            fields: early.fields.iter().map(|f| f.value).collect(),
            writes: Vec::new(),
            properties: Vec::new(),
            log: Vec::new(),
            sdk_reads: 0,
            thrown: None,
        }
    }

    fn allocate(&mut self, kind: ObjectKind) -> Result<Value> {
        if self.objects.len() >= MAX_OBJECTS {
            return Err(Error::Budget);
        }
        let index = self.objects.len() as u8;
        self.objects.push(Object::New(kind));
        Ok(Value::Instance(index))
    }
    fn object(&mut self, value: Value) -> Result<&mut Object> {
        let Value::Instance(id) = value else {
            return Err(Bad);
        };
        self.objects.get_mut(usize::from(id)).ok_or(Bad)
    }
    fn string<'a>(&'a self, early: &'a Early, value: Value) -> Result<&'a str> {
        Ok(match value {
            Value::String(idx) if idx >= DYNAMIC => {
                self.strings.get(usize::from(idx - DYNAMIC)).ok_or(Bad)?
            }
            Value::String(idx) => early.literals.get(&idx).ok_or(Bad)?,
            Value::Platform(s) => s,
            _ => return Err(Bad),
        })
    }
    fn save(&mut self, s: String) -> Result<Value> {
        if s.len() > MAX_TEXT || self.strings.len() >= 32 {
            return Err(Error::Budget);
        }
        let index = DYNAMIC + self.strings.len() as u16;
        self.strings.push(s);
        Ok(Value::String(index))
    }
    fn invoke(&mut self, early: &Early, service: Service, args: &[Value]) -> Result<Output> {
        let value = match (service, args) {
            // No class loading, file capability or synthetic exception
            // is supplied on behalf of an unavailable local dependency.
            (
                Service::UnlinkedLookup
                | Service::UnlinkedFiles
                | Service::Detail
                | Service::ErrorLog
                | Service::Init(ObjectKind::Path),
                _,
            ) => return Err(Error::Framework),
            (Service::Init(kind), [receiver, rest @ ..]) => {
                let object = match (kind, rest) {
                    (ObjectKind::Failure, [message]) => {
                        Object::Failure(self.string(early, *message)?.into())
                    }
                    (ObjectKind::Set, []) => Object::Set(BTreeSet::new()),
                    (ObjectKind::Builder, []) => Object::Builder(String::new()),
                    (ObjectKind::Tokens, [text, separators]) => Object::Tokens(Tokens {
                        text: self.string(early, *text)?.into(),
                        separators: self.string(early, *separators)?.into(),
                        offset: 0,
                    }),
                    _ => return Err(Bad),
                };
                let slot = self.object(*receiver)?;
                if !matches!(slot,Object::New(expected) if *expected==kind) {
                    return Err(Bad);
                }
                *slot = object;
                return Ok(Output::Value(None));
            }
            (Service::Property, [key]) => {
                if self.properties.len() >= 8 {
                    return Err(Error::Budget);
                }
                let key = self.string(early, *key)?.to_string();
                let value = property(&key)?;
                self.properties.push((key, value.is_some()));
                value.map_or(Value::Int(0), Value::Platform)
            }
            (Service::More, [receiver]) => {
                let Object::Tokens(tokens) = self.object(*receiver)? else {
                    return Err(Bad);
                };
                Value::Int(i32::from(tokens.next().is_some()))
            }
            (Service::Next, [receiver]) => {
                let Object::Tokens(tokens) = self.object(*receiver)? else {
                    return Err(Bad);
                };
                let value = tokens.take()?;
                self.save(value)?
            }
            (Service::Decimal, [input]) => {
                let text = self.string(early, *input)?;
                if !text.is_ascii() {
                    return Err(Error::Framework);
                }
                let Ok(num) = text.parse::<i32>() else {
                    return Ok(Output::InvalidDecimal);
                };
                Value::Int(num)
            }
            (Service::Append | Service::AppendInt, [receiver, input]) => {
                let text = if service == Service::AppendInt {
                    input.int()?.to_string()
                } else if *input == Value::Int(0) {
                    "null".into()
                } else {
                    self.string(early, *input)?.to_string()
                };
                let Object::Builder(builder) = self.object(*receiver)? else {
                    return Err(Bad);
                };
                if text.len() > MAX_TEXT - builder.len() {
                    return Err(Error::Budget);
                }
                builder.push_str(&text);
                *receiver
            }
            (Service::Text, [receiver]) => {
                let Object::Builder(builder) = self.object(*receiver)? else {
                    return Err(Bad);
                };
                let value = builder.clone();
                self.save(value)?
            }
            (Service::Info, [tag, message]) => {
                if self.log.len() >= 8 {
                    return Err(Error::Budget);
                }
                let tag = self.string(early, *tag)?.to_string();
                let msg = self.string(early, *message)?.to_string();
                if tag.is_empty() || tag.len() > 64 || tag.contains('\0') || msg.contains('\0') {
                    return Err(Error::Framework);
                }
                // A priority byte and two NUL-terminated strings.
                let bytes = tag.len() + msg.len() + 3;
                self.log.push((tag, msg));
                Value::Int(bytes as i32)
            }
            _ => return Err(Bad),
        };
        Ok(Output::Value(Some(value)))
    }

    fn throw(&mut self, src: Value, unit: u16) -> Result<()> {
        if self.thrown.is_some() {
            return Err(Bad);
        }
        let Object::Failure(message) = self.object(src)? else {
            return Err(Bad);
        };
        self.thrown = Some((unit, message.clone()));
        Ok(())
    }
    pub(super) fn failure(&self) -> Result<(u16, &str)> {
        self.thrown
            .as_ref()
            .map(|(unit, msg)| (*unit, msg.as_str()))
            .ok_or(Bad)
    }
    fn read(&mut self, early: &Early, field: u16, opcode: u8) -> Result<Value> {
        if opcode == 0x60 {
            let (id, n) = early.sdk.ok_or(Bad)?;
            if field != id {
                return Err(Bad);
            }
            self.sdk_reads += 1;
            return Ok(Value::Int(n));
        }
        if opcode != 0x63 {
            return Err(Bad);
        }
        let index = early.fields.iter().position(|f| f.id == field).ok_or(Bad)?;
        let Some(Cell::Boolean(value)) = self.fields.get(index) else {
            return Err(Bad);
        };
        Ok(Value::Int(i32::from(*value)))
    }
    fn store(&mut self, early: &Early, field: u16, opcode: u8, value: Value) -> Result<()> {
        let i = early.fields.iter().position(|f| f.id == field).ok_or(Bad)?;
        let cell = self.fields.get_mut(i).ok_or(Bad)?;
        if self.writes.contains(&i) {
            return Err(Bad);
        }
        *cell = match (*cell, opcode, value) {
            (Cell::Set(None), 0x69, Value::Instance(id))
                if matches!(self.objects.get(usize::from(id)), Some(Object::Set(_))) =>
            {
                Cell::Set(Some(id))
            }
            (Cell::Boolean(_), 0x6a, Value::Int(n @ (0 | 1))) => Cell::Boolean(n != 0),
            _ => return Err(Bad),
        };
        self.writes.push(i);
        Ok(())
    }
    pub(super) fn report(&self, early: &Early, out: &mut String) -> Result<usize> {
        for (key, present) in &self.properties {
            writeln!(
                out,
                "APK prologue property={} present={present}",
                key.escape_default()
            )
            .map_err(|_| Bad)?;
        }
        for (tag, msg) in &self.log {
            writeln!(
                out,
                "APK prologue Log.i {} {}",
                tag.escape_default(),
                msg.escape_default()
            )
            .map_err(|_| Bad)?;
        }
        if self.sdk_reads != 0 {
            let (_, value) = early.sdk.ok_or(Bad)?;
            writeln!(out, "APK prologue SDK_INT={value} reads={}", self.sdk_reads)
                .map_err(|_| Bad)?;
        }
        for &i in &self.writes {
            let field = &early.fields[i];
            write!(out, "APK prologue field={} {}=", field.id, field.name).map_err(|_| Bad)?;
            match self.fields[i] {
                Cell::Set(Some(id)) => {
                    let Some(Object::Set(set)) = self.objects.get(usize::from(id)) else {
                        return Err(Bad);
                    };
                    writeln!(out, "Set(size={})", set.len()).map_err(|_| Bad)?;
                }
                Cell::Boolean(value) => writeln!(out, "Boolean({value})").map_err(|_| Bad)?,
                _ => return Err(Bad),
            }
        }
        Ok(self.writes.len())
    }
}

impl Event<'_> {
    pub(super) fn early_step(
        &mut self,
        early: &Early,
        id: usize,
        op: Op,
        frame: &mut Frame,
        depth: usize,
    ) -> Result<Flow> {
        if self.phase != Phase::Utility || !early.has(id) {
            return Err(Bad);
        }
        // Java allows ignoring an invoke result. A later move-result can
        // never retrieve it, even if no CPU arithmetic occurred in between.
        if !matches!(op, Op::Result(_)) {
            frame.result = None;
        }
        let runtime = self.early.as_mut().ok_or(Bad)?;
        match op {
            Op::Label(dst, key) if early.literals.contains_key(&key) => {
                frame.put(dst, Value::String(key))
            }
            Op::Startup(StartupOp::Allocate { dst, kind }) => {
                let ty = *early.objects.get(&kind).ok_or(Bad)?;
                frame.put(dst, runtime.allocate(ty)?);
            }
            Op::Startup(StartupOp::ReadStatic { dst, field, opcode }) if id == early.hook => {
                frame.put(dst, runtime.read(early, field, opcode)?);
            }
            Op::Startup(StartupOp::Throw(src, unit)) if id == early.hook => {
                runtime.throw(frame.get(src)?, unit)?;
                self.phase = Phase::Failed;
                return Err(Error::Framework);
            }
            Op::Startup(StartupOp::Store { src, field, opcode }) if id == early.initializer => {
                runtime.store(early, field, opcode, frame.get(src)?)?;
            }
            Op::Startup(StartupOp::Catch(dst))
                if id == early.predicate
                    && frame.caught_exception
                    && early
                        .catch
                        .as_ref()
                        .is_some_and(|c| c.handler + 1 == frame.ip) =>
            {
                frame.regs[usize::from(dst)] = None;
                frame.caught_exception = false;
            }
            Op::Result(dst) => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            Op::Invoke {
                target: Call::Local(to),
                argc,
                args,
            } => {
                let mut values = [Value::Int(0); 3];
                let input = values.get_mut(..usize::from(argc)).ok_or(Bad)?;
                for (v, r) in input.iter_mut().zip(args) {
                    *v = frame.get(r)?;
                }
                if to == early.predicate {
                    if id != early.initializer || input.len() != 1 {
                        return Err(Bad);
                    }
                    if input[0] != Value::Int(0) {
                        runtime.string(early, input[0])?;
                    }
                    frame.result = self.invoke(to, input, depth + 1)?;
                    if !matches!(frame.result, Some(Value::Int(0 | 1))) {
                        return Err(Bad);
                    }
                } else {
                    let service = *early.services.get(&to).ok_or(Bad)?;
                    match runtime.invoke(early, service, input)? {
                        Output::Value(value) => frame.result = value,
                        Output::InvalidDecimal => {
                            let c = early.catch.as_ref().ok_or(Bad)?;
                            if id != early.predicate
                                || service != Service::Decimal
                                || !(c.first..c.limit).contains(&(frame.ip - 1))
                            {
                                return Err(Bad);
                            }
                            frame.caught_exception = true;
                            frame.ip = c.handler;
                        }
                    }
                }
            }
            Op::Return(None) if id == early.initializer || id == early.hook => {
                return Ok(Flow::Return(None));
            }
            Op::Return(Some(r)) if id == early.predicate && !frame.caught_exception => {
                let result = frame.get(r)?;
                if !matches!(result, Value::Int(0 | 1)) {
                    return Err(Bad);
                }
                return Ok(Flow::Return(Some(result)));
            }
            _ => return Err(Error::Framework),
        }
        Ok(Flow::Continue)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn returned(result: Result<Output>) -> Value {
        let Output::Value(Some(value)) = result.unwrap() else {
            panic!()
        };
        value
    }
    fn initialized(
        early: &Early,
        runtime: &mut Runtime,
        kind: ObjectKind,
        args: &[Value],
    ) -> Value {
        let receiver = runtime.allocate(kind).unwrap();
        let mut input = vec![receiver];
        input.extend_from_slice(args);
        assert!(matches!(
            runtime.invoke(early, Service::Init(kind), &input),
            Ok(Output::Value(None))
        ));
        assert!(runtime.invoke(early, Service::Init(kind), &input).is_err());
        receiver
    }
    #[test]
    fn native_properties_have_no_vm_identity_or_host_environment() {
        let e = Early::default();
        let mut r = Runtime::new(&e);
        for key in ["java.vm.version", "HOME", "PATH", "user.name"] {
            let result = returned(r.invoke(&e, Service::Property, &[Value::Platform(key)]));
            assert_eq!(result, Value::Int(0));
        }
        assert_eq!(
            returned(r.invoke(&e, Service::Property, &[Value::Platform("os.name")])),
            Value::Platform("Orbita")
        );
        assert!(r.invoke(&e, Service::Property, &[Value::Int(0)]).is_err());
        assert!(property("").is_err());
        assert!(property("invalid\n").is_err());
    }

    #[test]
    fn tokens_and_decimal_use_actual_inputs_and_typed_errors() {
        let e = Early::default();
        let mut r = Runtime::new(&e);
        let object = initialized(
            &e,
            &mut r,
            ObjectKind::Tokens,
            &[Value::Platform("::+15..-7::xx.."), Value::Platform(".:")],
        );
        for number in [15, -7] {
            assert_eq!(
                returned(r.invoke(&e, Service::More, &[object])),
                Value::Int(1)
            );
            let token = returned(r.invoke(&e, Service::Next, &[object]));
            assert_eq!(
                returned(r.invoke(&e, Service::Decimal, &[token])),
                Value::Int(number)
            );
        }
        let bad = returned(r.invoke(&e, Service::Next, &[object]));
        for value in [
            bad,
            Value::Platform("2147483648"),
            Value::Platform(""),
            Value::Platform(" 4"),
        ] {
            assert!(matches!(
                r.invoke(&e, Service::Decimal, &[value]),
                Ok(Output::InvalidDecimal)
            ));
        }
        assert_eq!(
            returned(r.invoke(&e, Service::More, &[object])),
            Value::Int(0)
        );
        assert!(r.invoke(&e, Service::Next, &[object]).is_err());
        assert!(r.invoke(&e, Service::Decimal, &[object]).is_err());
        assert!(
            r.invoke(&e, Service::Decimal, &[Value::Platform("١")])
                .is_err()
        );
    }

    #[test]
    fn throw_requires_an_initialized_exception_and_real_message() {
        let e = Early::default();
        let mut r = Runtime::new(&e);
        let failure = r.allocate(ObjectKind::Failure).unwrap();
        assert!(r.throw(failure, 4).is_err());
        let b = initialized(&e, &mut r, ObjectKind::Builder, &[]);
        assert!(r.throw(b, 4).is_err());
        returned(r.invoke(&e, Service::Append, &[b, Value::Platform("value ")]));
        returned(r.invoke(&e, Service::AppendInt, &[b, Value::Int(-23)]));
        let text = returned(r.invoke(&e, Service::Text, &[b]));
        assert!(r.failure().is_err());
        r.invoke(&e, Service::Init(ObjectKind::Failure), &[failure, text])
            .unwrap();
        r.throw(failure, 31).unwrap();
        assert_eq!(r.failure(), Ok((31, "value -23")));
        assert!(r.throw(failure, 7).is_err());
        assert_eq!(r.failure(), Ok((31, "value -23")));
    }
    #[test]
    fn unlinked_services_cannot_win_by_synthesizing_a_catch() {
        let e = Early::default();
        let mut r = Runtime::new(&e);
        for s in [
            Service::UnlinkedFiles,
            Service::UnlinkedLookup,
            Service::ErrorLog,
            Service::Detail,
        ] {
            assert!(matches!(
                r.invoke(&e, s, &[Value::Application]),
                Err(Error::Framework)
            ));
        }
        assert!(r.failure().is_err());
        assert!(r.log.is_empty());
        assert!(r.read(&e, 17, 0x60).is_err());
        assert!(r.read(&e, 17, 0x63).is_err());
        assert_eq!(r.sdk_reads, 0);
    }
    #[test]
    fn logs_builders_and_sets_are_private_and_bounded() {
        let e = Early::default();
        let mut r = Runtime::new(&e);
        let b = initialized(&e, &mut r, ObjectKind::Builder, &[]);
        let set = initialized(&e, &mut r, ObjectKind::Set, &[]);
        assert!(matches!(r.object(set).unwrap(),Object::Set(items) if items.is_empty()));
        assert!(r.invoke(&e, Service::Text, &[set]).is_err());
        for part in [Value::Platform("value="), Value::Int(0)] {
            assert_eq!(returned(r.invoke(&e, Service::Append, &[b, part])), b);
        }
        let text = returned(r.invoke(&e, Service::Text, &[b]));
        assert_eq!(r.string(&e, text).unwrap(), "value=null");
        let large = r.save("x".repeat(MAX_TEXT)).unwrap();
        assert!(r.invoke(&e, Service::Append, &[b, large]).is_err());
        assert!(r.save("x".repeat(MAX_TEXT + 1)).is_err());
        let args = [Value::Platform("Probe"), text];
        for _ in 0..8 {
            assert_eq!(returned(r.invoke(&e, Service::Info, &args)), Value::Int(18));
        }
        assert!(r.invoke(&e, Service::Info, &args).is_err());
        let mut out = String::new();
        r.report(&e, &mut out).unwrap();
        assert_eq!(out.lines().count(), 8);
        assert!(out.contains("Log.i Probe value=null"));
        let mut next = Runtime::new(&e);
        assert!(next.string(&e, text).is_err());
        assert!(next.object(b).is_err());
        assert!(next.log.is_empty());
        for _ in 0..MAX_OBJECTS {
            next.allocate(ObjectKind::Builder).unwrap();
        }
        assert_eq!(next.allocate(ObjectKind::Set), Err(Error::Budget));
    }
}
