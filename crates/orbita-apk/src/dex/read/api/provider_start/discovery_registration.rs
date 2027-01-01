//! A capturing lifecycle callback must store its actual outer reference
//! before invoking the same base constructor used by the first listener.
use super::*;

pub(crate) struct Registration {
    body: Option<Method>,
    base: Local,
    pub slot: usize,
    pub field: u16,
    pub parent: u16,
    pub register: u16,
    pub events: [u16; 7],
}

fn constructor(c: &mut Cursor<'_>, field: u16) -> Result<u16> {
    if c.take(0x5b)? != 0x01 || c.next()? != field {
        return Err(Bad);
    }
    c.ops.push(Op::Field {
        store: true,
        register: 1,
        actor: 0,
        field,
    });
    let parent = c.invoke(0x70, &[0])?;
    if c.next()? != 0xe {
        return Err(Bad);
    }
    c.ops.push(Op::Return(None));
    Ok(parent)
}

pub(super) fn capture(
    s: &mut Symbols<'_, '_>,
    child: &DexClass,
    def: usize,
    method: &DexMethod,
    owner: u16,
    register: u16,
    locate: &impl Fn(&str) -> Option<usize>,
) -> Result<Registration> {
    let d = s.d;
    let mut p = d.word(def + 24)?;
    if child.instance_fields != 1 || p == 0 || d.leb(&mut p)? != 0 || d.leb(&mut p)? != 1 {
        return Err(Bad);
    }
    d.leb(&mut p)?;
    d.leb(&mut p)?;
    let id = next_id(d, &mut p, 0, 0)?;
    let row = Table::read(d, 80, 8)?.at(id)?;
    if d.leb(&mut p)? != 0x1010 || d.u16(row)? != d.word(def)? || d.u16(row + 2)? != owner as usize
    {
        return Err(Bad);
    }
    let field = u16::try_from(id).map_err(|_| Bad)?;
    let at = method.code_offset.ok_or(Bad)?;
    if d.u16(at)? != 2
        || d.u16(at + 2)? != 2
        || d.u16(at + 4)? != 1
        || d.u16(at + 6)? != 0
        || d.word(at + 12)? != 6
        || method.code_units != 6
    {
        return Err(Bad);
    }
    isolated(child, method, at + 28)?;
    let mut c = Cursor {
        words: d.at(at + 16, 12)?.as_chunks::<2>().0,
        pc: 0,
        ops: Vec::new(),
        registers: 2,
        outs: 1,
        this: 0,
    };
    let parent = constructor(&mut c, field)?;
    let (_, base, class) = open(s, child, parent, true, locate)?;
    let call = declared(&class, parent, &[0x10000, 0x10001])?;
    if !call.direct
        || call.name != "<init>"
        || call.signature != "()V"
        || !members::accessible_to(call.access, &class.descriptor, &child.descriptor)
    {
        return Err(Bad);
    }
    let events = hooks::callbacks(child, &class)?;
    Ok(Registration {
        body: Some(c.finish(2)?),
        base,
        slot: 0,
        field,
        parent,
        register,
        events,
    })
}

impl Registration {
    pub(super) fn finish(
        &mut self,
        start: &mut ProviderStart,
        slot: usize,
        edges: &mut early::Edges,
        first: &hooks::Binding,
        lookup: &impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) -> Option<()> {
        let base = &self.base;
        if slot >= Discovery::MAX_METHODS
            || first.parent != self.parent
            || first.register != self.register
            || !lookup(&base.owner).is_some_and(|(file, ty, flags)| {
                file as usize == base.file && ty == base.ty && flags as usize == base.access
            })
        {
            return None;
        }
        let method = self.body.take()?;
        edges.trace(slot, &method.ops, None).ok()?;
        self.slot = slot;
        start.methods.push(Some(method));
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_second_listener_captures_owner_before_parent_and_return() {
        let words = [0x015b, 23, 0x1070, 99, 0, 0xe];
        let check = |words: [u16; 6]| {
            let bytes = words.map(u16::to_le_bytes);
            let mut cursor = Cursor {
                words: &bytes,
                pc: 0,
                ops: Vec::new(),
                registers: 2,
                outs: 1,
                this: 0,
            };
            constructor(&mut cursor, 23)
        };
        assert_eq!(check(words), Ok(99));
        for (i, value) in [
            (0, 0x105b),
            (0, 0x15c),
            (1, 22),
            (2, 0x106e),
            (4, 1),
            (5, 0x11),
        ] {
            let mut bad = words;
            bad[i] = value;
            assert!(check(bad).is_err());
        }
    }
}
