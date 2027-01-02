//! Run the linked factory and construct one Application in a restricted event.
//! The same native process, opaque handles, trap sites and fuel accounting
//! are used as for Activity events. A bound context verifies its own
//! APK via a revocable view. Only an installation may expose its path names.
//! No general file operations,
//! provider registry, permission grants, network, JNI or UI callbacks.
use super::*;
use crate::{
    dex::{
        Component, StartupOp,
        bootstrap::{Bootstrap, Origin, StaticValue},
    },
    native::{Executor, Image},
};
use core::fmt::Write;

mod create;
mod early;
#[cfg(feature = "stream-launch")]
mod opening;
#[cfg(feature = "stream-launch")]
mod provider;
pub(crate) use early::Contract;
#[cfg(all(test, feature = "stream-launch"))]
pub(crate) use early::checked_reference_paths;

#[cfg(test)]
pub(crate) fn startup_property(name: &str) -> Result<Option<&'static str>> {
    early::property(name)
}

/// The last verified boundary of a native Application event. None of
/// these outcomes claims to have created an Activity or granted permissions.
#[derive(Debug, PartialEq, Eq)]
pub enum StreamStop {
    /// The Application was attached. The next callback is not available.
    Attached,
    /// Manifest providers still need to start before Application.onCreate.
    Providers {
        /// Active declarations. A diagnostic may have constructed the first
        /// instance without publishing or authorizing any provider.
        count: usize,
    },
    /// Every declared provider callback returned. No provider was
    /// published and Application.onCreate is still outside the contract.
    ProvidersComplete {
        /// Number of actual onCreate returns verified for this event.
        count: usize,
    },
    /// A verified Application.onCreate entered after all provider
    /// callbacks returned. The callback itself is still suspended.
    #[cfg(feature = "stream-launch")]
    ApplicationEntered {
        /// Number of completed provider callbacks.
        providers: usize,
        /// Inherited application method in the primary DEX.
        method: usize,
        /// Outstanding method reference in that same DEX. A target in a
        /// secondary DEX may first require nested class initialization.
        pending: usize,
    },
    /// The entire Application.onCreate callback returned. No Activity has been entered.
    Created,
    /// The verified code reached a method with no executable binding.
    Dependency {
        /// Method number in the primary DEX.
        method: usize,
        /// Declaring class from the authenticated DEX.
        owner: String,
        /// Method name from the authenticated DEX.
        name: String,
    },
    /// An uncaught exception actually raised by the signed code.
    Exception {
        /// Method number in the primary DEX.
        method: usize,
        /// Position in 16-bit code units.
        unit: u16,
        /// Escaped, untrusted detail supplied by the application.
        message: String,
    },
}

const _: () = assert!(MAX_REGISTERS <= u64::BITS as usize);
const FUEL: usize = 256;
const MAX_DEPTH: usize = 8;
const FACTORY_ARGS: [Value; 3] = [
    Value::Factory,
    Value::PackageLoader,
    Value::ClassName(ClassId::Application),
];

#[derive(PartialEq, Eq)]
enum Phase {
    FactoryAllocated,
    FactoryReady,
    Initializing,
    Constructing,
    Constructed,
    Returned,
    Binding,
    Bound,
    Utility,
    Attached,
    ProvidersChecked,
    CreationPending,
    Creating,
    SuperCreated,
    Created,
    Blocked,
    Failed,
}

// Every attached Context is a borrow of the authenticated package and
// the original user-owned file identity. No child receives a desktop
// path, uid, fingerprint or filesystem/service callback in a register.
struct Context<'a> {
    package: &'a str,
    source: &'a Origin,
    signer: &'a crate::VerifiedSignature,
    loader: &'a crate::SignedClassPath,
}

// A native service may observe only register changes that were possible
// on one charged path. Do not execute instructions or pick a branch here.
fn changed_registers(before: &[Option<Value>], after: &[Option<Value>]) -> u64 {
    before
        .iter()
        .zip(after)
        .enumerate()
        .fold(0u64, |bits, (i, (a, b))| bits | (u64::from(a != b) << i))
}

fn constant_destinations(span: &[Op], registers: u8) -> Result<u64> {
    let mut writes = 0;
    for &op in span {
        let (dst, width) = match op {
            Op::Const(dst, _) => (dst, 1),
            Op::Long(crate::dex::Long::Const(dst, _)) => (dst, 2),
            _ => return Err(Bad),
        };
        if dst
            .checked_add(width)
            .is_none_or(|end| end > registers || usize::from(end) > MAX_REGISTERS)
        {
            return Err(Bad);
        }
        writes |= ((1u64 << width) - 1) << dst;
    }
    Ok(writes)
}

struct Entry {
    index: usize,
    // Last accepted native service site. A caller whose callee threw
    // stops on invoke, never on the following return.
    last: Option<usize>,
    calls: usize,
    steps: usize,
}

struct Event<'a> {
    plan: &'a Bootstrap,
    image: &'a Image,
    executor: &'a mut dyn Executor,
    fuel: usize,
    capacity: usize,
    phase: Phase,
    entries: Vec<Entry>,
    fields: Vec<StaticValue>,
    stores: Vec<(usize, StaticValue)>,
    implements: Option<bool>,
    context: Option<Context<'a>>,
    early: Option<early::Runtime>,
    installed_contract: Option<Contract>,
    #[cfg(feature = "stream-launch")]
    provider: Option<provider::State>,
    #[cfg(feature = "stream-launch")]
    opening: Option<opening::Opening>,
    #[cfg(feature = "stream-launch")]
    application_budget: opening::ApplicationBudget,
    #[cfg(feature = "stream-launch")]
    zone: crate::TimeZone,
    #[cfg(feature = "stream-launch")]
    provider_xml: Option<crate::providers::Document<'a>>,
}

