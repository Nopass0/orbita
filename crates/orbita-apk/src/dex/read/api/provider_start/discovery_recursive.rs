//! Decode both return paths, dependency recursion, cycle rejection and
//! the distinct cleanup intervals of an application initializer. An
//! approved reference is not permission to skip an unsupported service.
use super::*;
use iteration::spare;
const HAS: &str = "(Ljava/lang/Object;)Z";

pub(crate) struct Launch {
    pub simple: u16,
    pub contains: u16,
    pub has: u16,
    pub constructor: u16,
    pub invoke: u16,
    pub dependencies: u16,
    pub empty: u16,
    pub iterator: u16,
    pub create: u16,
    pub remove: u16,
    pub put: u16,
    pub get: u16,
}

impl Cursor<'_> {
    fn member_at(&mut self, field: u16, live: &[u8]) -> Result<u8> {
        let (dst, id) = self.member(0x54, self.this)?;
        if field != id {
            return Err(Bad);
        }
        spare(dst, live)?;
        Ok(dst)
    }
    fn copy_ref(&mut self, src: u8) -> Result<u8> {
        let pair = self.take(7)?;
        let dst = pair & 15;
        if pair >> 4 != src || dst >= self.this {
            return Err(Bad);
        }
        self.ops.push(Op::Move(dst, src));
        Ok(dst)
    }
    pub(super) fn reference_array(
        &mut self,
        symbols: &mut Symbols<'_, '_>,
        length: u8,
        kind: &str,
        live: &[u8],
    ) -> Result<u8> {
        let pair = self.take(0x23)?;
        let dst = pair & 15;
        let id = usize::from(self.next()?);
        if pair >> 4 != length || dst >= self.this || symbols.ty(id)? != kind {
            return Err(Bad);
        }
        spare(dst, live)?;
        self.ops.push(Op::NewArray(dst, length));
        Ok(dst)
    }
    pub(super) fn array_value(&mut self, src: u8, array: u8, index: u8) -> Result<()> {
        if self.take(0x4d)? != src || self.next()? != u16::from(array) | (u16::from(index) << 8) {
            return Err(Bad);
        }
        self.ops.push(Op::PutObject(src, array, index));
        Ok(())
    }
    pub(super) fn local_number(&mut self, value: i32) -> Result<u8> {
        let pair = self.take(0x12)?;
        let dst = pair & 15;
        if i32::from((pair as i8) >> 4) != value || dst >= self.this {
            return Err(Bad);
        }
        self.ops.push(Op::Const(dst, value));
        Ok(dst)
    }
    fn initialize_object(
        &mut self,
        symbols: &mut Symbols<'_, '_>,
        class: u8,
        zero: u8,
        interface: u16,
    ) -> Result<(u8, u16, u16)> {
        let params = self.reference_array(symbols, zero, CLASS_ARRAY, &[zero])?;
        let constructor = self.public_call(
            symbols,
            0x6e,
            &[class, params],
            CLASS,
            "getDeclaredConstructor",
            "([Ljava/lang/Class;)Ljava/lang/reflect/Constructor;",
        )?;
        let ctor = self.result()?;
        spare(ctor, &[zero])?;
        let args = self.reference_array(symbols, zero, OBJECT_ARRAY, &[ctor])?;
        let invoke = self.public_call(
            symbols,
            0x6e,
            &[ctor, args],
            CONSTRUCTOR,
            "newInstance",
            "([Ljava/lang/Object;)Ljava/lang/Object;",
        )?;
        let raw = self.result()?;
        let instance = self.copy_ref(raw)?;
        if self.take(0x1f)? != instance || self.next()? != interface || self.next()? != 0 {
            return Err(Bad);
        }
        self.ops.extend([
            Op::Startup(StartupOp::Cast {
                object: instance,
                interface,
            }),
            Op::Nop,
        ]);
        Ok((instance, constructor, invoke))
    }
    fn abstract_call(
        &mut self,
        interface: &DexClass,
        args: &[u8],
        descriptor: &str,
    ) -> Result<u16> {
        let id = self.invoke(0x72, args)?;
        if !interface
            .methods
            .iter()
            .any(|m| m.id == id && !m.direct && m.access == 0x401 && m.signature == descriptor)
        {
            return Err(Error::Framework);
        }
        Ok(id)
    }
    fn dependencies(
        &mut self,
        symbols: &mut Symbols<'_, '_>,
        init: u8,
        interface: &DexClass,
        map: u16,
        sites: &iteration::Sites,
        has: u16,
    ) -> Result<(u16, u16, u16)> {
        let dependencies = self.abstract_call(interface, &[init], "()Ljava/util/List;")?;
        let list = self.result()?;
        spare(list, &[init])?;
        let is_empty = self.public_call(symbols, 0x72, &[list], LIST, "isEmpty", "()Z")?;
        let result = self.int_result()?;
        spare(result, &[init, list])?;
        let empty = self.branch(0x39, result)?;
        let children = self.iterator_loop(symbols, LIST, list, &[init], CLASS)?;
        if children.has_next != sites.has_next
            || children.next != sites.next
            || children.cast != sites.cast_class
        {
            return Err(Bad);
        }
        let live = [init, children.register, children.item];
        let table = self.member_at(map, &live)?;
        if self.invoke(0x72, &[table, children.item])? != has {
            return Err(Bad);
        }
        let present = self.int_result()?;
        spare(present, &live)?;
        let known = self.branch(0x39, present)?;
        if self.invoke(0x70, &[self.this, children.item, self.this + 2])? != sites.target {
            return Err(Bad);
        }
        self.target(known)?;
        self.back(children.start)?;
        self.target(empty)?;
        self.target(children.end)?;
        Ok((dependencies, is_empty, children.iterator))
    }

    fn reject_cycle(&mut self, symbols: &mut Symbols<'_, '_>, class: u8, zero: u8) -> Result<()> {
        let mut scope = Scope::default();
        let (template, _) = self.string(symbols, &mut scope)?;
        let one = self.local_number(1)?;
        spare(template, &[zero])?;
        spare(one, &[zero, template])?;
        let array = self.reference_array(symbols, one, OBJECT_ARRAY, &[zero, template])?;
        self.public_call(
            symbols,
            0x6e,
            &[class],
            CLASS,
            "getName",
            "()Ljava/lang/String;",
        )?;
        let name = self.result()?;
        spare(name, &[template, zero, array])?;
        self.array_value(name, array, zero)?;
        self.public_call(
            symbols,
            0x71,
            &[template, array],
            STRING,
            "format",
            "(Ljava/lang/String;[Ljava/lang/Object;)Ljava/lang/String;",
        )?;
        let message = self.result()?;
        let dst = self.local(0x22)?;
        let kind = self.next()?;
        if dst == message || symbols.ty(usize::from(kind))? != ILLEGAL_STATE {
            return Err(Bad);
        }
        self.ops
            .push(Op::Startup(StartupOp::Allocate { dst, kind }));
        self.public_call(
            symbols,
            0x70,
            &[dst, message],
            ILLEGAL_STATE,
            "<init>",
            "(Ljava/lang/String;)V",
        )?;
        self.throw(dst)
    }
}

