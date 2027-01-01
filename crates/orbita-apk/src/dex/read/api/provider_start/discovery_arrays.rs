//! Native zero-capacity path through an application-owned collection.
//! Resolve its <clinit>, this(0) call, backing arrays and size field.
//! A non-zero capacity is a different private call, never an empty set.
use super::*;

pub(crate) struct Arrays {
    methods: Option<[Method; 3]>,
    pub slot: usize,
    pub init: u16,
    pub sized: u16,
    pub types: [u16; 2],
    pub arrays: [u16; 2],
    pub members: [u16; 2],
    pub size: u16,
}

fn declarations(
    s: &mut Symbols<'_, '_>,
    class: &DexClass,
    def: usize,
) -> Result<([u16; 2], [u16; 2])> {
    let d = s.d;
    let mut p = d.word(def + 24)?;
    let mut values = d.word(def + 28)?;
    if class.static_fields != 10
        || class.instance_fields != 4
        || p == 0
        || values == 0
        || d.leb(&mut p)? != 10
        || d.leb(&mut p)? != 4
    {
        return Err(Bad);
    }
    d.leb(&mut p)?;
    d.leb(&mut p)?;
    d.data(values, 1)?;
    if d.leb(&mut values)? != 6 {
        return Err(Bad);
    }
    let fields = Table::read(d, 80, 8)?;
    let mut id = 0;
    let mut names = BTreeSet::new();
    let mut arrays = [0; 2];
    let mut types = [0; 2];
    for n in 0..class.static_fields {
        id = next_id(d, &mut p, id, n)?;
        let row = fields.at(id)?;
        let access = d.leb(&mut p)?;
        let name = s.symbol(d.word(row + 4)?)?;
        let kind = d.u16(row + 2)?;
        let ty = s.ty(kind)?;
        if d.u16(row)? != d.word(def)? || !valid_identifier(&name) || !names.insert(name) {
            return Err(Bad);
        }
        match (n, access, ty.as_str()) {
            (0 | 1, 0x1a, "I")
                if matches!(early::encoded_value(d, &mut values, "I")?, Cell::Int(_)) => {}
            (2, 0x1a, "Z")
                if matches!(early::encoded_value(d, &mut values, "Z")?, Cell::Boolean(_)) => {}
            (3, 0x1a, "[I") | (4, 0x1a, OBJECT_ARRAY) => {
                if d.at(values, 1)? != [0x1e] {
                    return Err(Bad);
                }
                values += 1;
                arrays[n - 3] = u16::try_from(id).map_err(|_| Bad)?;
                types[n - 3] = kind as u16;
            }
            (5, 0x1a, STRING) => {
                s.symbol(Scope::encoded_string(d, &mut values)? as usize)?;
            }
            (6 | 8, 0xa, OBJECT_ARRAY) | (7 | 9, 0xa, "I") => {}
            _ => return Err(Bad),
        }
    }
    Ok((arrays, types))
}

fn empty(c: &mut Cursor<'_>, zero: u8, types: [u16; 2], arrays: [u16; 2]) -> Result<()> {
    for (index, (ty, field)) in types.into_iter().zip(arrays).enumerate() {
        let pair = c.take(0x23)?;
        let dst = pair & 15;
        if pair >> 4 != zero || dst >= c.this || index == 0 && dst == zero || c.next()? != ty {
            return Err(Bad);
        }
        c.ops.push(if index == 0 {
            Op::NewIntArray(dst, zero)
        } else {
            Op::NewArray(dst, zero)
        });
        c.store_shared(dst, field)?;
    }
    if c.next()? != 0xe {
        return Err(Bad);
    }
    c.ops.push(Op::Return(None));
    Ok(())
}

