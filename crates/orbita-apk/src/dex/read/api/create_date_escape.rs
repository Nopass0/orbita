//! Check all literal escaping branches before dispatching the forwarding
//! call. The two-key sparse payload lies beyond the last instruction.
use super::*;
const QUOTES: [(u8, usize); 2] = [(39, 48), (92, 20)];

pub(super) fn link(
    s: &mut Symbols<'_, '_>,
    class: &DexClass,
    copy: &DexClass,
    select: &selector::Selector,
    signature: &str,
    append: usize,
    labels: &mut Vec<(u32, String)>,
) -> Result<(Body, Body, Body, usize)> {
    let owner = &class.descriptor;
    let m = method(class, "escapeRegex", ESCAPE, 0xa)?;
    let mut c = Decoder::plain(s, class, m, (6, 3, 2, 86))?;
    let mut flow = Control::default();
    let length = |c: &mut Decoder<'_, '_, '_>, dst: u8| -> Result<()> {
        same(
            c.invoke(0x6e, &[4], STRING, "length", "()I")?,
            select.length,
        )?;
        c.fixed(u16::from_le_bytes([0x0a, dst]), Op::Result(dst))
    };
    let read = |c: &mut Decoder<'_, '_, '_>| -> Result<()> {
        same(
            c.invoke(0x6e, &[4, 0], STRING, "charAt", "(I)C")?,
            select.char_at,
        )?;
        c.fixed(0x010a, Op::Result(1))
    };
    let advance = |c: &mut Decoder<'_, '_, '_>| -> Result<()> {
        c.fixed(
            0x00d8,
            Op::Literal {
                operation: 0,
                dst: 0,
                left: 0,
                right: 1,
            },
        )?;
        c.require(0x0100)
    };
    c.constant(0, false, labels)?;
    same(c.invoke(0x6e, &[3, 0], BUILDER, "append", APPEND)?, append)?;
    c.fixed(0x0012, Op::Const(0, 0))?;
    flow.mark(&c, 6)?;
    length(&mut c, 1)?;
    flow.branch(&mut c, 0x1035, 69)?;
    read(&mut c)?;
    flow.sparse(&mut c, 1, 76, &QUOTES)?;
    flow.jump(&mut c, 63, false)?;
    flow.mark(&c, 20)?;
    advance(&mut c)?;
    length(&mut c, 2)?;
    flow.branch(&mut c, 0x2033, 29)?;
    flow.jump(&mut c, 63, false)?;
    flow.mark(&c, 29)?;
    let character = c.invoke(
        0x6e,
        &[3, 1],
        BUILDER,
        "append",
        "(C)Ljava/lang/StringBuilder;",
    )?;
    read(&mut c)?;
    c.fixed(0x0213, Op::Const(2, 69))?;
    c.require(69)?;
    flow.branch(&mut c, 0x2133, 63)?;
    c.constant(2, false, labels)?;
    same(c.invoke(0x6e, &[3, 2], BUILDER, "append", APPEND)?, append)?;
    c.fixed(0x0113, Op::Const(1, 81))?;
    c.require(81)?;
    flow.jump(&mut c, 63, false)?;
    flow.mark(&c, 48)?;
    flow.branch(&mut c, 0x0538, 63)?;
    advance(&mut c)?;
    length(&mut c, 2)?;
    flow.branch(&mut c, 0x2033, 59)?;
    c.fixed(0x0311, Op::Return(Some(3)))?;
    flow.mark(&c, 59)?;
    read(&mut c)?;
    flow.mark(&c, 63)?;
    same(
        c.invoke(
            0x6e,
            &[3, 1],
            BUILDER,
            "append",
            "(C)Ljava/lang/StringBuilder;",
        )?,
        character,
    )?;
    advance(&mut c)?;
    flow.jump(&mut c, 6, false)?;
    flow.mark(&c, 69)?;
    c.constant(0, false, labels)?;
    same(c.invoke(0x6e, &[3, 0], BUILDER, "append", APPEND)?, append)?;
    c.fixed(0x0311, Op::Return(Some(3)))?;
    c.require(0)?;
    flow.payload(&mut c, 16, &QUOTES)?;
    let escape = c.finish(m)?;

    let m = method(class, "access$100", ESCAPE, 0x1008)?;
    let mut c = Decoder::plain(s, class, m, (4, 3, 3, 5))?;
    same(
        c.invoke(0x71, &[1, 2, 3], owner, "escapeRegex", ESCAPE)?,
        usize::from(escape.id),
    )?;
    c.fixed(0x000c, Op::Result(0))?;
    c.fixed(0x0011, Op::Return(Some(0)))?;
    let forward = c.finish(m)?;

    let m = method(copy, "addRegex", signature, 0)?;
    let mut c = Decoder::plain(s, copy, m, (5, 3, 3, 8))?;
    member(&mut c, 2, 0, select.member)?;
    c.fixed(0x1112, Op::Const(1, 1))?;
    same(
        c.invoke(0x71, &[4, 0, 1], owner, "access$100", ESCAPE)?,
        usize::from(forward.id),
    )?;
    c.fixed(0x0012, Op::Const(0, 0))?;
    c.fixed(0x000f, Op::Return(Some(0)))?;
    let quote = c.finish(m)?;
    Ok((quote, forward, escape, character))
}
