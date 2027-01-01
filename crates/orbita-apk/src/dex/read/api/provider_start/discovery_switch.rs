//! Java synthetic enum maps. Resolve every field before compiling the
//! initializer, including each protected region and NoSuchFieldError catch.
use super::*;

// Secondary DEX bytes are transient. Find the candidate by its class_data
// and first enum reference, then verify its actual name in the primary DEX.
pub(super) fn owner(
    s: &mut Symbols<'_, '_>,
    file: usize,
    event: &str,
    locate: &impl Fn(&str) -> Option<usize>,
) -> Result<Class> {
    let d = s.d;
    let mut found = None;
    let defs = Table::read(d, 96, 32)?;
    for ordinal in 0..d.word(96)? {
        let def = defs.at(ordinal)?;
        if d.word(def + 4)? != 0x1000 || d.word(def + 12)? != 0 || d.word(def + 28)? != 0 {
            continue;
        }
        let data = d.word(def + 24)?;
        if data == 0 || d.at(data, 4)? != [2, 0, 1, 0] {
            continue;
        }
        let ty = u16::try_from(d.word(def)?).map_err(|_| Bad)?;
        let name = s.ty(ty as usize)?;
        if !same_package(&name, event) || locate(&name) != Some(ordinal) {
            continue;
        }
        let mut class = DexClass {
            file,
            descriptor: name.clone(),
            parent: s.parent(def, &name)?,
            access: 0x1000,
            interfaces: Vec::new(),
            static_fields: 0,
            instance_fields: 0,
            methods: Vec::new(),
        };
        if class.parent.as_deref() != Some(OBJECT) {
            continue;
        }
        s.members(def, &mut class)?;
        let mut item = Class {
            class,
            ty,
            fields: Vec::new(),
            constants: Vec::new(),
            text: None,
        };
        item.fields(s, def)?;
        if item.fields.len() != 2 || item.fields.iter().any(|f| f.access != 0x1018) {
            continue;
        }
        let m = item.initializer()?;
        let code = m.code_offset.ok_or(Bad)?;
        if m.code_units < 3
            || d.u16(code + 16)? != 0x71
            || body::owner(s, d.u16(code + 18)? as u16)? != event
        {
            continue;
        }
        if found.replace(item).is_some() {
            return Err(Bad);
        }
    }
    found.ok_or(Bad)
}

fn literal(c: &mut Cursor<'_>, live: &[u8], constants: &mut [u8; 16]) -> Result<()> {
    let packed = c.take(0x12)?;
    let dst = packed & 15;
    let number = packed >> 4;
    if dst >= c.this || !(1..=7).contains(&number) || live.contains(&dst) {
        return Err(Bad);
    }
    constants[dst as usize] = number;
    c.ops.push(Op::Const(dst, number as i32));
    Ok(())
}

fn is_literal(c: &Cursor<'_>) -> bool {
    c.words.get(c.pc).is_some_and(|word| word[0] == 0x12)
}

#[derive(Default)]
struct Plan {
    regions: Vec<(usize, usize, usize)>,
    constants: [u8; 16],
    keys: [u8; 7],
}

