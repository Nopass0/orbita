//! Exact operand and control-flow checks for fixed-size arrays of the
//! declaring class and a full loop over indexed application objects.
use super::*;

pub(super) struct Sites {
    pub(super) bound: u8,
    pub(super) instance: u16,
    pub(super) config: u16,
    pub(super) active: u16,
}

impl Sites {
    pub(super) fn instance_owner(&self, symbols: &mut Symbols<'_, '_>) -> Result<String> {
        let row = symbols.methods.at(usize::from(self.instance))?;
        let name = symbols.ty(symbols.d.u16(row)?)?;
        valid_class(&name).then_some(name).ok_or(Bad)
    }

    pub(super) fn resolve(
        &self,
        symbols: &mut Symbols<'_, '_>,
        src: &DexClass,
        dst: &DexClass,
    ) -> Result<(String, u16)> {
        let mut result = None;
        for (id, target, signature, direct) in [
            (
                self.instance,
                dst,
                alloc::format!("(I){}", dst.descriptor),
                true,
            ),
            (
                self.config,
                dst,
                alloc::format!("(){}", src.descriptor),
                false,
            ),
            (self.active, src, String::from("()Z"), false),
        ] {
            let row = symbols.methods.at(usize::from(id))?;
            let (name, proto) = symbols.signature(row)?;
            if symbols.ty(symbols.d.u16(row)?)? != target.descriptor
                || proto.descriptor != signature
            {
                return Err(Bad);
            }
            let method = target.method(&name, &signature).ok_or(Bad)?;
            if method.direct != direct
                || method.access & !0x10 != if direct { 9 } else { 1 }
                || method.code_units == 0
                || (id == self.active && method.id != id)
            {
                return Err(Error::Framework);
            }
            if direct {
                result = Some((name, method.id));
            }
        }
        result.ok_or(Bad)
    }
}

