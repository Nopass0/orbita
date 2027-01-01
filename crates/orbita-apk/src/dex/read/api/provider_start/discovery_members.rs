//! Exact local declarations for constructor and enum linking. Field IDs in
//! class_data start a new delta stream for each of static and instance data.
use super::*;

pub(super) struct Member {
    pub id: u16,
    pub access: usize,
    pub ty: u16,
    pub name: String,
}

pub(super) struct Class {
    pub class: DexClass,
    pub ty: u16,
    pub fields: Vec<Member>,
    pub constants: Vec<(u16, i64)>,
    pub text: Option<(u16, u16, String)>,
}

pub(super) fn accessible_to(flags: usize, owner: &str, caller: &str) -> bool {
    match flags & 7 {
        0 => same_package(owner, caller),
        1 => true,
        2 => owner == caller,
        _ => false,
    }
}

impl Class {
    pub(super) fn field(&self, id: u16) -> Result<&Member> {
        self.fields.iter().find(|m| m.id == id).ok_or(Bad)
    }
    pub(super) fn constructor(&self, id: u16, caller: &str) -> Result<&DexMethod> {
        let m = declared(&self.class, id, &[0x10000, 0x10001, 0x10002])?;
        if !m.direct
            || m.name != "<init>"
            || !m.signature.ends_with(")V")
            || !accessible_to(m.access, &self.class.descriptor, caller)
        {
            return Err(Error::Framework);
        }
        Ok(m)
    }
    pub(super) fn initializer(&self) -> Result<&DexMethod> {
        let m = self.class.method("<clinit>", "()V").ok_or(Bad)?;
        if !m.direct || m.access != 0x10008 {
            return Err(Bad);
        }
        Ok(m)
    }

    pub(super) fn fields(&mut self, s: &mut Symbols<'_, '_>, def: usize) -> Result<()> {
        let d = s.d;
        let mut p = d.word(def + 24)?;
        let mut at = d.word(def + 28)?;
        let n = if at == 0 {
            0
        } else {
            d.data(at, 1)?;
            d.leb(&mut at)?
        };
        if n > self.class.static_fields
            || self.class.static_fields + self.class.instance_fields > MAX_FIELDS
        {
            return Err(Error::Limit);
        }
        if p == 0 {
            return Err(Bad);
        }
        for _ in 0..4 {
            d.leb(&mut p)?;
        }
        let table = Table::read(d, 80, 8)?;
        for (shared, count) in [
            (true, self.class.static_fields),
            (false, self.class.instance_fields),
        ] {
            let mut index = 0;
            for i in 0..count {
                index = next_id(d, &mut p, index, i)?;
                let row = table.at(index)?;
                let id = u16::try_from(index).map_err(|_| Bad)?;
                let ty = d.u16(row + 2)? as u16;
                let name = s.symbol(d.word(row + 4)?)?;
                let access = d.leb(&mut p)?;
                if d.u16(row)? != usize::from(self.ty)
                    || (access & 8 != 0) != shared
                    || !accessible_to(access, &self.class.descriptor, &self.class.descriptor)
                    || self.fields.iter().any(|f| f.ty == ty && f.name == name)
                {
                    return Err(Bad);
                }
                if shared && i < n {
                    match s.ty(usize::from(ty))?.as_str() {
                        "J" if matches!(access, 0x18..=0x1a) => self
                            .constants
                            .push((id, candidates::signed_long(d, &mut at)?)),
                        STRING
                            if access == 0x1a
                                && self.class.interfaces.len() == 1
                                && self.class.interfaces[0] == THREAD_FACTORY
                                && self.text.is_none() =>
                        {
                            let label = u16::try_from(Scope::encoded_string(d, &mut at)?)
                                .map_err(|_| Bad)?;
                            let value = s.symbol(label as usize)?;
                            if value.len() > 256 {
                                return Err(Error::Limit);
                            }
                            self.text = Some((id, label, value));
                        }
                        _ => return Err(Error::Framework),
                    }
                }
                self.fields.push(Member {
                    id,
                    access,
                    ty,
                    name,
                });
            }
        }
        Ok(())
    }
}

