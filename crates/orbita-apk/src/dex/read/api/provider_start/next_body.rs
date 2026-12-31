//! Constructor stores and a complete observer-registration loop.
//! In particular the loop test calls the getter on every iteration.
use super::*;

pub(super) struct Sites {
    pub(super) count: u16,
    instance: u16,
    field: u16,
    observe: u16,
}

impl Cursor<'_> {
    pub(super) fn field_constructors(
        &mut self,
        symbols: &mut Symbols<'_, '_>,
        scope: &Scope,
        count: usize,
    ) -> Result<Vec<Member>> {
        let super_init = self.invoke(0x70, &[self.this])?;
        import(symbols, super_init, PROVIDER, "<init>", "()V")?;
        let Some(Op::Invoke { target, .. }) = self.ops.last_mut() else {
            return Err(Bad);
        };
        *target = Call::ProviderInit;
        let mut members = Vec::<Member>::new();
        for _ in 0..count {
            let dst = self.local(0x22)?;
            let ty = self.next()?;
            let owner = symbols.ty(usize::from(ty))?;
            let kind = match owner.as_str() {
                OBJECT => FollowKind::Object,
                SET => FollowKind::Set,
                MAP => FollowKind::Map,
                _ => return Err(Error::Framework),
            };
            self.ops
                .push(Op::Startup(StartupOp::Allocate { dst, kind: ty }));
            let constructor = self.invoke(0x70, &[dst])?;
            import(symbols, constructor, &owner, "<init>", "()V")?;
            let row = symbols.methods.at(usize::from(constructor))?;
            if symbols.d.u16(row)? != usize::from(ty) {
                return Err(Bad);
            }
            let field = self.put(scope, dst, &owner)?;
            if members.iter().any(|m| {
                m.field == field
                    || (m.kind == kind) != (m.ty == ty)
                    || (m.kind == kind) != (m.constructor == constructor)
            }) {
                return Err(Bad);
            }
            members.push(Member {
                kind,
                ty,
                constructor,
                field,
            });
        }
        if self.next()? != 0x000e {
            return Err(Bad);
        }
        self.ops.push(Op::Return(None));
        Ok(members)
    }

    pub(super) fn observer_loop(&mut self) -> Result<Sites> {
        let idx = self.local(0x12)?;
        self.ops.push(Op::Const(idx, 0));
        let head = self.pc;
        let entry = u16::try_from(self.ops.len()).map_err(|_| Bad)?;
        if self.next()? != 0x0071 {
            return Err(Bad);
        }
        let count = self.next()?;
        if self.next()? != 0 {
            return Err(Bad);
        }
        self.ops.push(Op::Invoke {
            target: Call::Local(usize::from(count)),
            argc: 0,
            args: [0; 5],
        });
        let limit = self.local(0x0a)?;
        if limit == idx {
            return Err(Bad);
        }
        self.ops.push(Op::Result(limit));
        let test = self.pc;
        if self.take(0x35)? != idx | (limit << 4) {
            return Err(Bad);
        }
        let exit = (
            self.ops.len(),
            test.checked_add_signed(self.next()? as i16 as isize)
                .ok_or(Bad)?,
        );
        self.ops.push(Op::If {
            condition: 3,
            left: idx,
            right: Some(limit),
            target: 0,
        });
        let instance = self.invoke(0x71, &[idx])?;
        let receiver = self.result()?;
        let dst = self.local(0x60)?;
        if receiver == idx || dst == idx || dst == receiver {
            return Err(Bad);
        }
        let field = self.next()?;
        self.ops.push(Op::Startup(StartupOp::ReadStatic {
            dst,
            field,
            opcode: 0x60,
        }));
        let observe = self.invoke(0x6e, &[receiver, self.this, dst])?;
        if self.take(0xd8)? != idx || self.next()?.to_le_bytes() != [idx, 1] {
            return Err(Bad);
        }
        self.ops.push(Op::Literal {
            operation: 0,
            dst: idx,
            left: idx,
            right: 1,
        });
        let at = self.pc;
        let offset = self.take(0x28)? as i8;
        if at.checked_add_signed(isize::from(offset)) != Some(head) {
            return Err(Bad);
        }
        self.ops.push(Op::Goto(entry));
        self.target(exit)?;
        let result = self.take(0x12)?;
        let src = result & 15;
        if result >> 4 != 1 || src >= self.this || self.take(0xf)? != src {
            return Err(Bad);
        }
        self.ops.push(Op::Const(src, 1));
        self.ops.push(Op::Return(Some(src)));
        Ok(Sites {
            count,
            instance,
            field,
            observe,
        })
    }
}

