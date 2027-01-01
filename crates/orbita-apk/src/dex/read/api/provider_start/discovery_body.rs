//! Complete control flow, including both null branches of the provider
//! callback and the monitor exit on a failed singleton construction.
use super::*;

pub(super) struct Sites {
    pub context: u16,
    pub application: u16,
    pub factory: u16,
    pub target: String,
    pub start: u16,
    pub logger: String,
    pub warning: u16,
    pub error: String,
    pub error_init: u16,
}

pub(super) fn owner(symbols: &mut Symbols<'_, '_>, id: u16) -> Result<String> {
    let row = symbols.methods.at(usize::from(id))?;
    let name = symbols.ty(symbols.d.u16(row)?)?;
    if !valid_class(&name) {
        return Err(Bad);
    }
    Ok(name)
}

pub(super) fn ordinary(symbols: &mut Symbols<'_, '_>, id: u16, expected: &str) -> Result<()> {
    let (name, signature) = symbols.signature(symbols.methods.at(usize::from(id))?)?;
    if !valid_identifier(&name) || signature.descriptor != expected {
        return Err(Bad);
    }
    Ok(())
}

impl Cursor<'_> {
    pub(super) fn short_jump(&mut self) -> Result<(usize, usize)> {
        let at = self.pc;
        let off = self.take(0x28)? as i8;
        if off <= 0 {
            return Err(Bad);
        }
        let index = self.ops.len();
        self.ops.push(Op::Goto(0));
        Ok((index, at + off as usize))
    }

    pub(super) fn discovery_callback(
        &mut self,
        symbols: &mut Symbols<'_, '_>,
        scope: &mut Scope,
        class: &str,
    ) -> Result<Sites> {
        let context = self.invoke(0x6e, &[self.this])?;
        import(
            symbols,
            context,
            class,
            "getContext",
            "()Landroid/content/Context;",
        )?;
        let receiver = self.result()?;
        let null = self.branch(0x38, receiver)?;
        let application = self.invoke(0x6e, &[receiver])?;
        import(
            symbols,
            application,
            CONTEXT,
            "getApplicationContext",
            "()Landroid/content/Context;",
        )?;
        let app = self.result()?;
        if app == receiver {
            return Err(Bad);
        }
        let missing = self.branch(0x38, app)?;
        let factory = self.invoke(0x71, &[receiver])?;
        let target = owner(symbols, factory)?;
        ordinary(symbols, factory, &alloc::format!("({CONTEXT}){target}"))?;
        let helper = self.result()?;
        let start = self.invoke(0x6e, &[helper])?;
        if owner(symbols, start)? != target {
            return Err(Bad);
        }
        ordinary(symbols, start, "()V")?;
        let done = self.short_jump()?;
        self.target(missing)?;
        let (text, _) = self.string(symbols, scope)?;
        let warning = self.invoke(0x71, &[text])?;
        let logger = owner(symbols, warning)?;
        ordinary(symbols, warning, "(Ljava/lang/String;)V")?;
        self.target(done)?;
        if self.next()? != 0 {
            return Err(Bad);
        }
        self.ops.push(Op::Nop);
        let reg = self.take(0x12)?;
        let result = reg & 15;
        if reg >> 4 != 1 || result >= self.this || self.take(0x0f)? != result {
            return Err(Bad);
        }
        self.ops.push(Op::Const(result, 1));
        self.ops.push(Op::Return(Some(result)));
        self.target(null)?;
        let exception = self.local(0x22)?;
        let kind = self.next()?;
        self.ops.push(Op::Startup(StartupOp::Allocate {
            dst: exception,
            kind,
        }));
        let error = symbols.ty(usize::from(kind))?;
        let (text, _) = self.string(symbols, scope)?;
        if text == exception {
            return Err(Bad);
        }
        let error_init = self.invoke(0x70, &[exception, text])?;
        import(
            symbols,
            error_init,
            &error,
            "<init>",
            "(Ljava/lang/String;)V",
        )?;
        self.throw(exception)?;
        Ok(Sites {
            context,
            application,
            factory,
            target,
            start,
            logger,
            warning,
            error,
            error_init,
        })
    }

    pub(super) fn read_shared(&mut self, field: u16) -> Result<u8> {
        let dst = self.local(0x62)?;
        if self.next()? != field {
            return Err(Bad);
        }
        self.ops.push(Op::Startup(StartupOp::ReadStatic {
            dst,
            field,
            opcode: 0x62,
        }));
        Ok(dst)
    }
    fn singleton(
        &mut self,
        ty: u16,
        instance: u16,
        lock: u16,
        ctor: u16,
    ) -> Result<(usize, usize, usize, usize)> {
        let first = self.read_shared(instance)?;
        let ready = self.branch(0x39, first)?;
        let monitor = self.read_shared(lock)?;
        self.monitor(monitor, true)?;
        let begin = self.pc;
        let cached = self.read_shared(instance)?;
        if cached == monitor {
            return Err(Bad);
        }
        let release = self.branch(0x39, cached)?;
        let dst = self.local(0x22)?;
        if dst == monitor || self.next()? != ty {
            return Err(Bad);
        }
        self.ops
            .push(Op::Startup(StartupOp::Allocate { dst, kind: ty }));
        if self.invoke(0x70, &[dst, self.this])? != ctor {
            return Err(Bad);
        }
        self.store_shared(dst, instance)?;
        self.target(release)?;
        self.monitor(monitor, false)?;
        let after = self.short_jump()?;
        let handler = self.pc;
        let catch = self.ops.len();
        let error = self.local(0xd)?;
        if error == monitor {
            return Err(Bad);
        }
        self.ops.push(Op::Startup(StartupOp::Catch(error)));
        self.monitor(monitor, false)?;
        let end = self.pc;
        self.throw(error)?;
        self.target(after)?;
        self.target(ready)?;
        let result = self.read_shared(instance)?;
        if self.take(0x11)? != result {
            return Err(Bad);
        }
        self.ops.push(Op::Return(Some(result)));
        Ok((begin, end, handler, catch))
    }
}

