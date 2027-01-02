//! Bind the table helpers, including every range operand. The array
//! element type, constructor and cast must agree with the get() path.
use super::*;

pub(super) fn constructor(
    s: &mut Symbols<'_, '_>,
    get: &Lookup,
    n: &Types,
) -> Result<(Body, [u16; 4], usize)> {
    let (def, node) = lookup(s, usize::from(get.file), get.node)?;
    if node.descriptor != n.node || node.parent.as_deref() != Some(OBJECT) {
        return Err(Bad);
    }
    let record = layout::Record::read(s, def, &node, NODES)?;
    let fields = [
        record.member(s, "hash", 0x10, "I")?.0,
        record.member(s, "key", 0x10, OBJECT)?.0,
        record.member(s, "val", 0x40, OBJECT)?.0,
        record.member(s, "next", 0x40, &n.node)?.0,
    ];
    let init = alloc::format!("(I{OBJECT}{OBJECT}{})V", n.node);
    let m = method(&node, "<init>", &init, 0x10000)?;
    let mut c = Decoder::plain(s, &node, m, (5, 5, 1, 12))?;
    let object = c.invoke(0x70, &[0], OBJECT, "<init>", "()V")?;
    for (i, id) in fields.iter().copied().enumerate() {
        field(&mut c, if i == 0 { 0x59 } else { 0x5b }, 1 + i as u8, 0, id)?;
    }
    c.fixed(0x000e, Op::Return(None))?;
    Ok((c.finish(m)?, fields, object))
}

pub(super) fn init(
    s: &mut Symbols<'_, '_>,
    class: &DexClass,
    link: &Link,
    get: &Lookup,
    n: &Types,
) -> Result<(Body, u16, u16)> {
    let control = link.layout.targets.first().ok_or(Bad)?;
    let m = method(class, "initTable", &alloc::format!("(){}", n.array), 0x12)?;
    let mut c = guarded(s, class, m, (10, 1, 6, 63), &[(30, 49)], 58)?;
    let mut flow = Control::default();
    flow.mark(&c, 0)?;
    field(&mut c, 0x54, 0, 9, get.table)?;
    c.fixed(0x0107, Op::Move(1, 0))?;
    flow.branch(&mut c, 0x0038, 8)?;
    c.fixed(0x1021, Op::ArrayLength(0, 1))?;
    flow.branch(&mut c, 0x0039, 57)?;
    flow.mark(&c, 8)?;
    field(&mut c, 0x52, 0, 9, control.id)?;
    c.fixed(0x0801, Op::Move(8, 0))?;
    flow.branch(&mut c, 0x003b, 17)?;
    c.invoke(0x71, &[], THREAD, "yield", "()V")?;
    flow.jump(&mut c, 0, false)?;
    flow.mark(&c, 17)?;
    read(&mut c, 0x62, 2, link.local_access)?;
    read(&mut c, 0x61, 4, control.destination)?;
    c.fixed(0xf712, Op::Const(7, -1))?;
    c.fixed(0x9307, Op::Move(3, 9))?;
    c.fixed(0x8601, Op::Move(6, 8))?;
    let cas = range(&mut c, 2, 6, "compareAndSwapInt", CAS_INT)?;
    c.fixed(0x000a, Op::Result(0))?;
    flow.branch(&mut c, 0x0038, 62)?;
    field(&mut c, 0x54, 0, 9, get.table)?;
    c.fixed(0x0107, Op::Move(1, 0))?;
    flow.branch(&mut c, 0x0038, 38)?;
    c.fixed(0x1021, Op::ArrayLength(0, 1))?;
    flow.branch(&mut c, 0x0039, 53)?;
    flow.mark(&c, 38)?;
    flow.branch(&mut c, 0x083d, 42)?;
    c.fixed(0x8001, Op::Move(0, 8))?;
    flow.jump(&mut c, 44, false)?;
    flow.mark(&c, 42)?;
    c.fixed(0x0013, Op::Const(0, 16))?;
    c.require(16)?;
    flow.mark(&c, 44)?;
    c.fixed(0x0223, Op::NewArray(2, 0))?;
    let array = c.word()?;
    if c.symbols.ty(usize::from(array))? != n.array {
        return Err(Bad);
    }
    c.fixed(0x2107, Op::Move(1, 2))?;
    field(&mut c, 0x5b, 2, 9, get.table)?;
    literal(&mut c, 10, 3, 0, 2)?;
    math(&mut c, 1, 8, 0, 3)?;
    flow.mark(&c, 53)?;
    field(&mut c, 0x59, 8, 9, control.id)?;
    c.fixed(0, Op::Nop)?;
    c.fixed(0, Op::Nop)?;
    flow.mark(&c, 57)?;
    c.fixed(0x0111, Op::Return(Some(1)))?;
    let handler = c.ops.len();
    c.fixed(0x000d, Op::Startup(StartupOp::Catch(0)))?;
    field(&mut c, 0x59, 8, 9, control.id)?;
    c.fixed(0x0027, Op::Startup(StartupOp::Throw(0, 61)))?;
    flow.mark(&c, 62)?;
    flow.jump(&mut c, 0, false)?;
    flow.resolve(&mut c)?;
    let mut body = c.finish(m)?;
    body.handler = Some(handler);
    Ok((body, array, cas))
}

