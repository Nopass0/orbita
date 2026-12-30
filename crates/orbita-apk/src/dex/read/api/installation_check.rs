//! Forward register and monitor checks for a static synchronized file set.
//! The checker neither acquires the lock nor chooses a branch. Catch edges
//! contribute the pre-instruction registers and never invent a result.
use super::{
    Bad, Boundary, Call, Cell, Early, Error, Field, GroupOp, Installer, MAX_REGISTERS, ObjectKind,
    Op, Result, Service, SetOp, Shape, StartupOp, Symbols, TEXT, Tables, boundaries,
    framework_field, literal,
};
use alloc::{collections::BTreeMap, vec, vec::Vec};

#[path = "installation_catches.rs"]
mod catches;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Word {
    Unknown,
    Zero,
    Bool,
    Int,
    Text,
    MaybeText,
    Context,
    Source,
    Data,
    Directory,
    Set,
    NewBuilder,
    Builder,
    MaybeLoader,
    Loader,
    NewExtractor,
    Extractor,
    List,
    Throwable,
    MaybeThrown,
}
use Word::*;

impl Word {
    fn scalar(self) -> bool {
        matches!(self, Zero | Bool | Int)
    }
    fn merge(self, other: Self) -> Self {
        if self == other {
            return self;
        }
        match (self, other) {
            (Zero | Bool, Zero | Bool) => Bool,
            (a, b) if a.scalar() && b.scalar() => Int,
            (Throwable | MaybeThrown | Zero, Throwable | MaybeThrown | Zero) => MaybeThrown,
            (Loader | MaybeLoader | Zero, Loader | MaybeLoader | Zero) => MaybeLoader,
            (Text | MaybeText | Zero, Text | MaybeText | Zero) => MaybeText,
            _ => Unknown,
        }
    }
}

#[derive(Clone, Copy)]
struct Registers {
    words: [Word; MAX_REGISTERS],
    held: bool,
    exception: bool,
}

impl Registers {
    fn merge(self, incoming: &mut [Option<Registers>], ip: usize) -> Result<()> {
        let slot = incoming.get_mut(ip).ok_or(Bad)?;
        if let Some(old) = slot {
            if old.held != self.held || old.exception != self.exception {
                return Err(Bad);
            }
            for (a, b) in old.words.iter_mut().zip(self.words) {
                *a = a.merge(b);
            }
        } else {
            *slot = Some(self);
        }
        Ok(())
    }
}

struct Calls {
    lock: u8,
    contains: bool,
    add: bool,
    loader: Option<(usize, usize)>,
}

impl Calls {
    fn verify(
        &mut self,
        early: &Early,
        ip: usize,
        target: Call,
        args: &[u8],
        bytes: &[u8],
        regs: &mut [Word; MAX_REGISTERS],
    ) -> Result<Option<Word>> {
        let mut inputs = [Unknown; 4];
        let mut packed = 0u16;
        for (i, &reg) in args.iter().enumerate() {
            if reg >= 16 {
                return Err(Bad);
            }
            packed |= u16::from(reg) << (4 * i);
            inputs[i] = regs[usize::from(reg)];
        }
        if bytes[1] != (args.len() as u8) << 4 || bytes[4..6] != packed.to_le_bytes() {
            return Err(Bad);
        }
        let inputs = &inputs[..args.len()];
        if let Call::Group(GroupOp::SetInterface(action)) = target {
            if bytes[0] != 0x72 || args[0] != self.lock || !matches!(inputs, [Set, Source | Data]) {
                return Err(Bad);
            }
            match action {
                SetOp::Add => self.add = true,
                SetOp::Contains => self.contains = true,
                _ => return Err(Error::Framework),
            }
            return Ok(Some(Bool));
        }
        let Call::Local(id) = target else {
            return Err(Error::Framework);
        };
        let service = *early.services.get(&id).ok_or(Bad)?;
        if service.opcode() != bytes[0]
            || id != usize::from(u16::from_le_bytes([bytes[2], bytes[3]]))
        {
            return Err(Bad);
        }
        let initialized = match (service, inputs) {
            (Service::Init(ObjectKind::Builder), [NewBuilder]) => Builder,
            (Service::Unlinked(Boundary::Open), [NewExtractor, Source, Directory]) => Extractor,
            (Service::Loader, [Context]) => {
                if self.loader.replace((id, ip)).is_some() {
                    return Err(Bad);
                }
                return Ok(Some(MaybeLoader));
            }
            (Service::Property, [Text]) => return Ok(Some(MaybeText)),
            (Service::Append, [Builder, Text | MaybeText | Zero])
            | (Service::AppendInt, [Builder, Int | Bool | Zero]) => return Ok(Some(Builder)),
            (Service::Text, [Builder]) => return Ok(Some(Text)),
            (Service::LogWarning, [Text, Text]) | (Service::Warning, [Text, Text, Throwable]) => {
                return Ok(Some(Int));
            }
            // These contracts check all arguments on the other arm too.
            // They do not make a callee or successful return available.
            (Service::Unlinked(Boundary::Clear), [Context])
            | (Service::Unlinked(Boundary::Close), [Extractor])
            | (Service::Unlinked(Boundary::Apply), [Loader, Directory, List]) => return Ok(None),
            (Service::Unlinked(Boundary::Directory), [Context, Data, Text]) => {
                return Ok(Some(Directory));
            }
            (Service::Unlinked(Boundary::Load), [Extractor, Context, Text, Zero | Bool]) => {
                return Ok(Some(List));
            }
            _ => return Err(Error::Framework),
        };
        regs[usize::from(args[0])] = initialized;
        Ok(None)
    }
}

