//! Resolve only public Trace members with an exact Field/Method prototype.
//! No host reflection or general invocation by name is available.
use super::*;
use crate::dex::ClassId;
use iteration::spare;
const LONG: &str = "Ljava/lang/Long;";
const BOOLEAN: &str = "Ljava/lang/Boolean;";
const FIELD: &str = "Ljava/lang/reflect/Field;";
const EXCEPTION: &str = "Ljava/lang/Exception;";

pub(crate) struct Binding {
    pub sdk: u16,
    pub tag: u16,
    pub primitive: u16,
    pub get_field: u16,
    pub get_long: u16,
    pub get_method: u16,
    pub box_long: u16,
    pub invoke: u16,
    pub boolean: u16,
    pub unbox: u16,
}
pub(super) struct Draft {
    binding: Binding,
    body: Method,
    handler: usize,
}

fn field_type(
    symbols: &mut Symbols<'_, '_>,
    id: u16,
    owner: &str,
    kind: &str,
    name: Option<&str>,
) -> Result<()> {
    let d = symbols.d;
    let row = Table::read(d, 80, 8)?.at(usize::from(id))?;
    if symbols.ty(d.u16(row)?)? != owner || symbols.ty(d.u16(row + 2)?)? != kind {
        return Err(Bad);
    }
    if let Some(expected) = name
        && symbols.symbol(d.word(row + 4)?)? != expected
    {
        return Err(Bad);
    }
    Ok(())
}

fn trace_tag(symbols: &mut Symbols<'_, '_>, class: &DexClass, def: usize, id: u16) -> Result<()> {
    field_type(symbols, id, &class.descriptor, "J", None)?;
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
            return (i > 0 && access == 0xa).then_some(()).ok_or(Bad);
        }
    }
    Err(Bad)
}

impl Cursor<'_> {
    fn static_read(&mut self, opcode: u8, live: &[u8]) -> Result<(u8, u16)> {
        let dst = self.local(opcode)?;
        spare(dst, live)?;
        if opcode == 0x61 {
            if dst + 1 >= self.this {
                return Err(Bad);
            }
            spare(dst + 1, live)?;
        }
        let field = self.next()?;
        self.ops
            .push(Op::Startup(StartupOp::ReadStatic { dst, field, opcode }));
        Ok((dst, field))
    }
    fn trace_class(&mut self, symbols: &mut Symbols<'_, '_>, live: &[u8]) -> Result<u8> {
        let dst = self.local(0x1c)?;
        spare(dst, live)?;
        if symbols.ty(usize::from(self.next()?))? != TRACE {
            return Err(Bad);
        }
        self.ops.push(Op::Class(dst, ClassId::Defined(20)));
        Ok(dst)
    }
    fn reflect_name(
        &mut self,
        symbols: &mut Symbols<'_, '_>,
        pool: &mut Scope,
        key: &str,
        expected: u16,
    ) -> Result<u8> {
        let (reg, id) = self.string(symbols, pool)?;
        if id != expected
            || pool
                .strings
                .get(usize::from(id))
                .is_none_or(|(_, name)| name != key)
        {
            return Err(Bad);
        }
        Ok(reg)
    }
    fn compare_sdk(&mut self, sdk: u8, live: &[u8]) -> Result<iteration::Branch> {
        let reg = self.local(0x13)?;
        spare(reg, live)?;
        let level = self.next()?;
        if level != 18 || reg == sdk {
            return Err(Bad);
        }
        self.ops.push(Op::Const(reg, i32::from(level)));
        let at = self.pc;
        if self.take(0x34)? != sdk | (reg << 4) {
            return Err(Bad);
        }
        let distance = self.next()? as i16;
        if distance <= 0 {
            return Err(Bad);
        }
        let branch = (self.ops.len(), at + distance as usize);
        self.ops.push(Op::If {
            condition: 2,
            left: sdk,
            right: Some(reg),
            target: 0,
        });
        Ok(branch)
    }
}

