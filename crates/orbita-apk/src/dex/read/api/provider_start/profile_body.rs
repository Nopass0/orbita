//! A private lock, integer/boolean/long constructor fields and the
//! monitor-protected reference predicate are verified as complete bodies.
use super::*;
use crate::dex::Long;

#[derive(Clone, Copy)]
enum Register {
    Int(i32),
    Low,
    High,
}

impl Cursor<'_> {
    fn write_field(
        &mut self,
        fields: &BTreeMap<u16, Decl>,
        base: bool,
        opcode: u8,
        src: u8,
        kind: &str,
    ) -> Result<u16> {
        if self.take(opcode)? != src | (self.this << 4) {
            return Err(Bad);
        }
        let id = self.next()?;
        if !fields
            .get(&id)
            .is_some_and(|m| m.base == base && m.kind == kind)
        {
            return Err(Bad);
        }
        self.ops.push(Op::ProviderField {
            register: src,
            field: id,
            store: true,
        });
        Ok(id)
    }
    pub(super) fn base_items(
        &mut self,
        symbols: &mut Symbols<'_, '_>,
        fields: &BTreeMap<u16, Decl>,
        dependency: &str,
        instance: u16,
    ) -> Result<(u16, u16, u16)> {
        let arg = self.this + 1;
        let object_init = self.invoke(0x70, &[self.this])?;
        import(symbols, object_init, OBJECT, "<init>", "()V")?;
        if self.invoke(0x71, &[arg])? != instance {
            return Err(Bad);
        }
        let item = self.result()?;
        let reference = self.write_field(fields, true, 0x5b, item, dependency)?;
        let number = self.write_field(fields, true, 0x59, arg, "I")?;
        if self.next()? != 0x000e {
            return Err(Bad);
        }
        self.ops.push(Op::Return(None));
        Ok((object_init, reference, number))
    }
    pub(super) fn private_lock(
        &mut self,
        symbols: &mut Symbols<'_, '_>,
        fields: &BTreeMap<u16, Decl>,
        parent: u16,
        object_init: u16,
    ) -> Result<(u16, u16)> {
        if self.invoke(0x70, &[self.this, self.this + 1])? != parent {
            return Err(Bad);
        }
        let reg = self.local(0x22)?;
        let ty = self.next()?;
        if symbols.ty(usize::from(ty))? != OBJECT
            || symbols
                .d
                .u16(symbols.methods.at(usize::from(object_init))?)?
                != usize::from(ty)
        {
            return Err(Bad);
        }
        self.ops
            .push(Op::Startup(StartupOp::Allocate { dst: reg, kind: ty }));
        if self.invoke(0x70, &[reg])? != object_init {
            return Err(Bad);
        }
        let lock = self.write_field(fields, false, 0x5b, reg, OBJECT)?;
        Ok((ty, lock))
    }
    pub(super) fn field_values(&mut self, fields: &BTreeMap<u16, Decl>) -> Result<()> {
        let mut regs = [None; 16];
        let mut writes = BTreeSet::new();
        loop {
            let word = *self.words.get(self.pc).ok_or(Bad)?;
            let [opcode, reg] = word;
            match opcode {
                0x12 | 0x14 => {
                    self.next()?;
                    let (dst, value) = if opcode == 0x12 {
                        (reg & 15, i32::from((reg as i8) >> 4))
                    } else {
                        (
                            reg,
                            (i32::from(self.next()?)) | (i32::from(self.next()?) << 16),
                        )
                    };
                    if dst >= self.this
                        || matches!(regs[usize::from(dst)], Some(Register::Low | Register::High))
                    {
                        return Err(Bad);
                    }
                    regs[usize::from(dst)] = Some(Register::Int(value));
                    self.ops.push(Op::Const(dst, value));
                }
                0x16 => {
                    let dst = self.local(0x16)?;
                    if dst + 1 >= self.this {
                        return Err(Bad);
                    }
                    let at = usize::from(dst);
                    if regs[at..at + 2].iter().any(Option::is_some) {
                        return Err(Bad);
                    }
                    regs[at] = Some(Register::Low);
                    regs[at + 1] = Some(Register::High);
                    let value = i64::from(self.next()? as i16);
                    self.ops.push(Op::Long(Long::Const(dst, value)));
                }
                0x59 | 0x5a | 0x5c => {
                    let src = reg & 15;
                    let at = usize::from(src);
                    let kind = match (opcode, regs[at]) {
                        (0x59, Some(Register::Int(_))) => "I",
                        (0x5c, Some(Register::Int(0 | 1))) => "Z",
                        (0x5a, Some(Register::Low))
                            if matches!(regs.get(at + 1), Some(Some(Register::High))) =>
                        {
                            "J"
                        }
                        _ => return Err(Bad),
                    };
                    let field = self.write_field(fields, false, opcode, src, kind)?;
                    if !writes.insert(field) {
                        return Err(Bad);
                    }
                }
                0x0e if self.next()? == 0x000e => {
                    self.ops.push(Op::Return(None));
                    return Ok(());
                }
                _ => return Err(Error::Framework),
            }
        }
    }

    pub(super) fn active_read(
        &mut self,
        fields: &BTreeMap<u16, Decl>,
        lock_field: u16,
    ) -> Result<(u16, usize, usize, usize)> {
        let (lock, id) = self.member(0x54, self.this)?;
        if id != lock_field {
            return Err(Bad);
        }
        self.monitor(lock, true)?;
        let start = self.pc;
        let (value, tested) = self.member(0x54, self.this)?;
        if lock == value
            || tested == lock_field
            || !fields
                .get(&tested)
                .is_some_and(|m| !m.base && valid_class(&m.kind))
        {
            return Err(Bad);
        }
        let null = self.branch(0x38, value)?;
        if self.take(0x12)? != value | 16 {
            return Err(Bad);
        }
        self.ops.push(Op::Const(value, 1));
        let pc = self.pc;
        let offset = self.take(0x28)? as i8;
        let release = (
            self.ops.len(),
            pc.checked_add_signed(isize::from(offset)).ok_or(Bad)?,
        );
        self.ops.push(Op::Goto(0));
        self.target(null)?;
        if self.take(0x12)? != value {
            return Err(Bad);
        }
        self.ops.push(Op::Const(value, 0));
        self.target(release)?;
        self.monitor(lock, false)?;
        if self.take(0x0f)? != value {
            return Err(Bad);
        }
        self.ops.push(Op::Return(Some(value)));
        let handler = self.pc;
        let error = self.local(0x0d)?;
        if error == lock {
            return Err(Bad);
        }
        self.ops.push(Op::Startup(StartupOp::Catch(error)));
        self.monitor(lock, false)?;
        let limit = self.pc;
        self.throw(error)?;
        Ok((tested, start, limit, handler))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn declarations() -> BTreeMap<u16, Decl> {
        [
            (1, "I"),
            (2, "Z"),
            (3, "J"),
            (4, OBJECT),
            (5, "Lsample/User;"),
        ]
        .into_iter()
        .map(|(i, k)| {
            (
                i,
                Decl {
                    base: false,
                    kind: k.into(),
                },
            )
        })
        .collect()
    }
    fn verify(words: &[u16], predicate: bool) -> Result<Method> {
        let bytes = words
            .iter()
            .copied()
            .map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        let mut c = Cursor {
            words: &bytes,
            pc: 0,
            ops: Vec::new(),
            registers: 5,
            this: 4,
            outs: 0,
        };
        let fields = declarations();
        if predicate {
            if c.active_read(&fields, 4)? != (5, 3, 14, 12) {
                return Err(Bad);
            }
        } else {
            c.field_values(&fields)?;
        }
        c.finish(1)
    }
    #[test]
    fn provider_initialization_validates_wide_fields_and_signed_constructor_literals() {
        let words = [
            0x0014, 0x2324, 0xffff, 0x4059, 1, 0x1112, 0x415c, 2, 0x0216, 0xffff, 0x425a, 3, 0xe,
        ];
        let method = verify(&words, false).unwrap();
        assert!(matches!(method.ops[0], Op::Const(0, -56540)));
        assert!(matches!(method.ops[4], Op::Long(Long::Const(2, -1))));
        for (i, bad) in [
            (0, 0x0414),
            (3, 0x3059),
            (4, 2),
            (5, 0x2112),
            (6, 0x405c),
            (7, 3),
            (8, 0x0316),
            (8, 0x0116),
            (10, 0x435a),
            (11, 1),
            (12, 0x10e),
        ] {
            let mut edit = words;
            edit[i] = bad;
            assert!(verify(&edit, false).is_err(), "{i}");
        }
        assert!(verify(&[0x0012, 0x4059, 1, 0x4059, 1, 0xe], false).is_err());
    }
    #[test]
    fn provider_initialization_reference_predicate_requires_the_same_lock_and_catch() {
        let words = [
            0x4054, 4, 0x1d, 0x4154, 5, 0x0138, 4, 0x1112, 0x0228, 0x0112, 0x001e, 0x010f, 0x010d,
            0x1e, 0x127,
        ];
        let method = verify(&words, true).unwrap();
        let mut edges = early::Edges::default();
        edges.trace(21, &method.ops, Some(9)).unwrap();
        assert!(edges.allows(21, 3, 7, 3, 2));
        assert!(edges.allows(21, 3, 7, 4, 2));
        assert!(!edges.allows(21, 3, 8, 3, 2));
        for (i, bad) in [
            (1, 5),
            (2, 0x11d),
            (3, 0x4054),
            (4, 4),
            (4, 3),
            (5, 0x139),
            (6, 5),
            (7, 0x2112),
            (8, 0x328),
            (9, 0x1112),
            (10, 0x11e),
            (11, 0xf),
            (12, 0xd),
            (13, 0x11e),
            (14, 0x27),
        ] {
            let mut edit = words;
            edit[i] = bad;
            assert!(verify(&edit, true).is_err(), "{i}");
        }
    }
}
