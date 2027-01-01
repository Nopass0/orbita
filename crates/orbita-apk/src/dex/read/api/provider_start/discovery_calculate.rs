//! The target depends on the predecessor of this exact listener and
//! the most recent parent. Both optional values flow through signed min.
use super::*;
const PARENTS: &str = "Ljava/util/ArrayList;";
const ENTRY: &str = "Ljava/util/Map$Entry;";
const HAS: &str = "(Ljava/lang/Object;)Z";

pub(crate) struct Target {
    methods: Option<[Method; 4]>,
    pub slot: usize,
    pub allowance: usize,
    pub lower: u16,
    pub ceil: u16,
    pub contains: u16,
    pub hash_contains: u16,
    pub compare: u16,
    pub parents: u16,
    pub empty: u16,
    pub push: u16,
    pub name: String,
    pub signature: String,
}

fn copy(c: &mut Cursor<'_>, dst: u8, src: u8) -> Result<()> {
    if c.take(7)? != dst | (src << 4) || dst >= c.this || usize::from(src) >= c.registers {
        return Err(Bad);
    }
    c.ops.push(Op::Move(dst, src));
    Ok(())
}
fn returned(c: &mut Cursor<'_>, dst: u8) -> Result<()> {
    reg(c.take(0x11)?, dst)?;
    c.ops.push(Op::Return(Some(dst)));
    Ok(())
}
fn scalar(c: &mut Cursor<'_>, dst: u8) -> Result<()> {
    reg(c.local(0xa)?, dst)?;
    c.ops.push(Op::Result(dst));
    Ok(())
}
fn minimum(
    s: &mut Symbols<'_, '_>,
    class: &DexClass,
    id: u16,
    state: &str,
    compare: u16,
) -> Result<Method> {
    let m = declared(class, id, &[8, 9, 0x18, 0x19])?;
    if !m.direct
        || !valid_identifier(&m.name)
        || m.signature != alloc::format!("({state}{state}){state}")
    {
        return Err(Bad);
    }
    let mut c = Cursor::straight(s.d, class, m, 2, 2, 12)?;
    reg(c.this, 1)?;
    let missing = c.branch(0x38, 2)?;
    if c.invoke(0x6e, &[2, 1])? != compare {
        return Err(Bad);
    }
    scalar(&mut c, 0)?;
    let greater = c.branch(0x3b, 0)?;
    copy(&mut c, 0, 2)?;
    let done = c.short_jump()?;
    c.target(missing)?;
    c.target(greater)?;
    copy(&mut c, 0, 1)?;
    c.target(done)?;
    returned(&mut c, 0)?;
    c.finish(2)
}

fn present(
    s: &mut Symbols<'_, '_>,
    map: &DexClass,
    contains: u16,
    table: u16,
) -> Result<(Method, u16)> {
    let m = declared(map, contains, &[1, 0x11])?;
    let mut c = Cursor::straight(s.d, map, m, 2, 2, 7)?;
    reg(c.this, 1)?;
    read(&mut c, 0x54, 0, 1, table)?;
    let check = c.public_call(s, 0x6e, &[0, 2], MAP, "containsKey", HAS)?;
    scalar(&mut c, 0)?;
    reg(c.take(0x0f)?, 0)?;
    c.ops.push(Op::Return(Some(0)));
    Ok((c.finish(2)?, check))
}

fn ceiling(
    s: &mut Symbols<'_, '_>,
    map: &DexClass,
    ceil: u16,
    contains: u16,
    a: &append::Append,
) -> Result<Method> {
    public(map, ceil, "(Ljava/lang/Object;)Ljava/util/Map$Entry;")?;
    let m = declared(map, ceil, &[1, 0x11])?;
    let mut c = Cursor::straight(s.d, map, m, 2, 2, 19)?;
    reg(c.this, 1)?;
    if c.invoke(0x6e, &[1, 2])? != contains {
        return Err(Bad);
    }
    scalar(&mut c, 0)?;
    let missing = c.branch(0x38, 0)?;
    read(&mut c, 0x54, 0, 1, a.table)?;
    if c.invoke(0x6e, &[0, 2])? != a.hash_get {
        return Err(Bad);
    }
    reg(c.result()?, 0)?;
    cast(&mut c, 0, a.entry)?;
    read(&mut c, 0x54, 0, 0, a.previous)?;
    returned(&mut c, 0)?;
    c.target(missing)?;
    reg(c.local_number(0)?, 0)?;
    returned(&mut c, 0)?;
    c.finish(2)
}