impl Graph<'_> {
    pub(super) fn class(
        &mut self,
        s: &mut Symbols<'_, '_>,
        name: &str,
        caller: &str,
    ) -> Result<Rc<Class>> {
        self.load(s, name, caller, false)
    }

    fn load(
        &mut self,
        s: &mut Symbols<'_, '_>,
        name: &str,
        caller: &str,
        interface: bool,
    ) -> Result<Rc<Class>> {
        if let Some(item) = self
            .draft
            .classes
            .iter()
            .find(|c| c.class.descriptor == name)
        {
            return (accessible_to(item.class.access, name, caller)
                && (item.class.access & 0x200 != 0) == interface)
                .then(|| item.clone())
                .ok_or(Bad);
        }
        let d = s.d;
        if self.draft.classes.len() >= 20 || !inheritance::valid_base(name) {
            return Err(Error::Limit);
        }
        let ordinal = (self.locate)(name).ok_or(Bad)?;
        if ordinal >= d.word(96)? {
            return Err(Bad);
        }
        let def = d.word(100)? + ordinal * 32;
        let ty = u16::try_from(d.word(def)?).map_err(|_| Bad)?;
        let access = d.word(def + 4)?;
        let parent = s.parent(def, name)?.ok_or(Bad)?;
        if s.ty(usize::from(ty))? != name
            || !accessible_to(access, name, caller)
            || !matches!(
                access,
                0 | 1 | 0x10 | 0x11 | 0x400 | 0x401 | 0x600 | 0x601 | 0x4010 | 0x4011
            )
            || (access & 0x4000 != 0) != (parent == ENUM)
            || (access & 0x200 != 0) != interface
        {
            return Err(Error::Framework);
        }
        let mut class = DexClass {
            file: self.file,
            descriptor: name.into(),
            parent: Some(parent),
            access,
            interfaces: Vec::new(),
            static_fields: 0,
            instance_fields: 0,
            methods: Vec::new(),
        };
        s.members(def, &mut class)?;
        let initializers = class
            .methods
            .iter()
            .filter(|m| m.name == "<clinit>")
            .count();
        if access & 0x200 != 0 {
            // No default methods or executable interface initializers.
            if class.parent.as_deref() != Some(OBJECT)
                || !class.interfaces.is_empty()
                || class.instance_fields + class.static_fields != 0
                || class.methods.iter().any(|m| {
                    m.direct
                        || m.access != 0x401
                        || m.code_offset.is_some()
                        || !valid_identifier(&m.name)
                })
            {
                return Err(Bad);
            }
        } else if ty == self.draft.link.owner || access & 0x4000 != 0 {
            if initializers != 1 {
                return Err(Bad);
            }
        } else if initializers != 0
            || class.static_fields != 0
                && !(self.pool
                    && class.static_fields == 1
                    && class.interfaces.len() == 1
                    && class.interfaces[0] == THREAD_FACTORY)
        {
            return Err(Bad);
        }
        for interface in &class.interfaces {
            if !matches!(interface.as_str(), RUNNABLE | ITERABLE | EXECUTOR)
                && !(self.pool && interface == THREAD_FACTORY)
                && self.load(s, interface, name, true)?.class.access & 0x200 == 0
            {
                return Err(Error::Framework);
            }
        }
        let mut item = Class {
            class,
            ty,
            fields: Vec::new(),
            constants: Vec::new(),
            text: None,
        };
        item.fields(s, def)?;
        let item = Rc::new(item);
        self.draft.classes.push(item.clone());
        Ok(item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_private_constructor_requires_same_declaring_class() {
        assert!(accessible_to(0x10002, "La/Outer;", "La/Outer;"));
        assert!(!accessible_to(0x10002, "La/Outer;", "La/Outer$1;"));
        assert!(accessible_to(0x10000, "La/Outer;", "La/Outer$1;"));
        assert!(!accessible_to(0x10000, "La/Outer;", "Lab/Outer;"));
        assert!(accessible_to(0x10001, "La/Outer;", "Lab/Outer;"));
        assert!(!accessible_to(0x10003, "La/Outer;", "La/Outer;"));
    }
}