impl Cursor<'_> {
    fn small(&mut self) -> Result<(u8, u8)> {
        let pair = self.take(0x12)?;
        let (dst, value) = (pair & 15, pair >> 4);
        if dst >= self.this || value > 7 {
            return Err(Bad);
        }
        self.ops.push(Op::Const(dst, i32::from(value)));
        Ok((dst, value))
    }

    pub(super) fn array_init(&mut self) -> Result<(u8, u16, u16)> {
        let (src, length) = self.small()?;
        let pair = self.take(0x23)?;
        let dst = pair & 15;
        if length == 0 || pair >> 4 != src || dst >= self.this {
            return Err(Bad);
        }
        let ty = self.next()?;
        self.ops.push(Op::NewArray(dst, src));
        if self.take(0x69)? != dst {
            return Err(Bad);
        }
        let field = self.next()?;
        self.ops.push(Op::Startup(StartupOp::Store {
            src: dst,
            field,
            opcode: 0x69,
        }));
        if self.next()? != 0x000e {
            return Err(Bad);
        }
        self.ops.push(Op::Return(None));
        Ok((length, ty, field))
    }

    fn increment(&mut self, reg: u8) -> Result<()> {
        if self.take(0xd8)? != reg || self.next()?.to_le_bytes() != [reg, 1] {
            return Err(Bad);
        }
        self.ops.push(Op::Literal {
            operation: 0,
            dst: reg,
            left: reg,
            right: 1,
        });
        Ok(())
    }

    pub(super) fn count_loop(&mut self) -> Result<Sites> {
        let (total, 0) = self.small()? else {
            return Err(Bad);
        };
        let (index, 0) = self.small()? else {
            return Err(Bad);
        };
        let at = self.pc;
        let entry = u16::try_from(self.ops.len()).map_err(|_| Bad)?;
        let (slot, bound) = self.small()?;
        if bound == 0 || total == index || [total, index].contains(&slot) {
            return Err(Bad);
        }
        let test = self.pc;
        if self.take(0x35)? != index | (slot << 4) {
            return Err(Bad);
        }
        let exit = (
            self.ops.len(),
            test.checked_add_signed(self.next()? as i16 as isize)
                .ok_or(Bad)?,
        );
        self.ops.push(Op::If {
            condition: 3,
            left: index,
            right: Some(slot),
            target: 0,
        });
        let instance = self.invoke(0x71, &[index])?;
        if self.result()? != slot {
            return Err(Bad);
        }
        let config = self.invoke(0x6e, &[slot])?;
        if self.result()? != slot {
            return Err(Bad);
        }
        let active = self.invoke(0x6e, &[slot])?;
        if self.local(0x0a)? != slot {
            return Err(Bad);
        }
        self.ops.push(Op::Result(slot));
        let skip = self.branch(0x38, slot)?;
        self.increment(total)?;
        self.target(skip)?;
        self.increment(index)?;
        let back = self.pc;
        let offset = self.take(0x28)? as i8;
        if back.checked_add_signed(isize::from(offset)) != Some(at) {
            return Err(Bad);
        }
        self.ops.push(Op::Goto(entry));
        self.target(exit)?;
        if self.take(0x0f)? != total {
            return Err(Bad);
        }
        self.ops.push(Op::Return(Some(total)));
        Ok(Sites {
            bound,
            instance,
            config,
            active,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const LOOP: [u16; 25] = [
        0x0012, 0x0112, 0x4212, 0x2135, 21, 0x1071, 42, 1, 0x020c, 0x106e, 43, 2, 0x020c, 0x106e,
        44, 2, 0x020a, 0x0238, 4, 0x00d8, 0x0100, 0x01d8, 0x0101, 0xeb28, 0x000f,
    ];
    fn decode(words: &[u16], init: bool) -> Result<Method> {
        let data = words
            .iter()
            .copied()
            .map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        let registers = if init { 1 } else { 3 };
        let mut c = Cursor {
            words: &data,
            pc: 0,
            ops: Vec::new(),
            registers,
            this: registers as u8,
            outs: usize::from(!init),
        };
        if init {
            c.array_init()?;
        } else {
            c.count_loop()?;
        }
        c.finish(0)
    }
    #[test]
    fn provider_initialization_count_loop_keeps_costs_slots_and_all_three_calls() {
        let method = decode(&LOOP, false).unwrap();
        let mut edges = early::Edges::default();
        edges.trace(13, &method.ops, None).unwrap();
        assert!(edges.allows(13, 0, 4, 5, 7));
        assert!(!edges.allows(13, 0, 4, 4, 7));
        assert!(edges.allows(13, 10, 4, 6, 6));
        assert!(!edges.allows(13, 10, 4, 6, 7));
        assert!(edges.allows(13, 10, 4, 7, 7));
        for (i, bad) in [
            (0, 0x1012),
            (1, 0x0012),
            (2, 0x0212),
            (2, 0xf212),
            (3, 0x1235),
            (4, 20),
            (5, 0x106e),
            (7, 2),
            (8, 0x000c),
            (9, 0x1071),
            (11, 1),
            (13, 0x1071),
            (15, 1),
            (16, 0x020c),
            (17, 0x0239),
            (18, 5),
            (20, 0x0200),
            (22, 0x0100),
            (23, 0xec28),
            (24, 0x010f),
        ] {
            let mut edited = LOOP;
            edited[i] = bad;
            assert!(decode(&edited, false).is_err(), "{i}");
        }
    }

    #[test]
    fn provider_initialization_typed_arrays_reject_missing_stores_and_invalid_lengths() {
        let init = [0x4012, 0x0023, 35, 0x0069, 12, 0x000e];
        assert!(decode(&init, true).is_ok());
        for (i, bad) in [
            (0, 0x12),
            (0, 0xf012),
            (1, 0x1023),
            (1, 0x0123),
            (3, 0x0067),
            (3, 0x0169),
            (5, 0x000f),
        ] {
            let mut edited = init;
            edited[i] = bad;
            assert!(decode(&edited, true).is_err(), "{i}");
        }
        assert!(decode(&init[..5], true).is_err());
    }
}
