//! Pre-super stores in an Application operate on its own declared fields.
//! Keep the original DEX operations, including the forward join around a
//! discarded exception. No external action is possible in this prefix.
use super::*;
use crate::dex::SlotType;
use Error::Framework as Unsupported;

pub(in crate::dex::read) const MAX_SLOTS: usize = 8;

// Only a mutable static field with an optional volatile modifier. Reads
// from another class also require both declarations to be public.
pub(in crate::dex::read) fn handler(class: usize, access: usize) -> Result<Field> {
    if !matches!(access & !0x40, 8 | 9 | 10 | 12) {
        return Err(Unsupported);
    }
    Ok(Field::ApplicationHandler(class & access & 1 != 0))
}

pub(in crate::dex::read) fn slot(owner: &str, ty: &str, access: usize) -> Result<Field> {
    // Mutable static, with optional visibility and volatile. No encoded
    // values, class initializer or concurrent application code at this point.
    if !matches!(access & !0x40, 8 | 9 | 10 | 12) {
        return Err(Unsupported);
    }
    Ok(Field::ApplicationSlot(match ty {
        CONTEXT => SlotType::Context,
        APPLICATION => SlotType::Application,
        ty if ty == owner => SlotType::Instance,
        _ => return Err(Unsupported),
    }))
}

#[derive(Clone, Copy, Default)]
pub(in crate::dex::read) struct Prefix {
    pub(in crate::dex::read) words: usize,
    pub(in crate::dex::read) ops: usize,
    pub(super) contexts: u64,
}

pub(in crate::dex::read) struct Input<'a> {
    pub code: &'a [u8],
    pub ops: &'a [Op],
    pub fields: &'a [Field],
    pub registers: usize,
    pub guard: Option<Guard>,
}

impl Chain<'_> {
    pub(in crate::dex::read) fn prepare_owner(
        &mut self,
        unit: &Tables<'_>,
        index: usize,
        global: usize,
        input: Input<'_>,
    ) -> Result<()> {
        let owner = unit.methods.get(index).ok_or(Bad)?.class;
        let name = unit.class(owner)?;
        let level = self.0.iter_mut().find(|l| l.name == name).ok_or(Bad)?;
        if level.methods.initializer == Some(global) {
            return super::numbers::validate(&input);
        }
        super::numbers::check_clock_fields(
            &input,
            level.methods.create == Some(global) && !level.bridge_create,
        )?;
        let guarded = input
            .guard
            .is_some_and(|guard| guard.kind == Fault::ContextSetup);
        if !guarded
            && !input
                .ops
                .iter()
                .any(|op| matches!(op, Op::StaticContext { .. }))
        {
            return Ok(());
        }
        if level.methods.create != Some(global) || level.bridge_create {
            return Err(Unsupported);
        }
        level.methods.prefix = input.prove(|id, receiver| {
            let target = unit.methods.get(id).ok_or(Bad)?;
            let class = unit.class(target.class)?;
            if (class == name && receiver == SlotType::Instance)
                || (class == APPLICATION && receiver != SlotType::Context)
                || class == CONTEXT
            {
                Ok(())
            } else {
                Err(Unsupported)
            }
        })?;
        Ok(())
    }
}

