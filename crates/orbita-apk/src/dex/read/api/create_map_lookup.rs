//! Bind get(Object) to the declared implementation on the map that was
//! constructed. Validate both the empty-table and populated-bucket paths.
use super::*;

#[derive(Clone)]
pub(crate) struct Lookup {
    pub file: u16,
    pub method: Body,
    pub hash: usize,
    pub equals: usize,
    pub spread: usize,
    pub helper: Option<Body>,
    pub insertion: Option<Insertion>,
    pub table: u16,
    pub index: usize,
    pub node: u16,
}

#[derive(Clone)]
pub(crate) struct Insertion {
    pub method: Body,
    pub target: usize,
}

// The application-facing interface belongs to the caller's DEX. Resolve
// the concrete method only on the map class that owns this exact table.
fn insertion(s: &mut Symbols<'_, '_>, class: &DexClass) -> Result<Insertion> {
    const PUT: &str = "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;";
    const VAL: &str = "(Ljava/lang/Object;Ljava/lang/Object;Z)Ljava/lang/Object;";
    let method = class.method("putIfAbsent", PUT).ok_or(Bad)?;
    if method.direct || method.access != 1 {
        return Err(Bad);
    }
    let mut c = Decoder::plain(s, class, method, (4, 3, 4, 6))?;
    c.fixed(0x1012, Op::Const(0, 1))?;
    let target = c.invoke(0x6e, &[1, 2, 3, 0], &class.descriptor, "putVal", VAL)?;
    if target != require_method(class, "putVal", VAL, 0x10, false)? {
        return Err(Bad);
    }
    c.fixed(0x000c, Op::Result(0))?;
    c.fixed(0x0011, Op::Return(Some(0)))?;
    Ok(Insertion {
        method: c.finish(method)?,
        target,
    })
}

impl Lookup {
    pub(crate) fn key(&self) -> usize {
        self.method.key(self.file)
    }
    pub(super) fn validate(&self, link: &Link, file: u16) -> Result<()> {
        if file != self.file
            || self.hash == self.spread
            || self
                .helper
                .as_ref()
                .is_some_and(|h| usize::from(h.id) != self.spread)
            || self.index >= link.layout.map_fields
            || link
                .layout
                .targets
                .iter()
                .any(|f| f.owner == SELF && (f.id == self.table || f.index == self.index))
            || !link.owners.contains_key(&self.node)
            || self.insertion.as_ref().is_some_and(|insert| {
                let ids = [usize::from(insert.method.id), insert.target];
                ids[0] == ids[1]
                    || ids.iter().any(|&id| {
                        [self.hash, self.spread, usize::from(self.method.id)].contains(&id)
                    })
            })
        {
            return Err(Bad);
        }
        Ok(())
    }
}

fn member(
    c: &mut Decoder<'_, '_, '_>,
    opcode: u8,
    dst: u8,
    receiver: u8,
    field: u16,
) -> Result<()> {
    c.fixed(
        u16::from_le_bytes([opcode, dst | receiver << 4]),
        Op::Startup(StartupOp::ReadMember {
            dst,
            receiver,
            field,
        }),
    )?;
    c.require(field)
}

fn branch(c: &mut Decoder<'_, '_, '_>, word: u16, delta: i16, target: u16) -> Result<()> {
    let [opcode, operands] = word.to_le_bytes();
    let (condition, left, right) = match opcode {
        0x32..=0x37 => (opcode - 0x32, operands & 15, Some(operands >> 4)),
        0x38..=0x3d => (opcode - 0x38, operands, None),
        _ => return Err(Bad),
    };
    c.fixed(
        word,
        Op::If {
            condition,
            left,
            right,
            target,
        },
    )?;
    c.require(delta as u16)
}

