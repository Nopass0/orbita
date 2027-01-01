//! Two signed app constructors create a bidirectional object graph.
//! Neither receiver may be released to the caller before both return.
use super::*;
#[path = "discovery_locks.rs"]
mod locks;

pub(crate) struct Helper {
    methods: Option<[Method; 2]>,
    pub slot: usize,
    pub parent: u16,
    pub owner: u16,
    pub field: u16,
    pub load: u16,
    pub load_name: String,
    pub access: Option<locks::Access>,
}

fn ctor<'a>(
    d: &File<'a>,
    class: &DexClass,
    id: u16,
    outs: usize,
    len: usize,
) -> Result<Cursor<'a>> {
    let m = declared(class, id, &[0x10000, 0x10001, 0x10004])?;
    let at = m.code_offset.ok_or(Bad)?;
    if !m.direct
        || m.name != "<init>"
        || m.code_units != len
        || d.word(at + 12)? != len
        || d.u16(at)? != 2
        || d.u16(at + 2)? != 2
        || d.u16(at + 4)? != outs
        || d.u16(at + 6)? != 0
    {
        return Err(Bad);
    }
    isolated(class, m, at + 16 + len * 2)?;
    Ok(Cursor {
        words: d.at(at + 16, len * 2)?.as_chunks::<2>().0,
        pc: 0,
        ops: Vec::new(),
        this: 0,
        outs,
        registers: 2,
    })
}

impl Helper {
    pub(super) fn capture(
        s: &mut Symbols<'_, '_>,
        class: &DexClass,
        plain: (&DexClass, u16, usize),
        derived: (&DexClass, u16, usize),
        field: u16,
        method: &DexMethod,
        object_init: u16,
        lock_field: u16,
        state: u16,
        strategy: u16,
    ) -> Result<Self> {
        let (older, parent, def) = plain;
        let (child, id, child_def) = derived;
        let d = s.d;
        let mut original = Fields::read(s, older, def)?;
        let extra = Fields::read(s, child, child_def)?;
        if older.instance_fields != 1
            || !same_package(&older.descriptor, &class.descriptor)
            || !same_package(&child.descriptor, &older.descriptor)
        {
            return Err(Bad);
        }
        for (_, flags, ty) in extra.0 {
            if flags != 0x42 || !valid_class(&s.ty(usize::from(ty))?) {
                return Err(Bad);
            }
        }
        let mut c = ctor(d, child, id, 2, 4)?;
        if c.invoke(0x70, &[0, 1])? != parent || c.next()? != 0xe {
            return Err(Bad);
        }
        c.ops.push(Op::Return(None));
        let derived = c.finish(2)?;
        let mut c = ctor(d, older, parent, 1, 6)?;
        if c.invoke(0x70, &[0])? != object_init {
            return Err(Bad);
        }
        let owner = original.take(s, glyph::store(&mut c, 0x5b, 1)?, 0x10, &class.descriptor)?;
        if c.next()? != 0xe {
            return Err(Bad);
        }
        c.ops.push(Op::Return(None));
        let access =
            locks::Access::capture(s, class, older, method, field, lock_field, state, strategy)
                .ok();
        Ok(Self {
            methods: Some([derived, c.finish(2)?]),
            slot: 0,
            parent,
            owner,
            field,
            load: method.id,
            load_name: method.name.clone(),
            access,
        })
    }
    pub(super) fn install(
        &mut self,
        start: &mut ProviderStart,
        slot: usize,
        edges: &mut early::Edges,
    ) -> Option<usize> {
        if slot + 2 > Discovery::MAX_METHODS {
            return None;
        }
        let methods = self.methods.take()?;
        for (n, m) in methods.iter().enumerate() {
            edges.trace(slot + n, &m.ops, None).ok()?;
        }
        let mut allowance = methods.iter().map(|m| m.ops.len()).sum();
        self.slot = slot;
        start.methods.extend(methods.map(Some));
        if let Some(mut access) = self.access.take()
            && let Some(extra) = access.install(start, slot + 2, edges)
        {
            allowance += extra;
            self.access = Some(access);
        }
        Some(allowance)
    }
}
