//! Link the anonymous formatter cache and its direct superclass. The
//! caller's map reference must be the same one used by the static cache.
use super::map_init::Decoder;
use super::*;

#[derive(Clone)]
pub(crate) struct Constructors {
    pub file: u16,
    pub child: Body,
    pub parent: Body,
    pub object: usize,
    pub capacity: i32,
    pub field: u16,
}
impl Constructors {
    pub(crate) fn keys(&self) -> [usize; 2] {
        [self.child.key(self.file), self.parent.key(self.file)]
    }
    pub(super) fn append(
        &self,
        methods: &mut Vec<Option<Method>>,
        edges: &mut early::Edges,
    ) -> Result<()> {
        self.child.append(self.file, methods, edges)?;
        self.parent.append(self.file, methods, edges)
    }
    pub(super) fn validate(&self, outer: &Entry, inner: &Entry) -> Result<()> {
        if self.file != outer.definition.0
            || self.file != inner.definition.0
            || self.child.id != outer.constructor
            || self.parent.id == self.child.id
            || self.field == inner.field
            || self.capacity <= 0
        {
            return Err(Bad);
        }
        Ok(())
    }
}

fn member(s: &mut Symbols<'_, '_>, def: usize, base: &DexClass) -> Result<u16> {
    let d = s.d;
    let mut pos = d.data(d.word(def + 24)?, 1)?;
    let count = d.leb(&mut pos)?;
    if count != base.static_fields
        || count > 32
        || base.instance_fields != 1
        || d.leb(&mut pos)? != 1
    {
        return Err(Bad);
    }
    d.leb(&mut pos)?;
    d.leb(&mut pos)?;
    for _ in 0..count {
        d.leb(&mut pos)?;
        d.leb(&mut pos)?;
    }
    let id = d.leb(&mut pos)?;
    let row = Table::read(d, 80, 8)?.at(id)?;
    if d.leb(&mut pos)? != 0x12
        || d.u16(row)? != d.word(def)?
        || s.ty(d.u16(row + 2)?)? != MAP
        || !valid_identifier(&s.symbol(d.word(row + 4)?)?)
    {
        return Err(Bad);
    }
    u16::try_from(id).map_err(|_| Bad)
}

pub(super) fn link(
    s: &mut Symbols<'_, '_>,
    child: &DexClass,
    base: &DexClass,
    base_at: usize,
    outer: &Entry,
    inner: &Entry,
) -> Result<Constructors> {
    let ctor = child.method("<init>", "()V").ok_or(Bad)?;
    let parent = base.method("<init>", "()V").ok_or(Bad)?;
    if child.static_fields != 0
        || child.instance_fields != 0
        || !parent.direct
        || !matches!(parent.access, 0x10000 | 0x10001 | 0x10004)
    {
        return Err(Bad);
    }
    let field = member(s, base_at, base)?;
    let mut c = Decoder::plain(s, child, ctor, (1, 1, 1, 4))?;
    let id = c.invoke(0x70, &[0], &base.descriptor, "<init>", "()V")?;
    if id != usize::from(parent.id) {
        return Err(Bad);
    }
    c.fixed(0x000e, Op::Return(None))?;
    let child = c.finish(ctor)?;
    let mut c = Decoder::plain(s, base, parent, (3, 1, 2, 12))?;
    let object = c.invoke(0x70, &[2], OBJECT, "<init>", "()V")?;
    if c.allocate(0, &inner.allocated)? != inner.allocation {
        return Err(Bad);
    }
    let word = c.word()?;
    let capacity = i32::from(word >> 12);
    if word & 0x0fff != 0x0112 || !(1..=7).contains(&capacity) {
        return Err(Bad);
    }
    c.emit(Op::Const(1, capacity));
    if c.invoke(0x70, &[0, 1], &inner.allocated, "<init>", "(I)V")?
        != usize::from(inner.constructor)
    {
        return Err(Bad);
    }
    c.fixed(
        0x205b,
        Op::Field {
            store: true,
            actor: 2,
            register: 0,
            field,
        },
    )?;
    c.require(field)?;
    c.fixed(0x000e, Op::Return(None))?;
    let parent = c.finish(parent)?;
    let constructors = Constructors {
        file: outer.definition.0,
        child,
        parent,
        field,
        object,
        capacity,
    };
    constructors.validate(outer, inner)?;
    Ok(constructors)
}
