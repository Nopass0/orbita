//! Resolve the map implementation from the defining DEX. The only
//! executable branch at runtime owns a private, initially empty record.
//! Check exception ranges and collision/resize paths before linking any
//! of these methods, even though those paths cannot publish a node.
use super::super::control::Control;
use super::*;

#[path = "create_map_count.rs"]
mod count;
#[path = "create_map_put.rs"]
mod put;
#[path = "create_map_table.rs"]
mod table;

const THREAD: &str = "Ljava/lang/Thread;";
const NULL: &str = "Ljava/lang/NullPointerException;";
const LOCAL_RANDOM: &str = "Lj$/util/concurrent/ThreadLocalRandom;";
const CAS_INT: &str = "(Ljava/lang/Object;JII)Z";
const CAS_LONG: &str = "(Ljava/lang/Object;JJJ)Z";
const CAS_OBJECT: &str = "(Ljava/lang/Object;JLjava/lang/Object;Ljava/lang/Object;)Z";
const VOLATILE: &str = "(Ljava/lang/Object;J)Ljava/lang/Object;";
const PUT: &str = "(Ljava/lang/Object;Ljava/lang/Object;Z)Ljava/lang/Object;";

#[derive(Clone)]
pub(crate) struct Write {
    pub file: u16,
    pub put: Body,
    pub init: Body,
    pub read: Body,
    pub node: Body,
    pub swap: Body,
    pub count: Body,
    pub node_fields: [u16; 4],
    pub array: u16,
    pub counters: (u16, usize),
    pub tree: (u16, String),
    pub object: usize,
    pub cas_int: u16,
    pub cas_long: u16,
    pub cas_object: u16,
    pub volatile: usize,
}
impl Write {
    pub(crate) fn bodies(&self) -> [&Body; 6] {
        [
            &self.put,
            &self.init,
            &self.read,
            &self.node,
            &self.swap,
            &self.count,
        ]
    }
    pub(crate) fn keys(&self) -> [usize; 6] {
        self.bodies().map(|b| b.key(self.file))
    }
    pub(super) fn validate(&self, loader: &SignedClassPath, link: &Link) -> Result<()> {
        let get = link.search.as_ref().ok_or(Bad)?;
        let insert = get.insertion.as_ref().ok_or(Bad)?;
        if self.file != get.file
            || self.put.id as usize != insert.target
            || !loader.external_definition(THREAD)
            || !loader.external_definition(NULL)
            || link.owners.get(&self.tree.0) != Some(&self.tree.1)
            || self.counters.1 >= link.layout.map_fields
            || self.counters.1 == get.index
            || self.array == get.node
            || self.cas_int == self.cas_long
            || self.cas_int == self.cas_object
            || self.cas_long == self.cas_object
        {
            return Err(Bad);
        }
        Ok(())
    }
}

struct Types {
    node: String,
    array: String,
    tree: String,
    tree_node: String,
}

// Checked catch-all handlers for monitor release and sizeCtl cleanup.
// Accept only the single canonical catch-all shared by the exact ranges.
fn guarded<'a, 'b: 'a, 'c>(
    s: &'a mut Symbols<'b, 'c>,
    class: &DexClass,
    method: &DexMethod,
    shape: (usize, usize, usize, usize),
    ranges: &[(usize, usize)],
    handler: u16,
) -> Result<Decoder<'a, 'b, 'c>> {
    let d = s.d;
    let at = method.code_offset.ok_or(Bad)? + 16 + shape.3 * 2;
    let start = at + (shape.3 & 1) * 2;
    if start != at && d.u16(at)? != 0 {
        return Err(Bad);
    }
    for (i, &(begin, end)) in ranges.iter().enumerate() {
        let item = start + i * 8;
        if begin >= end
            || end > shape.3
            || d.word(item)? != begin
            || d.u16(item + 4)? != end - begin
            || d.u16(item + 6)? != 1
        {
            return Err(Bad);
        }
    }
    let mut p = start + 8 * ranges.len();
    let addr = usize::from(handler);
    if addr >= shape.3
        || d.leb(&mut p)? != 1
        || d.leb(&mut p)? != 0
        || d.leb(&mut p)? != addr
        || p != start + 8 * ranges.len() + 3 + usize::from(addr >= 128)
    {
        return Err(Bad);
    }
    Decoder::stream(s, class, method, shape, ranges.len(), p - at)
}

fn method<'a>(
    class: &'a DexClass,
    name: &str,
    signature: &str,
    access: usize,
) -> Result<&'a DexMethod> {
    let m = class.method(name, signature).ok_or(Bad)?;
    if m.access != access
        || m.direct != (access & 0x1000a != 0)
        || m.code_offset.is_none()
        || m.code_units == 0
    {
        return Err(Bad);
    }
    Ok(m)
}

