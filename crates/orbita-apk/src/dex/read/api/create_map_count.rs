//! Decode addCount, including the contention path. An uncontended
//! baseCount update uses a checked wide pair in the map's own slots.
use super::*;

fn constant(
    c: &mut Decoder<'_, '_, '_>,
    link: &Link,
    owner: &str,
    dst: u8,
    name: &str,
) -> Result<()> {
    c.require(u16::from_le_bytes([0x60, dst]))?;
    let id = c.word()?;
    let s = &mut c.symbols;
    let d = s.d;
    let at = Table::read(d, 80, 8)?.at(usize::from(id))?;
    if !matches!(link.initial.get(&id), Some(StaticValue::Int(_)))
        || s.ty(d.u16(at)?)? != owner
        || s.ty(d.u16(at + 2)?)? != "I"
        || s.symbol(d.word(at + 4)?)? != name
    {
        return Err(Bad);
    }
    c.emit(Op::Startup(StartupOp::ReadStatic {
        dst,
        field: id,
        opcode: 0x60,
    }));
    Ok(())
}
fn sum(c: &mut Decoder<'_, '_, '_>, class: &DexClass) -> Result<()> {
    let id = method(class, "sumCount", "()J", 0x10)?.id;
    c.require(0x0174)?;
    c.require(id)?;
    c.require(23)?;
    c.emit(Op::Startup(StartupOp::Range {
        first: 23,
        method: id,
    }));
    c.fixed(0x0f0b, Op::WideResult(15))
}
pub(super) fn link(
    s: &mut Symbols<'_, '_>,
    class: &DexClass,
    record: &layout::Record,
    l: &Link,
    n: &Types,
    counters: u16,
    cas_int: u16,
) -> Result<(Body, u16)> {
    let m = method(class, "addCount", "(JI)V", 0x12)?;
    let next = record.member(s, "nextTable", 0xc2, &n.array)?.0;
    let map = &class.descriptor;
    let get = l.search.as_ref().ok_or(Bad)?;
    let targets = &l.layout.targets;
    let control = targets.first().ok_or(Bad)?;
    let base = targets.get(2).ok_or(Bad)?;
    let transfer = targets.get(1).ok_or(Bad)?;
    let cell = targets.get(4).ok_or(Bad)?;
    let mut c = Decoder::plain(s, class, m, (27, 4, 8, 188))?;
    let mut f = Control::default();
    c.fixed(0x0808, Op::Move(8, 23))?;
    c.require(23)?;
    long(&mut c, 0x0905, Long::Move(9, 24))?;
    c.require(24)?;
    c.fixed(0x0b02, Op::Move(11, 26))?;
    c.require(26)?;
    field(&mut c, 0x54, 0, 8, counters)?;
    c.fixed(0x0c07, Op::Move(12, 0))?;
    f.branch(&mut c, 0x0039, 29)?;
    read(&mut c, 0x62, 0, l.local_access)?;
    read(&mut c, 0x61, 2, base.destination)?;
    field(&mut c, 0x53, 4, 8, base.id)?;
    long(&mut c, 0x4d04, Long::Move(13, 4))?;
    long(&mut c, 0x069b, Long::Math(0, 6, 13, 9))?;
    c.require(0x090d)?;
    long(&mut c, 0x6f04, Long::Move(15, 6))?;
    c.fixed(0x0108, Op::Move(1, 23))?;
    c.require(23)?;
    let cas = range(&mut c, 0, 8, "compareAndSwapLong", CAS_LONG)?;
    c.fixed(0x000a, Op::Result(0))?;
    f.branch(&mut c, 0x0039, 77)?;
    f.mark(&c, 29)?;
    c.fixed(0x1012, Op::Const(0, 1))?;
    f.branch(&mut c, 0x0c38, 184)?;
    c.fixed(0xc121, Op::ArrayLength(1, 12))?;
    c.fixed(0x1212, Op::Const(2, 1))?;
    c.fixed(
        0x21b1,
        Op::Math {
            operation: 1,
            dst: 1,
            left: 1,
            right: 2,
        },
    )?;
    c.fixed(0x1301, Op::Move(3, 1))?;
    f.branch(&mut c, 0x013a, 184)?;
    c.invoke(0x71, &[], LOCAL_RANDOM, "getProbe", "()I")?;
    c.fixed(0x010a, Op::Result(1))?;
    c.fixed(
        0x31b5,
        Op::Math {
            operation: 5,
            dst: 1,
            left: 1,
            right: 3,
        },
    )?;
    c.fixed(0x0146, Op::GetObject(1, 12, 1))?;
    c.require(0x010c)?;
    c.fixed(0x1407, Op::Move(4, 1))?;
    f.branch(&mut c, 0x0138, 184)?;
    read(&mut c, 0x62, 13, l.local_access)?;
    read(&mut c, 0x61, 15, cell.destination)?;
    field(&mut c, 0x53, 5, 4, cell.id)?;
    long(&mut c, 0x1505, Long::Move(21, 5))?;
    c.require(5)?;
    long(&mut c, 0x139b, Long::Math(0, 19, 21, 9))?;
    c.require(0x0915)?;
    c.fixed(0x4e07, Op::Move(14, 4))?;
    long(&mut c, 0x1105, Long::Move(17, 5))?;
    c.require(5)?;
    same(
        usize::from(range(&mut c, 13, 8, "compareAndSwapLong", CAS_LONG)?),
        usize::from(cas),
    )?;
    c.fixed(0x010a, Op::Result(1))?;
    c.fixed(0x1001, Op::Move(0, 1))?;
    f.branch(&mut c, 0x0139, 70)?;
    f.jump(&mut c, 184, true)?;
    f.mark(&c, 70)?;
    f.branch(&mut c, 0x2b36, 73)?;
    c.fixed(0x000e, Op::Return(None))?;
    f.mark(&c, 73)?;
    sum(&mut c, class)?;
    f.mark(&c, 77)?;
    f.branch(&mut c, 0x0b3a, 183)?;
    f.mark(&c, 79)?;
    field(&mut c, 0x52, 0, 8, control.id)?;
    c.fixed(0x0601, Op::Move(6, 0))?;
    long(&mut c, 0x0081, Long::FromInt(0, 0))?;
    long(&mut c, 0x0231, Long::Compare(2, 15, 0))?;
    c.require(0x000f)?;
    f.branch(&mut c, 0x023a, 183)?;
    field(&mut c, 0x54, 0, 8, get.table)?;
    c.fixed(0x0707, Op::Move(7, 0))?;
    f.branch(&mut c, 0x0038, 183)?;
    c.fixed(0x7021, Op::ArrayLength(0, 7))?;
    c.fixed(0x0d01, Op::Move(13, 0))?;
    c.fixed(0x0115, Op::Const(1, 1 << 30))?;
    c.require(0x4000)?;
    f.branch(&mut c, 0x1035, 183)?;
    let stamp = c.invoke(0x71, &[13], map, "resizeStamp", "(I)I")?;
    same(
        stamp,
        usize::from(method(class, "resizeStamp", "(I)I", 0x18)?.id),
    )?;
    c.fixed(0x0e0a, Op::Result(14))?;
    f.branch(&mut c, 0x063b, 153)?;
    constant(&mut c, l, map, 0, "RESIZE_STAMP_SHIFT")?;
    math(&mut c, 10, 0, 6, 0)?;
    f.branch(&mut c, 0xe033, 183)?;
    literal(&mut c, 0, 0, 14, 1)?;
    f.branch(&mut c, 0x0632, 183)?;
    constant(&mut c, l, map, 0, "MAX_RESIZERS")?;
    c.fixed(
        0xe0b0,
        Op::Math {
            operation: 0,
            dst: 0,
            left: 0,
            right: 14,
        },
    )?;
    f.branch(&mut c, 0x0632, 183)?;
    field(&mut c, 0x54, 0, 8, next)?;
    c.fixed(0x0507, Op::Move(5, 0))?;
    f.branch(&mut c, 0x0038, 151)?;
    field(&mut c, 0x52, 0, 8, transfer.id)?;
    f.branch(&mut c, 0x003c, 129)?;
    f.jump(&mut c, 183, false)?;
    f.mark(&c, 129)?;
    read(&mut c, 0x62, 0, l.local_access)?;
    read(&mut c, 0x61, 2, control.destination)?;
    literal(&mut c, 0, 17, 6, 1)?;
    c.fixed(0x0108, Op::Move(1, 23))?;
    c.require(23)?;
    c.fixed(0x6401, Op::Move(4, 6))?;
    c.fixed(0x5b07, Op::Move(11, 5))?;
    c.fixed(0x0502, Op::Move(5, 17))?;
    c.require(17)?;
    same(
        usize::from(range(&mut c, 0, 6, "compareAndSwapInt", CAS_INT)?),
        usize::from(cas_int),
    )?;
    c.fixed(0x000a, Op::Result(0))?;
    f.branch(&mut c, 0x0038, 176)?;
    let transfer = alloc::format!("({}{})V", n.array, n.array);
    let transfer_id = c.invoke(0x70, &[8, 7, 11], map, "transfer", &transfer)?;
    same(
        transfer_id,
        usize::from(method(class, "transfer", &transfer, 0x12)?.id),
    )?;
    f.jump(&mut c, 176, false)?;
    f.mark(&c, 151)?;
    c.fixed(0x5b07, Op::Move(11, 5))?;
    f.jump(&mut c, 183, false)?;
    f.mark(&c, 153)?;
    read(&mut c, 0x62, 0, l.local_access)?;
    read(&mut c, 0x61, 2, control.destination)?;
    constant(&mut c, l, map, 1, "RESIZE_STAMP_SHIFT")?;
    math(&mut c, 8, 1, 14, 1)?;
    literal(&mut c, 0, 5, 1, 2)?;
    c.fixed(0x0108, Op::Move(1, 23))?;
    c.require(23)?;
    c.fixed(0x6401, Op::Move(4, 6))?;
    same(
        usize::from(range(&mut c, 0, 6, "compareAndSwapInt", CAS_INT)?),
        usize::from(cas_int),
    )?;
    c.fixed(0x000a, Op::Result(0))?;
    f.branch(&mut c, 0x0038, 176)?;
    c.fixed(0x0012, Op::Const(0, 0))?;
    same(
        c.invoke(0x70, &[8, 7, 0], map, "transfer", &transfer)?,
        transfer_id,
    )?;
    f.mark(&c, 176)?;
    sum(&mut c, class)?;
    c.fixed(0x0b02, Op::Move(11, 26))?;
    c.require(26)?;
    f.jump(&mut c, 79, false)?;
    f.mark(&c, 183)?;
    c.fixed(0x000e, Op::Return(None))?;
    f.mark(&c, 184)?;
    let full = c.invoke(0x70, &[8, 9, 10, 0], map, "fullAddCount", "(JZ)V")?;
    same(
        full,
        usize::from(method(class, "fullAddCount", "(JZ)V", 0x12)?.id),
    )?;
    c.fixed(0x000e, Op::Return(None))?;
    f.resolve(&mut c)?;
    Ok((c.finish(m)?, cas))
}
