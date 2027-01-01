//! Complete typed projection of one monitor-protected, indexed factory.
//! Its owner must declare the volatile array and the constructor itself.
use super::*;
use crate::dex::ClassId;

pub(crate) struct Factory {
    pub constructor: u16,
    pub base_init: u16,
    pub field: u16,
    pub config_reference: u16,
    pub config: u16,
    pub name: String,
    pub request: u16,
    pub target: u16,
    pub target_name: String,
}

pub(super) struct Bodies {
    pub(super) link: Factory,
    pub(super) methods: [Method; 3],
}

pub(super) fn code<'a>(
    d: &File<'a>,
    m: &DexMethod,
    params: usize,
    outs: usize,
    tries: usize,
) -> Result<Cursor<'a>> {
    let at = m.code_offset.ok_or(Bad)?;
    let registers = d.u16(at)?;
    if !(params..=16).contains(&registers)
        || d.u16(at + 2)? != params
        || d.u16(at + 4)? != outs
        || d.u16(at + 6)? != tries
        || !(1..=64).contains(&m.code_units)
        || d.word(at + 12)? != m.code_units
    {
        return Err(Bad);
    }
    Ok(Cursor {
        words: d.at(at + 16, 2 * m.code_units)?.as_chunks::<2>().0,
        pc: 0,
        ops: Vec::new(),
        registers,
        outs,
        this: (registers - params) as u8,
    })
}

fn index_field(symbols: &mut Symbols<'_, '_>, def: usize, class: &DexClass) -> Result<u16> {
    let d = symbols.d;
    let mut p = d.word(def + 24)?;
    if p == 0
        || class.static_fields != 1
        || class.instance_fields != 1
        || d.leb(&mut p)? != 1
        || d.leb(&mut p)? != 1
    {
        return Err(Bad);
    }
    for _ in 0..4 {
        d.leb(&mut p)?;
    }
    let field = d.leb(&mut p)?;
    let access = d.leb(&mut p)?;
    let row = Table::read(d, 80, 8)?.at(field)?;
    if !matches!(access, 2 | 0x12)
        || d.u16(row)? != d.word(def)?
        || symbols.ty(d.u16(row + 2)?)? != "I"
    {
        return Err(Bad);
    }
    u16::try_from(field).map_err(|_| Bad)
}

impl Bodies {
    pub(super) fn capture(
        src: &mut Symbols<'_, '_>,
        primary: &DexClass,
        dst: &mut Symbols<'_, '_>,
        secondary: &DexClass,
        def: usize,
        layout: &Layout,
        factory: u16,
        config_reference: u16,
    ) -> Result<Self> {
        let index = index_field(dst, def, secondary)?;
        let method = secondary
            .methods
            .iter()
            .find(|m| m.id == factory)
            .ok_or(Bad)?;
        let constructor = secondary.method("<init>", "(I)V").ok_or(Bad)?;
        if !constructor.direct || !matches!(constructor.access, 0x10001 | 0x10002) {
            return Err(Bad);
        }
        let get = indexed_factory(dst.d, secondary, method, layout, 1, constructor.id)?;
        let mut c = code(dst.d, constructor, 2, 1, 0)?;
        let this = c.this;
        let base_init = c.invoke(0x70, &[this])?;
        import(dst, base_init, OBJECT, "<init>", "()V")?;
        if c.take(0x59)? != (this << 4) | (this + 1) || c.next()? != index || c.next()? != 0xe {
            return Err(Bad);
        }
        c.ops.push(Op::ProviderField {
            register: this + 1,
            field: index,
            store: true,
        });
        c.ops.push(Op::Return(None));
        isolated(
            secondary,
            constructor,
            constructor.code_offset.ok_or(Bad)? + 16 + 2 * c.pc,
        )?;
        let init = c.finish(2)?;

        let (name, signature) = src.signature(src.methods.at(usize::from(config_reference))?)?;
        let config = secondary.method(&name, &signature.descriptor).ok_or(Bad)?;
        let mut c = code(dst.d, config, 1, 1, 0)?;
        let this = c.this;
        let (account, field) = c.member(0x52, this)?;
        if field != index {
            return Err(Bad);
        }
        let request = c.invoke(0x71, &[account])?;
        let row = dst.methods.at(usize::from(request))?;
        let (target_name, sig) = dst.signature(row)?;
        if dst.ty(dst.d.u16(row)?)? != primary.descriptor
            || sig.descriptor != alloc::format!("(I){}", primary.descriptor)
        {
            return Err(Bad);
        }
        let next = primary.method(&target_name, &sig.descriptor).ok_or(Bad)?;
        if !next.direct || !matches!(next.access, 9 | 0x19) || next.code_units == 0 {
            return Err(Bad);
        }
        let result = c.result()?;
        if c.take(0x11)? != result {
            return Err(Bad);
        }
        c.ops.push(Op::Return(Some(result)));
        isolated(
            secondary,
            config,
            config.code_offset.ok_or(Bad)? + 16 + 2 * c.pc,
        )?;
        let callback = c.finish(1)?;
        Ok(Self {
            link: Factory {
                constructor: constructor.id,
                base_init,
                field: index,
                config_reference,
                config: config.id,
                name,
                request,
                target: next.id,
                target_name,
            },
            methods: [get, init, callback],
        })
    }
}

