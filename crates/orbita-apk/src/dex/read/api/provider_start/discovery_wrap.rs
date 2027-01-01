//! Follow an ObserverWithState constructor into the signed adapter factory.
//! Resolve the listener interfaces from class definitions and check both
//! generated and reflective fallbacks before compiling the branch table.
use super::*;

pub(crate) struct Wrap {
    methods: Option<[Method; 4]>,
    classes: Vec<Local>,
    pub slot: usize,
    pub allowance: usize,
    pub parent: u16,
    pub clinit: u16,
    pub factory: u16,
    pub caches: [u16; 2],
    pub constants: [(u16, i32); 2],
    pub hashmap: u16,
    pub create_map: u16,
    pub interfaces: Vec<u16>,
    pub event: u16,
    pub full: u16,
    pub adapter: u16,
    pub constructor: u16,
    pub captures: [u16; 2],
    pub fields: [u16; 2],
    pub put: u16,
    pub map: String,
    pub name: String,
    pub signature: String,
}

fn store(c: &mut Cursor<'_>, register: u8) -> Result<u16> {
    if c.take(0x5b)? != register | (c.this << 4) {
        return Err(Bad);
    }
    let field = c.next()?;
    c.ops.push(Op::Field {
        store: true,
        actor: c.this,
        register,
        field,
    });
    Ok(field)
}

fn copied_cast(c: &mut Cursor<'_>, dst: u8, interface: u16) -> Result<()> {
    if c.take(7)? != dst | (c.this << 4) {
        return Err(Bad);
    }
    c.ops.push(Op::Move(dst, c.this));
    cast(c, dst, interface)
}

fn test(c: &mut Cursor<'_>, dst: u8) -> Result<u16> {
    if c.take(0x20)? != dst | (c.this << 4) {
        return Err(Bad);
    }
    let interface = c.next()?;
    c.ops.push(Op::Startup(StartupOp::Implements {
        dst,
        object: c.this,
        interface,
    }));
    Ok(interface)
}

fn returned(c: &mut Cursor<'_>, src: u8) -> Result<()> {
    reg(c.take(0x11)?, src)?;
    c.ops.push(Op::Return(Some(src)));
    Ok(())
}

fn base(c: &mut Cursor<'_>, s: &mut Symbols<'_, '_>) -> Result<u16> {
    c.public_call(s, 0x70, &[c.this], OBJECT, "<init>", "()V")
}

fn branch(c: &mut Cursor<'_>, opcode: u8, left: u8, right: u8) -> Result<(usize, usize)> {
    let pc = c.pc;
    if !matches!(opcode, 0x33 | 0x35) || c.take(opcode)? != left | (right << 4) {
        return Err(Bad);
    }
    let off = c.next()? as i16;
    if off <= 0 {
        return Err(Bad);
    }
    c.ops.push(Op::If {
        condition: opcode - 0x32,
        left,
        right: Some(right),
        target: 0,
    });
    Ok((c.ops.len() - 1, pc + off as usize))
}

fn caches(
    s: &mut Symbols<'_, '_>,
    owner: &DexClass,
    def: usize,
) -> Result<([u16; 2], [(u16, i32); 2])> {
    let d = s.d;
    let mut data = d.word(def + 24)?;
    let mut values = d.word(def + 28)?;
    if !owner.interfaces.is_empty()
        || owner.static_fields != 4
        || owner.instance_fields != 0
        || data == 0
        || values == 0
        || d.leb(&mut data)? != 4
        || d.leb(&mut data)? != 0
        || d.leb(&mut values)? != 2
    {
        return Err(Bad);
    }
    d.leb(&mut data)?;
    d.leb(&mut data)?;
    let fields = Table::read(d, 80, 8)?;
    let mut constants = [(0, 0); 2];
    let mut maps = [0; 2];
    let mut id = 0;
    let mut names = BTreeSet::new();
    for n in 0..4 {
        id = next_id(d, &mut data, id, n)?;
        let row = fields.at(id)?;
        let access = d.leb(&mut data)?;
        let name = s.symbol(d.word(row + 4)?)?;
        let ty = s.ty(d.u16(row + 2)?)?;
        if d.u16(row)? != d.word(def)? || !valid_identifier(&name) || !names.insert(name) {
            return Err(Bad);
        }
        let field = u16::try_from(id).map_err(|_| Bad)?;
        if n < 2 {
            let pair = d.at(values, 2)?;
            if access != 0x1a || ty != "I" || pair[0] != 4 {
                return Err(Bad);
            }
            constants[n] = (field, i32::from(pair[1] as i8));
            values += 2;
        } else {
            if access != 0xa || ty != TABLE {
                return Err(Bad);
            }
            maps[n - 2] = field;
        }
    }
    Ok((maps, constants))
}

