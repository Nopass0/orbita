//! Verify both iterator loops including branch targets, live register
//! isolation, the checked casts and the ClassNotFoundException handler.
use super::*;
use crate::dex::ClassId;

pub(crate) struct Sites {
    pub marker: u16,
    pub get_string: u16,
    pub key_set: u16,
    pub iterator: u16,
    pub has_next: u16,
    pub next: u16,
    pub cast_name: u16,
    pub get_value: u16,
    pub equals: u16,
    pub for_name: u16,
    pub literal: u16,
    pub assignable: u16,
    pub add: u16,
    pub cast_class: u16,
    pub target: u16,
    pub name: String,
}

pub(super) type Branch = (usize, usize);

pub(super) struct Loop {
    pub(super) iterator: u16,
    pub(super) has_next: u16,
    pub(super) next: u16,
    pub(super) register: u8,
    pub(super) start: Branch,
    pub(super) end: Branch,
    pub(super) item: u8,
    pub(super) cast: u16,
}

pub(super) fn spare(register: u8, live: &[u8]) -> Result<()> {
    (!live.contains(&register)).then_some(()).ok_or(Bad)
}

impl Cursor<'_> {
    pub(super) fn boolean(&mut self, live: &[u8]) -> Result<Branch> {
        let result = self.local(0xa)?;
        spare(result, live)?;
        self.ops.push(Op::Result(result));
        self.branch(0x38, result)
    }
    pub(super) fn back(&mut self, (target, at): Branch) -> Result<()> {
        let here = self.pc;
        let offset = self.take(0x28)? as i8;
        if offset >= 0
            || here.checked_sub(usize::from(offset.unsigned_abs())) != Some(at)
            || target >= self.ops.len()
        {
            return Err(Bad);
        }
        self.ops
            .push(Op::Goto(u16::try_from(target).map_err(|_| Bad)?));
        Ok(())
    }
    pub(super) fn iterator_loop(
        &mut self,
        symbols: &mut Symbols<'_, '_>,
        collection: &str,
        set: u8,
        live: &[u8],
        kind: &str,
    ) -> Result<Loop> {
        let iterator = self.invoke(0x72, &[set])?;
        import(
            symbols,
            iterator,
            collection,
            "iterator",
            "()Ljava/util/Iterator;",
        )?;
        let register = self.result()?;
        spare(register, live)?;
        let start = (self.ops.len(), self.pc);
        let has_next = self.invoke(0x72, &[register])?;
        import(symbols, has_next, ITERATOR, "hasNext", "()Z")?;
        let mut held = live.to_vec();
        held.push(register);
        let end = self.boolean(&held)?;
        let next = self.invoke(0x72, &[register])?;
        import(symbols, next, ITERATOR, "next", "()Ljava/lang/Object;")?;
        let item = self.result()?;
        spare(item, &held)?;
        if self.take(0x1f)? != item {
            return Err(Bad);
        }
        let cast = self.next()?;
        if symbols.ty(usize::from(cast))? != kind {
            return Err(Bad);
        }
        self.ops.push(Op::Startup(StartupOp::Cast {
            object: item,
            interface: cast,
        }));
        Ok(Loop {
            iterator,
            has_next,
            next,
            register,
            start,
            end,
            item,
            cast,
        })
    }
    pub(super) fn class_error(
        &mut self,
        symbols: &mut Symbols<'_, '_>,
        error: &DexClass,
    ) -> Result<()> {
        let src = self.local(0xd)?;
        self.ops.push(Op::Startup(StartupOp::Catch(src)));
        let dst = self.local(0x22)?;
        let kind = self.next()?;
        if dst == src || symbols.ty(usize::from(kind))? != error.descriptor {
            return Err(Bad);
        }
        self.ops
            .push(Op::Startup(StartupOp::Allocate { dst, kind }));
        let init = self.invoke(0x70, &[dst, src])?;
        import(
            symbols,
            init,
            &error.descriptor,
            "<init>",
            "(Ljava/lang/Throwable;)V",
        )?;
        declared(error, init, &[0x10001])?;
        self.throw(dst)
    }
}

