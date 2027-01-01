//! Bind the configuration constructor and the class it instantiates.
//! The checker must implement the field's own interface in the same DEX.
use super::*;
const LOCAL: &str = "Ljava/lang/ThreadLocal;";
const PAINT: &str = "Landroid/text/TextPaint;";
const NPE: &str = "Ljava/lang/NullPointerException;";

pub(crate) struct Setup {
    methods: Option<[Method; 5]>,
    classes: Vec<Local>,
    pub slot: usize,
    pub color: u16,
    pub strategy: u16,
    pub checker: u16,
    pub checker_field: u16,
    pub check_init: u16,
    pub clinit: u16,
    pub local: u16,
    pub local_init: u16,
    pub local_field: u16,
    pub paint: u16,
    pub paint_init: u16,
    pub paint_field: u16,
    pub set_size: u16,
    pub size_bits: u32,
    pub loader_field: u16,
    pub message: String,
    pub guard: u16,
    pub setter_ref: u16,
    pub setter: u16,
    pub initialize: u16,
    pub owner: String,
    pub name: String,
    pub signature: String,
}

pub(super) fn store(c: &mut Cursor<'_>, opcode: u8, src: u8) -> Result<u16> {
    if c.take(opcode)? != src | (c.this << 4) {
        return Err(Bad);
    }
    let field = c.next()?;
    c.ops.push(Op::Field {
        actor: c.this,
        register: src,
        field,
        store: true,
    });
    Ok(field)
}

fn guard(s: &mut Symbols<'_, '_>, owner: &DexClass, m: &DexMethod) -> Result<Method> {
    let mut c = Cursor::straight(s.d, owner, m, 2, 2, 13)?;
    let missing = c.branch(0x38, c.this)?;
    if c.take(0x11)? != c.this {
        return Err(Bad);
    }
    c.ops.push(Op::Return(Some(c.this)));
    c.target(missing)?;
    let (error, ty) = allocation(&mut c)?;
    if s.ty(usize::from(ty))? != NPE {
        return Err(Bad);
    }
    c.public_call(
        s,
        0x71,
        &[c.this + 1],
        STRING,
        "valueOf",
        "(Ljava/lang/Object;)Ljava/lang/String;",
    )?;
    let detail = c.result()?;
    if detail == error {
        return Err(Bad);
    }
    c.public_call(
        s,
        0x70,
        &[error, detail],
        NPE,
        "<init>",
        "(Ljava/lang/String;)V",
    )?;
    c.throw(error)?;
    c.finish(2)
}

fn plain_setter(s: &Symbols<'_, '_>, base: &Class, m: &DexMethod, strategy: u16) -> Result<Method> {
    let d = s.d;
    let at = m.code_offset.ok_or(Bad)?;
    if m.code_units != 3
        || d.word(at + 12)? != 3
        || d.u16(at)? != 2
        || d.u16(at + 2)? != 2
        || d.u16(at + 4)? != 0
        || d.u16(at + 6)? != 0
    {
        return Err(Bad);
    }
    isolated(&base.class, m, at + 22)?;
    let mut c = Cursor {
        words: d.at(at + 16, 6)?.as_chunks::<2>().0,
        pc: 0,
        ops: Vec::new(),
        registers: 2,
        outs: 0,
        this: 0,
    };
    if store(&mut c, 0x59, 1)? != strategy || c.take(0x11)? != 0 {
        return Err(Bad);
    }
    c.ops.push(Op::Return(Some(0)));
    c.finish(2)
}

fn fields(
    s: &mut Symbols<'_, '_>,
    d: &File<'_>,
    class: &DexClass,
    def: usize,
) -> Result<(u16, u16)> {
    let mut p = d.word(def + 24)?;
    let mut values = d.word(def + 28)?;
    if class.static_fields != 2
        || class.instance_fields != 1
        || p == 0
        || values == 0
        || d.leb(&mut p)? != 2
        || d.leb(&mut p)? != 1
    {
        return Err(Bad);
    }
    d.leb(&mut p)?;
    d.leb(&mut p)?;
    d.data(values, 1)?;
    if d.leb(&mut values)? != 1
        || !matches!(early::encoded_value(d, &mut values, "I")?, Cell::Int(_))
    {
        return Err(Bad);
    }
    let table = Table::read(d, 80, 8)?;
    let mut field = |previous, index, access, kind: &str| -> Result<usize> {
        let id = next_id(d, &mut p, previous, index)?;
        let row = table.at(id)?;
        if d.leb(&mut p)? != access || d.u16(row)? != d.word(def)? || s.ty(d.u16(row + 2)?)? != kind
        {
            return Err(Bad);
        }
        Ok(id)
    };
    let first = field(0, 0, 0x1a, "I")?;
    let local = u16::try_from(field(first, 1, 0x1a, LOCAL)?).map_err(|_| Bad)?;
    let paint = u16::try_from(field(0, 0, 0x12, PAINT)?).map_err(|_| Bad)?;
    Ok((local, paint))
}

