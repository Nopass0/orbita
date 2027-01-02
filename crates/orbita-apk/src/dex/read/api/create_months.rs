//! Bind a numeric month singleton only when its class initializer
//! constructs the declaring type and stores that same instance.
use super::*;

#[derive(Clone)]
pub(crate) struct Month {
    pub kind: u16,
    pub member: u16,
    pub initializer: Body,
    pub constructor: Body,
    pub object: usize,
}
impl Month {
    pub(crate) fn keys(&self, file: u16) -> [usize; 2] {
        [self.initializer.key(file), self.constructor.key(file)]
    }
}
fn month(s: &mut Symbols<'_, '_>, owner: &DexClass, bound: &Bound, suffix: &str) -> Result<Month> {
    // Bound has already verified the unique INSTANCE, access flags,
    // null default, NumberRule interface and signed class descriptor.
    let member = *bound.constants.get(suffix).ok_or(Bad)?;
    let table = Table::read(s.d, 80, 8)?;
    let row = table.at(usize::from(member))?;
    let kind = s.d.u16(row)? as u16;
    if s.d.u16(row + 2)? != usize::from(kind) {
        return Err(Bad);
    }
    let (_, class) = lookup(s, owner.file, kind)?;
    if class.instance_fields != 0
        || class.static_fields != 1
        || !bound
            .symbols
            .iter()
            .any(|(ty, name)| *ty == kind && name == &class.descriptor)
    {
        return Err(Bad);
    }
    let init = clinit(&class)?;
    let ctor = class.method("<init>", "()V").ok_or(Bad)?;
    if !ctor.direct || ctor.access != 0x10000 || ctor.code_offset.is_none() {
        return Err(Bad);
    }
    let mut c = Decoder::plain(s, &class, init, (1, 0, 1, 8))?;
    if c.allocate(0, &class.descriptor)? != kind
        || c.invoke(0x70, &[0], &class.descriptor, "<init>", "()V")? != usize::from(ctor.id)
    {
        return Err(Bad);
    }
    c.fixed(
        0x0069,
        Op::Startup(StartupOp::Store {
            src: 0,
            field: member,
            opcode: 0x69,
        }),
    )?;
    c.require(member)?;
    c.fixed(0x000e, Op::Return(None))?;
    let initializer = c.finish(init)?;
    let mut c = Decoder::plain(s, &class, ctor, (1, 1, 1, 4))?;
    let object = c.invoke(0x70, &[0], OBJECT, "<init>", "()V")?;
    c.fixed(0x000e, Op::Return(None))?;
    Ok(Month {
        kind,
        member,
        object,
        initializer,
        constructor: c.finish(ctor)?,
    })
}
pub(super) fn link(s: &mut Symbols<'_, '_>, owner: &DexClass, bound: &Bound) -> Result<[Month; 2]> {
    Ok([
        month(s, owner, bound, "TwoDigitMonthField")?,
        month(s, owner, bound, "UnpaddedMonthField")?,
    ])
}