pub(super) fn read(
    symbols: &mut Symbols<'_, '_>,
    class: &DexClass,
    run: &DexMethod,
    layout: &fields::Layout,
    error: &DexClass,
) -> Result<(Method, Sites, usize)> {
    let d = symbols.d;
    let at = run.code_offset.ok_or(Bad)?;
    let n = run.code_units;
    let registers = d.u16(at)?;
    if !(1..=128).contains(&n)
        || !(6..=16).contains(&registers)
        || d.u16(at + 2)? != 2
        || d.u16(at + 4)? != 3
        || d.u16(at + 6)? != 1
        || d.word(at + 12)? != n
        || run.direct
        || run.signature != "(Landroid/os/Bundle;)V"
    {
        return Err(Bad);
    }
    let mut c = Cursor {
        words: d.at(at + 16, n * 2)?.as_chunks::<2>().0,
        pc: 0,
        ops: Vec::new(),
        registers,
        outs: 3,
        this: (registers - 2) as u8,
    };
    let bundle = c.this + 1;
    let (context, id) = c.member(0x54, c.this)?;
    let field = c.local(0x60)?;
    if id != layout.context || field == context {
        return Err(Bad);
    }
    let marker = c.next()?;
    c.ops.push(Op::Startup(StartupOp::ReadStatic {
        dst: field,
        field: marker,
        opcode: 0x60,
    }));
    let get_string = c.invoke(0x6e, &[context, field])?;
    import(
        symbols,
        get_string,
        CONTEXT,
        "getString",
        "(I)Ljava/lang/String;",
    )?;
    let label = c.result()?;
    let null = c.branch(0x38, bundle)?;
    let from = c.pc;
    let (set, _, _) = c.new_object(symbols, HASH_SET)?;
    spare(set, &[label])?;
    let key_set = c.invoke(0x6e, &[bundle])?;
    import(symbols, key_set, BUNDLE, "keySet", "()Ljava/util/Set;")?;
    let keys = c.result()?;
    spare(keys, &[label, set])?;
    let first = c.iterator_loop(symbols, SET, keys, &[label, set], STRING)?;
    let live = [label, set, first.register, first.item];
    let default = c.local(0x12)?;
    spare(default, &live)?;
    c.ops.push(Op::Const(default, 0));
    let get_value = c.invoke(0x6e, &[bundle, first.item, default])?;
    import(
        symbols,
        get_value,
        BUNDLE,
        "getString",
        "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
    )?;
    let value = c.result()?;
    spare(value, &live)?;
    let equals = c.invoke(0x6e, &[label, value])?;
    import(symbols, equals, STRING, "equals", "(Ljava/lang/Object;)Z")?;
    let different = c.boolean(&live)?;
    let for_name = c.invoke(0x71, &[first.item])?;
    import(
        symbols,
        for_name,
        CLASS,
        "forName",
        "(Ljava/lang/String;)Ljava/lang/Class;",
    )?;
    let loaded = c.result()?;
    let live = [label, set, first.register];
    spare(loaded, &live)?;
    let token = c.local(0x1c)?;
    let literal = c.next()?;
    let live_class = [label, set, first.register, loaded];
    spare(token, &live_class)?;
    c.ops.push(Op::Class(token, ClassId::Defined(3)));
    let assignable = c.invoke(0x6e, &[token, loaded])?;
    import(
        symbols,
        assignable,
        CLASS,
        "isAssignableFrom",
        "(Ljava/lang/Class;)Z",
    )?;
    let unrelated = c.boolean(&live_class)?;
    let pair = c.take(0x07)?;
    let dst = pair & 15;
    spare(dst, &live)?;
    if pair >> 4 != loaded || dst >= c.this {
        return Err(Bad);
    }
    c.ops.push(Op::Move(dst, loaded));
    let (found, id) = c.member(0x54, c.this)?;
    if id != layout.set || found == dst {
        return Err(Bad);
    }
    spare(found, &live)?;
    let add = c.invoke(0x72, &[found, dst])?;
    import(symbols, add, SET, "add", "(Ljava/lang/Object;)Z")?;
    c.target(different)?;
    c.target(unrelated)?;
    c.back(first.start)?;
    c.target(first.end)?;
    let (discovered, id) = c.member(0x54, c.this)?;
    if id != layout.set || discovered == set {
        return Err(Bad);
    }
    let second = c.iterator_loop(symbols, SET, discovered, &[set], CLASS)?;
    if first.iterator != second.iterator
        || first.has_next != second.has_next
        || first.next != second.next
    {
        return Err(Bad);
    }
    let target = c.invoke(0x70, &[c.this, second.item, set])?;
    let called = declared(class, target, &[2, 0x12])?;
    if !called.direct
        || called.signature != "(Ljava/lang/Class;Ljava/util/Set;)Ljava/lang/Object;"
        || !valid_identifier(&called.name)
    {
        return Err(Bad);
    }
    let limit = c.pc;
    if c.next()? != 0 {
        return Err(Bad);
    }
    c.ops.push(Op::Nop);
    c.back(second.start)?;
    let handler = c.ops.len();
    let address = c.pc;
    c.class_error(symbols, error)?;
    c.target(null)?;
    c.target(second.end)?;
    if c.next()? != 0 || c.next()? != 0xe {
        return Err(Bad);
    }
    c.ops.extend([Op::Nop, Op::Return(None)]);
    let mut p = try_items(d, at + 16 + n * 2, [(from, limit, 1)])?;
    if d.leb(&mut p)? != 1 || d.at(p, 1)? != [1] {
        return Err(Bad);
    }
    p += 1;
    if symbols.ty(d.leb(&mut p)?)? != MISSING_CLASS || d.leb(&mut p)? != address {
        return Err(Bad);
    }
    isolated(class, run, p)?;
    let sites = Sites {
        marker,
        get_string,
        key_set,
        iterator: first.iterator,
        has_next: first.has_next,
        next: first.next,
        cast_name: first.cast,
        get_value,
        equals,
        for_name,
        literal,
        assignable,
        add,
        cast_class: second.cast,
        target,
        name: called.name.clone(),
    };
    Ok((c.finish(2)?, sites, handler))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_back_edge_requires_the_decoded_loop_entry() {
        for (word, pc, ip, accepted) in [
            (0xfe28u16, 0, 0, true),
            (0xff28, 0, 0, false),
            (0xfe28, 0, 1, false),
            (0xfd28, 0, 0, false),
            (0x0128, 3, 0, false),
            (0xfe29, 0, 0, false),
        ] {
            let words = [[0; 2], [0; 2], word.to_le_bytes()];
            let mut c = Cursor {
                words: &words,
                pc: 2,
                ops: vec![Op::Nop],
                registers: 2,
                outs: 0,
                this: 1,
            };
            assert_eq!(c.back((ip, pc)).is_ok(), accepted);
        }
        assert!(spare(2, &[0, 1, 2]).is_err());
        assert!(spare(3, &[0, 1, 2]).is_ok());
    }
}