impl Plan {
    fn table(
        &mut self,
        s: &mut Symbols<'_, '_>,
        c: &mut Cursor<'_>,
        map: &Class,
        name: &str,
        count: usize,
    ) -> Result<TableLink> {
        let call = c.public_call(s, 0x71, &[], name, "values", &alloc::format!("()[{name}"))?;
        let values = c.result()?;
        let pair = c.take(0x21)?;
        let length = pair & 15;
        if length >= c.this || pair >> 4 != values {
            return Err(Bad);
        }
        c.ops.push(Op::ArrayLength(length, values));
        let pair = c.take(0x23)?;
        let array = pair & 15;
        let kind = c.next()?;
        if array >= c.this
            || pair >> 4 != length
            || s.ty(kind as usize)? != "[I"
            || c.take(0x69)? != array
        {
            return Err(Bad);
        }
        c.ops.push(Op::NewIntArray(array, length));
        let field = c.next()?;
        if map.field(field)?.ty != kind {
            return Err(Bad);
        }
        c.ops.push(Op::Startup(StartupOp::Store {
            src: array,
            field,
            opcode: 0x69,
        }));
        for dst in [values, length, array] {
            self.constants[dst as usize] = 0;
        }
        let mut table = TableLink {
            field,
            call,
            ordinal: 0,
            reads: Vec::new(),
        };
        let mut used = 0u8;
        for i in 0..count {
            if is_literal(c) {
                literal(
                    c,
                    if i == 0 {
                        core::slice::from_ref(&array)
                    } else {
                        &[]
                    },
                    &mut self.constants,
                )?;
            }
            let begin = c.pc;
            let map = if i == 0 { array } else { c.read_shared(field)? };
            let constant = c.local(0x62)?;
            iteration::spare(constant, &[map])?;
            let id = c.next()?;
            let label = alias(s, id, name, name)?;
            if !valid_identifier(&label)
                || table
                    .reads
                    .iter()
                    .any(|a| a.reference == id || a.name == label)
            {
                return Err(Bad);
            }
            table.reads.push(Alias {
                reference: id,
                field: id,
                name: label,
            });
            c.ops.push(Op::Startup(StartupOp::ReadStatic {
                dst: constant,
                field: id,
                opcode: 0x62,
            }));
            let method = c.public_call(s, 0x6e, &[constant], name, "ordinal", "()I")?;
            if i > 0 && method != table.ordinal {
                return Err(Bad);
            }
            table.ordinal = method;
            let index = c.int_result()?;
            iteration::spare(index, &[map])?;
            for dst in [map, constant, index] {
                self.constants[dst as usize] = 0;
            }
            if is_literal(c) {
                literal(c, &[map, index], &mut self.constants)?;
            }
            let src = c.local(0x4b)?;
            let key = self.constants[src as usize];
            if c.next()? != u16::from_le_bytes([map, index])
                || !(1..=count).contains(&(key as usize))
                || used & (1 << key) != 0
            {
                return Err(Bad);
            }
            used |= 1 << key;
            *self.keys.get_mut(i).ok_or(Bad)? = key;
            c.ops.push(Op::PutArrayInt(src, map, index));
            let end = c.pc;
            let done = c.short_jump()?;
            self.regions.push((begin, end, c.pc));
            let caught = c.catch_register()?;
            self.constants[caught as usize] = 0;
            c.target(done)?;
        }
        Ok(table)
    }

    fn handlers(&self, s: &mut Symbols<'_, '_>, at: usize) -> Result<usize> {
        let d = s.d;
        let base = at + self.regions.len() * 8;
        let mut p = base;
        if d.leb(&mut p)? != self.regions.len() {
            return Err(Bad);
        }
        for (i, &(begin, end, handler)) in self.regions.iter().enumerate() {
            let entry = at + i * 8;
            if d.word(entry)? != begin
                || d.u16(entry + 4)? != end - begin
                || d.u16(entry + 6)? != p - base
                || d.at(p, 1)? != [1]
            {
                return Err(Bad);
            }
            p += 1;
            if s.ty(d.leb(&mut p)?)? != MISSING || d.leb(&mut p)? != handler {
                return Err(Bad);
            }
        }
        Ok(p)
    }
}

pub(super) fn compile(
    s: &mut Symbols<'_, '_>,
    map: &Class,
    m: &DexMethod,
    event: &str,
    state: &Class,
) -> Result<(Method, [TableLink; 2])> {
    let d = s.d;
    let at = m.code_offset.ok_or(Bad)?;
    let n = m.code_units;
    let registers = d.u16(at)?;
    let states = state.class.static_fields.checked_sub(1).ok_or(Bad)?;
    let events = d.u16(at + 6)?.checked_sub(states).ok_or(Bad)?;
    if !(1..=7).contains(&events)
        || !(1..=7).contains(&states)
        || !(3..=16).contains(&registers)
        || d.u16(at + 2)? != 0
        || d.u16(at + 4)? != 1
        || d.word(at + 12)? != n
        || !(20..=212).contains(&n)
    {
        return Err(Bad);
    }
    let mut c = Cursor {
        words: d.at(at + 16, n * 2)?.as_chunks::<2>().0,
        pc: 0,
        ops: Vec::new(),
        registers,
        outs: 1,
        this: registers as u8,
    };
    let mut plan = Plan::default();
    let first = plan.table(s, &mut c, map, event, events)?;
    let mut second = plan.table(s, &mut c, map, &state.class.descriptor, states)?;
    for read in &mut second.reads {
        if resolve_field(&state.fields, state.ty, &read.name)? != read.reference {
            return Err(Bad);
        }
    }
    if first.field == second.field || c.next()? != 0xe {
        return Err(Bad);
    }
    c.ops.push(Op::Return(None));
    let end = at + 16 + n * 2;
    if n % 2 == 1 && d.u16(end)? != 0 {
        return Err(Bad);
    }
    isolated(&map.class, m, plan.handlers(s, end.next_multiple_of(4))?)?;
    Ok((c.finish(0)?, [first, second]))
}