fn high_float(c: &mut Cursor<'_>, other: u8) -> Result<(u8, u32)> {
    let src = c.local(0x15)?;
    let bits = u32::from(c.next()?) << 16;
    // No floating point instructions are needed in the kernel.
    if src == other || !(1..0x7f80_0000).contains(&bits) {
        return Err(Bad);
    }
    c.ops.push(Op::Const(src, bits as i32));
    Ok((src, bits))
}

impl Setup {
    pub(super) fn capture(
        s: &mut Symbols<'_, '_>,
        base: &Class,
        m: &DexMethod,
        loader: &Class,
        object_init: u16,
        setter_ref: u16,
        setter: &DexMethod,
        initialize: &DexMethod,
        service: &DexClass,
        locate: &impl Fn(&str) -> Option<usize>,
    ) -> Result<Self> {
        let d = s.d;
        let mut c = Cursor::straight(d, &base.class, m, 2, 2, 26)?;
        if c.invoke(0x70, &[c.this])? != object_init {
            return Err(Bad);
        }
        let src = c.local(0x14)?;
        let word = i32::from(c.next()?) | (i32::from(c.next()?) << 16);
        c.ops.push(Op::Const(src, word));
        let color = store(&mut c, 0x59, src)?;
        let zero = c.local_number(0)?;
        let strategy = store(&mut c, 0x59, zero)?;
        if color == strategy {
            return Err(Bad);
        }
        for field in [color, strategy] {
            let item = base.field(field)?;
            if item.access != 0 || s.ty(usize::from(item.ty))? != "I" {
                return Err(Bad);
            }
        }
        let (dst, checker) = allocation(&mut c)?;
        let check_init = c.invoke(0x70, &[dst])?;
        let checker_field = store(&mut c, 0x5b, dst)?;
        let contract = base.field(checker_field)?;
        if contract.access != 0 {
            return Err(Bad);
        }
        let mut scope = Scope::default();
        let (message, handle) = c.string(s, &mut scope)?;
        if handle != 0 {
            return Err(Bad);
        }
        let validate = c.invoke(0x71, &[c.this + 1, message])?;
        let message = scope.strings.pop().ok_or(Bad)?.1;
        let argument = c.this + 1;
        let loader_field = store(&mut c, 0x5b, argument)?;
        let item = base.field(loader_field)?;
        if item.access != 0x10
            || s.ty(usize::from(item.ty))? != loader.class.interfaces[0]
            || c.next()? != 0xe
        {
            return Err(Bad);
        }
        c.ops.push(Op::Return(None));
        let parent = c.finish(2)?;

        let (_, guard_owner, pre) = open(s, &base.class, validate, true, locate)?;
        let check = accessible(
            &pre,
            &base.class,
            validate,
            "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
        )?;
        if pre.static_fields + pre.instance_fields != 0
            || !pre.interfaces.is_empty()
            || pre.methods.iter().any(|m| m.name == "<clinit>")
        {
            return Err(Bad);
        }
        let check_body = guard(s, &pre, check)?;

        let mut owners = Vec::new();
        let contract = candidates::interface(s, base.class.file, contract.ty, locate, &mut owners)?;
        let (def, local_owner, owner) = open(s, &base.class, check_init, true, locate)?;
        if checker != local_owner.ty
            || owner.interfaces.as_slice() != [contract.descriptor.as_str()]
            || contract.methods.is_empty()
            || contract.methods.iter().any(|method| {
                owner
                    .method(&method.name, &method.signature)
                    .is_none_or(|m| {
                        m.direct || !matches!(m.access, 1 | 0x11) || m.code_offset.is_none()
                    })
            })
        {
            return Err(Bad);
        }
        let (local_field, paint_field) = fields(s, d, &owner, def)?;
        let init = owner.method("<clinit>", "()V").ok_or(Bad)?;
        if init.access != 0x10008 || !init.direct {
            return Err(Bad);
        }
        let mut c = Cursor::straight(d, &owner, init, 0, 1, 8)?;
        let (dst, local) = allocation(&mut c)?;
        let local_init = c.public_call(s, 0x70, &[dst], LOCAL, "<init>", "()V")?;
        if s.ty(usize::from(local))? != LOCAL
            || c.take(0x69)? != dst
            || c.next()? != local_field
            || c.next()? != 0xe
        {
            return Err(Bad);
        }
        c.ops.push(Op::Startup(StartupOp::Store {
            src: dst,
            field: local_field,
            opcode: 0x69,
        }));
        c.ops.push(Op::Return(None));
        let static_init = c.finish(0)?;
        let ctor = declared(&owner, check_init, &[0x10000, 0x10001])?;
        if !callable(ctor, &owner, &base.class, "()V") {
            return Err(Bad);
        }
        let mut c = Cursor::straight(d, &owner, ctor, 1, 2, 16)?;
        if c.invoke(0x70, &[c.this])? != object_init {
            return Err(Bad);
        }
        let (dst, paint) = allocation(&mut c)?;
        if s.ty(usize::from(paint))? != PAINT {
            return Err(Bad);
        }
        let paint_init = c.public_call(s, 0x70, &[dst], PAINT, "<init>", "()V")?;
        if store(&mut c, 0x5b, dst)? != paint_field {
            return Err(Bad);
        }
        let (src, size_bits) = high_float(&mut c, dst)?;
        let set_size = c.public_call(s, 0x6e, &[dst, src], PAINT, "setTextSize", "(F)V")?;
        if c.next()? != 0xe {
            return Err(Bad);
        }
        c.ops.push(Op::Return(None));
        let methods = [
            parent,
            static_init,
            c.finish(1)?,
            check_body,
            plain_setter(s, base, setter, strategy)?,
        ];
        let mut classes = vec![guard_owner, local_owner];
        for (owner, ty, access) in owners {
            classes.push(Local {
                file: base.class.file,
                owner,
                ty,
                access,
            });
        }
        Ok(Self {
            methods: Some(methods),
            classes,
            slot: 0,
            color,
            strategy,
            checker,
            checker_field,
            check_init,
            clinit: init.id,
            local,
            local_init,
            local_field,
            paint,
            paint_init,
            paint_field,
            set_size,
            size_bits,
            loader_field,
            message,
            guard: validate,
            setter_ref,
            setter: setter.id,
            initialize: initialize.id,
            owner: service.descriptor.clone(),
            name: initialize.name.clone(),
            signature: initialize.signature.clone(),
        })
    }