pub(super) fn verify(
    early: &mut Early,
    mut plan: Installer,
    unit: &Tables<'_>,
    code: usize,
    registers: usize,
    words: &[u8],
    ops: &[Op],
) -> Result<usize> {
    let positions = boundaries(ops, words, Shape::Installer)?;
    let (protected, end) = catches::read(unit, code, &positions, ops, words.len() / 2)?;
    let [
        Op::Startup(StartupOp::ReadStatic {
            dst: lock,
            field,
            opcode: 0x62,
        }),
        Op::Monitor {
            enter: true,
            register,
        },
        ..,
        Op::Startup(StartupOp::Catch(caught)),
        Op::Monitor {
            enter: false,
            register: release,
        },
        Op::Startup(StartupOp::Throw(thrown, _)),
    ] = ops
    else {
        return Err(Error::Framework);
    };
    if lock != register
        || release != lock
        || lock == caught
        || caught != thrown
        || *field != plan.field
        || plan.caller.is_none()
        || (early.loader.is_some() && plan.loader_site.is_none())
        || !early
            .fields
            .iter()
            .any(|slot| slot.id == *field && matches!(slot.value, Cell::Set(None)))
        || !(6..=MAX_REGISTERS).contains(&registers)
    {
        return Err(Bad);
    }
    let mut calls = Calls {
        lock: *lock,
        contains: false,
        add: false,
        loader: None,
    };
    let cleanup = ops.len() - 3;
    let mut first = Registers {
        words: [Unknown; MAX_REGISTERS],
        held: false,
        exception: false,
    };
    first.words[registers - 6..registers]
        .copy_from_slice(&[Context, Source, Data, Text, Text, Bool]);
    let mut incoming = vec![None; ops.len()];
    first.merge(&mut incoming, 0)?;
    let mut previous = None;
    let mut work = TEXT;
    let mut symbols = Symbols::checked(&unit.d, &mut work)?;
    for (ip, &op) in ops.iter().enumerate() {
        let prior = previous.take();
        let Some(mut state) = incoming[ip].take() else {
            if matches!(op, Op::Nop) {
                continue;
            }
            return Err(Bad);
        };
        let pc = positions[ip];
        let bytes = &words[pc * 2..];
        if state.exception != matches!(op, Op::Startup(StartupOp::Catch(_))) {
            return Err(Bad);
        }
        if state.held
            && matches!(
                op,
                Op::Invoke { .. }
                    | Op::Label(..)
                    | Op::Startup(
                        StartupOp::Allocate { .. }
                            | StartupOp::ReadStatic { .. }
                            | StartupOp::Throw(..)
                    )
            )
        {
            let handlers = protected[ip].ok_or(Bad)?;
            let exceptional = Registers {
                exception: true,
                ..state
            };
            if handlers.any <= ip {
                return Err(Bad);
            }
            exceptional.merge(&mut incoming, handlers.any)?;
            if let Some(io) = handlers.io {
                exceptional.merge(&mut incoming, io)?;
            }
        }
        let regs = &mut state.words;
        if let Some(i) = regs
            .iter()
            .position(|r| matches!(r, NewBuilder | NewExtractor))
            && !matches!(op,Op::Invoke {args,..} if usize::from(args[0])==i)
        {
            return Err(Bad);
        }
        match op {
            Op::Startup(StartupOp::ReadStatic {
                dst, opcode: 0x62, ..
            }) if ip == 0 => regs[usize::from(dst)] = Set,
            Op::Monitor { enter, register } => {
                if register != *lock
                    || regs[usize::from(register)] != Set
                    || state.held == enter
                    || enter != (ip == 1)
                    || (!enter
                        && (protected[ip]
                            != Some(catches::Handlers {
                                io: None,
                                any: cleanup,
                            })
                            || !matches!(
                                ops.get(ip + 1),
                                Some(Op::Return(None) | Op::Startup(StartupOp::Throw(..)))
                            )))
                {
                    return Err(Bad);
                }
                state.held = enter;
            }
            Op::Return(None) if !state.held => continue,
            Op::Startup(StartupOp::Throw(src, at))
                if usize::from(at) == pc
                    && regs[usize::from(src)] == Throwable
                    && (state.held || ip + 1 == ops.len()) =>
            {
                continue;
            }
            _ if !state.held => return Err(Bad),
            Op::Startup(StartupOp::Catch(dst)) => {
                state.exception = false;
                regs[usize::from(dst)] = Throwable;
            }
            Op::Startup(StartupOp::ReadStatic {
                dst,
                field,
                opcode: 0x60,
            }) => {
                let Field::Static(value) = framework_field(unit, &mut symbols, field)? else {
                    return Err(Bad);
                };
                if early.sdk != Some((field, value)) {
                    return Err(Bad);
                }
                regs[usize::from(dst)] = Int;
            }
            Op::Startup(StartupOp::Allocate { dst, kind }) => {
                regs[usize::from(dst)] = if Some(kind) == plan.extractor {
                    NewExtractor
                } else if ObjectKind::of(unit.class(usize::from(kind))?)? == ObjectKind::Builder {
                    early.objects.insert(kind, ObjectKind::Builder);
                    NewBuilder
                } else {
                    return Err(Bad);
                };
            }
            Op::Invoke { target, argc, args } => {
                previous =
                    calls.verify(early, ip, target, &args[..usize::from(argc)], bytes, regs)?;
            }
            Op::Result(dst) => {
                let ty = prior.ok_or(Bad)?;
                if ty.scalar() != (bytes[0] == 0x0a) {
                    return Err(Bad);
                }
                regs[usize::from(dst)] = ty;
            }
            Op::Const(dst, value) => {
                regs[usize::from(dst)] = match value {
                    0 => Zero,
                    1 => Bool,
                    _ => Int,
                }
            }
            Op::Move(dst, src)
                if bytes[0] == 0x07 && matches!(regs[usize::from(src)], List | Throwable) =>
            {
                regs[usize::from(dst)] = regs[usize::from(src)];
            }
            Op::Label(dst, key) => {
                literal(&mut symbols, &mut early.literals, key)?;
                regs[usize::from(dst)] = Text;
            }
            Op::If {
                condition,
                left,
                right,
                target,
            } => {
                let l = usize::from(left);
                let mut taken = state;
                if let Some(r) = right {
                    if !state.words[l].scalar() || !state.words[usize::from(r)].scalar() {
                        return Err(Bad);
                    }
                } else if !state.words[l].scalar() {
                    let ty = match state.words[l] {
                        MaybeLoader => Loader,
                        MaybeThrown => Throwable,
                        _ => return Err(Bad),
                    };
                    (taken.words[l], state.words[l]) = match condition {
                        0 => (Zero, ty),
                        1 => (ty, Zero),
                        _ => return Err(Bad),
                    };
                }
                taken.merge(&mut incoming, usize::from(target))?;
            }
            Op::Goto(to) => {
                state.merge(&mut incoming, usize::from(to))?;
                continue;
            }
            Op::Nop => {}
            _ => return Err(Error::Framework),
        }
        if state.held && state.words[usize::from(*lock)] != Set {
            return Err(Bad);
        }
        state.merge(&mut incoming, ip + 1)?;
    }
    let (loader, site) = calls.loader.ok_or(Error::Framework)?;
    if !calls.add
        || !calls.contains
        || early.loader.is_some_and(|old| old != loader)
        || plan.loader_site.is_some_and(|old| old != site)
    {
        return Err(Bad);
    }
    early.loader = Some(loader);
    plan.loader_site = Some(site);
    early.installer = Some(plan);
    early.trace(plan.id, ops)?;
    Ok(end)
}