pub(super) fn indexed_factory(
    d: &File<'_>,
    class: &DexClass,
    method: &DexMethod,
    layout: &Layout,
    slot: u8,
    ctor: u16,
) -> Result<Method> {
    let mut c = code(d, method, 1, 2, 1)?;
    let (start, end, catch) = c.factory_body(layout.ty, slot, layout.field, ctor)?;
    let end_of_code = method.code_offset.ok_or(Bad)? + 16 + 2 * c.pc;
    let mut p = try_items(d, end_of_code, [(start, end, 1)])?;
    if d.at(p, 2)? != [1, 0] {
        return Err(Bad);
    }
    p += 2;
    if d.leb(&mut p)? != catch {
        return Err(Bad);
    }
    isolated(class, method, p)?;
    c.finish(1)
}

impl Cursor<'_> {
    fn array_read(&mut self, field: u16) -> Result<u8> {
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
    fn item_read(&mut self, field: u16) -> Result<u8> {
        let dst = self.array_read(field)?;
        if self.take(0x46)? != dst || self.next()?.to_le_bytes() != [dst, self.this] {
            return Err(Bad);
        }
        self.ops.push(Op::GetObject(dst, dst, self.this));
        Ok(dst)
    }
    fn copy_value(&mut self, dst: u8, src: u8) -> Result<()> {
        if self.take(7)? != dst | (src << 4) {
            return Err(Bad);
        }
        self.ops.push(Op::Move(dst, src));
        Ok(())
    }
    fn factory_body(
        &mut self,
        ty: u16,
        slot: u8,
        field: u16,
        ctor: u16,
    ) -> Result<(usize, usize, usize)> {
        let result = self.item_read(field)?;
        let hit = self.branch(0x39, result)?;
        let object = self.local(0x1c)?;
        if self.next()? != ty || object == result {
            return Err(Bad);
        }
        self.ops.push(Op::Class(object, ClassId::Defined(slot)));
        self.monitor(object, true)?;
        let start = self.pc;
        let array = self.item_read(field)?;
        if [object, result].contains(&array) {
            return Err(Bad);
        }
        self.copy_value(result, array)?;
        let release = self.branch(0x39, result)?;
        if self.array_read(field)? != array {
            return Err(Bad);
        }
        let instance = self.local(0x22)?;
        if [object, result, array].contains(&instance) || self.next()? != ty {
            return Err(Bad);
        }
        self.ops.push(Op::Startup(StartupOp::Allocate {
            dst: instance,
            kind: ty,
        }));
        if self.invoke(0x70, &[instance, self.this])? != ctor {
            return Err(Bad);
        }
        self.copy_value(result, instance)?;
        // move-object made both registers aliases. Keep the actual source of aput-object.
        let source = self.take(0x4d)?;
        if ![instance, result].contains(&source) || self.next()?.to_le_bytes() != [array, self.this]
        {
            return Err(Bad);
        }
        self.ops.push(Op::PutObject(source, array, self.this));
        self.target(release)?;
        self.monitor(object, false)?;
        let pc = self.pc;
        let delta = self.take(0x28)? as i8;
        let next = (
            self.ops.len(),
            pc.checked_add_signed(isize::from(delta)).ok_or(Bad)?,
        );
        self.ops.push(Op::Goto(0));
        let catch = self.pc;
        let error = self.local(0x0d)?;
        if error == object {
            return Err(Bad);
        }
        self.ops.push(Op::Startup(StartupOp::Catch(error)));
        self.monitor(object, false)?;
        let end = self.pc;
        self.throw(error)?;
        self.target(hit)?;
        self.target(next)?;
        if self.take(0x11)? != result {
            return Err(Bad);
        }
        self.ops.push(Op::Return(Some(result)));
        Ok((start, end, catch))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const WORDS: [u16; 32] = [
        0x0062, 10, 0x0046, 0x0400, 0x0039, 27, 0x011c, 3, 0x011d, 0x0262, 10, 0x0246, 0x0402,
        0x2007, 0x0039, 12, 0x0262, 10, 0x0322, 3, 0x2070, 30, 0x0043, 0x3007, 0x004d, 0x0402,
        0x011e, 0x0428, 0x020d, 0x011e, 0x0227, 0x0011,
    ];
    fn check(words: &[u16]) -> Result<Method> {
        let data = words
            .iter()
            .copied()
            .map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        let mut c = Cursor {
            words: &data,
            pc: 0,
            ops: Vec::new(),
            this: 4,
            registers: 5,
            outs: 2,
        };
        let region = c.factory_body(3, 1, 10, 30)?;
        if region != (9, 30, 28) {
            return Err(Bad);
        }
        c.finish(1)
    }
    #[test]
    fn provider_initialization_preserves_monitor_scope_on_miss_hit_and_cleanup() {
        let method = check(&WORDS).unwrap();
        assert_eq!(method.ops.len(), 20);
        let mut original = WORDS;
        original[24] = 0x034d;
        let alias = check(&original).unwrap();
        assert!(matches!(alias.ops[13], Op::PutObject(3, 2, 4)));
        let mut edges = early::Edges::default();
        edges.trace(15, &method.ops, Some(16)).unwrap();
        assert!(edges.allows(15, 2, 19, 2, 0));
        assert!(edges.allows(15, 2, 3, 2, 0));
        assert!(!edges.allows(15, 2, 4, 2, 0));
        assert!(edges.allows(15, 7, 14, 3, 1));
        assert!(edges.allows(15, 7, 9, 3, 1));
        assert!(!edges.allows(15, 7, 14, 3, 2));
        assert!(edges.allows(15, 15, 19, 2, 0));
        assert!(edges.allows(15, 16, 16, 1, 0));
    }
    #[test]
    fn provider_initialization_factory_does_not_accept_wrong_slot_or_bypass_unlock() {
        for (i, bad) in [
            (0, 0x0060),
            (1, 11),
            (3, 0x0300),
            (5, 21),
            (6, 0x001c),
            (7, 4),
            (8, 0x021d),
            (10, 11),
            (12, 0x0204),
            (13, 0x1007),
            (15, 13),
            (17, 9),
            (18, 0x0122),
            (19, 4),
            (21, 31),
            (22, 0x0034),
            (23, 0x1007),
            (24, 0x024d),
            (25, 0x0401),
            (26, 0x021e),
            (27, 0x0128),
            (28, 0x010d),
            (29, 0x021e),
            (30, 0x0127),
            (31, 0x0111),
        ] {
            let mut edited = WORDS;
            edited[i] = bad;
            assert!(check(&edited).is_err(), "{i}");
        }
    }
}
