//! Resolve declared instance fields in class_data order. A field ID, a
//! String ID and an index in the native record are different namespaces.
use super::*;

#[derive(Clone, Copy)]
struct Field {
    id: u16,
    index: usize,
    flags: usize,
    ty: usize,
}

pub(super) struct Record {
    class: ClassId,
    fields: BTreeMap<u16, Field>,
}
impl Record {
    pub(super) fn read(
        s: &mut Symbols<'_, '_>,
        def: usize,
        class: &DexClass,
        token: ClassId,
    ) -> Result<Self> {
        let d = s.d;
        let owner = d.word(def)?;
        let table = Table::read(d, 80, 8)?;
        let mut pos = d.data(d.word(def + 24)?, 1)?;
        let skip = d.leb(&mut pos)?;
        let count = d.leb(&mut pos)?;
        if skip > 64
            || skip != class.static_fields
            || !(1..=64).contains(&count)
            || count != class.instance_fields
        {
            return Err(Bad);
        }
        d.leb(&mut pos)?;
        d.leb(&mut pos)?;
        for _ in 0..skip {
            d.leb(&mut pos)?;
            d.leb(&mut pos)?;
        }
        let mut id = 0;
        let mut fields = BTreeMap::new();
        for index in 0..count {
            id = next_id(d, &mut pos, id, index)?;
            let flags = d.leb(&mut pos)?;
            let row = table.at(id)?;
            let name = d.word(row + 4)?;
            let ty = d.u16(row + 2)?;
            if d.u16(row)? != owner
                || flags & 8 != 0
                || (flags & 7).count_ones() > 1
                || !valid_identifier(&s.symbol(name)?)
            {
                return Err(Bad);
            }
            let descriptor = s.ty(ty)?;
            if !matches!(descriptor.as_str(), "I" | "J")
                && !valid_class(&descriptor)
                && !descriptor.strip_prefix('[').is_some_and(valid_class)
            {
                return Err(Bad);
            }
            let name = u16::try_from(name).map_err(|_| Bad)?;
            let field = Field {
                id: u16::try_from(id).map_err(|_| Bad)?,
                index,
                flags,
                ty,
            };
            if fields.insert(name, field).is_some() {
                return Err(Bad);
            }
        }
        Ok(Self {
            class: token,
            fields,
        })
    }
    pub(super) fn member(
        &self,
        s: &mut Symbols<'_, '_>,
        name: &str,
        flags: usize,
        ty: &str,
    ) -> Result<(u16, usize)> {
        for (&id, field) in &self.fields {
            if s.symbol(usize::from(id))? == name {
                if field.flags != flags || s.ty(field.ty)? != ty {
                    return Err(Bad);
                }
                return Ok((field.id, field.index));
            }
        }
        Err(Bad)
    }
    pub(super) fn len(&self) -> usize {
        self.fields.len()
    }
}

#[derive(Clone)]
pub(crate) struct Target {
    pub owner: ClassId,
    pub id: u16,
    pub index: usize,
    pub name: u16,
    pub destination: u16,
    pub declared: usize,
    pub offset: usize,
}

#[derive(Clone)]
pub(crate) struct Layout {
    pub targets: Vec<Target>,
    pub base: usize,
    pub scale: usize,
    pub leading: usize,
    pub base_field: u16,
    pub shift_field: u16,
    pub map_fields: usize,
    pub counter_fields: usize,
}
impl Layout {
    pub(super) fn validate(&self, link: &Link) -> Result<()> {
        if self.targets.len() != 5
            || !matches!(
                link.initial.get(&self.base_field),
                Some(StaticValue::Long(_))
            )
            || !matches!(
                link.initial.get(&self.shift_field),
                Some(StaticValue::Int(_))
            )
            || link
                .accessor
                .as_ref()
                .is_some_and(|plan| plan.declared != self.targets[0].declared)
        {
            return Err(Bad);
        }
        for (index, field) in self.targets.iter().enumerate() {
            if field.declared != self.targets[0].declared
                || field.offset != self.targets[0].offset
                || field.index >= self.count(field.owner)?
                || self.targets[..index]
                    .iter()
                    .any(|p| p.id == field.id || p.destination == field.destination)
                || !link.labels.contains_key(&field.name)
                || !matches!(
                    link.initial.get(&field.destination),
                    Some(StaticValue::Long(_))
                )
            {
                return Err(Bad);
            }
        }
        Ok(())
    }
    pub(crate) fn count(&self, class: ClassId) -> Result<usize> {
        match class {
            SELF => Ok(self.map_fields),
            CELL => Ok(self.counter_fields),
            _ => Err(Bad),
        }
    }
    pub(crate) fn nodes(&self) -> ClassId {
        NODES
    }
    pub(crate) fn counter(&self) -> ClassId {
        CELL
    }
}

impl Decoder<'_, '_, '_> {
    pub(super) fn reflected(&mut self, record: &Record, reg: u8, kind: &str) -> Result<Target> {
        let name = self.label(reg)?;
        let field = record.fields.get(&name).ok_or(Bad)?;
        if field.flags & 0x58 != 0x40 || self.symbols.ty(field.ty)? != kind {
            return Err(Bad);
        }
        let declared = self.invoke(
            0x6e,
            &[reg - 1, reg],
            CLASS,
            "getDeclaredField",
            "(Ljava/lang/String;)Ljava/lang/reflect/Field;",
        )?;
        self.fixed(u16::from_le_bytes([0x0c, reg]), Op::Result(reg))?;
        let offset = self.invoke(
            0x6e,
            &[0, reg],
            ACCESS,
            "objectFieldOffset",
            "(Ljava/lang/reflect/Field;)J",
        )?;
        self.fixed(u16::from_le_bytes([0x0b, reg]), Op::WideResult(reg))?;
        let destination = self.store(reg, 0x68, "J", 0x1a)?;
        Ok(Target {
            owner: record.class,
            id: field.id,
            index: field.index,
            name,
            destination,
            declared,
            offset,
        })
    }
}