fn class_init(
    s: &mut Symbols<'_, '_>,
    owner: &DexClass,
    maps: [u16; 2],
) -> Result<(Method, u16, u16, u16)> {
    let init = owner.method("<clinit>", "()V").ok_or(Bad)?;
    if !init.direct || init.access != 0x10008 {
        return Err(Bad);
    }
    let mut c = Cursor::straight(s.d, owner, init, 0, 1, 15)?;
    let (dst, kind, ctor) = c.new_object(s, MAP)?;
    c.store_shared(dst, maps[0])?;
    let (dst, second, other) = c.new_object(s, MAP)?;
    if kind != second || ctor != other {
        return Err(Bad);
    }
    c.store_shared(dst, maps[1])?;
    done(&mut c)?;
    Ok((c.finish(0)?, init.id, kind, ctor))
}

fn adapter_init(
    s: &mut Symbols<'_, '_>,
    class: &DexClass,
    def: usize,
    m: &DexMethod,
    types: [&str; 2],
    parent: u16,
) -> Result<(Method, [u16; 2])> {
    let d = s.d;
    let at = m.code_offset.ok_or(Bad)?;
    if class.instance_fields != 2
        || class.static_fields != 0
        || class.methods.iter().any(|m| m.name == "<clinit>")
        || d.u16(at)? != 3
        || d.u16(at + 2)? != 3
        || d.u16(at + 4)? != 1
        || d.u16(at + 6)? != 0
        || d.word(at + 12)? != 8
        || m.code_units != 8
    {
        return Err(Bad);
    }
    isolated(class, m, at + 32)?;
    let mut c = Cursor {
        words: d.at(at + 16, 16)?.as_chunks::<2>().0,
        pc: 0,
        ops: Vec::new(),
        registers: 3,
        this: 0,
        outs: 1,
    };
    let mut remaining = instance::Fields::read(s, class, def)?;
    if base(&mut c, s)? != parent {
        return Err(Bad);
    }
    let mut ids = [0; 2];
    for (n, ty) in types.into_iter().enumerate() {
        ids[n] = remaining.take(s, store(&mut c, n as u8 + 1)?, 0x12, ty)?;
    }
    done(&mut c)?;
    Ok((c.finish(3)?, ids))
}

fn size(c: &mut Cursor<'_>, s: &mut Symbols<'_, '_>, dst: u8) -> Result<()> {
    c.public_call(s, 0x72, &[4], LIST, "size", "()I")?;
    reg(c.local(0xa)?, dst)?;
    c.ops.push(Op::Result(dst));
    Ok(())
}

fn typed_cast(c: &mut Cursor<'_>, s: &mut Symbols<'_, '_>, dst: u8, ty: &str) -> Result<()> {
    if c.take(0x1f)? != dst {
        return Err(Bad);
    }
    let interface = c.next()?;
    if s.ty(interface as usize)? != ty {
        return Err(Bad);
    }
    c.ops.push(Op::Startup(StartupOp::Cast {
        object: dst,
        interface,
    }));
    Ok(())
}

fn generated(c: &mut Cursor<'_>, s: &mut Symbols<'_, '_>, pos: u8, dst: u8) -> Result<u16> {
    c.public_call(s, 0x72, &[4, pos], LIST, "get", "(I)Ljava/lang/Object;")?;
    reg(c.result()?, dst)?;
    typed_cast(c, s, dst, CONSTRUCTOR)?;
    let method = c.invoke(0x71, &[dst, 8])?;
    reg(c.result()?, dst)?;
    Ok(method)
}