    pub(super) fn install(
        &mut self,
        start: &mut ProviderStart,
        slot: usize,
        edges: &mut early::Edges,
        lookup: &impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) -> Option<usize> {
        if slot + 5 > Discovery::MAX_METHODS
            || [LOCAL, PAINT, NPE, STRING]
                .iter()
                .any(|name| lookup(name).is_some())
            || self.classes.iter().any(|item| {
                !lookup(&item.owner).is_some_and(|(file, id, flags)| {
                    usize::from(file) == item.file && id == item.ty && flags as usize == item.access
                })
            })
        {
            return None;
        }
        let methods = self.methods.take()?;
        let allowance = methods.iter().map(|m| m.ops.len()).sum();
        for (n, m) in methods.iter().enumerate() {
            edges.trace(slot + n, &m.ops, None).ok()?;
        }
        self.slot = slot;
        start.methods.extend(methods.map(Some));
        Some(allowance)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_text_size_constant_preserves_bits_without_replacing_paint() {
        let load = |words: [u16; 2]| {
            let words = words.map(u16::to_le_bytes);
            let mut c = Cursor {
                words: &words,
                pc: 0,
                ops: Vec::new(),
                registers: 3,
                outs: 2,
                this: 2,
            };
            high_float(&mut c, 0)
        };
        assert_eq!(load([0x115, 0x4120]), Ok((1, 0x41200000)));
        for words in [
            [0x15, 0x4120],
            [0x215, 0x4120],
            [0x114, 0x4120],
            [0x115, 0x7f80],
            [0x115, 0x7fff],
            [0x115, 0xff00],
            [0x115, 0],
        ] {
            assert!(load(words).is_err());
        }
    }
}
