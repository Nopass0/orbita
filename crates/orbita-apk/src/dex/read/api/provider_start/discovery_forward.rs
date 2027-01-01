//! A desugared default method calls a signed static companion with
//! the same receiver and owner. Neither return can be elided.
use super::*;

pub(crate) struct Forward {
    bodies: Option<[Method; 2]>,
    owner: String,
    file: usize,
    pub ty: u16,
    pub entry: u16,
    pub slot: usize,
}

// Both bodies may use exactly their incoming registers. Disallow
// extra locals, exception regions and overlapping method bodies.
fn code<'a>(d: &File<'a>, class: &DexClass, m: &DexMethod, outs: usize) -> Result<Cursor<'a>> {
    let at = m.code_offset.ok_or(Bad)?;
    if d.u16(at)? != 2
        || d.u16(at + 2)? != 2
        || d.u16(at + 4)? != outs
        || d.u16(at + 6)? != 0
        || !matches!(m.code_units, 1 | 4)
        || d.word(at + 12)? != m.code_units
    {
        return Err(Bad);
    }
    isolated(class, m, at + 16 + 2 * m.code_units)?;
    Ok(Cursor {
        words: d.at(at + 16, 2 * m.code_units)?.as_chunks::<2>().0,
        pc: 0,
        ops: Vec::new(),
        registers: 2,
        outs,
        this: 0,
    })
}

impl Forward {
    pub(super) fn capture(
        s: &mut Symbols<'_, '_>,
        listener: &DexClass,
        m: &DexMethod,
        full: &str,
        locate: &impl Fn(&str) -> Option<usize>,
    ) -> Result<Self> {
        if !matches!(m.access, 0x1001 | 0x1011) || m.direct {
            return Err(Bad);
        }
        let [parent] = listener.interfaces.as_slice() else {
            return Err(Bad);
        };
        let (_, interface) = definition(s, listener, parent, locate)?;
        let declaration = interface.method(&m.name, &m.signature).ok_or(Bad)?;
        if interface.access != 0x601
            || interface.interfaces.len() != 1
            || interface.interfaces[0] != full
            || declaration.direct
            || declaration.access != 0x401
            || declaration.code_offset.is_some()
        {
            return Err(Bad);
        }
        let mut c = code(s.d, listener, m, 2)?;
        let entry = c.invoke(0x71, &[0, 1])?;
        done(&mut c)?;
        let owner = body::owner(s, entry)?;
        // D8 companion names contain a hyphen. Accept this exact
        // suffix only for the listener's already resolved interface.
        if owner != alloc::format!("{}$-CC;", parent.strip_suffix(';').ok_or(Bad)?) {
            return Err(Bad);
        }
        let index = locate(&owner).ok_or(Bad)?;
        let d = s.d;
        if index >= d.word(96)? {
            return Err(Bad);
        }
        let def = d.word(100)? + 32 * index;
        let ty = u16::try_from(d.word(def)?).map_err(|_| Bad)?;
        if s.ty(usize::from(ty))? != owner
            || d.word(def + 4)? != 0x1011
            || d.word(def + 12)? != 0
            || d.word(def + 28)? != 0
        {
            return Err(Bad);
        }
        let mut companion = DexClass {
            file: listener.file,
            descriptor: owner.clone(),
            parent: s.parent(def, &owner)?,
            access: 0x1011,
            interfaces: Vec::new(),
            static_fields: 0,
            instance_fields: 0,
            methods: Vec::new(),
        };
        if companion.parent.as_deref() != Some(OBJECT) {
            return Err(Bad);
        }
        s.members(def, &mut companion)?;
        let target = declared(&companion, entry, &[9])?;
        if !target.direct
            || target.name.strip_prefix("$default$") != Some(m.name.as_str())
            || target.signature
                != alloc::format!("({parent}{}", m.signature.strip_prefix('(').ok_or(Bad)?)
            || companion.static_fields != 0
            || companion.instance_fields != 0
            || companion
                .methods
                .iter()
                .any(|other| other.name == "<clinit>")
        {
            return Err(Bad);
        }
        let mut callee = code(s.d, &companion, target, 0)?;
        done(&mut callee)?;
        Ok(Self {
            bodies: Some([c.finish(2)?, callee.finish(2)?]),
            file: listener.file,
            owner,
            ty,
            entry,
            slot: 0,
        })
    }

    pub(super) fn install(
        &mut self,
        start: &mut ProviderStart,
        slot: usize,
        edges: &mut early::Edges,
        lookup: &impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) -> Option<usize> {
        if slot + 2 > Discovery::MAX_METHODS
            || !lookup(&self.owner).is_some_and(|(file, ty, access)| {
                usize::from(file) == self.file && ty == self.ty && access == 0x1011
            })
        {
            return None;
        }
        let [body, callee] = self.bodies.take()?;
        let allowance = body.ops.len() + callee.ops.len();
        edges.trace(slot, &body.ops, None).ok()?;
        edges.trace(slot + 1, &callee.ops, None).ok()?;
        self.slot = slot;
        start.methods.extend([Some(body), Some(callee)]);
        Some(allowance)
    }
}