pub(super) fn factory(
    d: &File<'_>,
    class: &DexClass,
    method: &DexMethod,
    ty: u16,
    layout: &fields::Layout,
    ctor: u16,
) -> Result<(Method, usize)> {
    let at = method.code_offset.ok_or(Bad)?;
    let registers = d.u16(at)?;
    let n = method.code_units;
    if !(3..=16).contains(&registers)
        || !(1..=48).contains(&n)
        || d.u16(at + 2)? != 1
        || d.u16(at + 4)? != 2
        || d.u16(at + 6)? != 1
        || d.word(at + 12)? != n
    {
        return Err(Bad);
    }
    let mut c = Cursor {
        words: d.at(at + 16, n * 2)?.as_chunks::<2>().0,
        pc: 0,
        ops: Vec::new(),
        registers,
        outs: 2,
        this: (registers - 1) as u8,
    };
    let (begin, end, handler, catch) = c.singleton(ty, layout.instance, layout.lock, ctor)?;
    let mut pos = try_items(d, at + 16 + n * 2, [(begin, end, 1)])?;
    if d.at(pos, 2)? != [1, 0] {
        return Err(Bad);
    }
    pos += 2;
    if d.leb(&mut pos)? != handler {
        return Err(Bad);
    }
    isolated(class, method, pos)?;
    Ok((c.finish(1)?, catch))
}

#[cfg(test)]
mod tests {
    use super::*;
    const WORDS: [u16; 26] = [
        0x62, 11, 0x39, 21, 0x62, 12, 0x1d, 0x162, 11, 0x139, 9, 0x122, 4, 0x2070, 17, 0x21, 0x169,
        11, 0x1e, 0x428, 0x10d, 0x1e, 0x127, 0x62, 11, 0x11,
    ];
    fn verify(words: &[u16]) -> Result<Method> {
        let bytes = words
            .iter()
            .copied()
            .map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        let mut c = Cursor {
            words: &bytes,
            pc: 0,
            ops: Vec::new(),
            registers: 3,
            outs: 2,
            this: 2,
        };
        if c.singleton(4, 11, 12, 17)? != (7, 22, 20, 11) {
            return Err(Bad);
        }
        c.finish(1)
    }
    #[test]
    fn provider_initialization_singleton_binds_lock_context_and_published_receiver() {
        let m = verify(&WORDS).unwrap();
        let mut edges = early::Edges::default();
        edges.trace(3, &m.ops, Some(11)).unwrap();
        assert!(edges.allows(3, 1, 2, 2, 0));
        assert!(edges.allows(3, 1, 14, 2, 0));
        assert!(edges.allows(3, 5, 9, 2, 0));
        assert!(edges.allows(3, 10, 14, 2, 0));
        assert!(!edges.allows(3, 5, 10, 2, 0));
        for (n, word) in [
            (1, 12),
            (3, 16),
            (5, 11),
            (6, 0x11d),
            (7, 0x62),
            (10, 10),
            (11, 0x22),
            (12, 3),
            (14, 18),
            (15, 0x12),
            (16, 0x69),
            (17, 12),
            (18, 0x11e),
            (19, 0x328),
            (20, 0xd),
            (21, 0x11e),
            (22, 0x27),
            (24, 12),
            (25, 0x111),
        ] {
            let mut edited = WORDS;
            edited[n] = word;
            assert!(verify(&edited).is_err(), "{n}");
        }
    }
}