fn require_method(
    class: &DexClass,
    name: &str,
    signature: &str,
    access: usize,
    direct: bool,
) -> Result<usize> {
    let method = class.method(name, signature).ok_or(Bad)?;
    if method.access != access
        || method.direct != direct
        || method.code_offset.is_none()
        || method.code_units == 0
    {
        return Err(Bad);
    }
    Ok(usize::from(method.id))
}

fn spread_body(s: &mut Symbols<'_, '_>, class: &DexClass) -> Result<Body> {
    let method = class.method("spread", "(I)I").ok_or(Bad)?;
    if !method.direct || method.access != 0x18 {
        return Err(Bad);
    }
    let mut c = Decoder::plain(s, class, method, (3, 1, 0, 8))?;
    c.fixed(
        0x00e2,
        Op::Literal {
            operation: 10,
            dst: 0,
            left: 2,
            right: 16,
        },
    )?;
    c.require(0x1002)?;
    c.fixed(
        0x20b7,
        Op::Math {
            operation: 7,
            dst: 0,
            left: 0,
            right: 2,
        },
    )?;
    c.fixed(0x0114, Op::Const(1, i32::MAX))?;
    c.require(0xffff)?;
    c.require(0x7fff)?;
    c.fixed(
        0x10b5,
        Op::Math {
            operation: 5,
            dst: 0,
            left: 0,
            right: 1,
        },
    )?;
    c.fixed(0x000f, Op::Return(Some(0)))?;
    c.finish(method)
}