impl Arrays {
    pub(super) fn capture(
        s: &mut Symbols<'_, '_>,
        class: &DexClass,
        def: usize,
        ctor: u16,
        object_init: u16,
    ) -> Result<Self> {
        let d = s.d;
        let (arrays, types) = declarations(s, class, def)?;
        let mut fields = Fields::read(s, class, def)?;
        let m = class.method("<clinit>", "()V").ok_or(Bad)?;
        let mut c = Cursor::straight(d, class, m, 0, 0, 10)?;
        let zero = c.local_number(0)?;
        empty(&mut c, zero, types, arrays)?;
        let first = c.finish(0)?;
        let m = declared(class, ctor, &[0x10001])?;
        let mut c = Cursor::straight(d, class, m, 1, 2, 5)?;
        let zero = c.local_number(0)?;
        let sized = c.invoke(0x70, &[c.this, zero])?;
        let m = declared(class, sized, &[0x10001])?;
        if !m.direct || m.name != "<init>" || m.signature != "(I)V" || c.next()? != 0xe {
            return Err(Bad);
        }
        c.ops.push(Op::Return(None));
        let second = c.finish(1)?;
        let mut c = Cursor::straight(d, class, m, 2, 2, 21)?;
        if c.invoke(0x70, &[c.this])? != object_init {
            return Err(Bad);
        }
        let large = c.branch(0x39, c.this + 1)?;
        let mut members = [0; 2];
        for (idx, (access, ty)) in [(2, "[I"), (0, OBJECT_ARRAY)].into_iter().enumerate() {
            let value = c.read_shared(arrays[idx])?;
            members[idx] = fields.take(s, glyph::store(&mut c, 0x5b, value)?, access, ty)?;
        }
        let done = c.short_jump()?;
        c.target(large)?;
        let reserve = c.invoke(0x70, &[c.this, c.this + 1])?;
        let m = declared(class, reserve, &[2])?;
        if !m.direct || !valid_identifier(&m.name) || m.signature != "(I)V" {
            return Err(Bad);
        }
        c.target(done)?;
        let zero = c.local_number(0)?;
        let size = fields.take(s, glyph::store(&mut c, 0x59, zero)?, 0, "I")?;
        let [(_, 2, remaining)] = fields.0.as_slice() else {
            return Err(Bad);
        };
        if !valid_class(&s.ty(usize::from(*remaining))?) || c.next()? != 0xe {
            return Err(Bad);
        }
        c.ops.push(Op::Return(None));
        Ok(Self {
            methods: Some([first, second, c.finish(2)?]),
            slot: 0,
            init: ctor,
            sized,
            types,
            arrays,
            members,
            size,
        })
    }
    pub(super) fn install(
        &mut self,
        start: &mut ProviderStart,
        slot: usize,
        edges: &mut early::Edges,
    ) -> Option<usize> {
        if slot + 3 > Discovery::MAX_METHODS {
            return None;
        }
        let methods = self.methods.take()?;
        for (index, method) in methods.iter().enumerate() {
            edges.trace(slot + index, &method.ops, None).ok()?;
        }
        self.slot = slot;
        let allowance = methods.iter().map(|m| m.ops.len()).sum();
        start.methods.extend(methods.map(Some));
        Some(allowance)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_zero_length_arrays_keep_source_and_declared_type() {
        let check = |raw: [u16; 9]| {
            let words = raw.map(u16::to_le_bytes);
            let mut c = Cursor {
                words: &words,
                pc: 0,
                registers: 2,
                outs: 0,
                this: 2,
                ops: Vec::new(),
            };
            empty(&mut c, 0, [7, 8], [9, 10])
        };
        let body = [0x123, 7, 0x169, 9, 0x23, 8, 0x69, 10, 0xe];
        check(body).unwrap();
        for (index, next) in [
            (0, 0x23),
            (0, 0x1123),
            (1, 8),
            (2, 0x69),
            (3, 10),
            (4, 0x1023),
            (5, 7),
            (6, 0x169),
            (7, 9),
            (8, 0x11),
        ] {
            let mut broken = body;
            broken[index] = next;
            assert!(check(broken).is_err());
        }
    }
}