impl<'a> Event<'a> {
    fn new(plan: &'a Bootstrap, image: &'a Image, executor: &'a mut dyn Executor) -> Self {
        Self {
            plan,
            image,
            executor,
            fuel: FUEL,
            capacity: FUEL,
            phase: Phase::FactoryAllocated,
            entries: Vec::new(),
            fields: plan.fields.iter().map(|slot| slot.value).collect(),
            stores: Vec::new(),
            implements: None,
            context: None,
            early: None,
            installed_contract: None,
            #[cfg(feature = "stream-launch")]
            provider: None,
            #[cfg(feature = "stream-launch")]
            opening: None,
            #[cfg(feature = "stream-launch")]
            application_budget: opening::ApplicationBudget::default(),
            #[cfg(feature = "stream-launch")]
            zone: crate::TimeZone::default(),
            #[cfg(feature = "stream-launch")]
            provider_xml: None,
        }
    }

    fn run(mut self) -> Result<(u32, String, Option<StreamStop>)> {
        // Resolve the actual Application through the event's package
        // loader before exposing the opaque factory arguments to native code.
        if self.plan.attach.is_some() {
            self.plan.application_class()?;
        }
        let factory = &self.plan.factory;
        self.void(factory.init, &[Value::Factory], 0)?;
        if self.phase != Phase::FactoryReady {
            return Err(Bad);
        }
        let result = self.invoke(factory.application.ok_or(Bad)?, &FACTORY_ARGS, 0)?;
        if result != Some(Value::Application) || self.phase != Phase::Returned {
            return Err(Bad);
        }
        let mut status = 0;
        if let Some(attach) = &self.plan.attach {
            self.phase = Phase::Binding;
            if let Some(id) = attach.method {
                match self.void(id, &[Value::Application, Value::BaseContext], 0) {
                    Ok(())
                        if self.phase == Phase::Bound
                            && (attach.pending.is_none() || self.plan.early.is_some()) =>
                    {
                        self.phase = Phase::Attached
                    }
                    Err(Error::Framework) if self.phase == Phase::Blocked => status = 2,
                    Err(Error::Framework) if self.phase == Phase::Failed => status = 3,
                    Err(e) => return Err(e),
                    _ => return Err(Bad),
                }
            } else {
                // No override anywhere in the verified chain.
                self.bind()?;
                self.phase = Phase::Attached;
            }
        }
        let stop = match (&self.phase, self.plan.attach.as_ref()) {
            (Phase::Attached, Some(_)) => {
                let stop = self.after_attach()?;
                match stop {
                    StreamStop::Providers { .. } | StreamStop::Dependency { .. } => status = 2,
                    #[cfg(feature = "stream-launch")]
                    StreamStop::ApplicationEntered { .. } => status = 2,
                    _ => {}
                }
                Some(stop)
            }
            (Phase::Blocked, Some(a)) => {
                let p = a.pending.as_ref().ok_or(Bad)?;
                Some(StreamStop::Dependency {
                    method: p.id,
                    owner: p.owner.clone(),
                    name: p.name.clone(),
                })
            }
            (Phase::Failed, Some(a)) => {
                let (unit, message) = self.early.as_ref().ok_or(Bad)?.failure()?;
                Some(StreamStop::Exception {
                    method: a.pending.as_ref().ok_or(Bad)?.id,
                    unit,
                    message: message.escape_debug().to_string(),
                })
            }
            (Phase::Returned, None) => None,
            _ => return Err(Bad),
        };
        Ok((status, self.report()?, stop))
    }

    fn bind(&mut self) -> Result<()> {
        let attachment = self.plan.attach.as_ref().ok_or(Bad)?;
        let source = &attachment.source;
        if self.phase != Phase::Binding
            || self.context.is_some()
            || self.plan.package.is_empty()
            || source.size == 0
            || source.inode == 0
            || !source.path.starts_with('/')
        {
            return Err(Error::Framework);
        }
        #[cfg(feature = "storage")]
        if let Some(file) = &attachment.file {
            file.confirm()?;
        }
        self.context = Some(Context {
            source,
            package: &self.plan.package,
            signer: &self.plan.verified,
            loader: self.plan.loader()?,
        });
        self.phase = Phase::Bound;
        Ok(())
    }

