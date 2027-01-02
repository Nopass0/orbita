//! Full forward data-flow check for the property predicate and initializer.
//! An unselected branch and a typed catch receive the same checks as the
//! normal path. No branch result is computed here.
use super::*;
use ObjectKind::{Builder, Failure, Path, Set, Tokens};

#[path = "installation_check.rs"]
mod install;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ty {
    Unset,
    Zero,
    Bool,
    Int,
    Text,
    MaybeText,
    Context,
    MaybeInfo,
    Info,
    MaybeLoader,
    Loader,
    Caught,
    New(ObjectKind),
    Object(ObjectKind),
}
use Ty::*;
impl Ty {
    fn integer(self) -> bool {
        matches!(self, Zero | Bool | Int)
    }
    fn boolean(self) -> bool {
        matches!(self, Zero | Bool)
    }
    fn string(self) -> bool {
        matches!(self, Zero | Text | MaybeText)
    }
    fn join(self, other: Self) -> Self {
        if self == other {
            self
        } else if self.boolean() && other.boolean() {
            Bool
        } else if self.integer() && other.integer() {
            Int
        } else if self.string() && other.string() {
            MaybeText
        } else {
            Unset
        }
    }
}

type State = [Ty; MAX_REGISTERS];

fn merge(inputs: &mut [Option<State>], at: usize, state: State) -> Result<()> {
    let target = inputs.get_mut(at).ok_or(Bad)?;
    if let Some(regs) = target {
        for (cell, incoming) in regs.iter_mut().zip(state) {
            *cell = cell.join(incoming);
        }
    } else {
        *target = Some(state);
    }
    Ok(())
}

// Keep the original instruction boundaries. A mismatched object/scalar
// opcode, branch into a result or handler, or an uncharged cycle is invalid.
fn starts(ops: &[Op], words: &[u8]) -> Result<Vec<usize>> {
    boundaries(ops, words, Shape::Basic)
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Basic,
    Reference,
    Installer,
}

fn boundaries(ops: &[Op], words: &[u8], shape: Shape) -> Result<Vec<usize>> {
    let reference = shape == Shape::Reference;
    let installer = shape == Shape::Installer;
    let mut result = Vec::new();
    let mut at = 0;
    for (ip, &op) in ops.iter().enumerate() {
        result.push(at);
        if let Some(to) = op.branch_target()
            && (usize::from(to) <= ip
                || matches!(
                    ops.get(usize::from(to)),
                    None | Some(Op::Result(_) | Op::Startup(StartupOp::Catch(_)))
                ))
        {
            return Err(Bad);
        }
        at += match (op, *words.get(2 * at).ok_or(Bad)?) {
            (Op::Monitor { enter: true, .. }, 0x1d) | (Op::Monitor { enter: false, .. }, 0x1e)
                if installer =>
            {
                1
            }
            (Op::Startup(StartupOp::ReadStatic { opcode: 0x62, .. }), 0x62)
            | (Op::Const(..), 0x13)
                if installer =>
            {
                2
            }
            (
                Op::Invoke {
                    argc: 2,
                    target: Call::Group(GroupOp::SetInterface(_)),
                    ..
                },
                0x72,
            )
            | (Op::Invoke { argc: 4, .. }, 0x6e)
                if installer =>
            {
                3
            }
            (Op::Return(Some(_)), 0x11) if reference => 1,
            (Op::Const(..), 0x13) | (Op::LoaderTest { .. }, 0x20) if reference => 2,
            (Op::Return(Some(_)), 0x0f) if !reference => 1,
            (Op::Startup(StartupOp::Throw(..)), 0x27)
            | (Op::Nop, 0)
            | (Op::Const(..), 0x12)
            | (Op::Move(..), 0x01 | 0x07)
            | (Op::Result(_), 0x0a | 0x0c)
            | (Op::Return(None), 0x0e)
            | (Op::Goto(_), 0x28)
            | (Op::Startup(StartupOp::Catch(_)), 0x0d) => 1,
            (Op::Startup(StartupOp::ReadStatic { opcode: 0x60, .. }), 0x60)
            | (Op::Startup(StartupOp::ReadStatic { opcode: 0x63, .. }), 0x63)
            | (Op::Startup(StartupOp::ReadMember { .. }), 0x54)
            | (Op::Label(..), 0x1a)
            | (Op::Startup(StartupOp::Allocate { .. }), 0x22)
            | (Op::Startup(StartupOp::Store { .. }), 0x69 | 0x6a)
            | (Op::If { .. }, 0x32..=0x3d) => 2,
            (Op::Startup(StartupOp::Range { .. }), 0x77)
            | (Op::Invoke { argc: 1..=3, .. }, 0x6e | 0x70 | 0x71) => 3,
            _ => return Err(Error::Framework),
        };
    }
    if at * 2 != words.len()
        || ops.len() > 128
        || !matches!(
            ops.last(),
            Some(Op::Return(_) | Op::Startup(StartupOp::Throw(..)))
        )
    {
        return Err(Bad);
    }
    Ok(result)
}

