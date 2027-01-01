//! Resolve the exact cached Method field and both typed linkage-error
//! handlers. A missing method may resume only at its declared catch site.
use super::*;

pub(crate) struct Guard {
    pub field: u16,
    pub service: u16,
    pub fallback: u16,
    pub name: String,
    pub handler: usize,
    pub invoke: usize,
}

fn reflective_field(
    symbols: &mut Symbols<'_, '_>,
    def: usize,
    class: &DexClass,
    id: u16,
) -> Result<()> {
    let d = symbols.d;
    let mut p = d.word(def + 24)?;
    if p == 0 || d.leb(&mut p)? != class.static_fields {
        return Err(Bad);
    }
    for _ in 0..3 {
        d.leb(&mut p)?;
    }
    let mut key = 0;
    for i in 0..class.static_fields {
        key = next_id(d, &mut p, key, i)?;
        let access = d.leb(&mut p)?;
        if key == usize::from(id) {
            let row = Table::read(d, 80, 8)?.at(key)?;
            if i == 0
                || access != 0xa
                || d.u16(row)? != d.word(def)?
                || symbols.ty(d.u16(row + 2)?)? != REFLECT
            {
                return Err(Bad);
            }
            // The enclosing wrapper verifier established exactly one
            // encoded value (the tag) and no executable static initializer.
            return Ok(());
        }
    }
    Err(Bad)
}

impl Cursor<'_> {
    fn return_boolean(&mut self) -> Result<()> {
        let src = self.int_result()?;
        if self.take(0xf)? != src {
            return Err(Bad);
        }
        self.ops.push(Op::Return(Some(src)));
        Ok(())
    }
}

pub(super) fn read(
    symbols: &mut Symbols<'_, '_>,
    class: &DexClass,
    def: usize,
    target: u16,
) -> Result<(Method, Guard, [usize; 2])> {
    let d = symbols.d;
    let run = declared(class, target, &[9, 0x19])?;
    let at = run.code_offset.ok_or(Bad)?;
    let n = run.code_units;
    let registers = d.u16(at)?;
    if !(1..=32).contains(&n)
        || !(1..=16).contains(&registers)
        || d.u16(at + 2)? != 0
        || d.u16(at + 4)? != 0
        || d.u16(at + 6)? != 1
        || d.word(at + 12)? != n
        || !run.direct
        || run.signature != "()Z"
    {
        return Err(Bad);
    }
    let mut c = Cursor {
        words: d.at(at + 16, n * 2)?.as_chunks::<2>().0,
        pc: 0,
        ops: Vec::new(),
        registers,
        outs: 0,
        this: registers as u8,
    };
    let cache = c.local(0x62)?;
    let field = c.next()?;
    reflective_field(symbols, def, class, field)?;
    c.ops.push(Op::Startup(StartupOp::ReadStatic {
        dst: cache,
        field,
        opcode: 0x62,
    }));
    let hit = c.branch(0x39, cache)?;
    let invoke = c.ops.len();
    let service = c.public_call(symbols, 0x71, &[], TRACE, "isEnabled", "()Z")?;
    c.return_boolean()?;
    let end = c.pc - 1;
    c.target(hit)?;
    let cached = c.short_jump()?;
    let class_pc = c.pc;
    let missing_class = c.ops.len();
    c.catch_register()?;
    let absent = c.short_jump()?;
    let method_pc = c.pc;
    let handler = c.ops.len();
    c.catch_register()?;
    c.target(cached)?;
    c.target(absent)?;
    let fallback = c.end_call()?;
    let called = declared(class, fallback, &[0xa, 0x1a])?;
    if !called.direct || called.signature != "()Z" || !valid_identifier(&called.name) {
        return Err(Bad);
    }
    c.return_boolean()?;
    let mut p = try_items(d, at + 16 + n * 2, [(0, end, 1)])?;
    if d.leb(&mut p)? != 1 || d.at(p, 1)? != [2] {
        return Err(Bad);
    }
    p += 1;
    for (descriptor, address) in [(NO_METHOD, method_pc), (NO_CLASS, class_pc)] {
        if symbols.ty(d.leb(&mut p)?)? != descriptor || d.leb(&mut p)? != address {
            return Err(Bad);
        }
    }
    isolated(class, run, p)?;
    let guard = Guard {
        field,
        service,
        fallback,
        name: called.name.clone(),
        handler,
        invoke,
    };
    Ok((c.finish(0)?, guard, [handler, missing_class]))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_boolean_result_cannot_change_register_or_type() {
        for (word, ret, ok) in [
            (0x10au16, 0x10fu16, true),
            (0x10a, 0x0f, false),
            (0x10c, 0x10f, false),
            (0x10a, 0x111, false),
            (0x20a, 0x20f, false),
        ] {
            let words = [word.to_le_bytes(), ret.to_le_bytes()];
            let mut c = Cursor {
                words: &words,
                pc: 0,
                ops: Vec::new(),
                registers: 2,
                this: 2,
                outs: 0,
            };
            assert_eq!(c.return_boolean().is_ok(), ok);
        }
    }
}