    fn checked_context(&self) -> Result<&Context<'a>> {
        let context = self.context.as_ref().ok_or(Bad)?;
        if context.package != self.plan.package
            || !core::ptr::eq(context.signer, &self.plan.verified)
            || !core::ptr::eq(context.loader, self.plan.loader()?)
            || !core::ptr::eq(
                context.source,
                &self.plan.attach.as_ref().ok_or(Bad)?.source,
            )
        {
            return Err(Bad);
        }
        #[cfg(feature = "storage")]
        if let Some(file) = &self.plan.attach.as_ref().ok_or(Bad)?.file {
            file.check()?;
        }
        Ok(context)
    }

    fn void(&mut self, id: usize, args: &[Value], depth: usize) -> Result<()> {
        if self.invoke(id, args, depth)?.is_some() {
            return Err(Bad);
        }
        Ok(())
    }

    fn invoke(&mut self, id: usize, args: &[Value], depth: usize) -> Result<Option<Value>> {
        let plan = self.plan;
        if depth >= MAX_DEPTH || self.entries.len() >= plan.bindings.len() {
            return Err(Error::Budget);
        }
        let index = plan.bindings.iter().position(|b| b.id == id).ok_or(Bad)?;
        if self.entries.iter().any(|e| e.index == index) {
            return Err(Bad);
        }
        let method = plan
            .methods
            .get(index)
            .and_then(Option::as_ref)
            .ok_or(Bad)?;
        let mut frame = Frame::from_methods(&plan.methods, index, args)?;
        let n = usize::from(method.registers);
        let mut prior = vec![None; n];
        let row = self.entries.len();
        self.entries.push(Entry {
            index,
            last: None,
            calls: 0,
            steps: 0,
        });
        loop {
            if self.fuel == 0 {
                return Err(Error::Budget);
            }
            let before = self.fuel;
            let from = frame.ip;
            prior.copy_from_slice(&frame.regs[..n]);
            frame.service(self.image, self.executor, method.registers, &mut self.fuel)?;
            let changed = changed_registers(&prior, &frame.regs[..n]);
            let cost = before - self.fuel;
            // The CPU has already executed these instructions. Require a
            // matching charged span. No trap may skip a service, including
            // the very first invoke of the parent constructor.
            let span = method.ops.get(from..frame.ip).ok_or(Bad)?;
            let utility = plan.early.as_ref().filter(|e| e.has(id));
            let valid = if let Some(early) = utility {
                early.allows(id, from, frame.ip, cost, changed)
            } else {
                match span {
                    [
                        Op::If {
                            condition: 0,
                            left,
                            right: None,
                            target,
                        },
                        ..,
                    ] => {
                        plan.factory.helper == Some(id)
                            && usize::from(*target) == frame.ip
                            && frame.get(*left)? == Value::Int(0)
                            && self.implements == Some(false)
                            && changed == 0
                            && cost == 2
                    }
                    _ => {
                        cost == span.len() + 1
                            && changed & !constant_destinations(span, method.registers)? == 0
                    }
                }
            };
            if !valid {
                return Err(Bad);
            }
            let op = *method.ops.get(frame.ip).ok_or(Bad)?;
            self.entries[row].last = Some(frame.ip);
            self.entries[row].calls += 1;
            self.entries[row].steps += cost;
            frame.ip += 1;
            if let Some(early) = utility {
                match self.early_step(early, id, op, &mut frame, depth)? {
                    early::Flow::Continue => continue,
                    early::Flow::Return(value) => return Ok(value),
                }
            }
            if self.phase == Phase::SuperCreated && !matches!(op, Op::Result(_)) {
                // DEX may discard a non-void call's result. Its value may
                // only be consumed by the immediately following move-result.
                frame.result = None;
            }
            match op {
                Op::Invoke { target, argc, args } => {
                    let mut values = [Value::Int(0); 5];
                    let inputs = values.get_mut(..usize::from(argc)).ok_or(Bad)?;
                    for (v, r) in inputs.iter_mut().zip(args) {
                        *v = frame.get(r)?;
                    }
                    frame.result = self.dispatch(id, target, inputs, depth + 1)?;
                }
                Op::Result(dst) => {
                    let value = frame.result.take().ok_or(Bad)?;
                    frame.put(dst, value);
                }
                Op::ComponentCast(r, Component::Application)
                    if plan.factory.application == Some(id)
                        && self.phase == Phase::Returned
                        && frame.get(r)? == Value::Application => {}
                Op::Startup(StartupOp::Implements {
                    dst,
                    object,
                    interface,
                }) if plan.factory.helper == Some(id)
                    && self.phase == Phase::Returned
                    && frame.get(object)? == Value::Application =>
                {
                    let target = plan.interface.as_ref().ok_or(Bad)?;
                    if interface != target.id || self.implements.is_some() {
                        return Err(Bad);
                    }
                    // The chain ends at a trusted framework class which
                    // cannot implement an interface defined in this APK.
                    let implemented = plan
                        .classes
                        .iter()
                        .any(|class| class.interfaces.contains(&target.descriptor));
                    self.implements = Some(implemented);
                    frame.put(dst, Value::Int(i32::from(implemented)));
                }
                Op::Startup(StartupOp::Store { src, field, opcode })
                    if self.phase == Phase::Initializing
                        && plan
                            .classes
                            .iter()
                            .any(|class| class.initializer == Some(id)) =>
                {
                    self.store(plan.bindings[index].owner_type, &frame, src, field, opcode)?;
                }
                Op::Return(None) if frame.result.is_none() => return Ok(None),
                Op::Return(Some(r))
                    if self.phase == Phase::Returned
                        && frame.result.is_none()
                        && frame.get(r)? == Value::Application =>
                {
                    return Ok(Some(Value::Application));
                }
                // An implementing class would require virtual dispatch and
                // a new verified body. Never synthesize a getter result.
                _ => return Err(Error::Framework),
            }
        }
    }

    fn dispatch(
        &mut self,
        id: usize,
        target: Call,
        args: &[Value],
        depth: usize,
    ) -> Result<Option<Value>> {
        let plan = self.plan;
        let factory = &plan.factory;
        if matches!(self.phase, Phase::Creating | Phase::SuperCreated) {
            return self.create_service(id, target, args);
        }
        match target {
            Call::FactoryInit
                if id == factory.init
                    && args == [Value::Factory]
                    && self.phase == Phase::FactoryAllocated =>
            {
                self.phase = Phase::FactoryReady;
            }
            Call::FactorySuper(Component::Application)
                if factory.application == Some(id)
                    && args == FACTORY_ARGS
                    && self.phase == Phase::FactoryReady =>
            {
                self.phase = Phase::Initializing;
                // Java initializes superclasses first. All cells stay
                // private to this event. There are no concurrent readers.
                for class in plan.classes.iter().rev() {
                    if let Some(init) = class.initializer {
                        self.void(init, &[], depth)?;
                    }
                }
                self.phase = Phase::Constructing;
                self.void(
                    plan.classes.first().ok_or(Bad)?.constructor,
                    &[Value::Application],
                    depth,
                )?;
                if self.phase != Phase::Constructed {
                    return Err(Bad);
                }
                self.phase = Phase::Returned;
                return Ok(Some(Value::Application));
            }
            Call::Local(parent)
                if args == [Value::Application]
                    && self.phase == Phase::Constructing
                    && plan
                        .classes
                        .windows(2)
                        .any(|pair| pair[0].constructor == id && pair[1].constructor == parent) =>
            {
                self.void(parent, args, depth)?;
                if self.phase != Phase::Constructed {
                    return Err(Bad);
                }
            }
            Call::AppInit
                if args == [Value::Application]
                    && self.phase == Phase::Constructing
                    && plan
                        .classes
                        .last()
                        .is_some_and(|class| class.constructor == id) =>
            {
                self.phase = Phase::Constructed;
            }
            Call::AppAttach
                if args == [Value::Application, Value::BaseContext]
                    && plan.attach.as_ref().is_some_and(|a| a.method == Some(id)) =>
            {
                self.bind()?;
            }
            Call::Local(helper)
                if self.phase == Phase::Bound
                    && args == [Value::Application]
                    && plan.attach.as_ref().is_some_and(|a| {
                        a.method == Some(id) && a.pending.as_ref().is_some_and(|p| p.id == helper)
                    }) =>
            {
                self.checked_context()?;
                if let Some(early) = &plan.early {
                    if self.early.is_some() {
                        return Err(Bad);
                    }
                    let profile = self
                        .installed_contract
                        .or_else(|| plan.attach.as_ref().and_then(|a| a.contract));
                    self.early = Some(early::Runtime::begin(early, profile));
                    self.phase = Phase::Utility;
                    self.void(early.initializer, &[], depth)?;
                    if self.phase != Phase::Utility || helper != early.hook {
                        return Err(Bad);
                    }
                    self.void(helper, args, depth)?;
                    if self.phase != Phase::Utility {
                        return Err(Bad);
                    }
                    self.phase = Phase::Bound;
                    return Ok(None);
                }
                // A checked declaration is not executable code. Restrict
                // the stop to this exact trap. Never return to the caller.
                self.phase = Phase::Blocked;
                return Err(Error::Framework);
            }
            Call::FactoryHelper(helper)
                if factory.application == Some(id)
                    && factory.helper == Some(helper)
                    && args == [Value::Application]
                    && self.phase == Phase::Returned =>
            {
                return self.invoke(helper, args, depth);
            }
            _ => return Err(Error::Framework),
        }
        Ok(None)
    }

    fn store(
        &mut self,
        owner: usize,
        frame: &Frame,
        src: u8,
        field: u16,
        opcode: u8,
    ) -> Result<()> {
        let index = self
            .plan
            .fields
            .iter()
            .position(|s| s.owner == owner && s.field == field)
            .ok_or(Bad)?;
        let cell = self.fields.get_mut(index).ok_or(Bad)?;
        *cell = match (opcode, *cell) {
            (0x67, StaticValue::Int(_)) => match frame.get(src)? {
                Value::Int(n) => StaticValue::Int(n),
                _ => return Err(Bad),
            },
            (0x6a, StaticValue::Boolean(_)) => match frame.get(src)? {
                Value::Int(n @ (0 | 1)) => StaticValue::Boolean(n != 0),
                _ => return Err(Bad),
            },
            (0x68, StaticValue::Long(_)) => StaticValue::Long(frame.long(src)?),
            _ => return Err(Bad),
        };
        self.stores.push((index, *cell));
        Ok(())
    }

    // Count real returns and verify the chain of outstanding calls against
    // the signed methods. A phase by itself is not evidence of a return.
    fn completed(&self) -> Result<usize> {
        let mut count = 0;
        let mut waiting = None;
        let mut thrown = false;
        for entry in &self.entries {
            let binding = self.plan.bindings.get(entry.index).ok_or(Bad)?;
            let body = self
                .plan
                .methods
                .get(entry.index)
                .and_then(Option::as_ref)
                .ok_or(Bad)?;
            let op = body.ops.get(entry.last.ok_or(Bad)?).ok_or(Bad)?;
            if thrown || entry.calls == 0 || entry.calls > entry.steps {
                return Err(Bad);
            }
            match *op {
                Op::Return(_) => count += 1,
                Op::Invoke {
                    target: Call::Local(next),
                    ..
                } => {
                    let attach = self.plan.attach.as_ref().ok_or(Bad)?;
                    if waiting.is_some()
                        || attach.method != Some(binding.id)
                        || attach.pending.as_ref().map(|p| p.id) != Some(next)
                    {
                        return Err(Bad);
                    }
                    waiting = Some(next);
                }
                Op::Startup(StartupOp::Throw(_, unit)) => {
                    let (pc, _) = self.early.as_ref().ok_or(Bad)?.failure()?;
                    if pc != unit || waiting.take() != Some(binding.id) {
                        return Err(Bad);
                    }
                    thrown = true;
                }
                _ => return Err(Bad),
            }
        }
        if self.entries.is_empty()
            || thrown != (self.phase == Phase::Failed)
            || waiting.is_some() != (self.phase == Phase::Blocked)
        {
            return Err(Bad);
        }
        Ok(count)
    }

    fn report(self) -> Result<String> {
        let completed = self.completed()?;
        #[cfg(feature = "stream-launch")]
        let completed = if let Some(run) = &self.opening {
            let target = self.plan.provider_target()?.ok_or(Bad)?;
            let body = self.plan.inherited_target(target)?.ok_or(Bad)?;
            if self.phase != Phase::SuperCreated {
                return Err(Bad);
            }
            run.validate(body, self.provider.as_ref().ok_or(Bad)?.completed())?;
            let (_, used) = self.application_budget.usage(self.capacity, self.fuel)?;
            if used < run.total_calls()? {
                return Err(Bad);
            }
            completed + run.completed()
        } else {
            completed
        };
        if self.installed_contract.is_some() {
            // after_attach validated any provider returns with the same
            // signed XML. Phone consumes that boundary without a transcript.
            self.checked_context()?;
            self.plan.application_class()?;
            if self.early.is_none() {
                return Err(Bad);
            }
            return Ok(String::new());
        }
        let mut out = String::new();
        let plan = self.plan;
        let scope = if plan.attach.is_some() {
            "primary-code-only"
        } else {
            "primary-dex-only"
        };
        writeln!(
            out,
            "APK prologue verified v2 package={} {scope}",
            plan.package.escape_default()
        )
        .map_err(|_| Bad)?;
        if plan.attach.is_some() {
            let path = self.checked_context()?.loader;
            let app = plan.application_class()?;
            writeln!(
                out,
                "APK prologue loader files={} classes={} application={}/{}",
                path.files,
                path.classes(),
                app.file,
                app.type_id
            )
            .map_err(|_| Bad)?;
        }
        for (kind, bytes) in [
            ("file", plan.verified.file_sha256),
            ("certificate", plan.verified.certificate_sha256),
        ] {
            write!(out, "APK prologue {kind} sha256=").map_err(|_| Bad)?;
            for b in bytes {
                write!(out, "{b:02x}").map_err(|_| Bad)?;
            }
            out.push('\n');
        }
        #[cfg(feature = "stream-launch")]
        let mut calls = self.provider.as_ref().map_or(0, provider::State::calls);
        #[cfg(not(feature = "stream-launch"))]
        let mut calls = 0;
        for row in &self.entries {
            let b = &plan.bindings[row.index];
            calls += row.calls;
            writeln!(
                out,
                "APK prologue method={} offset={:#x} units={} calls={} steps={} {}->{}",
                b.id,
                b.offset,
                b.units,
                row.calls,
                row.steps,
                b.owner.escape_default(),
                b.name.escape_default()
            )
            .map_err(|_| Bad)?;
        }
        let entered = self.entries.len();
        #[cfg(feature = "stream-launch")]
        let entered = if let Some(run) = &self.opening {
            calls += run.total_calls()?;
            entered + run.entered()
        } else {
            entered
        };
        if let Some(implemented) = self.implements {
            let interface = plan.interface.as_ref().ok_or(Bad)?;
            writeln!(
                out,
                "APK prologue interface={} getter={} implemented={implemented}",
                interface.descriptor.escape_default(),
                interface.method
            )
            .map_err(|_| Bad)?;
        }
        for &(i, value) in &self.stores {
            let slot = &plan.fields[i];
            writeln!(
                out,
                "APK prologue field={} {}={value:?}",
                slot.field, slot.name
            )
            .map_err(|_| Bad)?;
        }
        let extra = match (&plan.early, &self.early) {
            (Some(early), Some(runtime)) => runtime.report(early, &mut out)?,
            (None, None) => 0,
            _ => return Err(Bad),
        };
        if plan.attach.is_some() {
            writeln!(
                out,
                "APK prologue factory returned={} entered={} completed={} calls={calls} steps={} stores={} code={}",
                plan.classes[0].owner.escape_default(),
                entered,
                completed,
                self.capacity-self.fuel,
                self.stores.len()+extra,
                self.image.code().len()
            ).map_err(|_|Bad)?;
        } else {
            writeln!(
                out,
                "APK prologue returned={} methods={} calls={calls} steps={} stores={} code={}",
                plan.classes[0].owner.escape_default(),
                self.entries.len(),
                self.capacity - self.fuel,
                self.stores.len() + extra,
                self.image.code().len()
            )
            .map_err(|_| Bad)?;
        }
        if let Some(attach) = &plan.attach {
            let source = self.checked_context()?.source;
            writeln!(
                out,
                "APK prologue BaseContext bound uid={} bytes={}",
                source.uid, source.size
            )
            .map_err(|_| Bad)?;
            match (&self.phase, &attach.pending) {
                (Phase::Blocked, Some(p)) => {
                    writeln!(
                        out,
                        "APK prologue unresolved method={} offset={:#x} units={} {}->{}(Landroid/content/Context;)V",
                        p.id, p.code, p.units, p.owner.escape_default(), p.name.escape_default()
                    ).map_err(|_| Bad)?;
                    out.push_str("APK prologue stopped inside attachBaseContext before static call. No installation, permissions or Activity.");
                }
                (Phase::Failed, Some(p)) => {
                    let (unit, message) = self.early.as_ref().ok_or(Bad)?.failure()?;
                    writeln!(
                        out,
                        "APK prologue uncaught method={} unit={unit} java.lang.RuntimeException {}",
                        p.id,
                        message.escape_default()
                    )
                    .map_err(|_| Bad)?;
                    out.push_str("APK prologue stopped on application exception. No installation, permissions or Activity.");
                }
                (Phase::Attached, _) => {
                    out.push_str("APK prologue attachBaseContext returned. No installation, permissions or Activity.");
                }
                (Phase::ProvidersChecked | Phase::SuperCreated, _) => {
                    let names = &attach.lifecycle.as_ref().ok_or(Bad)?.providers;
                    #[cfg(any(test, feature = "startup-probe"))]
                    if attach.contract.is_some() {
                        for (i, name) in names.iter().enumerate() {
                            let class = plan.loader()?.lookup(name)?.ok_or(Bad)?;
                            #[cfg(feature = "stream-launch")]
                            let initialized =
                                self.provider.as_ref().is_some_and(|s| i < s.completed());
                            #[cfg(not(feature = "stream-launch"))]
                            let initialized = {
                                let _ = i;
                                false
                            };
                            let state = if initialized {
                                "initialized"
                            } else {
                                "pending"
                            };
                            writeln!(
                                out,
                                "APK prologue {state} provider={}/{} {}",
                                class.file,
                                class.type_id,
                                class.descriptor.escape_default()
                            )
                            .map_err(|_| Bad)?;
                        }
                    }
                    #[cfg(feature = "stream-launch")]
                    if let Some(file) = &attach.file
                        && file.installed_reference()
                        && let Some(catalog) = &plan.loader()?.providers
                    {
                        let loaded = self.provider_xml.as_ref();
                        if let Some(xml) = loaded {
                            catalog.report_with(plan, &mut out, Some(xml))?;
                        } else {
                            catalog.report(plan, &mut out)?;
                        }
                    }
                    #[cfg(feature = "stream-launch")]
                    if let Some(runtime) = &self.provider {
                        let at = runtime.report(plan.provider_target()?.ok_or(Bad)?, &mut out)?;
                        if runtime.initialized() {
                            let document = self.provider_xml.as_ref().ok_or(Bad)?;
                            if !document.finished() || at != "after" {
                                return Err(Bad);
                            }
                            let initialized = runtime.completed();
                            let remaining = names.len().checked_sub(initialized).ok_or(Bad)?;
                            if remaining == 0
                                && let Some(body) = attach
                                    .lifecycle
                                    .as_ref()
                                    .and_then(|l| l.callback.as_ref())
                                    .and_then(|c| c.inherited.as_ref())
                            {
                                body.report(&mut out)?;
                                let (prior, used) =
                                    self.application_budget.usage(self.capacity, self.fuel)?;
                                let first=self.application_budget.formatter().unwrap_or(used);
                                writeln!(out,"APK prologue Application budget prior={prior} used={first} limit={STEPS}").map_err(|_|Bad)?;
                                if self.application_budget.formatter().is_some() {
                                    writeln!(out,"APK prologue Application continuation prior={} used={} limit={STEPS}",prior+first,used.checked_sub(first).ok_or(Bad)?).map_err(|_|Bad)?;
                                }
                                self.opening.as_ref().ok_or(Bad)?.report(body, &mut out)?;
                            }
                            write!(out,"APK prologue providers={} initialized={initialized} pending={remaining}. No provider published or Activity.",names.len()).map_err(|_|Bad)?;
                        } else {
                            write!(out,"APK prologue providers={} pending {at} attachInfo. No provider published or Activity.",names.len()).map_err(|_|Bad)?;
                        }
                        return Ok(out);
                    }
                    write!(out,"APK prologue providers={} pending before Application.onCreate. No provider or Activity.",names.len()).map_err(|_| Bad)?;
                }
                (Phase::CreationPending, _) => {
                    let target = attach
                        .lifecycle
                        .as_ref()
                        .and_then(|l| l.callback.as_ref())
                        .ok_or(Bad)?;
                    write!(
                        out,
                        "APK prologue unresolved method={} {}->onCreate()V. No Activity.",
                        target.id,
                        target.owner.escape_default()
                    )
                    .map_err(|_| Bad)?;
                }
                (Phase::Created, _) => {
                    out.push_str(
                        "APK prologue Application.onCreate returned. No permissions or Activity.",
                    );
                }
                _ => return Err(Bad),
            }
        } else {
            out.push_str("APK prologue stopped before attachBaseContext. No installation, permissions or Activity.");
        }
        Ok(out)
    }
}

