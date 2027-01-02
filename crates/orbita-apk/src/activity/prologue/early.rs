//! Event-private data for a checked static initializer. Object references
//! are opaque native slots. A registration can supply only its own sourceDir.
use super::*;
use crate::dex::{GroupOp, Member, SetOp};

#[path = "installation.rs"]
mod installation;
use crate::dex::bootstrap::{Cell, Early, ObjectKind, Service};
use alloc::collections::BTreeSet;

const MAX_TEXT: usize = 512;
const MAX_OBJECTS: usize = 16;

#[path = "contract.rs"]
mod contract;
pub(crate) use contract::Contract;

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

#[cfg(feature = "stream-launch")]
#[derive(Clone, Copy, PartialEq, Eq)]
enum LocalField {
    Initial(StaticValue),
    Reference(Value),
}

enum Object {
    New(ObjectKind),
    Path(Member),
    Failure(String),
    Set(BTreeSet<String>),
    Tokens(Tokens),
    Builder(String),
    #[cfg(feature = "stream-launch")]
    Locale {
        language: &'static str,
        country: &'static str,
    },
    #[cfg(feature = "stream-launch")]
    Local {
        owner: u16,
        fields: alloc::collections::BTreeMap<u16, LocalField>,
        base: Option<usize>,
    },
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
    monitor: Option<(usize, u8)>,
    paths: [Option<Value>; 2],
    strings: Vec<String>,
    string_limit: usize,
    fields: Vec<Cell>,
    writes: Vec<usize>,
    properties: Vec<(String, bool)>,
    log: Vec<(char, String, String)>,
    sdk_reads: usize,
    contract: Option<Contract>,
    thrown: Option<(u16, String)>,
}
impl Runtime {
    pub(super) fn new(early: &Early) -> Self {
        Self {
            objects: Vec::new(),
            monitor: None,
            paths: [None; 2],
            strings: Vec::new(),
            string_limit: 32,
            fields: early.fields.iter().map(|f| f.value).collect(),
            writes: Vec::new(),
            properties: Vec::new(),
            log: Vec::new(),
            sdk_reads: 0,
            contract: None,
            thrown: None,
        }
    }

    pub(super) fn begin(early: &Early, contract: Option<Contract>) -> Self {
        let mut runtime = Self::new(early);
        runtime.contract = contract;
        runtime
    }

    #[cfg(feature = "stream-launch")]
    pub(super) fn new_builder(&mut self) -> Result<Value> {
        self.allocate(ObjectKind::Builder)
    }

    #[cfg(feature = "stream-launch")]
    pub(super) fn initialize_builder(&mut self, early: &Early, receiver: Value) -> Result<()> {
        match self.invoke(early, Service::Init(ObjectKind::Builder), &[receiver])? {
            Output::Value(None) => Ok(()),
            _ => Err(Bad),
        }
    }

    #[cfg(feature = "stream-launch")]
    pub(super) fn finish_builder(&mut self, early: &Early, receiver: Value) -> Result<Value> {
        match self.invoke(early, Service::Text, &[receiver])? {
            Output::Value(Some(v @ Value::NewString(_))) => Ok(v),
            _ => Err(Bad),
        }
    }

    #[cfg(feature = "stream-launch")]
    pub(super) fn generated_string(&self, value: Value) -> Result<&str> {
        let Value::NewString(index) = value else {
            return Err(Bad);
        };
        self.strings
            .get(usize::from(index))
            .map(String::as_str)
            .ok_or(Bad)
    }

    pub(super) fn append(&mut self, receiver: Value, text: &str) -> Result<Value> {
        let Object::Builder(builder) = self.object(receiver)? else {
            return Err(Bad);
        };
        if text.len() > MAX_TEXT - builder.len() {
            return Err(Error::Budget);
        }
        builder.push_str(text);
        Ok(receiver)
    }

    #[cfg(feature = "stream-launch")]
    pub(super) fn local_flag(
        &mut self,
        receiver: Value,
        owner: u16,
        field: u16,
        method: usize,
    ) -> Result<Value> {
        let Object::Local {
            owner: kind,
            fields,
            base,
        } = self.object(receiver)?
        else {
            return Err(Bad);
        };
        if *kind != owner || *base != Some(method) {
            return Err(Bad);
        }
        match fields.get(&field) {
            Some(LocalField::Initial(StaticValue::Boolean(v))) => Ok(Value::Int(i32::from(*v))),
            _ => Err(Bad),
        }
    }
    #[cfg(feature = "stream-launch")]
    pub(super) fn locale_parts(&self, value: Value) -> Result<(&'static str, &'static str)> {
        let Value::Instance(index) = value else {
            return Err(Bad);
        };
        let Some(Object::Locale { language, country }) = self.objects.get(usize::from(index))
        else {
            return Err(Bad);
        };
        Ok((language, country))
    }

