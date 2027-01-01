//! Typed fields for a primary indexed object, its base constructor and
//! its synchronized predicate. These fields belong to one receiver even
//! when their declaring classes differ.
use super::*;
#[path = "profile_body.rs"]
mod operands;

const MAX_MEMBERS: usize = 64;

struct Decl {
    base: bool,
    kind: String,
}

pub(crate) struct Profile {
    pub constructor: u16,
    pub parent: u16,
    pub object_init: u16,
    pub parent_item: u16,
    pub parent_index: u16,
    pub lock_type: u16,
    pub lock: u16,
    pub query: u16,
    pub tested: u16,
    pub name: String,
    fields: BTreeMap<u16, Decl>,
}

impl Profile {
    pub(crate) fn defaults(&self) -> impl Iterator<Item = (u16, &str)> {
        self.fields
            .iter()
            .map(|(&id, member)| (id, member.kind.as_str()))
    }
    pub(crate) fn kind(&self, id: u16) -> Result<&str> {
        self.fields.get(&id).map(|f| f.kind.as_str()).ok_or(Bad)
    }
}

pub(super) struct Draft {
    pub(super) profile: Profile,
    pub(super) methods: [Method; 4],
}

fn declarations(
    symbols: &mut Symbols<'_, '_>,
    (def, class): (usize, &DexClass),
    base: bool,
    fields: &mut BTreeMap<u16, Decl>,
) -> Result<()> {
    let d = symbols.d;
    let mut pos = d.word(def + 24)?;
    if class.instance_fields + fields.len() > MAX_MEMBERS
        || pos == 0
        || d.leb(&mut pos)? != class.static_fields
        || d.leb(&mut pos)? != class.instance_fields
    {
        return Err(Error::Limit);
    }
    d.leb(&mut pos)?;
    d.leb(&mut pos)?;
    for _ in 0..class.static_fields {
        d.leb(&mut pos)?;
        d.leb(&mut pos)?;
    }
    let table = Table::read(d, 80, 8)?;
    let mut key = 0;
    let mut names = BTreeSet::new();
    for i in 0..class.instance_fields {
        key = next_id(d, &mut pos, key, i)?;
        let flags = d.leb(&mut pos)?;
        let row = table.at(key)?;
        let kind = symbols.ty(d.u16(row + 2)?)?;
        let name = symbols.symbol(d.word(row + 4)?)?;
        if d.u16(row)? != d.word(def)?
            || !matches!(flags & 7, 0 | 1 | 2 | 4)
            || !matches!(flags & !7, 0 | 0x10 | 0x40)
            || !matches!(type_letter(&kind, false)?, b'L' | b'I' | b'J' | b'Z')
            || !names.insert(name)
            || kind.len() > 256
            || fields
                .insert(u16::try_from(key).map_err(|_| Bad)?, Decl { base, kind })
                .is_some()
        {
            return Err(Error::Framework);
        }
    }
    Ok(())
}

impl Draft {
    pub(super) fn capture(
        symbols: &mut Symbols<'_, '_>,
        primary: (usize, &DexClass),
        parent: (usize, &DexClass),
        layout: &Layout,
        dependency: &str,
        sites: &super::body::Sites,
        factory: &indexed::Factory,
    ) -> Result<Self> {
        let mut fields = BTreeMap::new();
        declarations(symbols, parent, true, &mut fields)?;
        declarations(symbols, primary, false, &mut fields)?;
        let class = primary.1;
        let ctor = class.method("<init>", "(I)V").ok_or(Bad)?;
        let base = parent.1.method("<init>", "(I)V").ok_or(Bad)?;
        if !ctor.direct
            || !matches!(ctor.access, 0x10001 | 0x10002)
            || !base.direct
            || !matches!(base.access, 0x10001 | 0x10004)
            || parent.1.instance_fields != 2
        {
            return Err(Error::Framework);
        }
        let entry = class
            .method(
                &factory.target_name,
                &alloc::format!("(I){}", class.descriptor),
            )
            .ok_or(Bad)?;
        if entry.id != factory.target {
            return Err(Bad);
        }
        let get = indexed::indexed_factory(symbols.d, class, entry, layout, 0, ctor.id)?;
        let mut c = indexed::code(symbols.d, base, 2, 1, 0)?;
        let (object_init, parent_item, parent_index) =
            c.base_items(symbols, &fields, dependency, sites.instance)?;
        isolated(parent.1, base, base.code_offset.ok_or(Bad)? + 16 + 2 * c.pc)?;
        let parent_method = c.finish(2)?;
        let mut c = indexed::code(symbols.d, ctor, 2, 2, 0)?;
        let (lock_type, lock) = c.private_lock(symbols, &fields, base.id, object_init)?;
        c.field_values(&fields)?;
        isolated(class, ctor, ctor.code_offset.ok_or(Bad)? + 16 + 2 * c.pc)?;
        let init = c.finish(2)?;
        let active = class
            .methods
            .iter()
            .find(|m| m.id == sites.active)
            .ok_or(Bad)?;
        let mut c = indexed::code(symbols.d, active, 1, 0, 1)?;
        let (tested, start, end, handler) = c.active_read(&fields, lock)?;
        let exit = active.code_offset.ok_or(Bad)? + 16 + c.pc * 2;
        let mut tail = try_items(symbols.d, exit, [(start, end, 1)])?;
        if symbols.d.at(tail, 2)? != [1, 0] {
            return Err(Bad);
        }
        tail += 2;
        if symbols.d.leb(&mut tail)? != handler {
            return Err(Bad);
        }
        isolated(class, active, tail)?;
        let query = c.finish(1)?;
        Ok(Self {
            profile: Profile {
                constructor: ctor.id,
                parent: base.id,
                object_init,
                parent_item,
                parent_index,
                lock_type,
                lock,
                query: active.id,
                tested,
                name: active.name.clone(),
                fields,
            },
            methods: [get, init, parent_method, query],
        })
    }
}
