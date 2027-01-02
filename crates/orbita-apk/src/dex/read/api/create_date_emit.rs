//! Link both virtual calls on the concrete strategy classes, including
//! inherited methods on each numeric subclass. Each dispatch target is
//! checked independently of the symbol in the abstract owner.
use super::super::control::Control;
use super::*;

#[path = "create_date_escape.rs"]
mod quoting;

const STRING: &str = "Ljava/lang/String;";
const BUILDER: &str = "Ljava/lang/StringBuilder;";
const CHARACTER: &str = "Ljava/lang/Character;";
const APPEND: &str = "(Ljava/lang/String;)Ljava/lang/StringBuilder;";
const ESCAPE: &str = "(Ljava/lang/StringBuilder;Ljava/lang/String;Z)Ljava/lang/StringBuilder;";

#[derive(Clone)]
pub(crate) struct Assembly {
    pub number: Body,
    pub next: Body,
    pub numeric: Body,
    pub digit: Body,
    pub width: Body,
    pub quote: Body,
    pub forward: Body,
    pub escape: Body,
    pub is_number: usize,
    pub is_digit: usize,
    pub append: usize,
    pub append_int: usize,
    pub append_char: usize,
    pub labels: Vec<(u32, String)>,
}
impl Assembly {
    pub(crate) fn bodies(&self) -> [&Body; 8] {
        [
            &self.number,
            &self.next,
            &self.numeric,
            &self.digit,
            &self.width,
            &self.quote,
            &self.forward,
            &self.escape,
        ]
    }
    pub(crate) fn keys(&self, file: u16) -> [usize; 8] {
        self.bodies().map(|body| body.key(file))
    }
    pub(super) fn validate(&self, loader: &SignedClassPath, parser: &Parsing) -> Result<()> {
        let tokenizer = parser.tokenizer.as_ref().ok_or(Bad)?;
        parser.selector.as_ref().ok_or(Bad)?;
        if !loader.external_definition(CHARACTER)
            || self.is_number == usize::from(self.numeric.id)
            || self.is_number == usize::from(self.digit.id)
            || [self.number.id, self.quote.id]
                .iter()
                .any(|&id| usize::from(id) == tokenizer.add_regex)
            || self.append == self.append_int
            || self.append == self.append_char
            || self.append_char == self.append_int
            || self.labels.len() > 32
            || self.labels.iter().any(|(_, text)| text.is_empty())
        {
            return Err(Bad);
        }
        Ok(())
    }
}

fn method<'a>(
    class: &'a DexClass,
    name: &str,
    signature: &str,
    flags: usize,
) -> Result<&'a DexMethod> {
    let m = class.method(name, signature).ok_or(Bad)?;
    if m.access != flags
        || m.direct != (flags & 0x0a != 0)
        || m.code_offset.is_none()
        || m.code_units == 0
    {
        return Err(Bad);
    }
    Ok(m)
}
fn member(c: &mut Decoder<'_, '_, '_>, receiver: u8, dst: u8, field: u16) -> Result<()> {
    c.fixed(
        u16::from_le_bytes([0x54, (receiver << 4) | dst]),
        Op::Startup(StartupOp::ReadMember {
            receiver,
            dst,
            field,
        }),
    )?;
    c.require(field)
}
fn same(a: usize, b: usize) -> Result<()> {
    if a != b {
        return Err(Bad);
    }
    Ok(())
}

