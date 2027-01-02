//! Checked operands, branch targets and DEX exception ranges.
use super::*;

impl Cursor<'_, '_> {
    pub(super) fn mark(&self) -> Point {
        Point {
            pc: self.pc,
            op: self.ops.len(),
        }
    }
    pub(super) fn word(&mut self) -> Result<u16> {
        let word = File(self.code).u16(self.pc * 2)?;
        self.pc += 1;
        Ok(word as u16)
    }
    pub(super) fn take(&mut self, opcode: u8) -> Result<u8> {
        let raw = self.word()?;
        if raw as u8 != opcode {
            return Err(Bad);
        }
        Ok((raw >> 8) as u8)
    }
    pub(super) fn write(&mut self, reg: u8) -> Result<Operand> {
        if reg >= self.this.reg {
            return Err(Bad);
        }
        let generation = u16::try_from(self.ops.len()).map_err(|_| Bad)?;
        self.regs[usize::from(reg)] = Some(generation);
        Ok(Operand { reg, generation })
    }
    pub(super) fn check(&self, reg: u8, value: Operand) -> Result<()> {
        if reg != value.reg || self.regs.get(usize::from(reg)) != Some(&Some(value.generation)) {
            return Err(Bad);
        }
        Ok(())
    }
    pub(super) fn result(&mut self, opcode: u8) -> Result<Operand> {
        let reg = self.take(opcode)?;
        if !matches!(opcode, 0x0a | 0x0c) {
            return Err(Bad);
        }
        self.ops.push(Op::Result(reg));
        self.write(reg)
    }
    pub(super) fn zero(&mut self) -> Result<Operand> {
        let reg = self.take(0x12)?;
        if reg >> 4 != 0 {
            return Err(Bad);
        }
        self.ops.push(Op::Const(reg, 0));
        self.write(reg)
    }
    pub(super) fn text(&mut self) -> Result<Operand> {
        let reg = self.take(0x1a)?;
        let key = self.word()?;
        let text = self.symbols.symbol(usize::from(key))?;
        if text.len() > 512 {
            return Err(Error::Limit);
        }
        self.names.literals.insert(key, text);
        self.ops.push(Op::Label(reg, key));
        self.write(reg)
    }
    pub(super) fn allocate(&mut self) -> Result<(Operand, u16)> {
        let dst = self.take(0x22)?;
        let kind = self.word()?;
        self.ops
            .push(Op::Startup(StartupOp::Allocate { dst, kind }));
        Ok((self.write(dst)?, kind))
    }
    pub(super) fn catch(&mut self) -> Result<Operand> {
        let dst = self.take(0x0d)?;
        self.ops.push(Op::Startup(StartupOp::Catch(dst)));
        self.write(dst)
    }
    pub(super) fn jump(&mut self) -> Result<Jump> {
        let Point { pc, op } = self.mark();
        let delta = self.take(0x28)? as i8;
        if delta <= 0 {
            return Err(Bad);
        }
        self.ops.push(Op::Goto(0));
        Ok(Jump {
            op,
            address: pc + delta as usize,
        })
    }
    pub(super) fn branch(&mut self, opcode: u8, value: Operand) -> Result<Jump> {
        let Point { pc, op } = self.mark();
        let left = self.take(opcode)?;
        self.check(left, value)?;
        let delta = self.word()? as i16;
        if !matches!(opcode, 0x38 | 0x39) || delta <= 0 {
            return Err(Bad);
        }
        self.ops.push(Op::If {
            condition: opcode - 0x38,
            left,
            right: None,
            target: 0,
        });
        Ok(Jump {
            op,
            address: pc + delta as usize,
        })
    }
    pub(super) fn target(&mut self, jump: Jump) -> Result<()> {
        if self.pc != jump.address {
            return Err(Bad);
        }
        let dst = u16::try_from(self.ops.len()).map_err(|_| Bad)?;
        match self.ops.get_mut(jump.op).ok_or(Bad)? {
            Op::Goto(target) | Op::If { target, .. } if *target == 0 => *target = dst,
            _ => return Err(Bad),
        }
        Ok(())
    }

    // The encoded handler list may use a different order from the try items.
    // Each offset has to refer to a distinct handler boundary within it.
    pub(super) fn regions(
        &self,
        mut at: usize,
        ranges: [(Point, Point, Point); 4],
    ) -> Result<(usize, [Region; 4])> {
        let d = &self.unit.d;
        if at & 3 != 0 {
            if d.u16(at)? != 0 {
                return Err(Bad);
            }
            at += 2;
        }
        let start = at + 32;
        let mut p = start;
        if d.leb(&mut p)? != 4 {
            return Err(Bad);
        }
        let mut handlers = BTreeMap::new();
        for _ in 0..4 {
            let offset = p - start;
            // Only +1 (one typed catch) and 0 (a catch-all) are
            // admissible signed LEB128 sizes and both fit one byte.
            let size = d.at(p, 1)?[0];
            p += 1;
            let kind = match size {
                0 => None,
                1 => Some(self.unit.class(d.leb(&mut p)?)?),
                _ => return Err(Bad),
            };
            let address = d.leb(&mut p)?;
            handlers.insert(offset, (kind, address));
        }
        let kinds = [None, Some(EXCEPTION), Some(LINK_ERROR), Some(EXCEPTION)];
        let mut result = Vec::new();
        for (n, (first, limit, handler)) in ranges.into_iter().enumerate() {
            let row = at + 8 * n;
            let (kind, address) = handlers.remove(&d.u16(row + 6)?).ok_or(Bad)?;
            if d.word(row)? != first.pc
                || first.pc >= limit.pc
                || d.u16(row + 4)? != limit.pc - first.pc
                || kind != kinds[n]
                || address != handler.pc
                || kind.is_some_and(|t| self.index.find(t).is_some())
                || !matches!(
                    self.ops.get(handler.op),
                    Some(Op::Startup(StartupOp::Catch(_)))
                )
            {
                return Err(Bad);
            }
            result.push(Region {
                first: first.op,
                limit: limit.op,
                handler: handler.op,
                kind: kinds[n],
            });
        }
        Ok((p, result.try_into().map_err(|_| Bad)?))
    }
}