fn region(
    unit: &Tables<'_>,
    code: usize,
    units: usize,
    ops: &[Op],
    positions: &[usize],
    exception: &str,
) -> Result<Catch> {
    let d = &unit.d;
    let mut at = code + 16 + 2 * units;
    if units % 2 != 0 {
        if d.u16(at)? != 0 {
            return Err(Bad);
        }
        at += 2;
    }
    let boundary = |n| positions.binary_search(&n).map_err(|_| Bad);
    let first = boundary(d.word(at)?)?;
    let limit = boundary(d.word(at)?.checked_add(d.u16(at + 4)?).ok_or(Bad)?)?;
    if first >= limit || d.u16(at + 6)? != 1 || d.at(at + 8, 2)? != [1, 1] {
        return Err(Bad);
    }
    at += 10;
    let mut leb = || -> Result<usize> {
        let start = at;
        let v = d.leb(&mut at)?;
        if at > start + 1 && d.0[at - 1] == 0 {
            return Err(Bad);
        }
        Ok(v)
    };
    if unit.class(leb()?)? != exception {
        return Err(Error::Framework);
    }
    let handler = boundary(leb()?)?;
    if handler < limit
        || !matches!(ops.get(handler - 1), Some(Op::Goto(_) | Op::Return(_)))
        || !matches!(ops.get(handler), Some(Op::Startup(StartupOp::Catch(_))))
    {
        return Err(Bad);
    }
    Ok(Catch {
        first,
        limit,
        handler,
        end: at,
    })
}

fn handler(
    unit: &Tables<'_>,
    code: usize,
    units: usize,
    ops: &[Op],
    positions: &[usize],
    services: &BTreeMap<usize, Service>,
) -> Result<Catch> {
    let guard = region(unit, code, units, ops, positions, NUMBER)?;
    // Only Integer.parseInt(String) can throw into this handler.
    for pair in ops[guard.first..guard.limit].chunks(2) {
        let [
            Op::Invoke {
                target: Call::Local(id),
                ..
            },
            Op::Result(_),
        ] = pair
        else {
            return Err(Bad);
        };
        if services.get(id) != Some(&Service::Decimal) {
            return Err(Error::Framework);
        }
    }
    Ok(guard)
}

fn context_region(
    unit: &Tables<'_>,
    code: usize,
    units: usize,
    ops: &[Op],
    positions: &[usize],
    services: &BTreeMap<usize, Service>,
) -> Result<Catch> {
    let c = region(unit, code, units, ops, positions, EXCEPTION)?;
    let [
        Op::Invoke {
            target: Call::Local(lookup),
            ..
        },
        ..,
        Op::Startup(StartupOp::Range { method, .. }),
    ] = &ops[c.first..c.limit]
    else {
        return Err(Bad);
    };
    if services.get(lookup) != Some(&Service::Lookup)
        || services.get(&usize::from(*method)) != Some(&Service::Install)
    {
        return Err(Error::Framework);
    }
    Ok(c)
}

// The public compatibility profile is the only source of platform
// constants. Resolve the exact symbolic field, never a local field number.
fn framework_field(unit: &Tables<'_>, symbols: &mut Symbols<'_, '_>, field: u16) -> Result<Field> {
    let d = &unit.d;
    let row = Table::read(d, 80, 8)?.at(usize::from(field))?;
    let owner = unit.class(d.u16(row)?)?;
    let ty = unit.class(d.u16(row + 2)?)?;
    let name = symbols.symbol(d.word(row + 4)?)?;
    if owner == VERSION {
        return crate::device::field(owner, &name, ty).ok_or(Error::Framework);
    }
    crate::dex::catalog::field(owner, &name, ty).ok_or(Error::Framework)
}

fn preserves_new(op: Op, state: &State) -> bool {
    match op {
        Op::Invoke { .. } => true,
        Op::Label(dst, _)
        | Op::Result(dst)
        | Op::Startup(
            StartupOp::Allocate { dst, .. }
            | StartupOp::ReadMember { dst, .. }
            | StartupOp::ReadStatic { dst, .. },
        ) => !matches!(state[usize::from(dst)], New(_)),
        _ => false,
    }
}

