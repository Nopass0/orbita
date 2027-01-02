//! Verify the compiler-generated bridge into the private base constructor.
//! Numeric strategies write the inherited final field exactly once.
use super::*;

#[derive(Clone)]
pub(crate) struct Constructors {
    number: Body,
    derived: [Body; 4],
    bridge: Body,
    base: Body,
    pub object: usize,
    pub field: u16,
}
impl Constructors {
    pub(crate) fn bodies(&self) -> [&Body; 7] {
        let [a, b, c, d] = &self.derived;
        [&self.number, a, b, c, d, &self.bridge, &self.base]
    }
    pub(crate) fn keys(&self, file: u16) -> [usize; 7] {
        self.bodies().map(|m| m.key(file))
    }
}
fn delegated(s: &mut Symbols<'_, '_>, parser: &Parsing, entry: &Strategy) -> Result<Body> {
    let (_, class) = lookup(s, usize::from(parser.file), entry.kind)?;
    let number = &parser.classes[0];
    let method = class.method("<init>", "(I)V").ok_or(Bad)?;
    if class.descriptor != entry.name
        || class.parent.as_ref() != Some(&number.name)
        || method.id != entry.ctor
        || !method.direct
        || method.access != 0x10000
    {
        return Err(Bad);
    }
    let mut c = Decoder::plain(s, &class, method, (2, 2, 2, 4))?;
    if c.invoke(0x70, &[0, 1], &number.name, "<init>", "(I)V")? != usize::from(number.ctor) {
        return Err(Bad);
    }
    c.fixed(0x000e, Op::Return(None))?;
    c.finish(method)
}

pub(super) fn link(s: &mut Symbols<'_, '_>, parser: &Parsing) -> Result<Constructors> {
    let file = usize::from(parser.file);
    let (_, base) = lookup(s, file, parser.base.0)?;
    let [number, a, b, c, d] = &parser.classes;
    let signature = alloc::format!("({})V", a.name);
    let private = base.method("<init>", "()V").ok_or(Bad)?;
    let synthetic = base.method("<init>", &signature).ok_or(Bad)?;
    if base.descriptor != parser.base.1
        || !private.direct
        || private.access != 0x10002
        || !synthetic.direct
        || synthetic.access != 0x11000
    {
        return Err(Bad);
    }
    let mut dec = Decoder::plain(s, &base, private, (1, 1, 1, 4))?;
    let object = dec.invoke(0x70, &[0], OBJECT, "<init>", "()V")?;
    dec.fixed(0x000e, Op::Return(None))?;
    let plain = dec.finish(private)?;
    let mut dec = Decoder::plain(s, &base, synthetic, (2, 2, 1, 4))?;
    if dec.invoke(0x70, &[0], &base.descriptor, "<init>", "()V")? != usize::from(private.id) {
        return Err(Bad);
    }
    dec.fixed(0x000e, Op::Return(None))?;
    let bridge = dec.finish(synthetic)?;

    let (def, class) = lookup(s, file, number.kind)?;
    let members = members(s, def, &class)?;
    let member = members.get("field").ok_or(Bad)?;
    let ctor = class.method("<init>", "(I)V").ok_or(Bad)?;
    if class.descriptor != number.name
        || class.parent.as_ref() != Some(&base.descriptor)
        || ctor.id != number.ctor
        || !ctor.direct
        || ctor.access != 0x10000
        || member.flags != 0x12
        || s.ty(usize::from(member.ty))? != "I"
    {
        return Err(Bad);
    }
    let field = member.id;
    let mut dec = Decoder::plain(s, &class, ctor, (3, 2, 2, 7))?;
    dec.fixed(0x0012, Op::Const(0, 0))?;
    if dec.invoke(0x70, &[1, 0], &base.descriptor, "<init>", &signature)?
        != usize::from(synthetic.id)
    {
        return Err(Bad);
    }
    dec.fixed(
        0x1259,
        Op::Field {
            actor: 1,
            register: 2,
            store: true,
            field,
        },
    )?;
    dec.require(field)?;
    dec.fixed(0x000e, Op::Return(None))?;
    Ok(Constructors {
        number: dec.finish(ctor)?,
        derived: [
            delegated(s, parser, a)?,
            delegated(s, parser, b)?,
            delegated(s, parser, c)?,
            delegated(s, parser, d)?,
        ],
        bridge,
        base: plain,
        object,
        field,
    })
}