impl Target {
    pub(super) fn capture(
        s: &mut Symbols<'_, '_>,
        class: &DexClass,
        map: &DexClass,
        a: &append::Append,
        operands: [u16; 6],
        wrapper: u16,
        field: u16,
        state: &str,
        locate: &impl Fn(&str) -> Option<usize>,
    ) -> Result<Self> {
        let [current, observers, ty, compare, contains, push] = operands;
        let m = declared(class, a.calculate, &[2])?;
        let mut c = Cursor::straight(s.d, class, m, 2, 2, 55)?;
        reg(c.this, 4)?;
        read(&mut c, 0x54, 0, 4, observers)?;
        let ceil = c.invoke(0x6e, &[0, 5])?;
        reg(c.result()?, 0)?;
        reg(c.local_number(0)?, 1)?;
        let missing = c.branch(0x38, 0)?;
        c.public_call(s, 0x72, &[0], ENTRY, "getValue", "()Ljava/lang/Object;")?;
        reg(c.result()?, 2)?;
        cast(&mut c, 2, wrapper)?;
        read(&mut c, 0x54, 2, 2, field)?;
        let next = c.short_jump()?;
        c.target(missing)?;
        copy(&mut c, 2, 1)?;
        c.target(next)?;
        let (dst, parents) = c.member(0x54, 4)?;
        reg(dst, 3)?;
        let ordinal = locate(&class.descriptor).ok_or(Bad)?;
        if ordinal >= s.d.word(96)? {
            return Err(Bad);
        }
        let def = s.d.word(100)? + 32 * ordinal;
        instance::Fields::read(s, class, def)?.take(s, parents, 2, PARENTS)?;
        let empty = c.public_call(s, 0x6e, &[3], PARENTS, "isEmpty", "()Z")?;
        scalar(&mut c, 3)?;
        let absent = c.branch(0x39, 3)?;
        read(&mut c, 0x54, 1, 4, parents)?;
        c.public_call(s, 0x6e, &[1], PARENTS, "size", "()I")?;
        scalar(&mut c, 3)?;
        if c.take(0xd8)? != 3 || c.next()? != 0xff03 {
            return Err(Bad);
        }
        c.ops.push(Op::Literal {
            operation: 0,
            dst: 3,
            left: 3,
            right: -1,
        });
        c.public_call(s, 0x6e, &[1, 3], PARENTS, "get", "(I)Ljava/lang/Object;")?;
        reg(c.result()?, 1)?;
        cast(&mut c, 1, ty)?;
        let done = c.short_jump()?;
        // The empty branch enters both padding instructions, whereas the
        // non-empty path skips the first one. Preserve both native costs.
        c.target(absent)?;
        if c.next()? != 0 {
            return Err(Bad);
        }
        c.ops.push(Op::Nop);
        c.target(done)?;
        if c.next()? != 0 {
            return Err(Bad);
        }
        c.ops.push(Op::Nop);
        read(&mut c, 0x54, 3, 4, current)?;
        let lower = c.invoke(0x71, &[3, 2])?;
        reg(c.result()?, 3)?;
        if c.invoke(0x71, &[3, 1])? != lower {
            return Err(Bad);
        }
        reg(c.result()?, 3)?;
        returned(&mut c, 3)?;
        let first = c.finish(2)?;
        let second = ceiling(s, map, ceil, contains, a)?;
        let (third, hash_contains) = present(s, map, contains, a.table)?;
        let fourth = minimum(s, class, lower, state, compare)?;
        let target = declared(class, push, &[2])?;
        Ok(Self {
            methods: Some([first, second, third, fourth]),
            slot: 0,
            allowance: 0,
            lower,
            ceil,
            contains,
            hash_contains,
            compare,
            parents,
            empty,
            push,
            name: target.name.clone(),
            signature: target.signature.clone(),
        })
    }
    pub(super) fn install(
        &mut self,
        start: &mut ProviderStart,
        slot: usize,
        edges: &mut early::Edges,
        lookup: &impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) -> Option<()> {
        if slot + 4 > Discovery::MAX_METHODS
            || [ENTRY, PARENTS, MAP, "Ljava/lang/Enum;"]
                .iter()
                .any(|name| lookup(name).is_some())
        {
            return None;
        }
        let methods = self.methods.take()?;
        for (index, m) in methods.iter().enumerate() {
            edges.trace(slot + index, &m.ops, None).ok()?;
        }
        self.slot = slot;
        // The signed registry requests contains twice, min twice.
        self.allowance = methods.iter().map(|m| m.ops.len()).sum::<usize>()
            + methods[2].ops.len()
            + methods[3].ops.len();
        start.methods.extend(methods.map(Some));
        Some(())
    }
}