impl Early {
    pub(in super::super) fn verify(
        &mut self,
        unit: &Tables<'_>,
        id: usize,
        code: usize,
        registers: usize,
        words: &[u8],
        ops: &[Op],
    ) -> Result<usize> {
        if let Some(plan) = self.installer.filter(|plan| plan.id == id) {
            return install::verify(self, plan, unit, code, registers, words, ops);
        }
        if self.lookup == Some(id) {
            let positions = boundaries(ops, words, Shape::Reference)?;
            let guard = region(unit, code, words.len() / 2, ops, &positions, FAILURE)?;
            // The helper may return only its own Context's ApplicationInfo.
            // Check both the typed catch and the alternative null return.
            // A denied native request is never a Java exception.
            let [
                Op::Invoke {
                    target: Call::Local(owner),
                    argc: 1,
                    args: receiver,
                },
                Op::Result(result),
                Op::Return(Some(returned)),
                Op::Startup(StartupOp::Catch(caught)),
                Op::Label(tag, title),
                Op::Label(msg, warning),
                Op::Invoke {
                    target: Call::Local(log),
                    argc: 3,
                    args,
                },
                Op::Const(zero, 0),
                Op::Return(Some(null)),
            ] = ops
            else {
                return Err(Error::Framework);
            };
            let byte = |i: usize| words[2 * positions[i]];
            if (guard.first, guard.limit, guard.handler) != (0, 2, 3)
                || byte(0) != 0x6e
                || byte(1) != 0x0c
                || byte(6) != 0x71
                || byte(7) != 0x12
                || words[1] != 0x10
                || words[5] != 0
                || words[4] & 0xf0 != 0
                || words[2 * positions[6] + 1] != 0x30
                || words[2 * positions[6] + 5] & 0xf0 != 0
                || self.services.get(owner) != Some(&Service::Owner)
                || self.services.get(log) != Some(&Service::Warning)
                || usize::from(receiver[0]) + 1 != registers
                || result != returned
                || zero != null
                || tag == msg
                || caught == tag
                || caught == msg
                || args[..3] != [*tag, *msg, *caught]
            {
                return Err(Bad);
            }
            let mut work = TEXT;
            let mut symbols = Symbols::checked(&unit.d, &mut work)?;
            literal(&mut symbols, &mut self.literals, *title)?;
            literal(&mut symbols, &mut self.literals, *warning)?;
            let end = guard.end;
            self.lookup_catch = Some(guard);
            self.trace(id, ops)?;
            return Ok(end);
        }
        let loader = self.services.get(&id) == Some(&Service::Loader);
        let positions = if loader {
            boundaries(ops, words, Shape::Reference)?
        } else {
            starts(ops, words)?
        };
        let init = id == self.initializer;
        let mut first = [Unset; MAX_REGISTERS];
        let hook = id == self.hook;
        let mut loader_guard = None;
        if loader {
            first[registers.checked_sub(1).ok_or(Bad)?] = Context;
            let guard = region(unit, code, words.len() / 2, ops, &positions, FAILURE)?;
            // An error from the OS is never delivered to the Java catch.
            // Check its complete body and all native inputs even though
            // the present package resolver cannot throw RuntimeException.
            if !matches!(&ops[guard.first..guard.limit],
                [Op::Invoke { target: Call::Local(to), argc: 1, .. }, Op::Result(_)]
                    if self.services.get(to) == Some(&Service::PackageLoader))
            {
                return Err(Bad);
            }
            loader_guard = Some(guard);
        } else if hook {
            first[registers.checked_sub(1).ok_or(Bad)?] = Context;
            self.handler = Some(context_region(
                unit,
                code,
                words.len() / 2,
                ops,
                &positions,
                &self.services,
            )?);
        } else if !init {
            first[registers.checked_sub(1).ok_or(Bad)?] = MaybeText;
            self.catch = Some(handler(
                unit,
                code,
                words.len() / 2,
                ops,
                &positions,
                &self.services,
            )?);
        }
        let mut work = TEXT;
        let mut symbols = Symbols::checked(&unit.d, &mut work)?;
        let mut inputs = vec![None; ops.len()];
        merge(&mut inputs, 0, first)?;
        let mut result = None;
        for (ip, &op) in ops.iter().enumerate() {
            let mut state = inputs[ip].take().ok_or(Bad)?;
            let last = result.take();
            let at = 2 * positions[ip];
            let byte = words[at];
            if init
                && matches!(
                    op,
                    Op::If { .. } | Op::Goto(_) | Op::Startup(StartupOp::Catch(_))
                )
            {
                return Err(Error::Framework);
            }
            // Constructor arguments may require additional objects, e.g.
            // building an exception message. Never branch with an unbound
            // receiver, read it, copy it or overwrite its register.
            if state.iter().any(|t| matches!(t, New(_))) {
                let preserved = if hook {
                    preserves_new(op, &state)
                } else {
                    matches!(op, Op::Invoke { .. })
                        || matches!(op,Op::Label(dst,_) if !matches!(state[usize::from(dst)],New(_)))
                };
                if !preserved {
                    return Err(Bad);
                }
            }
            let guard = if hook {
                self.handler.as_ref()
            } else {
                loader_guard.as_ref()
            };
            let protected = guard.is_some_and(|c| (c.first..c.limit).contains(&ip));
            if let Some(c) = guard.filter(|_| protected) {
                merge(&mut inputs, c.handler, state)?;
            }
            match op {
                Op::Nop => (),
                Op::Const(dst, x) => {
                    state[usize::from(dst)] = match x {
                        0 => Zero,
                        1 => Bool,
                        _ => Int,
                    }
                }
                Op::Move(dst, src) if !loader => {
                    let ty = state[usize::from(src)];
                    if (byte == 1 && !ty.integer())
                        || (byte == 7 && !ty.string() && !(hook && ty == Context))
                    {
                        return Err(Bad);
                    }
                    state[usize::from(dst)] = ty;
                }
                Op::Label(dst, name) => {
                    literal(&mut symbols, &mut self.literals, name)?;
                    state[usize::from(dst)] = Text;
                }
                Op::LoaderTest { dst, object, .. } if loader => {
                    if !matches!(state[usize::from(object)], Loader | Zero) {
                        return Err(Bad);
                    }
                    state[usize::from(dst)] = Bool;
                }
                Op::Startup(StartupOp::Allocate { dst, kind }) if !loader => {
                    let ty = ObjectKind::of(unit.class(usize::from(kind))?)?;
                    self.objects.insert(kind, ty);
                    state[usize::from(dst)] = New(ty);
                }
                Op::Startup(StartupOp::ReadStatic {
                    dst,
                    field,
                    opcode: 0x63,
                }) if hook => {
                    if !self
                        .fields
                        .iter()
                        .any(|s| s.id == field && matches!(s.value, Cell::Boolean(_)))
                    {
                        return Err(Bad);
                    }
                    state[usize::from(dst)] = Bool;
                }
                Op::Startup(StartupOp::ReadStatic {
                    dst,
                    field,
                    opcode: 0x60,
                }) if hook || loader => {
                    let Field::Static(value) = framework_field(unit, &mut symbols, field)? else {
                        return Err(Error::Framework);
                    };
                    if self
                        .sdk
                        .replace((field, value))
                        .is_some_and(|old| old != (field, value))
                    {
                        return Err(Bad);
                    }
                    state[usize::from(dst)] = Int;
                }
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }) if hook && protected => {
                    if state[usize::from(receiver)] != Info {
                        return Err(Bad);
                    }
                    let Field::Package(member @ (Member::SourceDir | Member::DataDir)) =
                        framework_field(unit, &mut symbols, field)?
                    else {
                        return Err(Error::Framework);
                    };
                    if self
                        .members
                        .insert(field, member)
                        .is_some_and(|old| old != member)
                    {
                        return Err(Bad);
                    }
                    state[usize::from(dst)] = Text;
                }
                Op::Startup(StartupOp::Range { first, method }) if hook && protected => {
                    let n = usize::from(first);
                    if let Some(plan) = self.installer.as_mut()
                        && (plan.id != usize::from(method)
                            || plan.caller.replace(ip).is_some_and(|old| old != ip))
                    {
                        return Err(Bad);
                    }
                    if self.services.get(&usize::from(method)) != Some(&Service::Install)
                        || !matches!(
                            state.get(n..n + 6),
                            Some([Context, Object(Path), Object(Path), Text, Text, Bool | Zero])
                        )
                    {
                        return Err(Bad);
                    }
                }
                Op::Startup(StartupOp::Catch(dst)) if guard.is_some_and(|c| c.handler == ip) => {
                    state[usize::from(dst)] = Caught;
                }
                Op::Startup(StartupOp::Throw(r, pc))
                    if hook
                        && usize::from(pc) == positions[ip]
                        && !protected
                        && state[usize::from(r)] == Object(Failure) =>
                {
                    continue;
                }
                Op::Startup(StartupOp::Store { src, field, opcode }) if init => {
                    let cell = self.fields.iter().find(|s| s.id == field).ok_or(Bad)?;
                    let value = state[usize::from(src)];
                    if !self.writes.insert(field)
                        || !matches!(
                            (opcode, cell.value, value),
                            (0x69, Cell::Set(None), Object(Set))
                                | (0x6a, Cell::Boolean(_), Bool | Zero)
                        )
                    {
                        return Err(Bad);
                    }
                }
                Op::Startup(StartupOp::Catch(dst))
                    if !init
                        && !hook
                        && !loader
                        && self.catch.as_ref().is_some_and(|c| c.handler == ip) =>
                {
                    // A discarded exception cannot be read as a Java object.
                    state[usize::from(dst)] = Unset;
                }
                Op::Invoke {
                    target: Call::Local(to),
                    argc,
                    args,
                } => {
                    let n = usize::from(argc);
                    let packed = u16::from_le_bytes([words[at + 4], words[at + 5]]);
                    if words[at + 1] != (argc << 4) || packed >> (n * 4) != 0 {
                        return Err(Bad);
                    }
                    let service = self.services.get(&to).copied();
                    if loader {
                        let service = service.ok_or(Bad)?;
                        if byte != service.opcode() {
                            return Err(Bad);
                        }
                        let ty = |i: usize| state[usize::from(args[i])];
                        result = Some(match (service, argc) {
                            (Service::PackageLoader, 1) if protected && ty(0) == Context => Loader,
                            (Service::LogError, 2) if ty(0) == Text && ty(1) == Text => Int,
                            (Service::Warning, 3)
                                if ty(0) == Text && ty(1) == Text && ty(2) == Caught =>
                            {
                                Int
                            }
                            _ => return Err(Error::Framework),
                        });
                        merge(&mut inputs, ip + 1, state)?;
                        continue;
                    }
                    if service == Some(Service::Loader) {
                        if !hook
                            || !protected
                            || byte != 0x71
                            || argc != 1
                            || state[usize::from(args[0])] != Context
                            || self.loader.is_some()
                        {
                            return Err(Bad);
                        }
                        self.loader = Some(to);
                        result = Some(MaybeLoader);
                        merge(&mut inputs, ip + 1, state)?;
                        continue;
                    }
                    if self.services.get(&to) == Some(&Service::Decimal) {
                        let c = self.catch.as_ref().ok_or(Bad)?;
                        if init || hook || !(c.first..c.limit).contains(&ip) {
                            return Err(Bad);
                        }
                        merge(&mut inputs, c.handler, state)?;
                    }
                    if self.services.get(&to) == Some(&Service::Lookup) && !protected {
                        return Err(Bad);
                    }
                    result = self.call(init, to, byte, &args[..n], &mut state)?;
                    if !hook && state.iter().any(|t| matches!(t, New(_))) {
                        return Err(Bad);
                    }
                }
                Op::Result(dst) => {
                    let t = last.ok_or(Bad)?;
                    if (byte == 0x0a) != t.integer() {
                        return Err(Bad);
                    }
                    state[usize::from(dst)] = t;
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
                        if !state[l].integer() || !state[usize::from(r)].integer() {
                            return Err(Bad);
                        }
                    } else if state[l] == MaybeInfo && condition <= 1 {
                        (taken[l], state[l]) = if condition == 0 {
                            (Zero, Info)
                        } else {
                            (Info, Zero)
                        };
                    } else if state[l] == MaybeLoader && condition <= 1 {
                        (taken[l], state[l]) = if condition == 0 {
                            (Zero, Loader)
                        } else {
                            (Loader, Zero)
                        };
                    } else if state[l] == MaybeText && condition <= 1 {
                        (taken[l], state[l]) = if condition == 0 {
                            (Zero, Text)
                        } else {
                            (Text, Zero)
                        };
                    } else if !state[l].integer() {
                        return Err(Bad);
                    }
                    merge(&mut inputs, usize::from(target), taken)?;
                }
                Op::Goto(to) => {
                    merge(&mut inputs, usize::from(to), state)?;
                    continue;
                }
                Op::Return(None) if init || hook => continue,
                Op::Return(Some(r)) if loader && matches!(state[usize::from(r)], Loader | Zero) => {
                    continue;
                }
                Op::Return(Some(r))
                    if !init && !hook && !loader && state[usize::from(r)].boolean() =>
                {
                    continue;
                }
                _ => return Err(Error::Framework),
            }
            merge(&mut inputs, ip + 1, state)?;
        }
        self.trace(id, ops)?;
        let end = if init {
            code + 16 + words.len()
        } else if hook {
            self.handler.as_ref().ok_or(Bad)?.end
        } else if loader {
            loader_guard.ok_or(Bad)?.end
        } else {
            self.catch.as_ref().ok_or(Bad)?.end
        };
        Ok(end)
    }

    fn call(
        &mut self,
        init: bool,
        id: usize,
        opcode: u8,
        args: &[u8],
        state: &mut State,
    ) -> Result<Option<Ty>> {
        let mut values = [Unset; 3];
        for (dst, &r) in values.iter_mut().zip(args) {
            *dst = state[usize::from(r)];
        }
        let args_ty = &values[..args.len()];
        if id == self.predicate {
            if !init
                || self.called
                || opcode != 0x71
                || !matches!(args_ty, [Text | MaybeText | Zero])
            {
                return Err(Bad);
            }
            self.called = true;
            return Ok(Some(Bool));
        }
        let service = *self.services.get(&id).ok_or(Error::Framework)?;
        if service.opcode() != opcode {
            return Err(Bad);
        }
        let ty = match (service, args_ty) {
            (Service::Init(Failure), [New(Failure), Text])
            | (Service::Init(Path), [New(Path), Text])
            | (Service::Init(Tokens), [New(Tokens), Text, Text])
            | (Service::Init(Builder), [New(Builder)])
            | (Service::Init(Set), [New(Set)]) => {
                let New(kind) = values[0] else {
                    return Err(Bad);
                };
                state[usize::from(args[0])] = Object(kind);
                return Ok(None);
            }
            (Service::AppendInt, [Object(Builder), Int | Bool | Zero]) => Object(Builder),
            (Service::ErrorLog, [Text, Text, Caught]) => Int,
            (Service::Detail, [Caught]) => MaybeText,
            (Service::Lookup, [Context]) => MaybeInfo,
            (Service::Property, [Text]) => MaybeText,
            (Service::More, [Object(Tokens)]) => Bool,
            (Service::Next, [Object(Tokens)]) => Text,
            (Service::Decimal, [Text]) => Int,
            (Service::Append, [Object(Builder), Text | MaybeText | Zero]) => Object(Builder),
            (Service::Text, [Object(Builder)]) => Text,
            (Service::Info, [Text, Text]) => Int,
            _ => return Err(Error::Framework),
        };
        Ok(Some(ty))
    }

    // Authorized trap destinations and exact operation charges. Only a
    // native branch can select an edge. No CPU path may skip a service.
    fn trace(&mut self, id: usize, ops: &[Op]) -> Result<()> {
        let extra = if id == self.predicate {
            Some(self.catch.as_ref().ok_or(Bad)?.handler)
        } else {
            None
        };
        self.edges.trace(id, ops, extra)
    }
}