// A listener adapter uses a different synthetic class and a single
// Event table. Retain its exact field IDs, key assignments and handlers.
pub(in crate::dex::read::api::directory::bootstrap) fn listener_table(
    s: &mut Symbols<'_, '_>,
    caller: &DexClass,
    selector: u16,
    event: &str,
    locate: &impl Fn(&str) -> Option<usize>,
) -> Result<(Method, ListenerTable)> {
    let d = s.d;
    let field = Table::read(d, 80, 8)?.at(usize::from(selector))?;
    let ty = d.u16(field)? as u16;
    let name = s.ty(usize::from(ty))?;
    if !same_package(&name, &caller.descriptor) || s.ty(d.u16(field + 2)?)? != "[I" {
        return Err(Bad);
    }
    let index = locate(&name).ok_or(Bad)?;
    if index >= d.word(96)? {
        return Err(Bad);
    }
    let def = d.word(100)? + 32 * index;
    if d.word(def)? != usize::from(ty)
        || d.word(def + 4)? != 0x1000
        || d.word(def + 12)? != 0
        || d.word(def + 28)? != 0
    {
        return Err(Bad);
    }
    let mut class = DexClass {
        file: caller.file,
        descriptor: name.clone(),
        parent: s.parent(def, &name)?,
        access: 0x1000,
        interfaces: Vec::new(),
        static_fields: 0,
        instance_fields: 0,
        methods: Vec::new(),
    };
    if class.parent.as_deref() != Some(OBJECT) {
        return Err(Bad);
    }
    s.members(def, &mut class)?;
    if class.static_fields != 1 || class.instance_fields != 0 || class.methods.len() != 1 {
        return Err(Bad);
    }
    let mut map = Class {
        class,
        ty,
        fields: Vec::new(),
        constants: Vec::new(),
        text: None,
    };
    map.fields(s, def)?;
    if map.field(selector)?.access != 0x1018 {
        return Err(Bad);
    }
    let m = map.initializer()?;
    let at = m.code_offset.ok_or(Bad)?;
    let n = m.code_units;
    let registers = d.u16(at)?;
    if d.u16(at + 6)? != 7
        || !(3..=16).contains(&registers)
        || d.u16(at + 2)? != 0
        || d.u16(at + 4)? != 1
        || d.word(at + 12)? != n
        || !(20..=160).contains(&n)
    {
        return Err(Bad);
    }
    let mut c = Cursor {
        words: d.at(at + 16, n * 2)?.as_chunks::<2>().0,
        pc: 0,
        ops: Vec::new(),
        registers,
        outs: 1,
        this: registers as u8,
    };
    let mut plan = Plan::default();
    let table = plan.table(s, &mut c, &map, event, 7)?;
    if table.field != selector || c.next()? != 0xe {
        return Err(Bad);
    }
    c.ops.push(Op::Return(None));
    let end = at + 16 + n * 2;
    if n % 2 == 1 && d.u16(end)? != 0 {
        return Err(Bad);
    }
    isolated(&map.class, m, plan.handlers(s, end.next_multiple_of(4))?)?;
    let reads = table
        .reads
        .into_iter()
        .zip(plan.keys)
        .map(|(r, key)| (r.reference, key, r.name))
        .collect();
    Ok((
        c.finish(0)?,
        ListenerTable {
            owner: name,
            file: caller.file,
            ty,
            init: m.id,
            field: selector,
            call: table.call,
            ordinal: table.ordinal,
            reads,
        },
    ))
}
