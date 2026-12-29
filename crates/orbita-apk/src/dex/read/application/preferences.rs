//! A forward-only Application.onCreate that recovers a decimal preference.
//! Track registers on success, failure and each ordinary branch. Never let an
//! editor, a Context or a pending result change type at a join.
use super::*;

#[derive(Clone, Copy, Eq, PartialEq)]
enum Kind {
    Unknown,
    Context,
    Store,
    Editor,
    Literal,
    Text,
    Zero,
    One,
    Bool,
    Int,
}

type Values = [Kind; MAX_REGISTERS];

fn send(states: &mut [Option<Values>], from: usize, to: usize, incoming: Values) -> Result<()> {
    if to <= from {
        return Err(Error::Framework);
    }
    let slot = states.get_mut(to).ok_or(Bad)?;
    if let Some(current) = slot {
        for (old, new) in current.iter_mut().zip(incoming) {
            if *old != new {
                *old = Kind::Unknown;
            }
        }
    } else {
        *slot = Some(incoming);
    }
    Ok(())
}

fn invoke(call: Call, operands: &[Kind], protected: bool) -> Result<Kind> {
    use Call::Preferences;
    use Kind::*;
    Ok(match (call, operands) {
        (Preferences(Access::DefaultStore), [Context]) => Store,
        (Preferences(Access::Edit), [Store]) => Editor,
        (Preferences(Access::Text), [Store, Literal, Literal | Text]) => Text,
        (Preferences(Access::Flag), [Store, Literal, Zero | One | Bool]) => Bool,
        (Preferences(Access::PutText), [Editor, Literal, Literal | Text])
        | (Preferences(Access::PutFlag), [Editor, Literal, Zero | One | Bool])
        | (Preferences(Access::PutInt), [Editor, Literal, Zero | One | Int]) => Editor,
        (Preferences(Access::Apply), [Editor]) => Unknown,
        (Call::DebugLog, [Literal | Zero, Literal]) => Int,
        (Call::ContentEquals, [Literal | Text, Literal | Text]) => Bool,
        (Call::Strings(StringOp::ParseDecimal), [Literal | Text]) if protected => Unknown,
        _ => return Err(Error::Framework),
    })
}

