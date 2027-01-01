//! A state write and its paired getter use separate lock views of the
//! same receiver. Verify both normal exits and both catch-all cleanups.
use super::*;
const GUARD: &str = "Ljava/util/concurrent/locks/Lock;";
const GET: &str = "()Ljava/util/concurrent/locks/Lock;";

pub(crate) struct Access {
    methods: Option<[Method; 2]>,
    catches: [usize; 2],
    pub slot: usize,
    pub strategy: u16,
    pub reader: u16,
    pub read: u16,
    pub write: u16,
    pub acquire: u16,
    pub release: u16,
}

fn guarded_code<'a>(d: &File<'a>, m: &DexMethod, len: usize) -> Result<Cursor<'a>> {
    let at = m.code_offset.ok_or(Bad)?;
    let registers = d.u16(at)?;
    if !(3..=16).contains(&registers)
        || m.code_units != len
        || d.word(at + 12)? != len
        || d.u16(at + 2)? != 1
        || d.u16(at + 4)? != 1
        || d.u16(at + 6)? != 1
    {
        return Err(Bad);
    }
    Ok(Cursor {
        words: d.at(at + 16, len * 2)?.as_chunks::<2>().0,
        pc: 0,
        ops: Vec::new(),
        this: (registers - 1) as u8,
        outs: 1,
        registers,
    })
}

fn read(c: &mut Cursor<'_>, op: u8, expected: u16) -> Result<u8> {
    let (dst, id) = c.member(op, c.this)?;
    if id != expected {
        return Err(Bad);
    }
    Ok(dst)
}

fn lock(
    s: &mut Symbols<'_, '_>,
    c: &mut Cursor<'_>,
    field: u16,
    write: bool,
    acquire: bool,
    live: Option<u8>,
) -> Result<(u16, u16)> {
    let owner = read(c, 0x54, field)?;
    let getter = c.public_call(
        s,
        0x72,
        &[owner],
        API,
        if write { "writeLock" } else { "readLock" },
        GET,
    )?;
    let guard = c.result()?;
    if Some(guard) == live || Some(owner) == live {
        return Err(Bad);
    }
    let action = c.public_call(
        s,
        0x72,
        &[guard],
        GUARD,
        if acquire { "lock" } else { "unlock" },
        "()V",
    )?;
    Ok((getter, action))
}

fn cleanup(
    s: &mut Symbols<'_, '_>,
    c: &mut Cursor<'_>,
    class: &DexClass,
    m: &DexMethod,
    protected: (usize, usize),
    field: u16,
    write: bool,
    expected: (u16, u16),
) -> Result<usize> {
    let d = s.d;
    let handler = c.ops.len();
    let pc = c.pc;
    let thrown = c.catch_register()?;
    if lock(s, c, field, write, false, Some(thrown))? != expected {
        return Err(Bad);
    }
    c.throw(thrown)?;
    let at = m.code_offset.ok_or(Bad)?;
    let mut p = try_items(
        d,
        at + 16 + 2 * m.code_units,
        [(protected.0, protected.1, 1)],
    )?;
    if d.at(p, 2)? != [1, 0] {
        return Err(Bad);
    }
    p += 2;
    if d.leb(&mut p)? != pc {
        return Err(Bad);
    }
    isolated(class, m, p)?;
    Ok(handler)
}

impl Access {
    pub(super) fn capture(
        s: &mut Symbols<'_, '_>,
        class: &DexClass,
        older: &DexClass,
        load: &DexMethod,
        helper: u16,
        field: u16,
        state: u16,
        strategy: u16,
    ) -> Result<Self> {
        let d = s.d;
        let mut c = guarded_code(d, load, 49)?;
        let (write, acquire) = lock(s, &mut c, field, true, true, None)?;
        let begin = c.pc;
        let value = read(&mut c, 0x52, strategy)?;
        let manual = c.branch(0x39, value)?;
        let zero = c.local_number(0)?;
        if glyph::store(&mut c, 0x59, zero)? != state {
            return Err(Bad);
        }
        c.target(manual)?;
        let end = c.pc;
        let (again, release) = lock(s, &mut c, field, true, false, None)?;
        if again != write || c.next()? != 0 {
            return Err(Bad);
        }
        c.ops.push(Op::Nop);
        let reader = c.invoke(0x6e, &[c.this])?;
        let getter = declared(class, reader, &[1, 0x11])?;
        if getter.direct || !valid_identifier(&getter.name) || getter.signature != "()I" {
            return Err(Bad);
        }
        let result = c.local(0xa)?;
        c.ops.push(Op::Result(result));
        let skip = c.branch(0x39, result)?;
        let object = read(&mut c, 0x54, helper)?;
        let start = c.invoke(0x6e, &[object])?;
        let m = declared(older, start, &[0, 1, 0x10, 0x11])?;
        if m.direct || !valid_identifier(&m.name) || m.signature != "()V" {
            return Err(Bad);
        }
        c.target(skip)?;
        if c.next()? != 0xe {
            return Err(Bad);
        }
        c.ops.push(Op::Return(None));
        let first = cleanup(
            s,
            &mut c,
            class,
            load,
            (begin, end),
            field,
            true,
            (write, release),
        )?;
        let writer = c.finish(1)?;

        let mut c = guarded_code(d, getter, 32)?;
        let (read_lock, id) = lock(s, &mut c, field, false, true, None)?;
        if read_lock == write || id != acquire {
            return Err(Bad);
        }
        let begin = c.pc;
        let result = read(&mut c, 0x52, state)?;
        let end = c.pc;
        if lock(s, &mut c, field, false, false, Some(result))? != (read_lock, release)
            || c.take(0xf)? != result
        {
            return Err(Bad);
        }
        c.ops.push(Op::Return(Some(result)));
        let second = cleanup(
            s,
            &mut c,
            class,
            getter,
            (begin, end),
            field,
            false,
            (read_lock, release),
        )?;
        Ok(Self {
            methods: Some([writer, c.finish(1)?]),
            catches: [first, second],
            slot: 0,
            strategy,
            reader,
            read: read_lock,
            write,
            acquire,
            release,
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
            edges.trace(slot + n, &m.ops, Some(self.catches[n])).ok()?;
        }
        let allowance = methods.iter().map(|m| m.ops.len()).sum();
        self.slot = slot;
        start.methods.extend(methods.map(Some));
        Some(allowance)
    }
}
