//! Lower complete, straight-line class initialization and fixed-width
//! provider entries. Register types are compile-time facts only.
use super::*;
use crate::dex::StartupOp;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Ty {
    Empty,
    Pending(Service),
    Object(Service),
    String,
    Strings,
    Int(i32),
}

pub(super) fn arguments(
    word: u16,
    packed: u16,
    count: usize,
    outs: usize,
    regs: usize,
) -> Result<[u8; 5]> {
    if !(1..=5).contains(&count) || count > outs || word as usize >> 12 != count {
        return Err(Bad);
    }
    let mut args = [0; 5];
    for (i, slot) in args.iter_mut().enumerate() {
        let register = if i < 4 {
            (packed >> (4 * i)) & 15
        } else {
            (word >> 8) & 15
        };
        if register as usize >= regs || i >= count && register != 0 {
            return Err(Bad);
        }
        *slot = register as u8;
    }
    Ok(args)
}

fn assign(regs: &mut [Ty], dst: u8, kind: Ty) -> Result<()> {
    let slot = regs.get_mut(dst as usize).ok_or(Bad)?;
    if matches!(slot, Ty::Pending(_) | Ty::Object(Service::Base)) {
        return Err(Bad);
    }
    *slot = kind;
    Ok(())
}

fn field_type(name: &str, ty: Ty) -> bool {
    match ty {
        Ty::Object(service) => service != Service::Base && name == service.owner(),
        Ty::String => name == STRING,
        Ty::Strings => name == STRINGS,
        Ty::Int(_) => name == "I",
        _ => false,
    }
}

pub(super) fn compile(
    symbols: &mut Symbols<'_, '_>,
    scope: &mut Scope,
    method: &DexMethod,
) -> Result<Method> {
    let d = symbols.d;
    let at = method.code_offset.ok_or(Bad)?;
    let registers = d.u16(at)?;
    let params = d.u16(at + 2)?;
    let outs = d.u16(at + 4)?;
    let static_init = method.name == "<clinit>";
    let constructor = method.name == "<init>";
    let create = method.name == "onCreate";
    if !(1..=MAX_REGISTERS).contains(&registers)
        || params != usize::from(!static_init)
        || outs > 5
        || d.u16(at + 6)? != 0
        || d.word(at + 12)? != method.code_units
        || method.code_units > 128
    {
        return Err(Bad);
    }
    let mut regs = vec![Ty::Empty; registers];
    let this = registers - 1;
    if constructor {
        regs[this] = Ty::Pending(Service::Base);
    } else if create {
        regs[this] = Ty::Object(Service::Base);
    }
    let mut written = BTreeSet::new();
    let mut ops = Vec::new();
    let mut result = false;
    let mut words = d
        .at(at + 16, method.code_units * 2)?
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_le_bytes);
    while let Some(word) = words.next() {
        let opcode = word as u8;
        let a = (word >> 8) as u8;
        let x = a & 15;
        let y = a >> 4;
        let mut next = || words.next().ok_or(Bad);
        if result != (opcode == 0x0c) {
            return Err(Bad);
        }
        if constructor && ops.is_empty() && opcode != 0x70 {
            return Err(Bad);
        }
        let op = match opcode {
            0x12 => {
                let value = i32::from((a as i8) >> 4);
                assign(&mut regs, x, Ty::Int(value))?;
                Op::Const(x, value)
            }
            0x1a | 0x1b if static_init => {
                let mut index = u32::from(next()?);
                if opcode == 0x1b {
                    index |= u32::from(next()?) << 16;
                }
                let id = scope.literal(symbols, index)?;
                assign(&mut regs, a, Ty::String)?;
                Op::Label(a, id)
            }
            0x24 if static_init => {
                let ty = next()?;
                if symbols.ty(ty as usize)? != STRINGS {
                    return Err(Bad);
                }
                let args = arguments(word, next()?, y as usize, outs, registers)?;
                if args[..y as usize]
                    .iter()
                    .any(|&reg| regs[reg as usize] != Ty::String)
                {
                    return Err(Bad);
                }
                result = true;
                Op::Invoke {
                    target: Call::FilledArray,
                    argc: y,
                    args,
                }
            }
            0x0c if static_init => {
                assign(&mut regs, a, Ty::Strings)?;
                result = false;
                Op::Result(a)
            }
            0x22 if static_init => {
                let ty = next()?;
                let service = scope.external_type(symbols, ty)?;
                if service == Service::Base {
                    return Err(Bad);
                }
                assign(&mut regs, a, Ty::Pending(service))?;
                Op::Startup(StartupOp::Allocate { dst: a, kind: ty })
            }
            0x70 if !create => {
                let id = next()?;
                let service = scope.constructor(symbols, id)?;
                let count = if service == Service::File { 2 } else { 1 };
                let args = arguments(word, next()?, count, outs, registers)?;
                let receiver = args[0] as usize;
                if regs[receiver] != Ty::Pending(service)
                    || (service == Service::Base) != constructor
                    || count == 2 && regs[args[1] as usize] != Ty::String
                {
                    return Err(Bad);
                }
                regs[receiver] = Ty::Object(service);
                let target = if constructor {
                    Call::ProviderInit
                } else {
                    Call::Local(id as usize)
                };
                Op::Invoke {
                    target,
                    argc: count as u8,
                    args,
                }
            }
            0x69 if static_init => {
                let field = next()?;
                let def = scope.fields.get(&field).ok_or(Bad)?;
                let ty = *regs.get(a as usize).ok_or(Bad)?;
                if !def.shared || !field_type(&def.kind, ty) || !written.insert(field) {
                    return Err(Bad);
                }
                Op::Startup(StartupOp::Store {
                    src: a,
                    field,
                    opcode,
                })
            }
            0x59 if constructor => {
                let field = next()?;
                let def = scope.fields.get(&field).ok_or(Bad)?;
                let ty = *regs.get(x as usize).ok_or(Bad)?;
                if y as usize != this
                    || regs[this] != Ty::Object(Service::Base)
                    || def.shared
                    || def.kind != "I"
                    || !field_type(&def.kind, ty)
                    || !written.insert(field)
                {
                    return Err(Bad);
                }
                Op::ProviderField {
                    register: x,
                    field,
                    store: true,
                }
            }
            0x0e if word == 0x000e && !create => Op::Return(None),
            0x0f if create && matches!(regs.get(a as usize), Some(Ty::Int(0 | 1))) => {
                Op::Return(Some(a))
            }
            _ => return Err(Error::Opcode),
        };
        if matches!(op, Op::Return(_)) && words.len() != 0 {
            return Err(Bad);
        }
        ops.push(op);
    }
    if result
        || !matches!(ops.last(), Some(Op::Return(_)))
        || regs.iter().any(|t| matches!(t, Ty::Pending(_)))
    {
        return Err(Bad);
    }
    Ok(Method {
        guard: None,
        registers: registers as u8,
        params: params as u8,
        pairs: 0,
        ops,
    })
}
