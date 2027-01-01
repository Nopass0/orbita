//! Resolve a State-to-Event switch against the same signed primary
//! enum and the second table of the verified switch class.
use super::*;
impl Binding {
    pub(crate) fn rising(
        &self,
        primary: &DexIndex<'_>,
        event: &str,
        name: &str,
        signature: &str,
    ) -> Result<(Method, Rise)> {
        if primary.parts.len() != 1
            || !valid_identifier(name)
            || signature != alloc::format!("({}){event}", self.state_name)
        {
            return Err(Bad);
        }
        let class = primary.class(event)?.ok_or(Bad)?;
        let m = class.method(name, signature).ok_or(Bad)?;
        if class.file != 1
            || class.access != 0x4011
            || class.parent.as_deref() != Some(ENUM)
            || !m.direct
            || !matches!(m.access, 9 | 0x19)
        {
            return Err(Bad);
        }
        let d = File(&primary.parts[0]);
        let mut work = 16 * 1024;
        let mut s = Symbols::checked(&d, &mut work)?;
        let mut c = Cursor::straight(s.d, &class, m, 1, 1, 64)?;
        let map = c.local(0x62)?;
        let selector = c.next()?;
        if alias(&mut s, selector, &self.owner.owner, "[I")? != self.state_map_name {
            return Err(Bad);
        }
        c.ops.push(Op::Startup(StartupOp::ReadStatic {
            dst: map,
            field: selector,
            opcode: 0x62,
        }));
        let ordinal = c.public_call(&mut s, 0x6e, &[c.this], &self.state_name, "ordinal", "()I")?;
        let index = c.int_result()?;
        iteration::spare(index, &[map])?;
        let key = c.local(0x44)?;
        if c.next()? != u16::from_le_bytes([map, index]) {
            return Err(Bad);
        }
        c.ops.push(Op::GetInt(key, map, index));
        let (switch, end, first, count) = cases::begin(&mut c, key)?;
        if count != self.tables[1].reads.len() {
            return Err(Bad);
        }
        let mut labels = Vec::new();
        let mut fields = Vec::new();
        while c.pc < end {
            let index = u16::try_from(c.ops.len()).map_err(|_| Bad)?;
            labels.push((c.pc, index));
            let dst = if fields.is_empty() {
                let dst = c.local_number(0)?;
                fields.push(None);
                dst
            } else {
                let dst = c.local(0x62)?;
                let id = c.next()?;
                let name = alias(&mut s, id, event, event)?;
                if !self.tables[0]
                    .reads
                    .iter()
                    .any(|a| a.field == id && a.name == name)
                    || fields.contains(&Some(id))
                {
                    return Err(Bad);
                }
                fields.push(Some(id));
                c.ops.push(Op::Startup(StartupOp::ReadStatic {
                    dst,
                    field: id,
                    opcode: 0x62,
                }));
                dst
            };
            if c.take(0x11)? != dst {
                return Err(Bad);
            }
            c.ops.push(Op::Return(Some(dst)));
        }
        if fields.len() < 2 || c.pc != end {
            return Err(Bad);
        }
        cases::payload(&mut c, switch, first, &labels)?;
        let mut cases = Vec::new();
        for op in &c.ops[first..first + count] {
            let Op::Case { target, .. } = op else {
                return Err(Bad);
            };
            let at = labels.iter().position(|&(_, i)| i == *target).ok_or(Bad)?;
            cases.push(fields[at]);
        }
        Ok((
            c.finish(1)?,
            Rise {
                method: m.id,
                selector,
                ordinal,
                cases,
            },
        ))
    }
}