impl Sites {
    pub(super) fn check_observer(
        &self,
        symbols: &mut Symbols<'_, '_>,
        provider: &DexClass,
        locate: impl Fn(&str) -> Option<usize>,
    ) -> Result<()> {
        let d = symbols.d;
        let row = symbols.methods.at(usize::from(self.instance))?;
        let ty = d.u16(row)?;
        let owner = symbols.ty(ty)?;
        let ordinal = locate(&owner).ok_or(Bad)?;
        if ordinal >= d.word(96)? {
            return Err(Bad);
        }
        let def = d.word(100)? + 32 * ordinal;
        if d.word(def)? != ty {
            return Err(Bad);
        }
        let target = local_class(symbols, provider.file, def, &owner, OBJECT)?;
        for (id, direct, sig) in [
            (self.instance, true, alloc::format!("(I){owner}")),
            (
                self.observe,
                false,
                alloc::format!("({}I)V", provider.interfaces[0]),
            ),
        ] {
            let m = target.methods.iter().find(|m| m.id == id).ok_or(Bad)?;
            if m.signature != sig
                || m.direct != direct
                || m.access & !0x10 != (if direct { 9 } else { 1 })
                || m.code_units == 0
            {
                return Err(Error::Framework);
            }
        }
        // Resolve sget to a declared public static int in the same class.
        // No value is read before the class initializer runs.
        let field = Table::read(d, 80, 8)?.at(usize::from(self.field))?;
        if d.u16(field)? != ty || symbols.ty(d.u16(field + 2)?)? != "I" {
            return Err(Bad);
        }
        let mut p = d.word(def + 24)?;
        if p == 0 || d.leb(&mut p)? != target.static_fields {
            return Err(Bad);
        }
        for _ in 0..3 {
            d.leb(&mut p)?;
        }
        let mut key = 0;
        for i in 0..target.static_fields {
            key = next_id(d, &mut p, key, i)?;
            let flags = d.leb(&mut p)?;
            if key == usize::from(self.field) {
                return matches!(flags, 9 | 0x19).then_some(()).ok_or(Bad);
            }
        }
        Err(Bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const LOOP: [u16; 21] = [
        0x0012, 0x0071, 7, 0, 0x010a, 0x1035, 14, 0x1071, 8, 0, 0x010c, 0x0260, 9, 0x306e, 10,
        0x0231, 0x00d8, 0x0100, 0xef28, 0x1012, 0x000f,
    ];

    fn check(words: &[u16]) -> Result<Method> {
        let encoded = words
            .iter()
            .copied()
            .map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        let mut c = Cursor {
            words: &encoded,
            pc: 0,
            ops: Vec::new(),
            registers: 4,
            outs: 3,
            this: 3,
        };
        c.observer_loop()?;
        c.finish(1)
    }
    #[test]
    fn provider_initialization_validates_callback_back_edge_and_limits() {
        let method = check(&LOOP).unwrap();
        let mut edges = early::Edges::default();
        edges.trace(80, &method.ops, None).unwrap();
        assert!(edges.allows(80, 0, 1, 2, 1));
        assert!(!edges.allows(80, 0, 1, 2, 2));
        assert!(edges.allows(80, 8, 1, 3, 1));
        assert!(!edges.allows(80, 8, 1, 2, 1));
        assert!(edges.allows(80, 3, 11, 3, 1));
        assert!(!edges.allows(80, 3, 6, 3, 1));
    }
    #[test]
    fn provider_initialization_rejects_corrupt_observer_arguments_or_truncated_tail() {
        for (index, replacement) in [
            (0, 0x1012),
            (1, 0x0070),
            (1, 0x0171),
            (3, 1),
            (4, 0xa),
            (5, 0x0135),
            (6, 12),
            (7, 0x106e),
            (9, 1),
            (10, 0x000c),
            (11, 0x0160),
            (13, 0x3071),
            (15, 0x0211),
            (17, 0x0200),
            (18, 0xf128),
            (19, 0x3012),
            (20, 0x000e),
        ] {
            let mut bad = LOOP;
            bad[index] = replacement;
            assert!(check(&bad).is_err(), "{index}");
        }
        for n in 0..LOOP.len() {
            assert!(check(&LOOP[..n]).is_err());
        }
        assert!(check(&[LOOP.as_slice(), &[0]].concat()).is_err());
    }
}
