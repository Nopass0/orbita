//! Verify scalar Application initializers without executing their stores.
//! Values enter the process only through the generated code's service sites.
use super::*;
use ApplicationNumber as Kind;

pub(in crate::dex::read) fn field(ty: &str, class: usize, access: usize) -> Result<Field> {
    // No encoded values. Restrict external reads to public fields on
    // public classes. Stores require the owner and a verified launch phase.
    if !matches!(access & !0x40, 8 | 9 | 10 | 12) {
        return Err(Error::Framework);
    }
    let kind = match ty {
        "Z" => Kind::Boolean,
        "I" => Kind::Int,
        "J" => Kind::Long,
        _ => return Err(Error::Framework),
    };
    Ok(Field::ApplicationNumber(kind, class & access & 1 != 0))
}

// Accept the actual service result, including its second register. No
// intervening move, narrow truncation or unrelated value may be stored.
pub(in crate::dex::read) fn clock_store(ops: &[Op]) -> Result<(u8, u16)> {
    let [
        Op::Invoke {
            target: Call::Millis(_) | Call::Nanos(_),
            argc: 0,
            ..
        },
        Op::WideResult(dst),
        Op::ApplicationNumber {
            store: true,
            register,
            field,
        },
        ..,
    ] = ops
    else {
        return Err(Error::Framework);
    };
    if dst != register {
        return Err(Error::Framework);
    }
    Ok((*register, *field))
}

// Before relocation, the compiler has required the declaring class to
// own every write. The complete callback is checked again after linking.
pub(in crate::dex::read) fn check_clock_fields(
    input: &owner::Input<'_>,
    create: bool,
) -> Result<()> {
    for (i, op) in input.ops.iter().enumerate() {
        let Op::ApplicationNumber {
            store: true, field, ..
        } = *op
        else {
            continue;
        };
        if !create
            || !matches!(
                input.fields.get(usize::from(field)),
                Some(Field::ApplicationNumber(Kind::Long, _))
            )
        {
            return Err(Error::Framework);
        }
        clock_store(&input.ops[i.checked_sub(2).ok_or(Error::Framework)?..])?;
    }
    Ok(())
}

pub(super) fn validate(input: &owner::Input<'_>) -> Result<()> {
    if input.guard.is_some() {
        return Err(Error::Framework);
    }
    validate_stores(input.ops, |op| {
        let Op::ApplicationNumber {
            store: true,
            register,
            field,
        } = op
        else {
            return Err(Error::Framework);
        };
        let Some(&Field::ApplicationNumber(kind, _)) = input.fields.get(usize::from(field)) else {
            return Err(Bad);
        };
        Ok((register, kind))
    })
}

// Shared with the closed primary-DEX prologue. Only a straight-line
// sequence of constants and typed local stores may reach the return.
// A long store requires both words of the same undisturbed pair.
pub(in crate::dex::read) fn validate_stores(
    ops: &[Op],
    mut store: impl FnMut(Op) -> Result<(u8, Kind)>,
) -> Result<()> {
    #[derive(Clone, Copy)]
    enum Word {
        Empty,
        Boolean,
        Int,
        Low,
        High,
    }
    let mut regs = [Word::Empty; MAX_REGISTERS];
    let [body @ .., Op::Return(None)] = ops else {
        return Err(Error::Framework);
    };
    for &op in body {
        match op {
            Op::Const(r, n) => {
                *regs.get_mut(usize::from(r)).ok_or(Bad)? = if matches!(n, 0 | 1) {
                    Word::Boolean
                } else {
                    Word::Int
                };
            }
            Op::Long(Long::Const(r, _)) => {
                let i = usize::from(r);
                regs.get_mut(i..i + 2)
                    .ok_or(Bad)?
                    .copy_from_slice(&[Word::Low, Word::High]);
            }
            other => {
                let (src, kind) = store(other)?;
                let src = usize::from(src);
                match (kind, regs.get(src).ok_or(Bad)?) {
                    (Kind::Int, Word::Int | Word::Boolean) | (Kind::Boolean, Word::Boolean) => {}
                    (Kind::Long, Word::Low) if matches!(regs.get(src + 1), Some(Word::High)) => {}
                    _ => return Err(Bad),
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const RETURN: Op = Op::Return(None);
    fn store(field: u16) -> Op {
        Op::ApplicationNumber {
            store: true,
            field,
            register: 0,
        }
    }

    fn check(ops: &[Op], guard: Option<Guard>) -> Result<()> {
        let fields = [
            field("Z", 1, 9)?,
            field("I", 1, 9)?,
            field("J", 1, 9)?,
            Field::ApplicationSlot(crate::dex::SlotType::Application),
        ];
        validate(&owner::Input {
            code: &[],
            ops,
            fields: &fields,
            registers: 2,
            guard,
        })
    }

    #[test]
    fn notebook_initializer_preserves_boolean_and_both_words_of_long() {
        let one = Op::Const(0, 1);
        let wide = Op::Long(Long::Const(0, i64::MIN));
        check(&[one, store(0), store(1), wide, store(2), RETURN], None).unwrap();
        for (value, slot) in [
            (Op::Const(0, 2), 0),
            (one, 2),
            (wide, 1),
            (one, 3),
            (one, 4),
        ] {
            assert!(check(&[value, store(slot), RETURN], None).is_err());
        }
        assert!(check(&[store(0), RETURN], None).is_err());
        for r in [0, 1] {
            assert!(check(&[wide, Op::Const(r, 0), store(2), RETURN], None).is_err());
        }
    }

    #[test]
    fn notebook_initializer_never_swallows_a_throw_or_a_handler() {
        let one = Op::Const(0, 1);
        let guarded = Guard {
            first: 0,
            limit: 1,
            handler: 2,
            kind: Fault::Number,
        };
        assert!(check(&[one, store(0), RETURN], Some(guarded)).is_err());
        for op in [
            Op::ThrowFailure(0),
            Op::DiscardException(0),
            Op::Goto(2),
            Op::ApplicationNumber {
                store: false,
                field: 0,
                register: 0,
            },
            RETURN,
        ] {
            assert!(check(&[one, op, RETURN], None).is_err());
        }
        assert!(check(&[one, store(0)], None).is_err());
        assert!(check(&[Op::Return(Some(0))], None).is_err());
    }

    #[test]
    fn notebook_export_requires_both_the_class_and_static_field_to_be_public() {
        assert!(matches!(
            field("Z", 1, 9),
            Ok(Field::ApplicationNumber(Kind::Boolean, true))
        ));
        for (owner, access) in [(0, 9), (1, 8), (1, 10), (1, 12)] {
            assert!(matches!(
                field("I", owner, access),
                Ok(Field::ApplicationNumber(Kind::Int, false))
            ));
        }
        for (ty, access) in [
            ("I", 1),
            ("I", 0x19),
            ("Z", 11),
            ("F", 9),
            ("D", 9),
            (CONTEXT, 9),
        ] {
            assert!(field(ty, 1, access).is_err());
        }
    }
}