fn same(actual: usize, expected: usize) -> Result<()> {
    if actual != expected {
        return Err(Bad);
    }
    Ok(())
}
fn field(c: &mut Decoder<'_, '_, '_>, op: u8, reg: u8, actor: u8, id: u16) -> Result<()> {
    let action = match op {
        0x52..=0x54 => Op::Startup(StartupOp::ReadMember {
            dst: reg,
            receiver: actor,
            field: id,
        }),
        0x59 | 0x5b => Op::Field {
            store: true,
            actor,
            register: reg,
            field: id,
        },
        _ => return Err(Bad),
    };
    c.fixed(u16::from_le_bytes([op, reg | actor << 4]), action)?;
    c.require(id)
}
fn read(c: &mut Decoder<'_, '_, '_>, opcode: u8, dst: u8, id: u16) -> Result<()> {
    c.fixed(
        u16::from_le_bytes([opcode, dst]),
        Op::Startup(StartupOp::ReadStatic {
            dst,
            field: id,
            opcode,
        }),
    )?;
    c.require(id)
}
fn range(
    c: &mut Decoder<'_, '_, '_>,
    first: u8,
    count: u8,
    name: &str,
    signature: &str,
) -> Result<u16> {
    c.require(u16::from_le_bytes([0x74, count]))?;
    let method = c.word()?;
    c.require(u16::from(first))?;
    let s = &mut c.symbols;
    let at = s.methods.at(usize::from(method))?;
    let (member, proto) = s.signature(at)?;
    if member != name || proto.descriptor != signature || s.ty(s.d.u16(at)?)? != ACCESS {
        return Err(Bad);
    }
    c.emit(Op::Startup(StartupOp::Range { first, method }));
    Ok(method)
}
fn math(c: &mut Decoder<'_, '_, '_>, operation: u8, dst: u8, left: u8, right: u8) -> Result<()> {
    c.fixed(
        u16::from_le_bytes([0x90 + operation, dst]),
        Op::Math {
            operation,
            dst,
            left,
            right,
        },
    )?;
    c.require(u16::from_le_bytes([left, right]))
}
fn literal(c: &mut Decoder<'_, '_, '_>, operation: u8, dst: u8, left: u8, right: i8) -> Result<()> {
    c.fixed(
        u16::from_le_bytes([0xd8 + operation, dst]),
        Op::Literal {
            operation,
            dst,
            left,
            right: i32::from(right),
        },
    )?;
    c.require(u16::from_le_bytes([left, right as u8]))
}
fn long(c: &mut Decoder<'_, '_, '_>, word: u16, op: Long) -> Result<()> {
    c.fixed(word, Op::Long(op))
}
pub(super) fn link(
    s: &mut Symbols<'_, '_>,
    class: &DexClass,
    record: &layout::Record,
    l: &Link,
) -> Result<Write> {
    let g = l.search.as_ref().ok_or(Bad)?;
    let insert = g.insertion.as_ref().ok_or(Bad)?;
    let owner = class.descriptor.strip_suffix(';').ok_or(Bad)?;
    let names = Types {
        node: alloc::format!("{owner}$Node;"),
        array: alloc::format!("[{owner}$Node;"),
        tree: alloc::format!("{owner}$TreeBin;"),
        tree_node: alloc::format!("{owner}$TreeNode;"),
    };
    let targets = &l.layout.targets;
    let control = record.member(s, "sizeCtl", 0xc2, "I")?;
    let base = record.member(s, "baseCount", 0xc2, "J")?;
    let transfer = record.member(s, "transferIndex", 0xc2, "I")?;
    for (actual, at) in [(control, 0), (base, 2), (transfer, 1)] {
        let target = targets.get(at).ok_or(Bad)?;
        if actual != (target.id, target.index) || target.owner != SELF {
            return Err(Bad);
        }
    }
    let counters = record.member(
        s,
        "counterCells",
        0xc2,
        &alloc::format!("[{owner}$CounterCell;"),
    )?;
    let (node, node_fields, object) = table::constructor(s, g, &names)?;
    let (init, array, cas_int) = table::init(s, class, l, g, &names)?;
    let (read, swap, volatile, cas_object) = table::buckets(s, class, l, g, &names)?;
    let (count, cas_long) = count::link(s, class, record, l, &names, counters.0, cas_int)?;
    let (put, tree) = put::link(s, class, g, &names, node_fields)?;
    same(usize::from(put.id), insert.target)?;
    Ok(Write {
        file: g.file,
        put,
        init,
        read,
        node,
        swap,
        count,
        node_fields,
        array,
        counters,
        tree: (tree, names.tree),
        object,
        cas_int,
        cas_long,
        cas_object,
        volatile,
    })
}