fn fallback(
    s: &mut Symbols<'_, '_>,
    c: &mut Cursor<'_>,
    owner: &DexClass,
    cache: u16,
    classes: &mut Vec<Local>,
    locate: &impl Fn(&str) -> Option<usize>,
) -> Result<()> {
    c.public_call(s, 0x6e, &[8], OBJECT, "getClass", "()Ljava/lang/Class;")?;
    reg(c.result()?, 2)?;
    let check = c.invoke(0x71, &[2])?;
    let m = declared(owner, check, &[0xa, 8, 9])?;
    if !m.direct || m.signature != "(Ljava/lang/Class;)I" || !valid_identifier(&m.name) {
        return Err(Bad);
    }
    reg(c.local(0xa)?, 3)?;
    c.ops.push(Op::Result(3));
    reg(c.local_number(2)?, 4)?;
    let reflect = branch(c, 0x33, 3, 4)?;
    reg(c.read_shared(cache)?, 4)?;
    c.public_call(
        s,
        0x72,
        &[4, 2],
        TABLE,
        "get",
        "(Ljava/lang/Object;)Ljava/lang/Object;",
    )?;
    reg(c.result()?, 4)?;
    typed_cast(c, s, 4, LIST)?;
    size(c, s, 5)?;
    reg(c.local_number(1)?, 6)?;
    let plural = branch(c, 0x33, 5, 6)?;
    reg(c.local_number(0)?, 5)?;
    let create = generated(c, s, 5, 5)?;
    let m = declared(owner, create, &[0xa, 8, 9])?;
    let generated_type = m
        .signature
        .strip_prefix("(Ljava/lang/reflect/Constructor;Ljava/lang/Object;)")
        .ok_or(Bad)?;
    if !m.direct || !valid_identifier(&m.name) || !inheritance::valid_base(generated_type) {
        return Err(Bad);
    }
    let mut build =
        |c: &mut Cursor<'_>, s: &mut Symbols<'_, '_>, dst: u8, src: u8, ty: &str| -> Result<()> {
            let (register, kind) = allocation(c)?;
            reg(register, dst)?;
            let id = c.invoke(0x70, &[dst, src])?;
            let (_, local, class) = open(s, owner, id, true, locate)?;
            let ctor = declared(&class, id, &[0x10000, 0x10001, 0x10004])?;
            if local.ty != kind || !callable(ctor, &class, owner, &alloc::format!("({ty})V")) {
                return Err(Bad);
            }
            classes.push(local);
            returned(c, dst)
        };
    build(c, s, 6, 5, generated_type)?;
    c.target(plural)?;
    size(c, s, 5)?;
    let array = alloc::format!("[{generated_type}");
    reg(c.reference_array(s, 5, &array, &[4, 8])?, 5)?;
    reg(c.local_number(0)?, 6)?;
    let head = (c.ops.len(), c.pc);
    size(c, s, 7)?;
    let finish = branch(c, 0x35, 6, 7)?;
    if generated(c, s, 6, 7)? != create {
        return Err(Bad);
    }
    c.array_value(7, 5, 6)?;
    if c.take(0xd8)? != 6 || c.next()? != 0x0106 {
        return Err(Bad);
    }
    c.ops.push(Op::Literal {
        operation: 0,
        dst: 6,
        left: 6,
        right: 1,
    });
    c.back(head)?;
    c.target(finish)?;
    build(c, s, 6, 5, &array)?;
    c.target(reflect)?;
    build(c, s, 4, 8, OBJECT)
}

