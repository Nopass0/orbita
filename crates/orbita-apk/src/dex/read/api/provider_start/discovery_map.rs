//! Resolve a fast indexed map's protected virtual get and inherited put.
//! The linked-list and hash-table paths must refer to the same entry type.
use super::*;
#[path = "discovery_scan.rs"]
pub(super) mod scan;

const ENTRY_INTERFACE: &str = "Ljava/util/Map$Entry;";
const GET_VALUE: &str = "(Ljava/lang/Object;)Ljava/lang/Object;";
const PUT_VALUE: &str = "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;";

pub(crate) struct Append {
    methods: Option<[Method; 4]>,
    classes: [Local; 2],
    pub slot: usize,
    pub readers: Option<scan::Draft>,
    pub allowance: usize,
    pub lookup: u16,
    pub insert: u16,
    pub inherited: u16,
    pub table: u16,
    pub hash_get: u16,
    pub hash_put: u16,
    pub entry: u16,
    pub constructor: u16,
    pub count: u16,
    pub first: u16,
    pub last: u16,
    pub key: u16,
    pub value: u16,
    pub previous: u16,
    pub calculate: u16,
    pub owner: String,
    pub name: String,
    pub signature: String,
}

fn returned(c: &mut Cursor<'_>, expected: u8) -> Result<()> {
    reg(c.take(0x11)?, expected)?;
    c.ops.push(Op::Return(Some(expected)));
    Ok(())
}
fn store(c: &mut Cursor<'_>, opcode: u8, actor: u8, register: u8) -> Result<u16> {
    reg(c.take(opcode)?, register | (actor << 4))?;
    let field = c.next()?;
    c.ops.push(Op::Field {
        store: true,
        actor,
        register,
        field,
    });
    Ok(field)
}
fn entry_init(
    s: &mut Symbols<'_, '_>,
    class: &DexClass,
    m: &DexMethod,
    parent: u16,
    value: u16,
) -> Result<(Method, u16)> {
    let d = s.d;
    let at = m.code_offset.ok_or(Bad)?;
    if d.u16(at)? != 3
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
    if c.invoke(0x70, &[0])? != parent {
        return Err(Bad);
    }
    let key = store(&mut c, 0x5b, 0, 1)?;
    if store(&mut c, 0x5b, 0, 2)? != value {
        return Err(Bad);
    }
    done(&mut c)?;
    Ok((c.finish(3)?, key))
}
fn increment(c: &mut Cursor<'_>, field: u16) -> Result<()> {
    if c.take(0xd8)? != 1 || c.next()? != 0x0101 {
        return Err(Bad);
    }
    c.ops.push(Op::Literal {
        operation: 0,
        dst: 1,
        left: 1,
        right: 1,
    });
    if store(c, 0x59, c.this, 1)? != field {
        return Err(Bad);
    }
    Ok(())
}