pub(super) fn buckets(
    s: &mut Symbols<'_, '_>,
    class: &DexClass,
    link: &Link,
    get: &Lookup,
    n: &Types,
) -> Result<(Body, Body, usize, u16)> {
    let m = method(
        class,
        "tabAt",
        &alloc::format!("({}I){}", n.array, n.node),
        0x18,
    )?;
    let mut c = Decoder::plain(s, class, m, (7, 2, 4, 16))?;
    read(&mut c, 0x62, 0, link.local_access)?;
    long(&mut c, 0x6181, Long::FromInt(1, 6))?;
    read(&mut c, 0x60, 3, link.layout.shift_field)?;
    long(&mut c, 0x31c3, Long::Math(8, 1, 1, 3))?;
    read(&mut c, 0x61, 3, link.layout.base_field)?;
    long(&mut c, 0x31bb, Long::Math(0, 1, 1, 3))?;
    let volatile = c.invoke(0x6e, &[0, 5, 1, 2], ACCESS, "getObjectVolatile", VOLATILE)?;
    c.fixed(0x000c, Op::Result(0))?;
    if c.cast(0, &n.node)? != get.node {
        return Err(Bad);
    }
    c.fixed(0x0011, Op::Return(Some(0)))?;
    let fetch = c.finish(m)?;

    let m = method(
        class,
        "casTabAt",
        &alloc::format!("({}I{}{})Z", n.array, n.node, n.node),
        0x18,
    )?;
    let mut c = Decoder::plain(s, class, m, (10, 4, 6, 18))?;
    read(&mut c, 0x62, 0, link.local_access)?;
    long(&mut c, 0x7181, Long::FromInt(1, 7))?;
    read(&mut c, 0x60, 3, link.layout.shift_field)?;
    long(&mut c, 0x31c3, Long::Math(8, 1, 1, 3))?;
    read(&mut c, 0x61, 3, link.layout.base_field)?;
    long(&mut c, 0x13bb, Long::Math(0, 3, 3, 1))?;
    c.fixed(0x6107, Op::Move(1, 6))?;
    long(&mut c, 0x3204, Long::Move(2, 3))?;
    c.fixed(0x8407, Op::Move(4, 8))?;
    c.fixed(0x9507, Op::Move(5, 9))?;
    let cas = range(&mut c, 0, 6, "compareAndSwapObject", CAS_OBJECT)?;
    c.fixed(0x000a, Op::Result(0))?;
    c.fixed(0x000f, Op::Return(Some(0)))?;
    Ok((fetch, c.finish(m)?, volatile, cas))
}
