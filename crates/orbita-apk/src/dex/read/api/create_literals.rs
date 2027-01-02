//! CharacterLiteral stores a single UTF-16 unit in a char field.
//! StringLiteral stores the reference to the independently sliced text.
use super::*;

#[derive(Clone)]
pub(crate) struct Literal {
    pub constructor: Body,
    pub kind: u16,
    pub object: usize,
    pub field: u16,
    pub character: bool,
}
impl Literal {
    pub(crate) fn key(&self, file: u16) -> usize {
        self.constructor.key(file)
    }
}
fn literal(
    s: &mut Symbols<'_, '_>,
    owner: &DexClass,
    bound: &Bound,
    character: bool,
) -> Result<Literal> {
    let (suffix, sig, ty, opcode) = if character {
        ("CharacterLiteral", "(C)V", "C", 0x015e)
    } else {
        ("StringLiteral", "(Ljava/lang/String;)V", STRING, 0x015b)
    };
    let (kind, name, target) = bound.classes.get(suffix).ok_or(Bad)?;
    let (def, class) = lookup(s, owner.file, *kind)?;
    if &class.descriptor != name || class.static_fields != 0 || class.instance_fields != 1 {
        return Err(Bad);
    }
    let fields = members(s, def, &class)?;
    let value = fields.get("mValue").ok_or(Bad)?;
    if value.flags != 0x12 || s.ty(usize::from(value.ty))? != ty {
        return Err(Bad);
    }
    let ctor = class.method("<init>", sig).ok_or(Bad)?;
    if *target != usize::from(ctor.id) || !ctor.direct || ctor.access != 0x10000 {
        return Err(Bad);
    }
    let mut c = Decoder::plain(s, &class, ctor, (2, 2, 1, 6))?;
    let object = c.invoke(0x70, &[0], OBJECT, "<init>", "()V")?;
    let field = value.id;
    c.fixed(
        opcode,
        Op::Field {
            store: true,
            actor: 0,
            register: 1,
            field,
        },
    )?;
    c.require(field)?;
    c.fixed(0x000e, Op::Return(None))?;
    Ok(Literal {
        constructor: c.finish(ctor)?,
        kind: *kind,
        object,
        field,
        character,
    })
}
pub(super) fn link(
    s: &mut Symbols<'_, '_>,
    owner: &DexClass,
    bound: &Bound,
) -> Result<[Literal; 2]> {
    Ok([
        literal(s, owner, bound, true)?,
        literal(s, owner, bound, false)?,
    ])
}