impl Append {
    pub(super) fn capture(
        s: &mut Symbols<'_, '_>,
        map: &DexClass,
        def: usize,
        put: u16,
        count: u16,
        endpoints: [u16; 3],
        parent: u16,
        registry: &DexClass,
        calculate: u16,
        locate: &impl Fn(&str) -> Option<usize>,
    ) -> Result<Self> {
        let method = declared(map, put, &[1, 0x11])?;
        let mut c = Cursor::straight(s.d, map, method, 3, 3, 20)?;
        if c.this != 3 {
            return Err(Bad);
        }
        let lookup = c.invoke(0x6e, &[3, 4])?;
        let get = declared(map, lookup, &[4, 1, 0x11, 0x14])?;
        let entry_name = get
            .signature
            .strip_prefix("(Ljava/lang/Object;)")
            .ok_or(Bad)?;
        if get.direct || !valid_identifier(&get.name) || !inheritance::valid_base(entry_name) {
            return Err(Bad);
        }
        reg(c.result()?, 0)?;
        let absent = c.branch(0x38, 0)?;
        let (dst, value) = c.member(0x54, 0)?;
        reg(dst, 1)?;
        returned(&mut c, 1)?;
        c.target(absent)?;
        let (dst, table) = c.member(0x54, 3)?;
        reg(dst, 1)?;
        instance::Fields::read(s, map, def)?.take(s, table, 2, MAP)?;
        let insert = c.invoke(0x6e, &[3, 4, 5])?;
        reg(c.result()?, 2)?;
        let hash_put = c.public_call(s, 0x6e, &[1, 4, 2], MAP, "put", PUT_VALUE)?;
        reg(c.local_number(0)?, 1)?;
        returned(&mut c, 1)?;
        let root = c.finish(3)?;

        let mut c = Cursor::straight(s.d, map, get, 2, 2, 9)?;
        let this = c.this;
        read(&mut c, 0x54, 0, this, table)?;
        let hash_get = c.public_call(s, 0x6e, &[0, this + 1], MAP, "get", GET_VALUE)?;
        reg(c.result()?, 0)?;
        reg(c.take(0x1f)?, 0)?;
        let entry = c.next()?;
        if s.ty(entry as usize)? != entry_name {
            return Err(Bad);
        }
        c.ops.push(Op::Startup(StartupOp::Cast {
            object: 0,
            interface: entry,
        }));
        returned(&mut c, 0)?;
        let second = c.finish(2)?;

        let descriptor = map.parent.as_deref().ok_or(Bad)?;
        let (base_local, base) = definition(s, map, descriptor, locate)?;
        if !matches!(base.access, 1 | 0x401)
            || base.interfaces.len() != 1
            || base.interfaces[0] != ITERABLE
        {
            return Err(Bad);
        }
        let (name, proto) = s.signature(s.methods.at(insert as usize)?)?;
        if body::owner(s, insert)? != map.descriptor
            || !valid_identifier(&name)
            || proto.descriptor
                != alloc::format!("(Ljava/lang/Object;Ljava/lang/Object;){entry_name}")
            || map.method(&name, &proto.descriptor).is_some()
        {
            return Err(Bad);
        }
        let inherited = base.method(&name, &proto.descriptor).ok_or(Bad)?;
        if inherited.direct || !matches!(inherited.access, 1 | 4 | 0x11 | 0x14) {
            return Err(Bad);
        }
        let mut c = Cursor::straight(s.d, &base, inherited, 3, 3, 29)?;
        if c.this != 2 || allocation(&mut c)? != (0, entry) {
            return Err(Bad);
        }
        let constructor = c.invoke(0x70, &[0, 3, 4])?;
        let (entry_def, entry_local, item) = open(s, &base, constructor, true, locate)?;
        let init = declared(&item, constructor, &[0x10000, 0x10001, 0x10004])?;
        if entry_local.ty != entry
            || item.static_fields != 0
            || item.instance_fields != 4
            || item.interfaces.len() != 1
            || item.interfaces[0] != ENTRY_INTERFACE
            || item.methods.iter().any(|m| m.name == "<clinit>")
            || !callable(
                init,
                &item,
                &base,
                "(Ljava/lang/Object;Ljava/lang/Object;)V",
            )
        {
            return Err(Bad);
        }
        read(&mut c, 0x52, 1, 2, count)?;
        increment(&mut c, count)?;
        let (dst, last) = c.member(0x54, 2)?;
        reg(dst, 1)?;
        let append = c.branch(0x39, 1)?;
        let first = store(&mut c, 0x5b, 2, 0)?;
        if store(&mut c, 0x5b, 2, 0)? != last {
            return Err(Bad);
        }
        returned(&mut c, 0)?;
        c.target(append)?;
        let next = store(&mut c, 0x5b, 1, 0)?;
        read(&mut c, 0x54, 1, 2, last)?;
        let previous = store(&mut c, 0x5b, 0, 1)?;
        if store(&mut c, 0x5b, 2, 0)? != last {
            return Err(Bad);
        }
        returned(&mut c, 0)?;
        let third = c.finish(3)?;
        let (fourth, key) = entry_init(s, &item, init, parent, value)?;
        let mut fields = instance::Fields::read(s, &item, entry_def)?;
        for field in [key, value] {
            fields.take(s, field, 0x10, OBJECT)?;
        }
        for field in [next, previous] {
            fields.take(s, field, 0, entry_name)?;
        }
        let ordinal = locate(descriptor).ok_or(Bad)?;
        if ordinal >= s.d.word(96)? {
            return Err(Bad);
        }
        let base_def = s.d.word(100)? + 32 * ordinal;
        let mut fields = instance::Fields::read(s, &base, base_def)?;
        fields.take(s, count, 2, "I")?;
        fields.take(s, first, 0, entry_name)?;
        fields.take(s, last, 2, entry_name)?;
        let target = declared(registry, calculate, &[2])?;
        Ok(Self {
            methods: Some([root, second, third, fourth]),
            classes: [base_local, entry_local],
            readers: scan::Draft::capture(s, map, &base, &item, [first, last, value], endpoints)
                .ok(),
            slot: 0,
            allowance: 0,
            lookup,
            insert,
            inherited: inherited.id,
            table,
            hash_get,
            hash_put,
            entry,
            constructor,
            count,
            first,
            last,
            key,
            value,
            previous,
            calculate,
            owner: registry.descriptor.clone(),
            name: target.name.clone(),
            signature: target.signature.clone(),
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
            || [ENTRY_INTERFACE, MAP, OBJECT, ITERABLE]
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
