//! Prove the enum allocation sequence, field names, ordinal order and final
//! array contents. All values are created by the signed initializer at run time.
use super::*;

fn ordinal(c: &mut Cursor<'_>, value: usize, live: &[u8]) -> Result<u8> {
    let pair = c.take(0x12)?;
    let dst = pair & 15;
    if dst >= c.this || live.contains(&dst) || value > 7 || pair >> 4 != value as u8 {
        return Err(Bad);
    }
    c.ops.push(Op::Const(dst, value as i32));
    Ok(dst)
}

impl Graph<'_> {
    pub(super) fn constant(
        &mut self,
        s: &mut Symbols<'_, '_>,
        caller: &str,
        field: u16,
    ) -> Result<u16> {
        let row = Table::read(s.d, 80, 8)?.at(field as usize)?;
        let name = s.ty(s.d.u16(row)?)?;
        let class = self.class(s, &name, caller)?;
        let member = class.field(field)?;
        if class.class.access & 0x4000 == 0 || member.access != 0x4019 || member.ty != class.ty {
            return Err(Bad);
        }
        let id = class.initializer()?.id;
        self.schedule(&class, id)?;
        let readers = &mut self.draft.link.readers;
        if !readers.contains(&(field, id)) {
            readers.push((field, id));
        }
        Ok(class.ty)
    }

    pub(super) fn enumeration(
        &mut self,
        s: &mut Symbols<'_, '_>,
        owner: &Rc<Class>,
        m: &DexMethod,
    ) -> Result<Method> {
        let class = &owner.class;
        let count = class.static_fields.checked_sub(1).ok_or(Bad)?;
        if !(1..=7).contains(&count)
            || class.instance_fields != 0
            || !owner.constants.is_empty()
            || !class.interfaces.is_empty()
            || class.parent.as_deref() != Some(ENUM)
        {
            return Err(Error::Framework);
        }
        let mut c = Cursor::straight(s.d, class, m, 0, 3, 96)?;
        let mut live = Vec::new();
        let mut entries = Vec::new();
        for i in 0..count {
            let dst = c.local(0x22)?;
            if live.contains(&dst) || c.next()? != owner.ty {
                return Err(Bad);
            }
            c.ops.push(Op::Startup(StartupOp::Allocate {
                dst,
                kind: owner.ty,
            }));
            live.push(dst);
            let text = c.local(0x1a)?;
            let label = c.next()?;
            let name = s.symbol(usize::from(label))?;
            if live.contains(&text) || name.len() > 128 || !valid_identifier(&name) {
                return Err(Bad);
            }
            c.ops.push(Op::Label(text, label));
            let index = ordinal(&mut c, i, &live)?;
            if text == index {
                return Err(Bad);
            }
            live.push(index);
            let id = c.invoke(0x70, &[dst, text, index])?;
            let init = owner.constructor(id, &class.descriptor)?;
            if init.access != 0x10002
                || init.signature != "(Ljava/lang/String;I)V"
                || init.code_units != 4
                || c.take(0x69)? != dst
            {
                return Err(Bad);
            }
            self.schedule(owner, id)?;
            let field = c.next()?;
            let item = owner.field(field)?;
            if item.access != 0x4019
                || item.ty != owner.ty
                || item.name != name
                || entries.iter().any(|&(_, _, stored)| stored == field)
            {
                return Err(Bad);
            }
            self.draft.link.labels.push((label, name));
            c.ops.push(Op::Startup(StartupOp::Store {
                src: dst,
                field,
                opcode: 0x69,
            }));
            entries.push((dst, index, field));
        }
        let length = ordinal(&mut c, count, &live)?;
        let pair = c.take(0x23)?;
        let array = pair & 15;
        let ty = c.next()?;
        if pair >> 4 != length
            || array >= c.this
            || live.contains(&array)
            || s.ty(usize::from(ty))? != alloc::format!("[{}", class.descriptor)
        {
            return Err(Bad);
        }
        c.ops.push(Op::NewArray(array, length));
        for (src, index, _) in entries {
            if c.take(0x4d)? != src || c.next()? != u16::from_le_bytes([array, index]) {
                return Err(Bad);
            }
            c.ops.push(Op::PutObject(src, array, index));
        }
        if c.take(0x69)? != array {
            return Err(Bad);
        }
        let field = c.next()?;
        let values = owner.field(field)?;
        if values.access != 0x101a || values.ty != ty || c.next()? != 0xe {
            return Err(Bad);
        }
        c.ops.push(Op::Startup(StartupOp::Store {
            src: array,
            field,
            opcode: 0x69,
        }));
        c.ops.push(Op::Return(None));
        c.finish(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_enum_rejects_clobbered_or_signed_ordinals() {
        for (value, register, valid) in [
            (0, 1, true),
            (1, 1, true),
            (8, 1, false),
            (1, 0, false),
            (1, 2, false),
        ] {
            let words = [[0x12, value << 4 | register]];
            let mut c = Cursor {
                words: &words,
                pc: 0,
                ops: Vec::new(),
                registers: 2,
                outs: 3,
                this: 2,
            };
            assert_eq!(ordinal(&mut c, value as usize, &[0]).is_ok(), valid);
        }
    }
}