impl Wrap {
    pub(super) fn capture(
        s: &mut Symbols<'_, '_>,
        wrapper: &DexClass,
        def: usize,
        init: &DexMethod,
        state: &str,
        state_field: u16,
        marker: &str,
        types: &[Local],
        map: &DexClass,
        put: u16,
        locate: &impl Fn(&str) -> Option<usize>,
    ) -> Result<Self> {
        if wrapper.instance_fields != 2 {
            return Err(Bad);
        }
        let mut c = Cursor::straight(s.d, wrapper, init, 3, 1, 12)?;
        let parent = base(&mut c, s)?;
        let factory = c.invoke(0x71, &[c.this + 1])?;
        let (owner_def, owner_local, owner) = open(s, wrapper, factory, true, locate)?;
        let get = declared(&owner, factory, &[8, 9, 0x18, 0x19])?;
        let result = get
            .signature
            .strip_prefix("(Ljava/lang/Object;)")
            .ok_or(Bad)?;
        if !get.direct
            || !valid_identifier(&get.name)
            || !inheritance::valid_base(result)
            || get.access & 1 == 0 && !same_package(&owner.descriptor, &wrapper.descriptor)
        {
            return Err(Bad);
        }
        let dst = c.result()?;
        let callback = store(&mut c, dst)?;
        let input = c.this + 2;
        if store(&mut c, input)? != state_field {
            return Err(Bad);
        }
        let mut fields = instance::Fields::read(s, wrapper, def)?;
        fields.take(s, callback, 0, result)?;
        fields.take(s, state_field, 0, state)?;
        done(&mut c)?;
        let prepare = c.finish(3)?;
        let (cache_fields, constants) = caches(s, &owner, owner_def)?;
        let (begin, clinit, hashmap, create_map) = class_init(s, &owner, cache_fields)?;
        let mut c = Cursor::straight(s.d, &owner, get, 1, 3, 121)?;
        if c.this != 8 {
            return Err(Bad);
        }
        let event = test(&mut c, 0)?;
        let full = test(&mut c, 1)?;
        let interfaces = types
            .iter()
            .filter(|v| v.access & 0x200 != 0)
            .map(|v| v.ty)
            .collect::<Vec<_>>();
        if !interfaces.contains(&full) || interfaces.contains(&event) {
            return Err(Bad);
        }
        let full_name = s.ty(full as usize)?;
        if !same_package(&owner.descriptor, &full_name) {
            return Err(Bad);
        }
        let (event_local, event_class) = definition(s, &owner, result, locate)?;
        if event_local.ty != event
            || event_class.access != 0x601
            || event_class.static_fields != 0
            || event_class.instance_fields != 0
            || event_class.interfaces.len() != 1
            || event_class.interfaces[0] != marker
            || event_class.methods.len() != 1
            || event_class.methods.iter().any(|m| {
                m.direct
                    || m.access != 0x401
                    || m.code_offset.is_some()
                    || !valid_identifier(&m.name)
            })
        {
            return Err(Bad);
        }
        let no_event = c.branch(0x38, 0)?;
        let no_full = c.branch(0x38, 1)?;
        let (dst, adapter) = allocation(&mut c)?;
        reg(dst, 2)?;
        copied_cast(&mut c, 3, full)?;
        copied_cast(&mut c, 4, event)?;
        let constructor = c.invoke(0x70, &[2, 3, 4])?;
        let (adapter_def, adapter_local, implementation) =
            open(s, &owner, constructor, true, locate)?;
        let ctor = declared(&implementation, constructor, &[0x10000, 0x10001, 0x10004])?;
        if adapter_local.ty != adapter
            || implementation.interfaces.len() != 1
            || implementation.interfaces[0] != result
            || !callable(
                ctor,
                &implementation,
                &owner,
                &alloc::format!("({full_name}{result})V"),
            )
        {
            return Err(Bad);
        }
        let declaration = &event_class.methods[0];
        let callback_body = implementation
            .method(&declaration.name, &declaration.signature)
            .ok_or(Bad)?;
        if callback_body.direct
            || !matches!(callback_body.access, 1 | 0x11)
            || callback_body.code_offset.is_none()
        {
            return Err(Bad);
        }
        let (adapt, captures) = adapter_init(
            s,
            &implementation,
            adapter_def,
            ctor,
            [&full_name, result],
            parent,
        )?;
        returned(&mut c, 2)?;
        c.target(no_event)?;
        c.target(no_full)?;
        let not_full = c.branch(0x38, 1)?;
        if allocation(&mut c)? != (2, adapter) {
            return Err(Bad);
        }
        copied_cast(&mut c, 3, full)?;
        reg(c.local_number(0)?, 4)?;
        if c.invoke(0x70, &[2, 3, 4])? != constructor {
            return Err(Bad);
        }
        returned(&mut c, 2)?;
        c.target(not_full)?;
        let neither = c.branch(0x38, 0)?;
        copied_cast(&mut c, 2, event)?;
        returned(&mut c, 2)?;
        c.target(neither)?;
        let mut classes = vec![owner_local, event_local, adapter_local];
        fallback(s, &mut c, &owner, cache_fields[1], &mut classes, locate)?;
        let put_method = declared(map, put, &[1, 0x11])?;
        Ok(Self {
            methods: Some([prepare, begin, c.finish(1)?, adapt]),
            classes,
            slot: 0,
            allowance: 0,
            parent,
            clinit,
            factory,
            caches: cache_fields,
            constants,
            hashmap,
            create_map,
            interfaces,
            event,
            full,
            adapter,
            constructor,
            captures,
            fields: [callback, state_field],
            put,
            map: map.descriptor.clone(),
            name: put_method.name.clone(),
            signature: put_method.signature.clone(),
        })
    }
    pub(super) fn install(
        &mut self,
        start: &mut ProviderStart,
        slot: usize,
        edges: &mut early::Edges,
        lookup: &impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) -> Option<()> {
        if slot + 4 > Discovery::MAX_METHODS
            || [MAP, LIST, TABLE, OBJECT, CLASS, CONSTRUCTOR]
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
        for (index, m) in methods.iter().enumerate() {
            edges.trace(slot + index, &m.ops, None).ok()?;
        }
        self.slot = slot;
        self.allowance = methods.iter().map(|m| m.ops.len()).sum();
        start.methods.extend(methods.map(Some));
        Some(())
    }
}