pub(in crate::dex::read) fn guarded_preferences(method: &Method) -> Result<()> {
    use Kind::*;
    let ops = &method.ops;
    let guard = method.guard.ok_or(Bad)?;
    let join = guard.decimal_join(ops)?;
    let registers = usize::from(method.registers);
    if method.params != 1
        || method.pairs != 0
        || !(1..=MAX_REGISTERS).contains(&registers)
        || ops.len() > 256
        || !matches!(ops.last(), Some(Op::Return(None)))
        || !matches!(ops.first(), Some(Op::Invoke {
            target: Call::AppCreate,
            argc: 1,
            args,
        }) if usize::from(args[0]) + 1 == registers)
    {
        return Err(Error::Framework);
    }
    // At most 256 * 49 bytes. Every allowed edge is forward so one pass
    // covers each predecessor, including the exceptional path, before use.
    let mut states = alloc::vec![None; ops.len()];
    let mut initial = [Unknown; MAX_REGISTERS];
    initial[registers - 1] = Context;
    send(&mut states, 0, 1, initial)?;
    let mut result = Unknown;
    for (pc, &op) in ops.iter().enumerate().skip(1) {
        let mut values = states[pc].take().ok_or(Error::Framework)?;
        let regs = &mut values[..registers];
        // The compiler forbids jumping into move-result. Check that rule
        // here too, so only the immediately preceding call can supply it.
        let previous = core::mem::replace(&mut result, Unknown);
        match op {
            Op::Label(dst, _) => *regs.get_mut(usize::from(dst)).ok_or(Bad)? = Literal,
            Op::Const(dst, number) => {
                *regs.get_mut(usize::from(dst)).ok_or(Bad)? = match number {
                    0 => Zero,
                    1 => One,
                    _ => Int,
                };
            }
            Op::Result(dst) if previous != Unknown => {
                *regs.get_mut(usize::from(dst)).ok_or(Bad)? = previous;
            }
            Op::DiscardException(dst) if pc == usize::from(guard.handler) => {
                *regs.get_mut(usize::from(dst)).ok_or(Bad)? = Unknown;
            }
            Op::Invoke { target, argc, args } => {
                let count = usize::from(argc);
                let mut operands = [Unknown; 3];
                let operands = operands.get_mut(..count).ok_or(Bad)?;
                for (k, &r) in operands.iter_mut().zip(&args) {
                    *k = *regs.get(usize::from(r)).ok_or(Bad)?;
                }
                let protected = pc == usize::from(guard.first);
                result = invoke(target, operands, protected)?;
                if protected {
                    send(&mut states, pc, usize::from(guard.handler), values)?;
                }
            }
            Op::If {
                condition: 0 | 1,
                left,
                right: None,
                target,
            } if regs.get(usize::from(left)) == Some(&Bool)
                && !matches!(ops.get(usize::from(target)), Some(Op::Result(_))) =>
            {
                send(&mut states, pc, usize::from(target), values)?;
            }
            Op::Goto(_) if pc == usize::from(guard.limit) => {
                send(&mut states, pc, join, values)?;
                continue;
            }
            Op::Return(None) if pc + 1 == ops.len() => return Ok(()),
            _ => return Err(Error::Framework),
        }
        send(&mut states, pc, pc + 1, values)?;
    }
    Err(Error::Framework)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Call::Preferences as Store;
    use alloc::vec;

    fn call(target: Call, args: &[u8]) -> Op {
        let mut regs = [0; 5];
        regs[..args.len()].copy_from_slice(args);
        Op::Invoke {
            target,
            argc: args.len() as u8,
            args: regs,
        }
    }

    fn body() -> Method {
        Method {
            guard: Some(Guard {
                kind: Fault::Number,
                first: 10,
                limit: 11,
                handler: 12,
            }),
            registers: 5,
            params: 1,
            pairs: 0,
            ops: vec![
                call(Call::AppCreate, &[4]),
                call(Store(Access::DefaultStore), &[4]),
                Op::Result(0),
                Op::Label(1, 0),
                Op::Const(2, 0),
                call(Store(Access::Flag), &[0, 1, 2]),
                Op::Result(2),
                Op::If {
                    condition: 1,
                    left: 2,
                    right: None,
                    target: 9,
                },
                Op::Label(1, 1),
                Op::Label(3, 2),
                call(Call::Strings(StringOp::ParseDecimal), &[1]),
                Op::Goto(14),
                Op::DiscardException(2),
                Op::Label(3, 3),
                call(Call::DebugLog, &[1, 3]),
                Op::Return(None),
            ],
        }
    }

    #[test]
    fn guarded_decimal_verifies_each_edge_before_using_merged_values() {
        let check = |pc: usize, op: Op| {
            let mut m = body();
            m.ops[pc] = op;
            guarded_preferences(&m)
        };
        guarded_preferences(&body()).unwrap();
        assert!(check(12, Op::Label(2, 0)).is_ok());
        assert!(check(0, call(Call::AppCreate, &[2])).is_err());
        assert!(check(1, call(Store(Access::DefaultStore), &[3])).is_err());
        assert!(check(5, call(Store(Access::Flag), &[1, 0, 2])).is_err());
        assert!(check(8, Op::Const(1, 2)).is_err());
        assert!(check(10, call(Call::Strings(StringOp::ParseDecimal), &[0])).is_err());
        assert!(check(10, call(Call::Strings(StringOp::ParseRadix), &[1, 2])).is_err());
        assert!(check(10, call(Call::Local(7), &[1])).is_err());
        assert!(check(12, Op::DiscardException(1)).is_err());
        assert!(check(12, Op::Result(1)).is_err());
        assert!(check(13, Op::DiscardException(2)).is_err());
        assert!(check(13, Op::Const(3, 2)).is_err());
        assert!(check(13, call(Call::AppCreate, &[4])).is_err());
        assert!(check(13, call(Call::Local(7), &[4])).is_err());
        assert!(check(13, Op::Goto(15)).is_err());
        assert!(check(13, Op::Return(None)).is_err());
        assert!(check(14, call(Call::DebugLog, &[1, 0])).is_err());
        assert!(check(14, call(Call::DebugLog, &[1, 5])).is_err());
        assert!(check(14, call(Call::Strings(StringOp::ParseDecimal), &[1])).is_err());
        assert!(check(15, Op::Return(Some(1))).is_err());
        for target in [0, 6, 7, 11, 12, 13, 16] {
            assert!(
                check(
                    7,
                    Op::If {
                        condition: 1,
                        left: 2,
                        right: None,
                        target
                    }
                )
                .is_err()
            );
        }
        for target in [0, 10, 11, 12, 16] {
            assert!(check(11, Op::Goto(target)).is_err());
        }
        let mut m = body();
        m.guard.as_mut().unwrap().kind = Fault::Io;
        assert!(guarded_preferences(&m).is_err());
        m.guard = None;
        assert!(guarded_preferences(&m).is_err());
    }
}
