//! A static settings holder may initialize scalar fields and read a named
//! private preference from a previously checked Application context. All
//! branches are forward. The verifier never evaluates a branch or a value.
use super::*;
use alloc::vec;

pub(super) const MAX_FIELDS: usize = 16;
pub(super) const MAX_WORDS: usize = 128;

pub(super) fn field(ty: &str, class: usize, access: usize) -> Result<Field> {
    if !matches!(access & !0x40, 8 | 9 | 10 | 12) {
        return Err(Error::Framework);
    }
    let kind = match ty {
        "Z" => SettingsField::Boolean,
        "I" => SettingsField::Int,
        STRING => SettingsField::Text,
        _ => return Err(Error::Framework),
    };
    Ok(Field::Settings(kind, class & access & 1 != 0))
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Ty {
    Unknown,
    Zero,
    Bool,
    Int,
    Text,
    Context(u16),
    Preferences,
}

impl Ty {
    fn boolean(self) -> bool {
        matches!(self, Self::Zero | Self::Bool)
    }
    fn integer(self) -> bool {
        self.boolean() || self == Self::Int
    }
    fn join(self, other: Self) -> Self {
        if self == other {
            self
        } else if self.boolean() && other.boolean() {
            Self::Bool
        } else if self.integer() && other.integer() {
            Self::Int
        } else {
            Self::Unknown
        }
    }
    fn fits(self, target: SettingsField) -> bool {
        match target {
            SettingsField::Boolean => self.boolean(),
            SettingsField::Int => self.integer(),
            SettingsField::Text => self == Self::Text,
        }
    }
}

#[derive(Clone, Copy)]
struct State {
    regs: [Ty; MAX_REGISTERS],
    // This fact survives another sget of the very same field. The
    // initializer cannot mutate a Context or call a foreign helper.
    live: Option<u16>,
    result: Ty,
}
impl State {
    fn set(&mut self, r: u8, ty: Ty) -> Result<()> {
        *self.regs.get_mut(usize::from(r)).ok_or(Bad)? = ty;
        Ok(())
    }
    fn get(&self, r: u8) -> Result<Ty> {
        let ty = *self.regs.get(usize::from(r)).ok_or(Bad)?;
        if ty == Ty::Unknown {
            return Err(Bad);
        }
        Ok(ty)
    }
    fn merge(self, inputs: &mut [Option<Self>], next: usize) -> Result<()> {
        match inputs.get_mut(next).ok_or(Bad)? {
            Some(state) => {
                for (a, b) in state.regs.iter_mut().zip(self.regs) {
                    *a = a.join(b);
                }
                if state.live != self.live {
                    state.live = None;
                }
                state.result = state.result.join(self.result);
            }
            empty => *empty = Some(self),
        }
        Ok(())
    }
}

pub(super) fn validate(
    code: &[u8],
    ops: &[Op],
    fields: &[Field],
    public_context: impl Fn(u16) -> bool,
) -> Result<()> {
    if code.len() > 2 * MAX_WORDS
        || ops.len() > MAX_WORDS
        || !matches!(ops.last(), Some(Op::Return(None)))
    {
        return Err(Error::Framework);
    }
    let mut inputs = vec![None; ops.len()];
    inputs[0] = Some(State {
        regs: [Ty::Unknown; MAX_REGISTERS],
        live: None,
        result: Ty::Unknown,
    });
    let mut pc = 0;
    for (i, &op) in ops.iter().enumerate() {
        let mut state = inputs[i].ok_or(Bad)?;
        let previous = core::mem::replace(&mut state.result, Ty::Unknown);
        if let Some(target) = op.branch_target()
            && (usize::from(target) <= i
                || matches!(ops.get(usize::from(target)), None | Some(Op::Result(_))))
        {
            return Err(Bad);
        }
        let opcode = *code.get(pc).ok_or(Bad)?;
        let mut fallthrough = true;
        let words = match (op, opcode) {
            (Op::Const(r, n), 0x12..=0x15 | 0x60 | 0x63) => {
                // A platform int is never evidence that a literal access
                // mode is private, even if its present value happens to be 0.
                state.set(
                    r,
                    match (opcode, n) {
                        (0x60, _) => Ty::Int,
                        (0x63, _) => Ty::Bool,
                        (_, 0) => Ty::Zero,
                        (_, 1) => Ty::Bool,
                        _ => Ty::Int,
                    },
                )?;
                match opcode {
                    0x12 => 1,
                    0x14 => 3,
                    _ => 2,
                }
            }
            (Op::Label(r, _), 0x1a | 0x1b) => {
                state.set(r, Ty::Text)?;
                if opcode == 0x1a { 2 } else { 3 }
            }
            (Op::SettingsContext { register, field }, 0x62)
                if public_context(field)
                    && fields.get(usize::from(field))
                        == Some(&Field::ApplicationSlot(SlotType::Context)) =>
            {
                state.set(register, Ty::Context(field))?;
                2
            }
            (
                Op::SettingsField {
                    store,
                    register,
                    field,
                },
                _,
            ) => {
                let Some(Field::Settings(kind, _)) = fields.get(usize::from(field)) else {
                    return Err(Bad);
                };
                if opcode != kind.read() + if store { 7 } else { 0 } {
                    return Err(Bad);
                }
                if store {
                    if !state.get(register)?.fits(*kind) {
                        return Err(Bad);
                    }
                } else {
                    // Never promote an unwritten String slot to a literal.
                    state.set(
                        register,
                        match kind {
                            SettingsField::Int => Ty::Int,
                            SettingsField::Boolean => Ty::Bool,
                            SettingsField::Text => return Err(Error::Framework),
                        },
                    )?;
                }
                2
            }
            (
                Op::Invoke {
                    target: Call::Preferences(access),
                    argc: 3,
                    args,
                },
                0x6e | 0x72,
            ) => {
                let [a, b, c, _, _] = args;
                let call = (access, opcode, state.get(a)?, state.get(b)?, state.get(c)?);
                state.result = match call {
                    (Access::Open, 0x6e, Ty::Context(field), Ty::Text, Ty::Zero)
                        if Some(field) == state.live =>
                    {
                        Ty::Preferences
                    }
                    (Access::Flag, 0x72, Ty::Preferences, Ty::Text, flag) if flag.boolean() => {
                        Ty::Bool
                    }
                    _ => return Err(Error::Framework),
                };
                3
            }
            (Op::Result(r), 0x0a | 0x0c)
                if matches!(
                    (opcode, previous),
                    (0x0a, Ty::Bool) | (0x0c, Ty::Preferences)
                ) =>
            {
                state.set(r, previous)?;
                1
            }
            (
                Op::If {
                    condition,
                    left,
                    right,
                    target,
                },
                0x32..=0x3d,
            ) => {
                let mut taken = state;
                let a = state.get(left)?;
                if let Ty::Context(field) = a {
                    if right.is_some() || condition > 1 {
                        return Err(Bad);
                    }
                    if condition == 0 {
                        state.live = Some(field);
                        taken.live = None;
                    } else {
                        taken.live = Some(field);
                        state.live = None;
                    }
                } else if !a.integer()
                    || right.is_some_and(|r| !state.get(r).is_ok_and(Ty::integer))
                {
                    return Err(Bad);
                }
                taken.merge(&mut inputs, usize::from(target))?;
                2
            }
            (Op::Goto(target), 0x28..=0x2a) => {
                state.merge(&mut inputs, usize::from(target))?;
                fallthrough = false;
                usize::from(opcode - 0x27)
            }
            (Op::Return(None), 0x0e) if i + 1 == ops.len() => {
                fallthrough = false;
                1
            }
            _ => return Err(Error::Framework),
        };
        if fallthrough {
            state.merge(&mut inputs, i + 1)?;
        }
        pc += 2 * words;
    }
    if pc != code.len() {
        return Err(Bad);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    // The ordinary decoder already established the operand and branch
    // indices. This verifier additionally checks the retained opcodes.
    fn guarded() -> (Vec<u8>, Vec<Op>, Vec<Field>) {
        let words: [u16; 16] = [
            0x62, 0, 0x38, 0, 0x62, 0, 0x1a, 0, 0x12, 0x6e, 0, 0, 0x0c, 0x63, 0, 0x0e,
        ];
        let code = words.iter().flat_map(|n| n.to_le_bytes()).collect();
        let ops = vec![
            Op::SettingsContext {
                register: 0,
                field: 0,
            },
            Op::If {
                condition: 0,
                left: 0,
                right: None,
                target: 8,
            },
            Op::SettingsContext {
                register: 0,
                field: 0,
            },
            Op::Label(1, 0),
            Op::Const(2, 0),
            Op::Invoke {
                target: Call::Preferences(Access::Open),
                argc: 3,
                args: [0, 1, 2, 0, 0],
            },
            Op::Result(0),
            Op::SettingsField {
                store: false,
                register: 1,
                field: 2,
            },
            Op::Return(None),
        ];
        let context = Field::ApplicationSlot(SlotType::Context);
        let fields = vec![context, context, field("Z", 1, 9).unwrap()];
        (code, ops, fields)
    }

    #[test]
    fn settings_private_store_requires_a_live_public_context_and_literal_zero() {
        let (code, ops, fields) = guarded();
        validate(&code, &ops, &fields, |_| true).unwrap();
        assert!(validate(&code, &ops, &fields, |_| false).is_err());
        for (id, change) in [
            (
                1,
                Op::If {
                    condition: 1,
                    left: 0,
                    right: None,
                    target: 8,
                },
            ),
            (
                2,
                Op::SettingsContext {
                    register: 0,
                    field: 1,
                },
            ),
            (4, Op::Const(2, 1)),
            (
                5,
                Op::Invoke {
                    target: Call::Preferences(Access::Open),
                    argc: 3,
                    args: [1, 0, 2, 0, 0],
                },
            ),
            (
                5,
                Op::Invoke {
                    target: Call::Preferences(Access::Edit),
                    argc: 1,
                    args: [0; 5],
                },
            ),
        ] {
            let mut bad = ops.clone();
            bad[id] = change;
            assert!(validate(&code, &bad, &fields, |_| true).is_err());
        }
        let mut bad = code;
        bad[16] = 0x60;
        bad.splice(18..18, [0, 0]);
        assert!(validate(&bad, &ops, &fields, |_| true).is_err());
    }

    #[test]
    fn settings_rejects_cycles_misplaced_results_and_partial_methods() {
        let (code, ops, fields) = guarded();
        for target in [0, 1, 6, 9] {
            let mut bad = ops.clone();
            bad[1] = Op::If {
                condition: 0,
                left: 0,
                right: None,
                target,
            };
            assert!(validate(&code, &bad, &fields, |_| true).is_err());
        }
        for (offset, wrong) in [(24, 0x0a), (26, 0x62), (30, 0x11)] {
            let mut bad = code.clone();
            bad[offset] = wrong;
            assert!(validate(&bad, &ops, &fields, |_| true).is_err());
        }
        assert!(validate(&code[..30], &ops[..8], &fields, |_| true).is_err());
        assert!(validate(&[0; MAX_WORDS * 2 + 2], &ops, &fields, |_| true).is_err());
    }
}