impl Input<'_> {
    pub(in crate::dex::read) fn prove(
        &self,
        mut getter: impl FnMut(usize, SlotType) -> Result<()>,
    ) -> Result<Prefix> {
        use SlotType::*;
        let this = self.registers.checked_sub(1).ok_or(Bad)?;
        let mut regs = [None; MAX_REGISTERS];
        *regs.get_mut(this).ok_or(Bad)? = Some(Instance);
        let mut stored = [None; MAX_SLOTS];
        let site = self
            .ops
            .iter()
            .position(|op| {
                matches!(
                    op,
                    Op::Invoke {
                        target: Call::AppCreate,
                        ..
                    }
                )
            })
            .ok_or(Unsupported)?;
        if !(1..=32).contains(&site)
            || (self.ops.len() > site + 1 && !matches!(self.ops.last(), Some(Op::Return(None))))
        {
            return Err(Unsupported);
        }
        if self
            .guard
            .is_some_and(|g| g.kind == Fault::OwnPackage && usize::from(g.first) <= site)
        {
            return Err(Unsupported);
        }
        if let Some(g) = self.guard.filter(|g| g.kind != Fault::OwnPackage) {
            if g.kind != Fault::ContextSetup
                || g.first >= g.limit
                || g.limit.checked_add(1) != Some(g.handler)
                || usize::from(g.handler) >= site
                || !matches!(self.ops.get(usize::from(g.limit)),Some(Op::Goto(to)) if *to == g.handler+1)
                || !matches!(
                    self.ops.get(usize::from(g.handler)),
                    Some(Op::DiscardException(_))
                )
            {
                return Err(Unsupported);
            }
            // Exactly an optional reload of the local receiver, the
            // sealed getter and a store. No foreign calls or side effects.
            let covered = &self.ops[usize::from(g.first)..usize::from(g.limit)];
            let covered = match covered {
                [Op::StaticContext { store: false, .. }, tail @ ..] => tail,
                rest => rest,
            };
            if !matches!(
                covered,
                [
                    Op::Invoke {
                        target: Call::ApplicationContext,
                        ..
                    },
                    Op::Result(_),
                    Op::StaticContext { store: true, .. }
                ]
            ) {
                return Err(Unsupported);
            }
        }
        let mut words = 0;
        let code = File(self.code);
        let mut pending = false;
        for (ip, op) in self.ops[..site].iter().enumerate() {
            let raw = code.u16(2 * words)?;
            if pending != matches!(op, Op::Result(_)) {
                return Err(Unsupported);
            }
            words += match *op {
                Op::StaticContext {
                    register,
                    field,
                    store,
                } => {
                    let Some(Field::ApplicationSlot(kind)) = self.fields.get(usize::from(field))
                    else {
                        return Err(Unsupported);
                    };
                    let dst = usize::from(register);
                    let value = regs.get_mut(dst).ok_or(Bad)?;
                    if store {
                        let src = value.ok_or(Unsupported)?;
                        if raw & 255 != 0x69
                            || !(src == *kind
                                || *kind == Context
                                || src == Instance && *kind == Application)
                            || stored.contains(&Some(field))
                        {
                            return Err(Unsupported);
                        }
                        *stored.iter_mut().find(|v| v.is_none()).ok_or(Unsupported)? = Some(field);
                    } else {
                        if raw & 255 != 0x62 || dst == this || !stored.contains(&Some(field)) {
                            return Err(Unsupported);
                        }
                        *value = Some(*kind);
                    }
                    2
                }
                Op::Invoke {
                    target: Call::ApplicationContext,
                    argc: 1,
                    args,
                } if matches!(raw & 255, 0x6e | 0x74) => {
                    let receiver = regs
                        .get(usize::from(args[0]))
                        .ok_or(Bad)?
                        .ok_or(Unsupported)?;
                    getter(code.u16(2 * words + 2)?, receiver)?;
                    pending = true;
                    3
                }
                Op::Result(dst) if raw & 255 == 0x0c && usize::from(dst) != this => {
                    *regs.get_mut(usize::from(dst)).ok_or(Bad)? = Some(Context);
                    pending = false;
                    1
                }
                Op::Goto(to)
                    if raw == 0x0228
                        && self
                            .guard
                            .is_some_and(|g| usize::from(g.limit) == ip && to == g.handler + 1) =>
                {
                    1
                }
                Op::DiscardException(dst)
                    if raw & 255 == 0x0d
                        && usize::from(dst) != this
                        && self.guard.is_some_and(|g| usize::from(g.handler) == ip) =>
                {
                    // Neither the exception nor an old reference may be used
                    // after the join without another checked assignment.
                    *regs.get_mut(usize::from(dst)).ok_or(Bad)? = None;
                    1
                }
                _ => return Err(Unsupported),
            }
        }
        if pending || stored[0].is_none() || !matches!(code.u16(2 * words)? & 255, 0x6f | 0x75) {
            return Err(Unsupported);
        }
        // Reload only a Context established by this same prelude.
        // Neither an Application reference nor a replacement store can
        // be used as a post-super Context capability.
        for op in &self.ops[site + 1..] {
            if let Op::StaticContext {
                field,
                register,
                store,
            } = *op
                && (store
                    || usize::from(register) >= this
                    || !stored.contains(&Some(field))
                    || self.fields.get(usize::from(field))
                        != Some(&Field::ApplicationSlot(Context)))
            {
                return Err(Unsupported);
            }
        }
        let contexts = regs
            .iter()
            .enumerate()
            .fold(0, |bits, (i, v)| bits | (u64::from(v.is_some()) << i));
        Ok(Prefix {
            ops: site,
            words,
            contexts,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bootslots_screen_rejects_foreign_declarations_and_kind_confusion() {
        let class = "Ldev/app/Owner;";
        for access in [0, 1, 0x19, 0x89, 0x1009] {
            assert!(slot(class, CONTEXT, access).is_err());
        }
        for ty in [
            "Ldev/app/Other;",
            "Ljava/lang/Object;",
            "I",
            "[Landroid/content/Context;",
        ] {
            assert!(slot(class, ty, 9).is_err());
        }
        let declared = [
            slot(class, class, 9).unwrap(),
            slot(class, CONTEXT, 0x49).unwrap(),
            slot(class, APPLICATION, 10).unwrap(),
        ];
        let field = |register, field, store| Op::StaticContext {
            register,
            field,
            store,
        };
        let call = |target, receiver| Op::Invoke {
            target,
            argc: 1,
            args: [receiver, 0, 0, 0, 0],
        };
        let ops = [
            field(1, 0, true),
            field(0, 0, false),
            call(Call::ApplicationContext, 0),
            Op::Result(0),
            field(0, 1, true),
            field(0, 1, false),
            call(Call::AppCreate, 1),
            Op::Return(None),
        ];
        let code: Vec<_> = [
            0x0169u16, 0, 0x0062, 0, 0x106e, 6, 0, 0x000c, 0x0069, 1, 0x0062, 1, 0x106f, 1, 1,
            0x000e,
        ]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();
        let check = |ops: &[Op], code: &[u8], fields: &[Field]| {
            Input {
                ops,
                code,
                fields,
                registers: 2,
                guard: None,
            }
            .prove(|id, kind| {
                if id == 6 && kind == SlotType::Instance {
                    Ok(())
                } else {
                    Err(Unsupported)
                }
            })
        };
        let proof = check(&ops, &code, &declared).unwrap();
        assert_eq!((proof.ops, proof.words, proof.contexts), (6, 12, 3));
        for (ty, expected) in [
            (APPLICATION, SlotType::Application),
            (CONTEXT, SlotType::Context),
        ] {
            let mut base = declared;
            base[0] = slot(class, ty, 9).unwrap();
            // Method references to a concrete subtype require the matching
            // static register type, even when its value aliases this.
            assert!(check(&ops, &code, &base).is_err());
            Input {
                ops: &ops,
                code: &code,
                fields: &base,
                registers: 2,
                guard: None,
            }
            .prove(|id, kind| {
                assert_eq!((id, kind), (6, expected));
                Ok(())
            })
            .unwrap();
        }
        for (at, replacement) in [
            (0, field(0, 0, true)),
            (1, field(0, 1, false)),
            (1, field(1, 0, false)),
            (2, call(Call::GetClassLoader, 0)),
            (3, Op::Result(1)),
            (4, field(0, 2, true)),
            (5, field(1, 1, false)),
            (6, call(Call::AppAttach, 1)),
            (7, field(0, 1, false)),
        ] {
            let mut bad = ops;
            bad[at] = replacement;
            assert!(check(&bad, &code, &declared).is_err());
        }
        let mut after = ops.to_vec();
        after.insert(7, field(0, 1, false));
        let mut version = code.clone();
        version.splice(30..30, [0x62, 0, 1, 0]);
        check(&after, &version, &declared).unwrap();
        for wrong in [
            field(0, 1, true),
            field(0, 0, false),
            field(0, 2, false),
            field(1, 1, false),
        ] {
            after[7] = wrong;
            assert!(check(&after, &version, &declared).is_err());
        }
        let mut bad = declared;
        bad[1] = Field::AppContext;
        assert!(check(&ops, &code, &bad).is_err());
        for (at, byte) in [(10, 7), (14, 0x0a), (24, 0x6e)] {
            let mut bad = code.clone();
            bad[at] = byte;
            assert!(check(&ops, &bad, &declared).is_err());
        }
    }
}