    #[cfg(feature = "stream-launch")]
    pub(super) fn locale_us(&mut self) -> Result<Value> {
        if let Some(index) = self.objects.iter().position(|o| {
            matches!(
                o,
                Object::Locale {
                    language: "en",
                    country: "US"
                }
            )
        }) {
            return Ok(Value::Instance(index as u8));
        }
        if self.objects.len() >= MAX_OBJECTS {
            return Err(Error::Budget);
        }
        let index = self.objects.len() as u8;
        self.objects.push(Object::Locale {
            language: "en",
            country: "US",
        });
        Ok(Value::Instance(index))
    }
    #[cfg(feature = "stream-launch")]
    pub(super) fn literal(&mut self, text: &str) -> Result<Value> {
        self.save(text.into())
    }
    #[cfg(feature = "stream-launch")]
    pub(super) fn local_object(
        &mut self,
        owner: u16,
        defaults: &alloc::collections::BTreeMap<u16, StaticValue>,
    ) -> Result<Value> {
        if self.objects.len() >= MAX_OBJECTS {
            return Err(Error::Budget);
        }
        let id = self.objects.len() as u8;
        self.objects.push(Object::Local {
            owner,
            fields: defaults
                .iter()
                .map(|(&k, &v)| (k, LocalField::Initial(v)))
                .collect(),
            base: None,
        });
        Ok(Value::Instance(id))
    }
    #[cfg(feature = "stream-launch")]
    pub(super) fn initialize_base(
        &mut self,
        receiver: Value,
        owner: u16,
        method: usize,
    ) -> Result<()> {
        let Object::Local {
            owner: kind, base, ..
        } = self.object(receiver)?
        else {
            return Err(Bad);
        };
        if *kind != owner || base.is_some() {
            return Err(Bad);
        }
        *base = Some(method);
        Ok(())
    }
    #[cfg(feature = "stream-launch")]
    pub(super) fn clear_reference(
        &mut self,
        receiver: Value,
        owner: u16,
        field: u16,
        method: usize,
    ) -> Result<()> {
        let Object::Local {
            owner: kind,
            fields,
            base,
        } = self.object(receiver)?
        else {
            return Err(Bad);
        };
        if *kind != owner || *base != Some(method) {
            return Err(Bad);
        }
        let cell = fields.get_mut(&field).ok_or(Bad)?;
        if *cell != LocalField::Initial(StaticValue::Null) {
            return Err(Bad);
        }
        *cell = LocalField::Initial(StaticValue::Null);
        Ok(())
    }
    #[cfg(feature = "stream-launch")]
    pub(super) fn store_formatter(
        &mut self,
        receiver: Value,
        owner: u16,
        field: u16,
        method: usize,
        format: Value,
    ) -> Result<()> {
        let Object::Local {
            owner: kind,
            fields,
            base,
        } = self.object(receiver)?
        else {
            return Err(Bad);
        };
        if *kind != owner || *base != Some(method) || !matches!(format, Value::DateFormat(0..=1)) {
            return Err(Bad);
        }
        let cell = fields.get_mut(&field).ok_or(Bad)?;
        if *cell != LocalField::Initial(StaticValue::Null) {
            return Err(Bad);
        }
        *cell = LocalField::Reference(format);
        Ok(())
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
            // DEX literals use every bit of their u16 index. Keep strings
            // issued by this event in a separate reference namespace.
            Value::NewString(idx) => self.strings.get(usize::from(idx)).ok_or(Bad)?,
            Value::String(idx) => early.literals.get(&idx).ok_or(Bad)?,
            Value::Platform(s) => s,
            _ => return Err(Bad),
        })
    }
    #[cfg(feature = "stream-launch")]
    pub(super) fn next_formatter(&mut self) -> Result<()> {
        if self.string_limit != 32
            || self.strings.is_empty()
            || self.strings.len() > self.string_limit
        {
            return Err(Bad);
        }
        // The first parser retains string identities. Reserve at most
        // one additional bounded group without recycling a live handle.
        self.string_limit = self.strings.len() + 32;
        Ok(())
    }
    fn save(&mut self, s: String) -> Result<Value> {
        if s.len() > MAX_TEXT || self.strings.len() >= self.string_limit {
            return Err(Error::Budget);
        }
        let index = self.strings.len() as u8;
        self.strings.push(s);
        Ok(Value::NewString(index))
    }
    fn read_path(&mut self, plan: &Bootstrap, member: Member, actor: Value) -> Result<Value> {
        if actor != Value::ApplicationInfo(0) {
            return Err(Bad);
        }
        if matches!(member, Member::SourceDir) {
            application_info(plan)?;
        } else {
            installed(plan)?;
        }
        let (slot, path): (usize, fn(&str) -> Result<String>) = match member {
            Member::SourceDir => (0, files::source_path),
            Member::DataDir => (1, files::data_dir),
            _ => return Err(Bad),
        };
        if let Some(value) = self.paths[slot] {
            return Ok(value);
        }
        // Resolve sourceDir on the exact version before issuing its
        // opaque name. Reuse checks revocation above without another I/O.
        #[cfg(feature = "storage")]
        if slot == 0 {
            installed_file(plan)?.confirm_directory()?;
        }
        let value = self.save(path(&plan.package)?)?;
        self.paths[slot] = Some(value);
        Ok(value)
    }

    fn checked_files(&mut self, source: Value, data: Value) -> Result<()> {
        if !matches!(self.object(source)?, Object::Path(Member::SourceDir))
            || !matches!(self.object(data)?, Object::Path(Member::DataDir))
        {
            return Err(Bad);
        }
        Ok(())
    }

    fn invoke(&mut self, early: &Early, service: Service, args: &[Value]) -> Result<Output> {
        let value = match (service, args) {
            // No class loading, file capability or synthetic exception
            // is supplied on behalf of an unavailable local dependency.
            (
                Service::Lookup
                | Service::Loader
                | Service::PackageLoader
                | Service::Owner
                | Service::Warning
                | Service::Install
                | Service::Unlinked(_)
                | Service::Detail
                | Service::ErrorLog,
                _,
            ) => return Err(Error::Framework),
            (Service::Init(kind), [receiver, rest @ ..]) => {
                let object = match (kind, rest) {
                    // Only a string value just obtained from the same
                    // ApplicationInfo can create either opaque File.
                    (ObjectKind::Path, [value]) if self.paths[0] == Some(*value) => {
                        Object::Path(Member::SourceDir)
                    }
                    (ObjectKind::Path, [value]) if self.paths[1] == Some(*value) => {
                        Object::Path(Member::DataDir)
                    }
                    (ObjectKind::Path, _) => return Err(Error::Framework),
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
                self.append(*receiver, &text)?
            }
            (Service::Text, [receiver]) => {
                let Object::Builder(builder) = self.object(*receiver)? else {
                    return Err(Bad);
                };
                let value = builder.clone();
                self.save(value)?
            }
            (Service::Info | Service::LogError | Service::LogWarning, [tag, message]) => {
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
                let priority = match service {
                    Service::Info => 'i',
                    Service::LogWarning => 'w',
                    _ => 'e',
                };
                self.log.push((priority, tag, msg));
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
    // DEX-local field numbers are checked at each call site. The actual
    // platform value and the checked loader API belong to this event.
    pub(super) fn sdk_level(&mut self, early: &Early) -> Result<Value> {
        let (_, n) = early.sdk.ok_or(Bad)?;
        self.sdk_reads += 1;
        if let Some(profile) = self.contract {
            return Ok(Value::Int(profile.level()));
        }
        Ok(Value::Int(n))
    }

    fn read(&mut self, early: &Early, field: u16, opcode: u8) -> Result<Value> {
        if opcode == 0x60 {
            if field != early.sdk.ok_or(Bad)?.0 {
                return Err(Bad);
            }
            return self.sdk_level(early);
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
        if let Some(profile) = self.contract {
            profile.report(self, early, out)?;
        }
        for (key, present) in &self.properties {
            writeln!(
                out,
                "APK prologue property={} present={present}",
                key.escape_default()
            )
            .map_err(|_| Bad)?;
        }
        for (priority, tag, msg) in &self.log {
            writeln!(
                out,
                "APK prologue Log.{priority} {} {}",
                tag.escape_default(),
                msg.escape_default()
            )
            .map_err(|_| Bad)?;
        }
        let ordinary = self.contract.is_none();
        if ordinary && self.sdk_reads != 0 {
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

// Revalidate every use. A probe on a detached file is never an
// installation. Removal, replacement and logout revoke the same view
// as getPackageCodePath in the regular Activity service.
#[cfg(feature = "storage")]
fn installed_file(plan: &Bootstrap) -> Result<&crate::storage::prologue::ProbeFile> {
    plan.attach
        .as_ref()
        .and_then(|a| a.file.as_ref())
        .ok_or(Error::Storage)
}

// A registration never substitutes for a regular install in the data
// directory, class loader or MultiDex installation services.
fn application_info(plan: &Bootstrap) -> Result<()> {
    #[cfg(feature = "storage")]
    {
        let file = installed_file(plan)?;
        if file.registered() {
            return file.check();
        }
    }
    installed(plan)
}

#[cfg(all(test, feature = "stream-launch"))]
pub(crate) fn checked_reference_paths(plan: &Bootstrap) -> Result<(String, String)> {
    let empty = Early::default();
    let e = plan.early.as_ref().unwrap_or(&empty);
    let mut r = Runtime::new(e);
    let owner = Value::ApplicationInfo(0);
    let source = r.read_path(plan, Member::SourceDir, owner)?;
    let data = r.read_path(plan, Member::DataDir, owner)?;
    Ok((r.string(e, source)?.into(), r.string(e, data)?.into()))
}

pub(super) fn installed(plan: &Bootstrap) -> Result<()> {
    #[cfg(feature = "storage")]
    {
        let attach = plan.attach.as_ref().ok_or(Error::Storage)?;
        let file = installed_file(plan)?;
        if !file.installed_reference()
            && crate::installed_path(&plan.package).as_deref() != Some(attach.source.path.as_str())
        {
            return Err(Error::Storage);
        }
        let size = file.installed_size()?;
        if size != attach.source.size {
            return Err(Error::Changed);
        }
        Ok(())
    }
    #[cfg(not(feature = "storage"))]
    {
        let _ = plan;
        Err(Error::Storage)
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
        let loader = early.loader == Some(id);
        let installer = early.installer.filter(|p| p.id == id && p.caller.is_some());
        if id == early.hook || early.lookup == Some(id) || loader || installer.is_some() {
            self.checked_context()?;
        }
        if loader || installer.is_some() {
            installed(self.plan)?;
        }
        let runtime = self.early.as_mut().ok_or(Bad)?;
        match op {
            Op::Label(dst, key) if early.literals.contains_key(&key) => {
                frame.put(dst, Value::String(key))
            }
            Op::Startup(StartupOp::Allocate { dst, kind }) => {
                if installer.is_some_and(|p| p.extractor == Some(kind)) {
                    return Err(Error::Framework);
                }
                let ty = *early.objects.get(&kind).ok_or(Bad)?;
                frame.put(dst, runtime.allocate(ty)?);
            }
            Op::LoaderTest { dst, object, class } if loader => {
                let result = java::loader_test(class, frame.get(object)?)?;
                if let Some(profile) = &mut runtime.contract {
                    profile.checked(class, result)?;
                }
                frame.put(dst, result);
            }
            Op::Startup(StartupOp::ReadStatic {
                dst,
                field,
                opcode: 0x62,
            }) if installer.is_some_and(|p| p.field == field) => {
                frame.put(dst, runtime.static_set(early, field)?);
            }
            Op::Monitor { enter, register } if installer.is_some() => {
                let expected = runtime.static_set(early, installer.ok_or(Bad)?.field)?;
                runtime.transition(id, enter, expected, frame.get(register)?)?;
            }
            Op::Invoke {
                target: Call::Group(GroupOp::SetInterface(action)),
                argc: 2,
                args,
            } if installer.is_some() => {
                frame.result =
                    Some(runtime.file_set(id, action, frame.get(args[0])?, frame.get(args[1])?)?);
            }
            Op::Startup(StartupOp::ReadStatic { dst, field, opcode })
                if id == early.hook || loader || installer.is_some() =>
            {
                frame.put(dst, runtime.read(early, field, opcode)?);
            }
            Op::Startup(StartupOp::ReadMember {
                dst,
                receiver,
                field,
            }) if id == early.hook => {
                let member = *early.members.get(&field).ok_or(Bad)?;
                let value = runtime.read_path(self.plan, member, frame.get(receiver)?)?;
                frame.put(dst, value);
            }
            Op::Startup(StartupOp::Range { first, method }) if id == early.hook => {
                if early.services.get(&usize::from(method)) != Some(&Service::Install)
                    || frame.get(first)? != Value::Application
                {
                    return Err(Bad);
                }
                installed(self.plan)?;
                let mut input = [Value::Int(0); 6];
                for (i, slot) in input.iter_mut().enumerate() {
                    *slot = frame.get(first.checked_add(i as u8).ok_or(Bad)?)?;
                }
                runtime.checked_files(input[1], input[2])?;
                runtime.string(early, input[3])?;
                runtime.string(early, input[4])?;
                let plan = early.installer.ok_or(Error::Framework)?;
                if plan.id != usize::from(method)
                    || plan.caller != frame.ip.checked_sub(1)
                    || !matches!(input[5], Value::Int(0 | 1))
                    || runtime.monitor.is_some()
                {
                    return Err(Bad);
                }
                let result = self.void(plan.id, &input, depth + 1);
                // User instructions cannot resume after a native service
                // failure. Unwind the event-local monitor on every refusal.
                let held = self.early.as_mut().ok_or(Bad)?.monitor.take();
                result?;
                if held.is_some() {
                    return Err(Bad);
                }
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
                let mut values = [Value::Int(0); 4];
                let input = values.get_mut(..usize::from(argc)).ok_or(Bad)?;
                for (v, r) in input.iter_mut().zip(args) {
                    *v = frame.get(r)?;
                }
                if early.loader == Some(to) {
                    let site = frame.ip.checked_sub(1).ok_or(Bad)?;
                    let direct = id == early.hook
                        && early
                            .handler
                            .as_ref()
                            .is_some_and(|c| (c.first..c.limit).contains(&site));
                    let locked = installer.is_some_and(|plan| plan.loader_site == Some(site))
                        && runtime.monitor.is_some_and(|(owner, _)| owner == id);
                    if !(direct || locked) || input != [Value::Application] {
                        return Err(Bad);
                    }
                    frame.result = self.invoke(to, input, depth + 1)?;
                    if !matches!(frame.result, Some(Value::Int(0) | Value::PackageLoader)) {
                        return Err(Bad);
                    }
                } else if loader && early.services.get(&to) == Some(&Service::PackageLoader) {
                    if input != [Value::Application] {
                        return Err(Bad);
                    }
                    frame.result = Some(Value::PackageLoader);
                } else if early.lookup == Some(to) {
                    if id != early.hook
                        || input != [Value::Application]
                        || !early
                            .handler
                            .as_ref()
                            .is_some_and(|guard| guard.first + 1 == frame.ip)
                    {
                        return Err(Bad);
                    }
                    frame.result = self.invoke(to, input, depth + 1)?;
                    if frame.result != Some(Value::ApplicationInfo(0)) {
                        return Err(Bad);
                    }
                } else if early.lookup == Some(id)
                    && early.services.get(&to) == Some(&Service::Owner)
                {
                    if input != [Value::Application] || frame.ip != 1 {
                        return Err(Bad);
                    }
                    application_info(self.plan)?;
                    frame.result = Some(Value::ApplicationInfo(0));
                } else if to == early.predicate {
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
            Op::Return(None)
                if installer.is_some() && runtime.monitor.is_none() && !frame.caught_exception =>
            {
                return Ok(Flow::Return(None));
            }
            Op::Return(None) if id == early.initializer || id == early.hook => {
                return Ok(Flow::Return(None));
            }
            Op::Return(Some(r)) if loader && !frame.caught_exception => {
                let value = frame.get(r)?;
                if !matches!(value, Value::Int(0) | Value::PackageLoader) {
                    return Err(Bad);
                }
                return Ok(Flow::Return(Some(value)));
            }
            Op::Return(Some(r)) if early.lookup == Some(id) && !frame.caught_exception => {
                let owner = frame.get(r)?;
                if owner != Value::ApplicationInfo(0) || frame.ip != 3 {
                    return Err(Bad);
                }
                application_info(self.plan)?;
                return Ok(Flow::Return(Some(owner)));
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

#[cfg(all(test, feature = "storage"))]
#[path = "profile_tests.rs"]
mod profile;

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
    #[cfg(feature = "stream-launch")]
    #[test]
    fn inherited_instance_writes_require_declared_owner_receiver_field_and_base() {
        let mut r = Runtime::new(&Early::default());
        let defaults = alloc::collections::BTreeMap::from([
            (1, StaticValue::Null),
            (2, StaticValue::Boolean(false)),
        ]);
        let object = r.local_object(8, &defaults).unwrap();
        let other = r.local_object(8, &defaults).unwrap();
        assert_ne!(object, other);
        assert!(r.clear_reference(object, 8, 1, 37).is_err());
        assert!(r.initialize_base(object, 9, 37).is_err());
        r.initialize_base(object, 8, 37).unwrap();
        assert!(r.initialize_base(object, 8, 37).is_err());
        assert!(r.clear_reference(other, 8, 1, 37).is_err());
        assert!(r.clear_reference(object, 8, 1, 38).is_err());
        assert!(r.clear_reference(object, 9, 1, 37).is_err());
        assert!(r.clear_reference(object, 8, 2, 37).is_err());
        assert!(r.clear_reference(object, 8, 3, 37).is_err());
        r.clear_reference(object, 8, 1, 37).unwrap();
        assert!(r.local_flag(other, 8, 2, 37).is_err());
        assert!(r.local_flag(object, 8, 1, 37).is_err());
        assert_eq!(r.local_flag(object, 8, 2, 37), Ok(Value::Int(0)));
        let us = r.locale_us().unwrap();
        assert_ne!(us, object);
        assert_eq!(r.locale_us().unwrap(), us);
        assert!(r.local_flag(us, 8, 2, 37).is_err());
        assert!(r.generated_string(us).is_err());
        for (receiver, owner, field, method, value) in [
            (other, 8, 1, 37, Value::DateFormat(0)),
            (object, 9, 1, 37, Value::DateFormat(0)),
            (object, 8, 2, 37, Value::DateFormat(0)),
            (object, 8, 1, 38, Value::DateFormat(0)),
            (object, 8, 1, 37, Value::AtomicAccessor),
            (object, 8, 1, 37, Value::MapBuckets),
        ] {
            assert!(
                r.store_formatter(receiver, owner, field, method, value)
                    .is_err()
            );
        }
        r.store_formatter(object, 8, 1, 37, Value::DateFormat(0))
            .unwrap();
        assert!(r.clear_reference(object, 8, 1, 37).is_err());
        assert!(
            r.store_formatter(object, 8, 1, 37, Value::DateFormat(0))
                .is_err()
        );
        assert_eq!(r.local_flag(object, 8, 2, 37), Ok(Value::Int(0)));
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
    fn issued_paths_never_alias_high_dex_string_ids() {
        let mut e = Early::default();
        let path = "/data/app/dev.orbita.application/base.apk";
        for key in [0, 0x8000, u16::MAX] {
            e.literals.insert(key, path.into());
        }
        let mut r = Runtime::new(&e);
        let source = r.save(path.into()).unwrap();
        r.paths[0] = Some(source);
        for key in [0, 0x8000, u16::MAX] {
            let literal = Value::String(key);
            assert_ne!(source, literal);
            assert_eq!(r.string(&e, literal), Ok(path));
            let file = r.allocate(ObjectKind::Path).unwrap();
            assert!(
                r.invoke(&e, Service::Init(ObjectKind::Path), &[file, literal])
                    .is_err()
            );
        }
        assert_eq!(r.string(&e, source), Ok(path));
        initialized(&e, &mut r, ObjectKind::Path, &[source]);
    }

    #[cfg(feature = "storage")]
    #[test]
    fn verified_probe_paths_are_owner_only_and_revoked_without_executing_apk() {
        use crate::{Package, storage};
        use orbita_fs::{BlockSize, FsCapabilities, MemoryVolume, VolumeId};
        const APP: &[u8] = include_bytes!("../../../tests/application/Application.apk");
        let block = BlockSize(4096);
        let mut fs = MemoryVolume::new(
            VolumeId(1),
            block,
            8192,
            FsCapabilities {
                block_size: block,
                features: &[],
            },
        );
        fs.select_desktop_home(1000, [0; 16], false).unwrap();
        let package = Package::inspect(APP.to_vec()).unwrap();
        storage::install(&mut fs, &package).unwrap();
        fs.replace_file_path("/home/user/probe.apk", APP).unwrap();
        let line = "apk-prologue --attach Android/dev.orbita.application.apk";
        let revision = fs.revision();
        let detached = storage::prepare_probe(
            &mut fs,
            1000,
            "/home/user",
            "apk-prologue --attach probe.apk",
        )
        .unwrap();
        let e = Early::default();
        let mut r = Runtime::new(&e);
        let actor = Value::ApplicationInfo(0);
        assert_eq!(
            r.read_path(&detached, Member::SourceDir, actor),
            Err(Error::Storage)
        );
        let plan = storage::prepare_probe(&mut fs, 1000, "/home/user", line).unwrap();
        assert_eq!(fs.revision(), revision);
        assert!(storage::prepare_probe(&mut fs, 1001, "/home/user", line).is_err());
        assert!(
            r.read_path(&plan, Member::SourceDir, Value::ApplicationInfo(1))
                .is_err()
        );
        assert!(
            r.read_path(&plan, Member::DataDir, Value::Application)
                .is_err()
        );
        let source = r.read_path(&plan, Member::SourceDir, actor).unwrap();
        let data = r.read_path(&plan, Member::DataDir, actor).unwrap();
        assert_eq!(
            r.string(&e, source),
            Ok("/data/app/dev.orbita.application/base.apk")
        );
        assert_eq!(
            r.string(&e, data),
            Ok("/data/user/0/dev.orbita.application")
        );
        assert_eq!(r.read_path(&plan, Member::SourceDir, actor), Ok(source));
        let a = initialized(&e, &mut r, ObjectKind::Path, &[source]);
        let b = initialized(&e, &mut r, ObjectKind::Path, &[data]);
        assert!(r.checked_files(a, b).is_ok());
        assert!(r.checked_files(b, a).is_err());

        let set = initialized(&e, &mut r, ObjectKind::Set, &[]);
        let alias = initialized(&e, &mut r, ObjectKind::Path, &[source]);
        assert_ne!(alias, a);
        r.transition(7, true, set, set).unwrap();
        for (op, key, expected) in [
            (SetOp::Contains, a, 0),
            (SetOp::Add, a, 1),
            (SetOp::Contains, alias, 1),
            (SetOp::Add, alias, 0),
            (SetOp::Contains, b, 0),
            (SetOp::Add, b, 1),
        ] {
            assert_eq!(r.file_set(7, op, set, key), Ok(Value::Int(expected)));
        }
        for bad in [set, source, Value::Int(0), Value::Instance(u8::MAX)] {
            assert!(r.file_set(7, SetOp::Add, set, bad).is_err());
        }
        assert!(r.file_set(7, SetOp::Remove, set, a).is_err());
        assert!(r.file_set(6, SetOp::Contains, set, a).is_err());
        r.transition(7, false, set, set).unwrap();
        assert!(r.file_set(7, SetOp::Contains, set, a).is_err());

        let other = r.allocate(ObjectKind::Path).unwrap();
        assert!(
            r.invoke(
                &e,
                Service::Init(ObjectKind::Path),
                &[
                    other,
                    Value::Platform("/data/user/0/dev.orbita.application")
                ]
            )
            .is_err()
        );
        storage::remove(&mut fs, &package).unwrap();
        storage::install(&mut fs, &package).unwrap();
        for member in [Member::DataDir, Member::SourceDir] {
            assert_eq!(r.read_path(&plan, member, actor), Err(Error::Changed));
        }

        // Simulate opening the same installed package on cold storage.
        // No materialization, even for the private installation check.
        use alloc::sync::Arc;
        use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use orbita_fs::{FileSource, FsError};
        struct Cold {
            tampered: AtomicBool,
            calls: AtomicUsize,
        }
        impl FileSource for Cold {
            fn load(&self) -> core::result::Result<Arc<Vec<u8>>, FsError> {
                panic!("no whole-file load")
            }
            fn range_len(&self) -> Option<usize> {
                Some(APP.len())
            }
            fn read_at(&self, at: usize, out: &mut [u8]) -> core::result::Result<usize, FsError> {
                out.copy_from_slice(&APP[at..at + out.len()]);
                self.calls.fetch_add(1, Ordering::Relaxed);
                if self.tampered.load(Ordering::Relaxed) && at == 0 && !out.is_empty() {
                    out[0] ^= 1;
                }
                Ok(out.len())
            }
        }
        let source = Arc::new(Cold {
            tampered: AtomicBool::new(false),
            calls: AtomicUsize::new(0),
        });
        let path = "/home/user/Android/dev.orbita.application.apk";
        fs.install_source(path, APP.len(), source.clone()).unwrap();
        let revision = fs.revision();
        let cold = storage::prepare_probe(&mut fs, 1000, "/home/user", line).unwrap();
        let view = cold.attach.as_ref().unwrap().file.as_ref().unwrap();
        view.confirm().unwrap();
        let mut r = Runtime::new(&e);
        let before = source.calls.load(Ordering::Relaxed);
        let name = r.read_path(&cold, Member::SourceDir, actor).unwrap();
        assert_eq!(source.calls.load(Ordering::Relaxed), before + 1);
        assert_eq!(
            r.string(&e, name),
            Ok("/data/app/dev.orbita.application/base.apk")
        );
        assert_eq!(fs.revision(), revision);
        // A cached path needs only a live version. New path issuance reads
        // and authenticates the central directory, even on a single page.
        assert_eq!(r.read_path(&cold, Member::SourceDir, actor), Ok(name));
        assert_eq!(source.calls.load(Ordering::Relaxed), before + 1);
        source.tampered.store(true, Ordering::Relaxed);
        let mut fresh = Runtime::new(&e);
        assert_eq!(
            fresh.read_path(&cold, Member::SourceDir, actor),
            Err(Error::Changed)
        );
        source.tampered.store(false, Ordering::Relaxed);
        assert_eq!(
            r.read_path(&cold, Member::SourceDir, actor),
            Err(Error::Changed)
        );
        let reopened = storage::prepare_probe(&mut fs, 1000, "/home/user", line).unwrap();
        let view = reopened.attach.as_ref().unwrap().file.as_ref().unwrap();
        view.confirm().unwrap();
        fs.install_source(path, APP.len(), source).unwrap();
        assert_eq!(view.confirm(), Err(Error::Changed));
        assert_eq!(
            r.read_path(&reopened, Member::SourceDir, actor),
            Err(Error::Changed)
        );
    }

    #[cfg(feature = "storage")]
    #[test]
    fn cached_installation_paths_require_the_current_private_version() {
        use crate::{Package, storage};
        use orbita_fs::{BlockSize, FsCapabilities, InodePermissions, MemoryVolume, VolumeId};
        const APK: &[u8] = include_bytes!("../../../tests/application/Application.apk");
        const LINE: &str = "apk-prologue --attach Android/dev.orbita.application.apk";
        const STATE: &str = "/home/user/Android/.storage/dev.orbita.application.prs";
        let block_size = BlockSize(4096);
        let mut fs = MemoryVolume::new(
            VolumeId(1),
            block_size,
            1024,
            FsCapabilities {
                block_size,
                features: &[],
            },
        );
        fs.select_desktop_home(1000, [0; 16], false).unwrap();
        let package = Package::inspect(APK.to_vec()).unwrap();
        storage::install(&mut fs, &package).unwrap();
        let save = |fs: &mut MemoryVolume| {
            let path = "/home/user/Android/dev.orbita.application.apk";
            let installed =
                Package::inspect_snapshot(storage::snapshot(fs, path).unwrap()).unwrap();
            let prefs = storage::preferences(fs, &installed).unwrap();
            let mut app = installed.launch_with(prefs).unwrap();
            assert!(app.needs_save());
            storage::save_preferences(fs, &mut app).unwrap();
        };
        let actor = Value::ApplicationInfo(0);
        let issued = |fs: &mut MemoryVolume| {
            let before = fs.revision();
            let plan = storage::prepare_probe(fs, 1000, "/home/user", LINE).unwrap();
            let mut event = Runtime::new(&Early::default());
            for member in [Member::SourceDir, Member::DataDir] {
                let name = event.read_path(&plan, member, actor).unwrap();
                assert_eq!(event.read_path(&plan, member, actor), Ok(name));
            }
            assert_eq!(fs.revision(), before);
            (plan, event)
        };
        let stale = |(plan, mut event): (Bootstrap, Runtime)| {
            for member in [Member::SourceDir, Member::DataDir] {
                assert_eq!(event.read_path(&plan, member, actor), Err(Error::Changed));
            }
            assert_eq!(
                installed_file(&plan).unwrap().confirm_directory(),
                Err(Error::Changed)
            );
        };
        // First real Application creates the directory and the record.
        let empty = issued(&mut fs);
        save(&mut fs);
        stale(empty);
        let saved = issued(&mut fs);
        save(&mut fs);
        stale(saved);
        let valid = fs.read_file_path(STATE).unwrap();
        let saved = issued(&mut fs);
        fs.replace_file_path(STATE, &valid).unwrap();
        stale(saved);
        let saved = issued(&mut fs);
        fs.set_permissions_path(STATE, InodePermissions(0)).unwrap();
        assert!(storage::prepare_probe(&mut fs, 1000, "/home/user", LINE).is_err());
        fs.set_permissions_path(STATE, InodePermissions(0o600))
            .unwrap();
        stale(saved);
        let saved = issued(&mut fs);
        fs.remove_path(STATE).unwrap();
        stale(saved);
        // Now .storage exists, but this package's record is absent.
        let empty = issued(&mut fs);
        save(&mut fs);
        stale(empty);
        let saved = issued(&mut fs);
        fs.select_desktop_home(1000, [0; 16], false).unwrap();
        stale(saved);
        let _fresh = issued(&mut fs);
    }

    #[test]
    fn a_static_set_requires_its_own_live_monitor() {
        let e = Early::default();
        let mut r = Runtime::new(&e);
        let set = initialized(&e, &mut r, ObjectKind::Set, &[]);
        let other = initialized(&e, &mut r, ObjectKind::Set, &[]);
        let raw = r.allocate(ObjectKind::Set).unwrap();
        assert!(r.static_set(&e, 0).is_err());
        assert!(r.transition(1, true, raw, raw).is_err());
        assert!(r.transition(1, true, set, other).is_err());
        assert!(r.transition(1, false, set, set).is_err());
        r.transition(1, true, set, set).unwrap();
        assert!(r.transition(1, true, set, set).is_err());
        assert!(r.transition(1, false, other, other).is_err());
        assert!(r.transition(2, false, set, set).is_err());
        assert!(Runtime::new(&e).transition(1, false, set, set).is_err());
        r.transition(1, false, set, set).unwrap();
        assert!(r.monitor.is_none());
    }

    #[test]
    fn unlinked_services_cannot_win_by_synthesizing_a_catch() {
        let e = Early::default();
        let mut r = Runtime::new(&e);
        for s in [
            Service::Install,
            Service::Lookup,
            Service::Loader,
            Service::PackageLoader,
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
        assert_eq!(
            returned(r.invoke(&e, Service::LogError, &args)),
            Value::Int(18)
        );
        assert_eq!(
            returned(r.invoke(&e, Service::LogWarning, &args)),
            Value::Int(18)
        );
        for _ in 0..6 {
            assert_eq!(returned(r.invoke(&e, Service::Info, &args)), Value::Int(18));
        }
        assert!(r.invoke(&e, Service::Info, &args).is_err());
        let mut out = String::new();
        r.report(&e, &mut out).unwrap();
        assert_eq!(out.lines().count(), 8);
        assert!(out.contains("Log.i Probe value=null"));
        assert!(out.contains("Log.e Probe value=null"));
        assert!(out.contains("Log.w Probe value=null"));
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