impl Edges {
    pub(in crate::dex::read::api::directory::bootstrap) fn trace(
        &mut self,
        id: usize,
        ops: &[Op],
        handler: Option<usize>,
    ) -> Result<()> {
        self.trace_handlers(id, ops, handler.as_slice())
    }
    pub(in crate::dex::read::api::directory::bootstrap) fn trace_handlers(
        &mut self,
        id: usize,
        ops: &[Op],
        handlers: &[usize],
    ) -> Result<()> {
        self.record(id, ops, handlers, scalar)
    }
    #[cfg(feature = "stream-launch")]
    pub(in crate::dex::read::api::directory::bootstrap) fn trace_map(
        &mut self,
        id: usize,
        ops: &[Op],
        handler: Option<usize>,
    ) -> Result<()> {
        self.record(id, ops, handler.as_slice(), |op| {
            scalar(op)
                || matches!(
                    op,
                    Op::Long(
                        crate::dex::Long::Math(0 | 8, ..)
                            | crate::dex::Long::Move(..)
                            | crate::dex::Long::Const(_, 1)
                            | crate::dex::Long::Compare(..)
                    ) | Op::Math {
                        operation: 8 | 10,
                        ..
                    } | Op::Literal {
                        operation: 0,
                        right: 2,
                        ..
                    }
                )
        })
    }
    fn record(
        &mut self,
        id: usize,
        ops: &[Op],
        handlers: &[usize],
        scalar: fn(Op) -> bool,
    ) -> Result<()> {
        let mut entries = vec![0usize];
        entries.extend_from_slice(handlers);
        for (i, op) in ops.iter().enumerate() {
            if i + 1 < ops.len()
                && !scalar(*op)
                && !matches!(op, Op::Return(_) | Op::Startup(StartupOp::Throw(..)))
            {
                entries.push(i + 1);
            }
        }
        for entry in entries {
            let mut todo = vec![(entry, 1usize, 0u64)];
            let mut seen = BTreeSet::new();
            while let Some((ip, cost, mut writes)) = todo.pop() {
                if !seen.insert((ip, cost, writes)) {
                    continue;
                }
                if seen.len() > 128 || self.0.len() >= 512 {
                    return Err(Error::Limit);
                }
                let &op = ops.get(ip).ok_or(Bad)?;
                if !scalar(op) {
                    self.0.insert(((id, entry, ip, cost), writes));
                } else {
                    // Record destinations on this path only. A register
                    // skipped by a branch must keep its original value.
                    if let Op::Const(dst, _)
                    | Op::Move(dst, _)
                    | Op::Literal { dst, .. }
                    | Op::Math { dst, .. } = op
                    {
                        if usize::from(dst) >= MAX_REGISTERS {
                            return Err(Bad);
                        }
                        writes |= 1u64 << dst;
                    }
                    if let Op::Long(crate::dex::Long::Compare(dst, _, _)) = op {
                        if usize::from(dst) >= MAX_REGISTERS {
                            return Err(Bad);
                        }
                        writes |= 1u64 << dst;
                    }
                    if let Op::Long(
                        crate::dex::Long::Math(0 | 1 | 8, dst, _, _)
                        | crate::dex::Long::FromInt(dst, _)
                        | crate::dex::Long::Const(dst, _)
                        | crate::dex::Long::Move(dst, _),
                    ) = op
                    {
                        if usize::from(dst) + 1 >= MAX_REGISTERS {
                            return Err(Bad);
                        }
                        writes |= 3u64 << dst;
                    }
                    if let Some(to) = op.branch_target() {
                        todo.push((usize::from(to), cost + 1, writes));
                    }
                    if !matches!(op, Op::Goto(_)) {
                        todo.push((ip + 1, cost + 1, writes));
                    }
                }
            }
        }
        Ok(())
    }
}
fn scalar(op: Op) -> bool {
    matches!(
        op,
        Op::Nop
            | Op::Long(crate::dex::Long::Math(1, ..) | crate::dex::Long::FromInt(..))
            | Op::Move(..)
            | Op::Const(..)
            | Op::Goto(_)
            | Op::If { .. }
            | Op::Case { .. }
            | Op::Math {
                operation: 0 | 1 | 5 | 6 | 7,
                ..
            }
            | Op::Literal {
                operation: 1,
                right: 31,
                ..
            }
            | Op::Literal {
                operation: 0,
                right: -80 | -1 | 1,
                ..
            }
            | Op::Literal {
                operation: 2 | 3,
                right: 100,
                ..
            }
            | Op::Literal {
                operation: 2,
                right: 7,
                ..
            }
            | Op::Literal {
                operation: 10,
                right: 1 | 2 | 4 | 8 | 16,
                ..
            }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn typed_edges_prohibit_uninitialized_uses_and_scalar_confusion() {
        assert_eq!(Zero.join(Text), MaybeText);
        assert_eq!(Text.join(Int), Unset);
        assert_eq!(Object(Set).join(Object(Builder)), Unset);
        assert_eq!(Unset.join(Text), Unset);
        let mut e = Early {
            predicate: 7,
            ..Early::default()
        };
        e.services.insert(8, Service::Decimal);
        e.services.insert(9, Service::Init(Builder));
        let mut state = [Unset; MAX_REGISTERS];
        assert!(e.call(false, 8, 0x71, &[0], &mut state).is_err());
        state[0] = MaybeText;
        assert!(e.call(false, 8, 0x71, &[0], &mut state).is_err());
        state[0] = Text;
        assert!(e.call(false, 8, 0x6e, &[0], &mut state).is_err());
        assert_eq!(e.call(false, 8, 0x71, &[0], &mut state), Ok(Some(Int)));
        assert!(e.call(false, 7, 0x71, &[0], &mut state).is_err());
        assert_eq!(e.call(true, 7, 0x71, &[0], &mut state), Ok(Some(Bool)));
        assert!(e.call(true, 7, 0x71, &[0], &mut state).is_err());
        state[0] = New(Set);
        assert!(e.call(false, 9, 0x70, &[0], &mut state).is_err());
        state[0] = New(Builder);
        assert_eq!(e.call(false, 9, 0x70, &[0], &mut state), Ok(None));
        assert_eq!(state[0], Object(Builder));
        assert!(e.call(false, 9, 0x70, &[0], &mut state).is_err());
    }
    #[test]
    fn constructor_argument_building_cannot_leak_the_pending_exception() {
        let mut state = [Unset; MAX_REGISTERS];
        state[0] = New(Failure);
        assert!(preserves_new(Op::Label(1, 6), &state));
        assert!(preserves_new(
            Op::Startup(StartupOp::Allocate { dst: 1, kind: 1 }),
            &state
        ));
        for op in [
            Op::Label(0, 1),
            Op::Move(0, 1),
            Op::Move(1, 0),
            Op::Goto(1),
            Op::Return(None),
            Op::Startup(StartupOp::Throw(0, 10)),
            Op::Startup(StartupOp::Allocate { dst: 0, kind: 1 }),
        ] {
            assert!(!preserves_new(op, &state));
        }
        let mut e = Early::default();
        e.services.insert(2, Service::Init(Failure));
        assert!(e.call(false, 2, 0x70, &[0, 1], &mut state).is_err());
        state[1] = Text;
        assert_eq!(e.call(false, 2, 0x70, &[0, 1], &mut state), Ok(None));
        assert_eq!(state[0], Object(Failure));
    }
    #[test]
    fn branch_destinations_do_not_combine_at_a_join() {
        let mut e = Early::default();
        let ops = [
            Op::If {
                condition: 0,
                left: 0,
                right: None,
                target: 3,
            },
            Op::Const(1, 17),
            Op::Goto(5),
            Op::Move(2, 0),
            Op::Nop,
            Op::Return(None),
        ];
        e.trace(13, &ops).unwrap();
        for changed in [0, 1 << 1, 1 << 2] {
            assert!(e.allows(13, 0, 5, 4, changed));
            assert!(!e.allows(13, 0, 5, 3, changed));
        }
        for changed in [1, (1 << 1) | (1 << 2), 1 << 47] {
            assert!(!e.allows(13, 0, 5, 4, changed));
        }
        assert!(e.trace(14, &[Op::Const(48, 17), Op::Return(None)]).is_err());
    }

    #[test]
    fn branch_costs_cannot_skip_a_native_service() {
        let mut e = Early::default();
        let ops = [
            Op::Const(0, 1),
            Op::If {
                condition: 0,
                left: 0,
                right: None,
                target: 4,
            },
            Op::Label(1, 0),
            Op::Goto(5),
            Op::Label(1, 1),
            Op::Return(Some(0)),
        ];
        e.trace(42, &ops).unwrap();
        for dest in [2, 4] {
            assert!(e.permits(42, 0, dest, 3));
            assert!(!e.permits(42, 0, dest, 2));
            assert!(!e.permits(42, 1, dest, 2));
        }
        assert!(e.permits(42, 3, 5, 2));
        assert!(e.permits(42, 5, 5, 1));
        assert!(!(1..=6).any(|n| e.permits(42, 0, 5, n)));
        for (to, op) in [
            (0, Op::Nop),
            (1, Op::Startup(StartupOp::Catch(0))),
            (1, Op::Result(0)),
        ] {
            assert!(
                starts(
                    &[Op::Goto(to), op, Op::Return(None)],
                    &[0x28, 0, 0, 0, 14, 0]
                )
                .is_err()
            );
        }
    }
    #[test]
    fn decimal_handler_is_typed_and_protects_only_parse_calls() {
        let ops = [
            Op::Invoke {
                target: Call::Local(7),
                argc: 1,
                args: [0; 5],
            },
            Op::Result(0),
            Op::Goto(4),
            Op::Startup(StartupOp::Catch(1)),
            Op::Return(Some(0)),
        ];
        let mut bytes = vec![0u8; 32];
        bytes.extend_from_slice(&[0, 0, 0, 0, 4, 0, 1, 0, 1, 1, 0, 5]);
        let parse = |bytes: &[u8], name: &str, service| {
            let unit = Tables {
                d: File(bytes),
                strings: vec![name.into()],
                types: vec![0],
                protos: vec![],
                widths: vec![],
                methods: vec![],
            };
            handler(
                &unit,
                0,
                7,
                &ops,
                &[0, 3, 4, 5, 6],
                &BTreeMap::from([(7, service)]),
            )
        };
        let c = parse(&bytes, NUMBER, Service::Decimal).unwrap();
        assert_eq!((c.first, c.limit, c.handler), (0, 2, 3));
        assert!(parse(&bytes, NUMBER, Service::Info).is_err());
        assert!(parse(&bytes, "Ljava/lang/Exception;", Service::Decimal).is_err());
        for (at, value) in [
            (30, 1),
            (32, 1),
            (36, 3),
            (38, 0),
            (40, 2),
            (41, 0x7f),
            (42, 1),
            (43, 6),
        ] {
            let mut invalid = bytes.clone();
            invalid[at] = value;
            assert!(parse(&invalid, NUMBER, Service::Decimal).is_err());
        }
    }
}
