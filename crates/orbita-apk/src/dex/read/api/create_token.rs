//! Link the signed UTF-16 token scanner. Its two loops distinguish
//! consecutive format letters from quoted text and escaped apostrophes.
use super::*;
use cases::{Control, small};

#[derive(Clone)]
pub(crate) struct Token {
    pub method: Body,
    pub builder: u16,
    pub init: usize,
    pub append: usize,
    pub text: usize,
    pub units: usize,
}
impl Token {
    pub(crate) fn key(&self, file: u16) -> usize {
        self.method.key(file)
    }
    pub(crate) fn operations(&self) -> usize {
        self.method.ops.len()
    }
}
fn next(c: &mut Decoder<'_, '_, '_>, dst: u8, delta: i8) -> Result<()> {
    c.fixed(
        u16::from_le_bytes([0xd8, dst]),
        Op::Literal {
            operation: 0,
            dst,
            left: 2,
            right: i32::from(delta),
        },
    )?;
    c.require(u16::from_le_bytes([2, delta as u8]))
}
fn character(c: &mut Decoder<'_, '_, '_>, id: usize, reg: u8, dst: u8) -> Result<()> {
    if c.invoke(0x6e, &[14, reg], STRING, "charAt", "(I)C")? != id {
        return Err(Bad);
    }
    c.fixed(u16::from_le_bytes([0x0a, dst]), Op::Result(dst))
}
fn append(c: &mut Decoder<'_, '_, '_>, source: u8) -> Result<usize> {
    c.invoke(
        0x6e,
        &[0, source],
        BUILDER,
        "append",
        "(C)Ljava/lang/StringBuilder;",
    )
}
pub(super) fn link(
    s: &mut Symbols<'_, '_>,
    class: &DexClass,
    method: &DexMethod,
    length: usize,
    char_at: usize,
) -> Result<Token> {
    let mut c = Decoder::plain(s, class, method, (16, 3, 2, 119))?;
    let mut control = Control::default();
    let builder = c.allocate(0, BUILDER)?;
    let init = c.invoke(0x70, &[0], BUILDER, "<init>", "()V")?;
    small(&mut c, 1, 0)?;
    c.fixed(0x0244, Op::GetInt(2, 15, 1))?;
    c.require(0x010f)?;
    if c.invoke(0x6e, &[14], STRING, "length", "()I")? != length {
        return Err(Bad);
    }
    c.fixed(0x030a, Op::Result(3))?;
    character(&mut c, char_at, 2, 4)?;
    small(&mut c, 5, b'Z')?;
    small(&mut c, 6, b'A')?;
    control.branch(&mut c, 0x6434, 24)?;
    control.branch(&mut c, 0x5437, 32)?;
    control.mark(&c, 24)?;
    small(&mut c, 7, b'z')?;
    small(&mut c, 8, b'a')?;
    control.branch(&mut c, 0x8434, 54)?;
    control.branch(&mut c, 0x7436, 54)?;

    control.mark(&c, 32)?;
    let push = append(&mut c, 4)?;
    control.mark(&c, 35)?;
    next(&mut c, 5, 1)?;
    control.branch(&mut c, 0x3535, 112)?;
    next(&mut c, 5, 1)?;
    character(&mut c, char_at, 5, 5)?;
    control.branch(&mut c, 0x4533, 112)?;
    if append(&mut c, 4)? != push {
        return Err(Bad);
    }
    c.fixed(0, Op::Nop)?;
    next(&mut c, 2, 1)?;
    control.jump(&mut c, 35, false)?;

    control.mark(&c, 54)?;
    small(&mut c, 9, b'\'')?;
    if append(&mut c, 9)? != push {
        return Err(Bad);
    }
    small(&mut c, 10, 0)?;
    control.mark(&c, 60)?;
    control.branch(&mut c, 0x3235, 112)?;
    character(&mut c, char_at, 2, 4)?;
    small(&mut c, 11, 1)?;
    control.branch(&mut c, 0x9433, 94)?;
    next(&mut c, 12, 1)?;
    control.branch(&mut c, 0x3c35, 87)?;
    next(&mut c, 12, 1)?;
    character(&mut c, char_at, 12, 12)?;
    control.branch(&mut c, 0x9c33, 87)?;
    next(&mut c, 2, 1)?;
    if append(&mut c, 4)? != push {
        return Err(Bad);
    }
    control.jump(&mut c, 110, false)?;
    control.mark(&c, 87)?;
    control.branch(&mut c, 0x0a39, 91)?;
    small(&mut c, 12, 1)?;
    control.jump(&mut c, 92, false)?;
    control.mark(&c, 91)?;
    small(&mut c, 12, 0)?;
    control.mark(&c, 92)?;
    c.fixed(0xca01, Op::Move(10, 12))?;
    control.jump(&mut c, 110, false)?;

    control.mark(&c, 94)?;
    control.branch(&mut c, 0x0a39, 107)?;
    control.branch(&mut c, 0x6434, 100)?;
    control.branch(&mut c, 0x5437, 104)?;
    control.mark(&c, 100)?;
    control.branch(&mut c, 0x8434, 107)?;
    control.branch(&mut c, 0x7436, 107)?;
    control.mark(&c, 104)?;
    next(&mut c, 2, -1)?;
    control.jump(&mut c, 112, false)?;
    control.mark(&c, 107)?;
    if append(&mut c, 4)? != push {
        return Err(Bad);
    }
    control.mark(&c, 110)?;
    c.fixed(
        0xb2b0,
        Op::Math {
            operation: 0,
            dst: 2,
            left: 2,
            right: 11,
        },
    )?;
    control.jump(&mut c, 60, false)?;

    control.mark(&c, 112)?;
    c.fixed(0x024b, Op::PutArrayInt(2, 15, 1))?;
    c.require(0x010f)?;
    let text = c.invoke(0x6e, &[0], BUILDER, "toString", "()Ljava/lang/String;")?;
    c.fixed(0x010c, Op::Result(1))?;
    c.fixed(0x0111, Op::Return(Some(1)))?;
    control.resolve(&mut c)?;
    Ok(Token {
        method: c.finish(method)?,
        builder,
        init,
        append: push,
        text,
        units: method.code_units,
    })
}