#[cfg(all(
    feature = "startup-probe",
    any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64"))
))]
pub(crate) fn run(plan: &Bootstrap, zone: crate::TimeZone) -> Result<(u32, String)> {
    execute(plan, None, zone).map(|(status, report, _)| (status, report))
}

#[cfg(feature = "stream-launch")]
pub(crate) fn open_source(plan: &Bootstrap, zone: crate::TimeZone) -> Result<StreamStop> {
    let contract = plan.installed_attach_contract()?;
    execute(plan, contract, zone)?.2.ok_or(Bad)
}

#[cfg(feature = "stream-launch")]
fn execute(
    plan: &Bootstrap,
    installed_contract: Option<Contract>,
    zone: crate::TimeZone,
) -> Result<(u32, String, Option<StreamStop>)> {
    #[cfg(any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64")))]
    use crate::native::begin;
    // There is no guest executor on the host. Never enter generated code.
    #[cfg(not(any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64"))))]
    fn begin(_: &Image) -> Result<alloc::boxed::Box<dyn Executor>> {
        Err(Error::Framework)
    }

    let image = plan.native_image()?;
    let mut executor = begin(image)?;
    let mut event = Event::new(plan, image, executor.as_mut());
    event.installed_contract = installed_contract;
    event.zone = zone;
    event.run()
}