pub(super) fn link(
    s: &mut Symbols<'_, '_>,
    class: &DexClass,
    parser: &Parsing,
) -> Result<Assembly> {
    let owner = &class.descriptor;
    let token = parser.tokenizer.as_ref().ok_or(Bad)?;
    let select = parser.selector.as_ref().ok_or(Bad)?;
    let file = usize::from(parser.file);
    let (_, base) = lookup(s, file, parser.base.0)?;
    let (_, number) = lookup(s, file, parser.classes[0].kind)?;
    let (_, copy) = lookup(s, file, select.kind)?;
    let add = alloc::format!("({owner}{BUILDER})Z");
    let virtual_test = method(&base, "isNumber", "()Z", 0)?;
    if number.parent.as_ref() != Some(&base.descriptor)
        || copy.parent.as_ref() != Some(&base.descriptor)
        || copy.descriptor != select.descriptor
        || number.descriptor != parser.classes[0].name
    {
        return Err(Bad);
    }
    for entry in &parser.classes[1..] {
        let (_, sub) = lookup(s, file, entry.kind)?;
        if sub.parent.as_ref() != Some(&number.descriptor)
            || sub.method("addRegex", &add).is_some()
            || sub.method("isNumber", "()Z").is_some()
        {
            return Err(Bad);
        }
    }
    let mut labels = Vec::new();
    let m = method(class, "getFieldWidth", "()I", 0)?;
    let mut c = Decoder::plain(s, class, m, (2, 1, 1, 7))?;
    member(&mut c, 1, 0, token.current)?;
    same(
        c.invoke(0x6e, &[0], STRING, "length", "()I")?,
        select.length,
    )?;
    c.fixed(0x000a, Op::Result(0))?;
    c.fixed(0x000f, Op::Return(Some(0)))?;
    let width = c.finish(m)?;

    let m = method(&number, "isNumber", "()Z", 0)?;
    let mut c = Decoder::plain(s, &number, m, (2, 1, 0, 2))?;
    c.fixed(0x1012, Op::Const(0, 1))?;
    c.fixed(0x000f, Op::Return(Some(0)))?;
    let numeric = c.finish(m)?;

    let m = method(&copy, "isNumber", "()Z", 0)?;
    let mut c = Decoder::plain(s, &copy, m, (4, 1, 2, 23))?;
    let mut flow = Control::default();
    member(&mut c, 3, 0, select.member)?;
    c.fixed(0x0112, Op::Const(1, 0))?;
    same(
        c.invoke(0x6e, &[0, 1], STRING, "charAt", "(I)C")?,
        select.char_at,
    )?;
    c.fixed(0x000a, Op::Result(0))?;
    c.fixed(0x0113, Op::Const(1, 39))?;
    c.require(39)?;
    flow.branch(&mut c, 0x1033, 18)?;
    member(&mut c, 3, 1, select.member)?;
    c.fixed(0x1212, Op::Const(2, 1))?;
    same(
        c.invoke(0x6e, &[1, 2], STRING, "charAt", "(I)C")?,
        select.char_at,
    )?;
    c.fixed(0x000a, Op::Result(0))?;
    flow.mark(&c, 18)?;
    let is_digit = c.invoke(0x71, &[0], CHARACTER, "isDigit", "(C)Z")?;
    c.fixed(0x010a, Op::Result(1))?;
    c.fixed(0x010f, Op::Return(Some(1)))?;
    flow.resolve(&mut c)?;
    let digit = c.finish(m)?;

    let m = method(class, "isNextNumber", "()Z", 0)?;
    let mut c = Decoder::plain(s, class, m, (2, 1, 1, 14))?;
    let mut flow = Control::default();
    member(&mut c, 1, 0, token.next)?;
    flow.branch(&mut c, 0x0038, 12)?;
    let is_number = c.invoke(0x6e, &[0], &base.descriptor, "isNumber", "()Z")?;
    same(is_number, usize::from(virtual_test.id))?;
    c.fixed(0x000a, Op::Result(0))?;
    flow.branch(&mut c, 0x0038, 12)?;
    c.fixed(0x1012, Op::Const(0, 1))?;
    flow.jump(&mut c, 13, false)?;
    flow.mark(&c, 12)?;
    c.fixed(0x0012, Op::Const(0, 0))?;
    flow.mark(&c, 13)?;
    c.fixed(0x000f, Op::Return(Some(0)))?;
    flow.resolve(&mut c)?;
    let next = c.finish(m)?;

    let m = method(&number, "addRegex", &add, 0)?;
    let mut c = Decoder::plain(s, &number, m, (4, 3, 2, 32))?;
    let mut flow = Control::default();
    same(
        c.invoke(0x6e, &[2], owner, "isNextNumber", "()Z")?,
        usize::from(next.id),
    )?;
    c.fixed(0x000a, Op::Result(0))?;
    flow.branch(&mut c, 0x0038, 25)?;
    c.constant(0, false, &mut labels)?;
    let append = c.invoke(0x6e, &[3, 0], BUILDER, "append", APPEND)?;
    same(
        c.invoke(0x6e, &[2], owner, "getFieldWidth", "()I")?,
        usize::from(width.id),
    )?;
    c.fixed(0x000a, Op::Result(0))?;
    let append_int = c.invoke(
        0x6e,
        &[3, 0],
        BUILDER,
        "append",
        "(I)Ljava/lang/StringBuilder;",
    )?;
    c.constant(0, true, &mut labels)?;
    same(c.invoke(0x6e, &[3, 0], BUILDER, "append", APPEND)?, append)?;
    flow.jump(&mut c, 30, false)?;
    flow.mark(&c, 25)?;
    c.constant(0, false, &mut labels)?;
    same(c.invoke(0x6e, &[3, 0], BUILDER, "append", APPEND)?, append)?;
    flow.mark(&c, 30)?;
    c.fixed(0x1012, Op::Const(0, 1))?;
    c.fixed(0x000f, Op::Return(Some(0)))?;
    flow.resolve(&mut c)?;
    let number = c.finish(m)?;
    let (quote, forward, escape, append_char) =
        quoting::link(s, class, &copy, select, &add, append, &mut labels)?;
    Ok(Assembly {
        number,
        next,
        numeric,
        digit,
        width,
        quote,
        forward,
        escape,
        is_number,
        is_digit,
        append,
        append_int,
        append_char,
        labels,
    })
}