pub(super) fn link(
    s: &mut Symbols<'_, '_>,
    class: &DexClass,
    record: &layout::Record,
) -> Result<(Lookup, String)> {
    const GET: &str = "(Ljava/lang/Object;)Ljava/lang/Object;";
    let method = class.method("get", GET).ok_or(Bad)?;
    if method.access != 1 || method.direct {
        return Err(Bad);
    }
    let owner = &class.descriptor;
    let node_name = alloc::format!("{}$Node;", owner.strip_suffix(';').ok_or(Bad)?);
    let node_array = alloc::format!("[{node_name}");
    let (table, index) = record.member(s, "table", 0xc0, &node_array)?;
    let mut c = Decoder::plain(s, class, method, (10, 2, 3, 87))?;

    // Read the defining type from the later find(...) reference. It must
    // belong to this same DEX, even for the first access to an empty map.
    let find = c.symbols.methods.at(File(c.code).u16(2 * 52)?)?;
    let node = c.symbols.d.u16(find)? as u16;
    let (def, component) = lookup(c.symbols, class.file, node)?;
    if component.descriptor != node_name
        || component.parent.as_deref() != Some(OBJECT)
        || !matches!(component.access, 0 | 1)
        || component.instance_fields != 4
        || component.static_fields != 0
        || component.method("<clinit>", "()V").is_some()
    {
        return Err(Bad);
    }
    let fields = layout::Record::read(c.symbols, def, &component, NODES)?;
    let (hash_field, _) = fields.member(c.symbols, "hash", 0x10, "I")?;
    let (key, _) = fields.member(c.symbols, "key", 0x10, OBJECT)?;
    let (value, _) = fields.member(c.symbols, "val", 0x40, OBJECT)?;
    let (next, _) = fields.member(c.symbols, "next", 0x40, &node_name)?;
    let hash = c.invoke(0x6e, &[9], OBJECT, "hashCode", "()I")?;
    c.fixed(0x000a, Op::Result(0))?;
    let spread = c.invoke(0x71, &[0], owner, "spread", "(I)I")?;
    if spread != require_method(class, "spread", "(I)I", 0x18, true)? {
        return Err(Bad);
    }
    c.fixed(0x000a, Op::Result(0))?;
    member(&mut c, 0x54, 1, 8, table)?;
    c.fixed(0x1207, Op::Move(2, 1))?;
    c.fixed(0x0312, Op::Const(3, 0))?;
    branch(&mut c, 0x0138, 74, 50)?;
    c.fixed(0x2121, Op::ArrayLength(1, 2))?;
    c.fixed(0x1401, Op::Move(4, 1))?;
    branch(&mut c, 0x013d, 70, 50)?;
    c.fixed(
        0x01d8,
        Op::Literal {
            operation: 0,
            dst: 1,
            left: 4,
            right: -1,
        },
    )?;
    c.require(0xff04)?;
    c.fixed(
        0x01b5,
        Op::Math {
            operation: 5,
            dst: 1,
            left: 1,
            right: 0,
        },
    )?;
    let signature = alloc::format!("({node_array}I){node_name}");
    if c.invoke(0x71, &[2, 1], owner, "tabAt", &signature)?
        != require_method(class, "tabAt", &signature, 0x18, true)?
    {
        return Err(Bad);
    }
    c.fixed(0x010c, Op::Result(1))?;
    c.fixed(0x1507, Op::Move(5, 1))?;
    branch(&mut c, 0x0138, 60, 50)?;
    member(&mut c, 0x52, 1, 5, hash_field)?;
    c.fixed(0x1601, Op::Move(6, 1))?;
    branch(&mut c, 0x0133, 18, 29)?;
    member(&mut c, 0x54, 1, 5, key)?;
    c.fixed(0x1707, Op::Move(7, 1))?;
    branch(&mut c, 0x9132, 10, 27)?;
    branch(&mut c, 0x0738, 23, 36)?;
    let equals = c.invoke(0x6e, &[9, 7], OBJECT, "equals", "(Ljava/lang/Object;)Z")?;
    c.fixed(0x010a, Op::Result(1))?;
    branch(&mut c, 0x0138, 17, 36)?;
    member(&mut c, 0x54, 1, 5, value)?;
    c.fixed(0x0111, Op::Return(Some(1)))?;

    // The negative hash path searches a special node. The collision
    // branch advances one link and repeats the real equality checks.
    branch(&mut c, 0x063b, 12, 36)?;
    let signature = alloc::format!("(ILjava/lang/Object;){node_name}");
    if c.invoke(0x6e, &[5, 0, 9], &node_name, "find", &signature)?
        != require_method(&component, "find", &signature, 0, false)?
    {
        return Err(Bad);
    }
    c.fixed(0x010c, Op::Result(1))?;
    c.fixed(0x1707, Op::Move(7, 1))?;
    branch(&mut c, 0x0138, 4, 35)?;
    member(&mut c, 0x54, 3, 7, value)?;
    c.fixed(0x0311, Op::Return(Some(3)))?;
    member(&mut c, 0x54, 1, 5, next)?;
    c.fixed(0x1507, Op::Move(5, 1))?;
    branch(&mut c, 0x0138, 22, 50)?;
    member(&mut c, 0x52, 1, 5, hash_field)?;
    branch(&mut c, 0x0133, -7, 36)?;
    member(&mut c, 0x54, 1, 5, key)?;
    c.fixed(0x1707, Op::Move(7, 1))?;
    branch(&mut c, 0x9132, 10, 48)?;
    branch(&mut c, 0x0738, -14, 36)?;
    if c.invoke(0x6e, &[9, 7], OBJECT, "equals", "(Ljava/lang/Object;)Z")? != equals {
        return Err(Bad);
    }
    c.fixed(0x010a, Op::Result(1))?;
    branch(&mut c, 0x0138, -20, 36)?;
    member(&mut c, 0x54, 1, 5, value)?;
    c.fixed(0x0111, Op::Return(Some(1)))?;
    c.fixed(0x0311, Op::Return(Some(3)))?;
    if c.ops.len() != 51 {
        return Err(Bad);
    }
    Ok((
        Lookup {
            file: u16::try_from(class.file).map_err(|_| Bad)?,
            method: c.finish(method)?,
            helper: spread_body(s, class).ok(),
            insertion: insertion(s, class).ok(),
            hash,
            equals,
            spread,
            table,
            index,
            node,
        },
        node_name,
    ))
}