#[cfg(all(
    test,
    feature = "stream-launch",
    feature = "storage",
    target_os = "linux",
    target_arch = "x86_64"
))]
pub(crate) fn test_pinned_event(
    plan: &Bootstrap,
    ordinary: bool,
    zone: crate::TimeZone,
) -> Result<(u32, String)> {
    extern crate std;
    let image = plan.native_image()?;
    let mut worker = crate::native::signed_host::start(plan)?;
    let mut event = Event::new(plan, image, &mut worker);
    event.zone = zone;
    if ordinary {
        event.installed_contract = plan.installed_attach_contract()?;
    }
    let result = event.run();
    std::println!(
        "pinned process entry count and last native method/site {:?}",
        worker.position()
    );
    let (status, report, stop) = result?;
    assert_eq!(
        stop,
        Some(StreamStop::ApplicationEntered {
            providers: 4,
            method: 9446,
            pending: 12854
        })
    );
    let calls = if report.contains("size=2 traversed=1") {
        4584
    } else {
        4575
    };
    assert_eq!(worker.position(), (calls, Some((158, 17))));
    Ok((status, report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dex::bootstrap::Slot;
    use crate::native::{Entry, Slots, Trap};
    #[cfg(feature = "storage")]
    mod create;

    const APP: &[u8] = include_bytes!("../../tests/application/Application.apk");
    fn fixture() -> Bootstrap {
        Bootstrap::read_at(APP.len(), |at, out| {
            out.copy_from_slice(&APP[at..at + out.len()]);
            Some(out.len())
        })
        .unwrap()
    }

    // This harness tests the supervisor protocol with our local fixture.
    // It cannot process a computation or execute native bytes on the host.
    struct Services<'a> {
        image: &'a Image,
        fail: Option<usize>,
        calls: usize,
    }
    impl Executor for Services<'_> {
        fn enter(&mut self, entry: Entry, _: &mut Slots) -> Result<Trap> {
            self.calls += 1;
            let mut trap = self.image.test_service_at(entry)?;
            if self.fail == Some(self.calls) {
                trap.next += 1;
            }
            Ok(trap)
        }
    }

    #[cfg(feature = "storage")]
    pub(super) fn with_installed_fixture(plan: &Bootstrap, inspect: impl FnOnce(&mut Event<'_>)) {
        // This harness can only open the signed Journal sample. No other
        // executable, production dispatch or field value is modified.
        assert_eq!(plan.verified, fixture().verified);
        let attach = plan.attach.as_ref().unwrap();
        assert!(attach.method.is_none() && attach.pending.is_none());
        plan.application_class().unwrap();
        let image = Image::compile(&plan.methods).unwrap();
        let mut executor = Services {
            image: &image,
            fail: None,
            calls: 0,
        };
        let mut event = Event::new(plan, &image, &mut executor);
        event.void(plan.factory.init, &[Value::Factory], 0).unwrap();
        assert!(event.phase == Phase::FactoryReady);
        assert_eq!(
            event.invoke(plan.factory.application.unwrap(), &FACTORY_ARGS, 0),
            Ok(Some(Value::Application))
        );
        assert!(event.phase == Phase::Returned);
        event.phase = Phase::Binding;
        event.bind().unwrap();
        assert!(event.phase == Phase::Bound);
        inspect(&mut event);
    }

    #[test]
    fn local_factory_protocol_stops_before_context_and_requires_every_trap() {
        let plan = fixture();
        let image = Image::compile(&plan.methods).unwrap();
        let mut executor = Services {
            image: &image,
            fail: None,
            calls: 0,
        };
        let (status, out, _) = Event::new(&plan, &image, &mut executor).run().unwrap();
        assert_eq!(status, 0);
        let count = executor.calls;
        assert_eq!(count, 11);
        assert!(out.contains("methods=4 calls=11 steps=11 stores=0"));
        assert!(out.contains("stopped before attachBaseContext"));
        for call in 1..=count {
            let mut executor = Services {
                image: &image,
                fail: Some(call),
                calls: 0,
            };
            assert!(Event::new(&plan, &image, &mut executor).run().is_err());
            assert_eq!(executor.calls, call);
        }
        let mut event = Event::new(&plan, &image, &mut executor);
        event.fuel = count - 1;
        assert_eq!(event.run(), Err(Error::Budget));
    }

    #[test]
    fn service_only_return_cannot_change_an_opaque_handle() {
        struct Corrupt<'a>(Services<'a>);
        impl Executor for Corrupt<'_> {
            fn enter(&mut self, entry: Entry, slots: &mut Slots) -> Result<Trap> {
                let trap = self.0.enter(entry, slots)?;
                if self.0.calls == 2 {
                    // A return-void is not allowed to clear the receiver.
                    slots[0] = 0;
                }
                Ok(trap)
            }
        }
        let plan = fixture();
        let image = Image::compile(&plan.methods).unwrap();
        let mut bad = Corrupt(Services {
            image: &image,
            fail: None,
            calls: 0,
        });
        assert_eq!(Event::new(&plan, &image, &mut bad).run(), Err(Bad));
        assert_eq!(bad.0.calls, 2);
    }

    #[test]
    fn register_checks_cover_wide_and_last_slots() {
        let mut incoming = [None; MAX_REGISTERS];
        incoming[0] = Some(Value::Factory);
        let mut outgoing = incoming;
        outgoing[0] = Some(Value::Int(0));
        outgoing[47] = Some(Value::Int(1));
        assert_eq!(changed_registers(&incoming, &outgoing), 1 | (1u64 << 47));
        let ops = [Op::Const(0, 0), Op::Long(crate::dex::Long::Const(46, -1))];
        assert_eq!(constant_destinations(&ops, 48), Ok(1 | (3u64 << 46)));
        assert_eq!(constant_destinations(&ops, 47), Err(Bad));
        assert_eq!(constant_destinations(&[Op::Const(255, 1)], 48), Err(Bad));
        assert_eq!(constant_destinations(&[Op::Move(0, 1)], 2), Err(Bad));
    }

    #[test]
    fn completed_requires_a_native_return_in_the_bound_method() {
        let plan = fixture();
        let image = Image::compile(&plan.methods).unwrap();
        let mut executor = Services {
            image: &image,
            fail: None,
            calls: 0,
        };
        let mut event = Event::new(&plan, &image, &mut executor);
        assert_eq!(event.completed(), Err(Bad));
        event.void(plan.factory.init, &[Value::Factory], 0).unwrap();
        assert_eq!(event.completed(), Ok(1));
        let returned = event.entries[0].last;
        for last in [None, Some(0), Some(usize::MAX)] {
            event.entries[0].last = last;
            assert_eq!(event.completed(), Err(Bad));
        }
        event.entries[0].last = returned;
        for phase in [Phase::Failed, Phase::Blocked] {
            event.phase = phase;
            assert_eq!(event.completed(), Err(Bad));
        }
        event.phase = Phase::FactoryReady;
        event.entries[0].steps = 0;
        assert_eq!(event.completed(), Err(Bad));
    }

    #[test]
    fn framework_context_binds_once_after_the_factory_returns() {
        let origin = Origin {
            uid: 1000,
            inode: 8,
            size: APP.len(),
            path: "/home/user/probe.apk".into(),
        };
        let plan = Bootstrap::read_attach_at(origin, |at, out| {
            out.copy_from_slice(&APP[at..at + out.len()]);
            Some(out.len())
        })
        .unwrap();
        let image = Image::compile(&plan.methods).unwrap();
        let mut executor = Services {
            image: &image,
            fail: None,
            calls: 0,
        };
        let mut event = Event::new(&plan, &image, &mut executor);
        assert!(event.bind().is_err());
        assert!(event.checked_context().is_err());
        event.phase = Phase::Binding;
        event.bind().unwrap();
        assert!(event.bind().is_err());
        let context = event.checked_context().unwrap();
        assert_eq!(context.package, plan.package);
        assert_eq!(context.signer.file_sha256, plan.verified.file_sha256);
        assert!(core::ptr::eq(context.loader, plan.loader().unwrap()));
        let application = plan.application_class().unwrap();
        assert_eq!(application.descriptor, plan.classes[0].owner);
        assert_eq!(application.file, 1);
        let another = crate::SignedClassPath::read_at(APP.len(), |at, out| {
            out.copy_from_slice(&APP[at..at + out.len()]);
            Some(out.len())
        })
        .unwrap();
        // Equal bytes are insufficient to substitute a different loader
        // for the one bound to this factory and event.
        event.context.as_mut().unwrap().loader = &another;
        assert!(event.checked_context().is_err());
        let (status, out, _) = Event::new(&plan, &image, &mut executor).run().unwrap();
        assert_eq!(status, 0);
        assert_eq!(executor.calls, 11);
        assert!(out.contains("entered=4 completed=4 calls=11 steps=11"));
        assert!(out.contains("BaseContext bound uid=1000"));
        assert!(out.contains("primary-code-only"));
        assert!(out.contains("APK prologue loader files="));
        assert!(out.contains("attachBaseContext returned"));
        assert!(!out.contains("stopped"));
    }

    #[cfg(feature = "storage")]
    #[test]
    fn bound_context_cannot_follow_another_login_or_the_same_path_again() {
        use orbita_fs::{BlockSize, FsCapabilities, MemoryVolume, VolumeId};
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
        fs.replace_file_path("/home/user/probe.apk", APP).unwrap();
        let plan = crate::storage::prepare_probe(
            &mut fs,
            1000,
            "/home/user",
            "apk-prologue --attach probe.apk",
        )
        .unwrap();
        let image = Image::compile(&plan.methods).unwrap();
        let mut executor = Services {
            image: &image,
            fail: None,
            calls: 0,
        };
        let mut event = Event::new(&plan, &image, &mut executor);
        event.phase = Phase::Binding;
        event.bind().unwrap();
        assert_eq!(event.checked_context().unwrap().source.uid, 1000);
        fs.select_desktop_home(1002, [2; 16], true).unwrap();
        assert!(matches!(event.checked_context(), Err(Error::Changed)));
        fs.select_desktop_home(1000, [0; 16], false).unwrap();
        let mut event = Event::new(&plan, &image, &mut executor);
        event.phase = Phase::Binding;
        assert_eq!(event.bind(), Err(Error::Changed));
        assert!(event.context.is_none());
        assert_eq!(executor.calls, 0);
    }

    #[test]
    fn cells_accept_only_typed_native_values_and_preserve_pair_sign() {
        let mut plan = fixture();
        for (id, value) in [
            StaticValue::Int(0),
            StaticValue::Boolean(false),
            StaticValue::Long(0),
        ]
        .into_iter()
        .enumerate()
        {
            plan.fields.push(Slot {
                owner: 4,
                field: id as u16,
                name: alloc::format!("field{id}"),
                value,
            });
        }
        let image = Image::compile(&plan.methods).unwrap();
        let mut executor = Services {
            image: &image,
            fail: None,
            calls: 0,
        };
        let mut event = Event::new(&plan, &image, &mut executor);
        let index = plan
            .bindings
            .iter()
            .position(|b| b.id == plan.factory.init)
            .unwrap();
        let mut frame = Frame::from_methods(&plan.methods, index, &[Value::Factory]).unwrap();
        assert!(event.store(4, &frame, 0, 0, 0x67).is_err());
        frame.put(0, Value::Int(-3));
        event.store(4, &frame, 0, 0, 0x67).unwrap();
        assert!(event.store(4, &frame, 0, 1, 0x6a).is_err());
        frame.put(0, Value::Int(1));
        assert!(event.store(5, &frame, 0, 1, 0x6a).is_err());
        event.store(4, &frame, 0, 1, 0x6a).unwrap();
        assert!(event.store(4, &frame, 0, 2, 0x68).is_err());
        frame.put_long(0, -1).unwrap();
        event.store(4, &frame, 0, 2, 0x68).unwrap();
        assert_eq!(
            event.fields,
            [
                StaticValue::Int(-3),
                StaticValue::Boolean(true),
                StaticValue::Long(-1)
            ]
        );
        assert_eq!(event.stores.len(), 3);
        assert_eq!(plan.fields[2].value, StaticValue::Long(0));
    }
}