impl Draft {
    pub(super) fn capture(
        symbols: &mut Symbols<'_, '_>,
        class: &DexClass,
        def: usize,
        guard: &enabled::Guard,
    ) -> Result<Self> {
        let d = symbols.d;
        let run = declared(class, guard.fallback, &[0xa, 0x1a])?;
        let at = run.code_offset.ok_or(Bad)?;
        let n = run.code_units;
        let registers = d.u16(at)?;
        if !(1..=96).contains(&n)
            || !(8..=16).contains(&registers)
            || d.u16(at + 2)? != 0
            || d.u16(at + 4)? != 3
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
            outs: 3,
            this: registers as u8,
        };
        let mut pool = Scope::default();
        let target = c.reflect_name(symbols, &mut pool, "isTagEnabled", 0)?;
        let (level, sdk) = c.static_read(0x60, &[target])?;
        field_type(symbols, sdk, VERSION, "I", Some("SDK_INT"))?;
        let zero = c.local_number(0)?;
        spare(zero, &[target, level])?;
        let low = c.compare_sdk(level, &[target, zero])?;
        let start = c.pc;
        let (cached, id) = c.static_read(0x62, &[target, zero])?;
        if id != guard.field {
            return Err(Bad);
        }
        let one = c.local_number(1)?;
        spare(one, &[target, zero, cached])?;
        let null = c.local_number(0)?;
        spare(null, &[target, zero, cached, one])?;
        let hit = c.branch(0x39, cached)?;
        let live = [target, zero, one, null];
        let class_token = c.trace_class(symbols, &live)?;
        let key = c.reflect_name(symbols, &mut pool, "TRACE_TAG_APP", 1)?;
        spare(key, &live)?;
        spare(key, &[class_token])?;
        let get_field = c.public_call(
            symbols,
            0x6e,
            &[class_token, key],
            CLASS,
            "getField",
            "(Ljava/lang/String;)Ljava/lang/reflect/Field;",
        )?;
        let field = c.result()?;
        spare(field, &live)?;
        let get_long = c.public_call(
            symbols,
            0x6e,
            &[field, null],
            FIELD,
            "getLong",
            "(Ljava/lang/Object;)J",
        )?;
        let dst = c.local(0x0b)?;
        if dst + 1 >= c.this {
            return Err(Bad);
        }
        spare(dst, &live)?;
        spare(dst + 1, &live)?;
        c.ops.push(Op::WideResult(dst));
        if c.take(0x68)? != dst {
            return Err(Bad);
        }
        let tag = c.next()?;
        trace_tag(symbols, class, def, tag)?;
        c.ops.push(Op::Startup(StartupOp::Store {
            src: dst,
            field: tag,
            opcode: 0x68,
        }));
        let literal = c.trace_class(symbols, &live)?;
        let params = c.reference_array(symbols, one, CLASS_ARRAY, &live)?;
        spare(params, &[literal])?;
        let (kind, primitive) = c.static_read(0x62, &[target, zero, one, null, literal, params])?;
        field_type(symbols, primitive, LONG, CLASS, Some("TYPE"))?;
        c.array_value(kind, params, zero)?;
        let get_method = c.public_call(
            symbols,
            0x6e,
            &[literal, target, params],
            CLASS,
            "getMethod",
            "(Ljava/lang/String;[Ljava/lang/Class;)Ljava/lang/reflect/Method;",
        )?;
        let method = c.result()?;
        spare(method, &live)?;
        c.store_shared(method, guard.field)?;
        c.target(hit)?;
        let (method, id) = c.static_read(0x62, &live)?;
        if id != guard.field {
            return Err(Bad);
        }
        let args = c.reference_array(symbols, one, OBJECT_ARRAY, &[target, zero, null, method])?;
        let (wide, id) = c.static_read(0x61, &[target, zero, null, method, args])?;
        if id != tag {
            return Err(Bad);
        }
        let box_long = c.public_call(
            symbols,
            0x71,
            &[wide, wide + 1],
            LONG,
            "valueOf",
            "(J)Ljava/lang/Long;",
        )?;
        let value = c.result()?;
        spare(value, &[target, zero, null, method, args])?;
        c.array_value(value, args, zero)?;
        let invoke = c.public_call(
            symbols,
            0x6e,
            &[method, null, args],
            REFLECT,
            "invoke",
            "(Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
        )?;
        let boxed = c.result()?;
        spare(boxed, &[target, zero])?;
        if c.take(0x1f)? != boxed {
            return Err(Bad);
        }
        let boolean = c.next()?;
        if symbols.ty(usize::from(boolean))? != BOOLEAN {
            return Err(Bad);
        }
        c.ops.push(Op::Startup(StartupOp::Cast {
            object: boxed,
            interface: boolean,
        }));
        let unbox = c.public_call(symbols, 0x6e, &[boxed], BOOLEAN, "booleanValue", "()Z")?;
        let value = c.int_result()?;
        let limit = c.pc;
        if c.take(0xf)? != value {
            return Err(Bad);
        }
        c.ops.push(Op::Return(Some(value)));
        let address = c.pc;
        let handler = c.ops.len();
        let exception = c.catch_register()?;
        spare(exception, &[target, zero])?;
        let wrap = c.invoke(0x71, &[target, exception])?;
        let method = declared(class, wrap, &[0xa, 0x1a])?;
        if !method.direct || method.signature != "(Ljava/lang/String;Ljava/lang/Exception;)V" {
            return Err(Bad);
        }
        c.target(low)?;
        if c.take(0xf)? != zero {
            return Err(Bad);
        }
        c.ops.push(Op::Return(Some(zero)));
        let mut p = try_items(d, at + 16 + n * 2, [(start, limit, 1)])?;
        if d.leb(&mut p)? != 1 || d.at(p, 1)? != [1] {
            return Err(Bad);
        }
        p += 1;
        if symbols.ty(d.leb(&mut p)?)? != EXCEPTION || d.leb(&mut p)? != address {
            return Err(Bad);
        }
        isolated(class, run, p)?;
        let binding = Binding {
            sdk,
            tag,
            primitive,
            get_field,
            get_long,
            get_method,
            box_long,
            invoke,
            boolean,
            unbox,
        };
        Ok(Self {
            binding,
            body: c.finish(0)?,
            handler,
        })
    }
    pub(super) fn finish(
        self,
        link: &mut Initialize,
        trace: &mut Trace,
        start: &mut ProviderStart,
        lookup: impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) {
        if self.binding.sdk != trace.begin.sdk
            || [EXCEPTION, LONG, BOOLEAN, FIELD]
                .iter()
                .any(|s| lookup(s).is_some())
            || trace
                .edges
                .trace(11, &self.body.ops, Some(self.handler))
                .is_err()
        {
            return;
        }
        start.methods.push(Some(self.body));
        link.reflect = Some(self.binding);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_reflected_longs_require_two_free_registers() {
        for (dst, ok) in [(1u8, true), (2, false), (3, false), (4, false)] {
            let words = [[0x61, dst], [1, 0]];
            let mut c = Cursor {
                words: &words,
                pc: 0,
                ops: Vec::new(),
                registers: 4,
                this: 4,
                outs: 0,
            };
            assert_eq!(c.static_read(0x61, &[3]).is_ok(), ok);
        }
    }
}