pub(super) fn read(
    symbols: &mut Symbols<'_, '_>,
    helper: &DexClass,
    method: &DexMethod,
    layout: &fields::Layout,
    error: &DexClass,
    interface: &DexClass,
    sites: &iteration::Sites,
    trace: &lookup::Sites,
) -> Result<(Method, u16, [usize; 2], Launch)> {
    let d = symbols.d;
    let at = method.code_offset.ok_or(Bad)?;
    let n = method.code_units;
    let registers = d.u16(at)?;
    if !(1..=192).contains(&n)
        || !(6..=16).contains(&registers)
        || d.u16(at + 2)? != 3
        || d.u16(at + 4)? != 3
        || d.u16(at + 6)? != 4
        || d.word(at + 12)? != n
        || !method.direct
        || method.id != sites.target
        || method.signature != "(Ljava/lang/Class;Ljava/util/Set;)Ljava/lang/Object;"
    {
        return Err(Bad);
    }
    let mut c = Cursor {
        words: d.at(at + 16, n * 2)?.as_chunks::<2>().0,
        pc: 0,
        ops: Vec::new(),
        registers,
        outs: 3,
        this: (registers - 3) as u8,
    };
    let class = c.this + 1;
    let visiting = c.this + 2;
    let enabled = c.end_call()?;
    if body::owner(symbols, enabled)? != trace.trace {
        return Err(Bad);
    }
    body::ordinary(symbols, enabled, "()Z")?;
    let disabled = c.boolean(&[])?;
    let first = c.pc;
    let simple = c.public_call(
        symbols,
        0x6e,
        &[class],
        CLASS,
        "getSimpleName",
        "()Ljava/lang/String;",
    )?;
    let name = c.result()?;
    if c.invoke(0x71, &[name])? != trace.begin {
        return Err(Bad);
    }
    c.target(disabled)?;
    let contains = c.public_call(symbols, 0x72, &[visiting, class], SET, "contains", HAS)?;
    let present = c.int_result()?;
    let zero = c.local_number(0)?;
    spare(zero, &[present])?;
    let cycle = c.branch(0x39, present)?;
    let map = c.member_at(layout.map, &[zero])?;
    let has = c.public_call(symbols, 0x72, &[map, class], TABLE, "containsKey", HAS)?;
    let cached = c.int_result()?;
    spare(cached, &[zero])?;
    let hit = c.branch(0x39, cached)?;
    if c.invoke(0x72, &[visiting, class])? != sites.add {
        return Err(Bad);
    }
    let second = c.pc;
    let (instance, constructor, invoke) =
        c.initialize_object(symbols, class, zero, sites.literal)?;
    let (dependencies, empty, iterator) =
        c.dependencies(symbols, instance, interface, layout.map, sites, has)?;
    let context = c.member_at(layout.context, &[instance])?;
    let create = c.abstract_call(
        interface,
        &[instance, context],
        "(Landroid/content/Context;)Ljava/lang/Object;",
    )?;
    let value = c.result()?;
    let remove = c.public_call(symbols, 0x72, &[visiting, class], SET, "remove", HAS)?;
    let table = c.member_at(layout.map, &[value])?;
    let put = c.public_call(
        symbols,
        0x72,
        &[table, class, value],
        TABLE,
        "put",
        "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
    )?;
    let limit = c.pc;
    let inserted = c.short_jump()?;
    let wrapped = c.pc;
    let wrap = c.ops.len();
    c.class_error(symbols, error)?;
    c.target(hit)?;
    let table = c.member_at(layout.map, &[])?;
    let get = c.public_call(
        symbols,
        0x72,
        &[table, class],
        TABLE,
        "get",
        "(Ljava/lang/Object;)Ljava/lang/Object;",
    )?;
    let previous = c.result()?;
    let last = c.pc;
    if c.copy_ref(previous)? != value {
        return Err(Bad);
    }
    c.target(inserted)?;
    if c.next()? != 0 {
        return Err(Bad);
    }
    c.ops.push(Op::Nop);
    if c.end_call()? != trace.end || c.take(0x11)? != value {
        return Err(Bad);
    }
    c.ops.push(Op::Return(Some(value)));
    c.target(cycle)?;
    let rejected = c.pc;
    c.reject_cycle(symbols, class, zero)?;
    let cleanup = c.pc;
    let finally = c.ops.len();
    let fault = c.catch_register()?;
    if c.end_call()? != trace.end {
        return Err(Bad);
    }
    let rethrow = c.short_jump()?;
    let pending = (c.ops.len(), c.pc);
    c.throw(fault)?;
    c.target(rethrow)?;
    c.back(pending)?;
    // One catch-all covers all but the reflective block, whose wrapped
    // cause is itself inside the cleanup interval.
    let base = (at + 16 + n * 2).next_multiple_of(4) + 32;
    let mut p = base;
    if d.leb(&mut p)? != 2 || d.leb(&mut p)? != 0 || d.leb(&mut p)? != cleanup {
        return Err(Bad);
    }
    let offset = p - base;
    if d.leb(&mut p)? != 0 || d.leb(&mut p)? != wrapped {
        return Err(Bad);
    }
    if try_items(
        d,
        at + 16 + n * 2,
        [
            (first, second, 1),
            (second, limit, offset),
            (wrapped + 1, last, 1),
            (rejected, cleanup, 1),
        ],
    )? != base
    {
        return Err(Bad);
    }
    isolated(helper, method, p)?;
    Ok((
        c.finish(3)?,
        enabled,
        [wrap, finally],
        Launch {
            simple,
            contains,
            has,
            constructor,
            invoke,
            dependencies,
            empty,
            iterator,
            create,
            remove,
            put,
            get,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_reflection_keeps_array_source_index_and_length_distinct() {
        for (op, pair, ok) in [
            (0x44du16, 0x203u16, true),
            (0x44d, 0x302, false),
            (0x34d, 0x203, false),
            (0x44b, 0x203, false),
        ] {
            let words = [op.to_le_bytes(), pair.to_le_bytes()];
            let mut c = Cursor {
                words: &words,
                pc: 0,
                ops: Vec::new(),
                registers: 6,
                this: 5,
                outs: 0,
            };
            assert_eq!(c.array_value(4, 3, 2).is_ok(), ok);
        }
    }
}
