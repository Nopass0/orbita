//! Typed linking of an Android paths provider override. No code is admitted
//! without both security branches, the catch-all release and final return.
//! Unsupported helper bodies remain unresolved APK-local calls.
use super::*;
use crate::dex::StartupOp;

#[path = "cache.rs"]
mod cache;
pub(crate) use cache::Cache;
#[path = "next.rs"]
mod next;
pub(crate) use next::{FollowDraft, FollowKind, Following};
#[path = "plain.rs"]
mod plain;
pub(crate) use plain::{Plain, PlainDraft};
#[path = "discovery.rs"]
mod discovery;
pub(crate) use discovery::{Discovery, DiscoveryDraft};
#[path = "parser.rs"]
mod parser;
pub(super) use parser::compile as parse;
pub(crate) use parser::{Parser, XmlApi};

const SECURITY: &str = "Ljava/lang/SecurityException;";

pub(crate) struct Override {
    pub exported: u16,
    pub grants: u16,
    pub authority: u16,
    pub split: u16,
    pub remove: u16,
    pub strategy: u16,
    pub strategy_name: String,
    pub exception: u16,
    pub exception_init: u16,
}

struct Cursor<'a> {
    words: &'a [[u8; 2]],
    pc: usize,
    ops: Vec<Op>,
    registers: usize,
    outs: usize,
    this: u8,
}

impl Cursor<'_> {
    fn next(&mut self) -> Result<u16> {
        let word = self.words.get(self.pc).ok_or(Bad)?;
        self.pc += 1;
        Ok(u16::from_le_bytes(*word))
    }
    fn take(&mut self, opcode: u8) -> Result<u8> {
        let word = self.next()?;
        if word as u8 != opcode {
            return Err(Bad);
        }
        Ok((word >> 8) as u8)
    }
    fn local(&mut self, opcode: u8) -> Result<u8> {
        let dst = self.take(opcode)?;
        if dst >= self.this {
            return Err(Bad);
        }
        Ok(dst)
    }
    fn member(&mut self, opcode: u8, receiver: u8) -> Result<(u8, u16)> {
        let pair = self.take(opcode)?;
        let dst = pair & 15;
        if pair >> 4 != receiver || dst >= self.this {
            return Err(Bad);
        }
        let field = self.next()?;
        self.ops.push(Op::Startup(StartupOp::ReadMember {
            dst,
            receiver,
            field,
        }));
        Ok((dst, field))
    }
    fn info(&mut self, symbols: &mut Symbols<'_, '_>, name: &str, kind: &str) -> Result<(u8, u16)> {
        let (dst, id) = self.member(if kind == "Z" { 0x55 } else { 0x54 }, self.this + 2)?;
        let d = symbols.d;
        let row = Table::read(d, 80, 8)?.at(id as usize)?;
        if symbols.ty(d.u16(row)?)? != INFO
            || symbols.ty(d.u16(row + 2)?)? != kind
            || symbols.symbol(d.word(row + 4)?)? != name
        {
            return Err(Bad);
        }
        Ok((dst, id))
    }
    fn branch(&mut self, opcode: u8, expected: u8) -> Result<(usize, usize)> {
        let at = self.pc;
        if self.take(opcode)? != expected {
            return Err(Bad);
        }
        let skip = self.next()? as i16;
        if skip <= 0 {
            return Err(Bad);
        }
        self.ops.push(Op::If {
            condition: opcode - 0x38,
            left: expected,
            right: None,
            target: 0,
        });
        Ok((self.ops.len() - 1, at + skip as usize))
    }
    fn target(&mut self, (ip, at): (usize, usize)) -> Result<()> {
        if self.pc != at {
            return Err(Bad);
        }
        let to = u16::try_from(self.ops.len()).map_err(|_| Bad)?;
        match self.ops.get_mut(ip) {
            Some(Op::If { target, .. } | Op::Goto(target)) => *target = to,
            _ => return Err(Bad),
        }
        Ok(())
    }
    fn invoke(&mut self, opcode: u8, args: &[u8]) -> Result<u16> {
        let word = self.next()?;
        let id = self.next()?;
        let packed = self.next()?;
        let regs = lower::arguments(word, packed, args.len(), self.outs, self.registers)?;
        if word as u8 != opcode || regs[..args.len()] != *args {
            return Err(Bad);
        }
        let call = if opcode == 0x6f {
            Call::ProviderAttach
        } else {
            Call::Local(id as usize)
        };
        self.ops.push(Op::Invoke {
            target: call,
            argc: args.len() as u8,
            args: regs,
        });
        Ok(id)
    }
    fn result(&mut self) -> Result<u8> {
        let dst = self.local(0x0c)?;
        self.ops.push(Op::Result(dst));
        Ok(dst)
    }
    fn string(&mut self, symbols: &mut Symbols<'_, '_>, scope: &mut Scope) -> Result<(u8, u16)> {
        let word = self.next()?;
        let dst = (word >> 8) as u8;
        let mut index = u32::from(self.next()?);
        if word as u8 == 0x1b {
            index |= u32::from(self.next()?) << 16;
        } else if word as u8 != 0x1a {
            return Err(Bad);
        }
        if dst >= self.this {
            return Err(Bad);
        }
        let id = scope.literal(symbols, index)?;
        self.ops.push(Op::Label(dst, id));
        Ok((dst, id))
    }
    fn monitor(&mut self, reg: u8, enter: bool) -> Result<()> {
        if self.take(if enter { 0x1d } else { 0x1e })? != reg {
            return Err(Bad);
        }
        self.ops.push(Op::Monitor {
            enter,
            register: reg,
        });
        Ok(())
    }
    fn throw(&mut self, expected: u8) -> Result<()> {
        let pos = self.pc;
        if self.take(0x27)? != expected {
            return Err(Bad);
        }
        self.ops
            .push(Op::Startup(StartupOp::Throw(expected, pos as u16)));
        Ok(())
    }
    fn denied(&mut self, symbols: &mut Symbols<'_, '_>, scope: &mut Scope) -> Result<(u16, u16)> {
        let dst = self.local(0x22)?;
        let ty = self.next()?;
        if symbols.ty(ty as usize)? != SECURITY {
            return Err(Bad);
        }
        self.ops
            .push(Op::Startup(StartupOp::Allocate { dst, kind: ty }));
        let (text, _) = self.string(symbols, scope)?;
        if dst == text {
            return Err(Bad);
        }
        let init = self.invoke(0x70, &[dst, text])?;
        import(symbols, init, SECURITY, "<init>", "(Ljava/lang/String;)V")?;
        if symbols.d.u16(symbols.methods.at(init as usize)?)? != ty as usize {
            return Err(Bad);
        }
        self.throw(dst)?;
        Ok((ty, init))
    }
}

fn import(
    symbols: &mut Symbols<'_, '_>,
    id: u16,
    owner: &str,
    name: &str,
    sig: &str,
) -> Result<()> {
    let row = symbols.methods.at(id as usize)?;
    let (actual, proto) = symbols.signature(row)?;
    if symbols.ty(symbols.d.u16(row)?)? != owner || actual != name || proto.descriptor != sig {
        return Err(Error::Framework);
    }
    Ok(())
}

// Match code-unit ranges and byte offsets relative to the encoded
// handler list. Each method verifies the whole referenced list below.
fn try_items<const N: usize>(
    d: &File<'_>,
    end: usize,
    regions: [(usize, usize, usize); N],
) -> Result<usize> {
    let aligned = end.next_multiple_of(4);
    if end != aligned && d.u16(end)? != 0 {
        return Err(Bad);
    }
    for (i, (first, limit, expected)) in regions.into_iter().enumerate() {
        let at = aligned + i * 8;
        if first >= limit
            || d.word(at)? != first
            || d.u16(at + 4)? != limit - first
            || d.u16(at + 6)? != expected
        {
            return Err(Bad);
        }
    }
    Ok(aligned + N * 8)
}

// Two monitor-protected regions lead to the same catch-all. The handler
// releases the original map and rethrows the exact captured exception.
fn guarded(
    d: &File<'_>,
    end: usize,
    regions: [(usize, usize); 2],
    handler: usize,
) -> Result<usize> {
    let mut pos = try_items(d, end, regions.map(|(lo, hi)| (lo, hi, 1)))?;
    if d.at(pos, 2)? != [1, 0] {
        return Err(Bad);
    }
    pos += 2;
    if d.leb(&mut pos)? != handler {
        return Err(Bad);
    }
    Ok(pos)
}

fn isolated(class: &DexClass, method: &DexMethod, end: usize) -> Result<()> {
    let at = method.code_offset.ok_or(Bad)?;
    if class.methods.iter().any(|m| {
        m.id != method.id
            && m.code_offset
                .is_some_and(|other| other < end && at < other + 16 + 2 * m.code_units)
    }) {
        return Err(Bad);
    }
    Ok(())
}

type Compiled = (Method, Override, Option<(Method, Cache)>);

pub(super) fn compile(
    symbols: &mut Symbols<'_, '_>,
    scope: &mut Scope,
    class: &DexClass,
    method: &DexMethod,
    def: usize,
) -> Result<Compiled> {
    let d = symbols.d;
    let at = method.code_offset.ok_or(Bad)?;
    let n = method.code_units;
    let registers = d.u16(at)?;
    let outs = d.u16(at + 4)?;
    if n > 128
        || !(5..=16).contains(&registers)
        || d.u16(at + 2)? != 3
        || outs != 3
        || d.u16(at + 6)? != 2
        || d.word(at + 12)? != n
    {
        return Err(Bad);
    }
    let this = registers as u8 - 3;
    let mut c = Cursor {
        words: d.at(at + 16, n * 2)?.as_chunks::<2>().0,
        pc: 0,
        ops: Vec::new(),
        registers,
        outs,
        this,
    };

    // Super attaches the real Application and calls the virtual onCreate.
    // The following branches must use the exact boolean fields read here.
    let parent = c.invoke(0x6f, &[this, this + 1, this + 2])?;
    import(symbols, parent, PROVIDER, "attachInfo", ATTACH)?;
    if d.u16(symbols.methods.at(parent as usize)?)? != d.word(def + 8)? {
        return Err(Bad);
    }
    let (reg, exported) = c.info(symbols, "exported", "Z")?;
    let unsafe_export = c.branch(0x39, reg)?;
    let (reg, grants) = c.info(symbols, "grantUriPermissions", "Z")?;
    let unsafe_grant = c.branch(0x38, reg)?;
    let (owner, authority) = c.info(symbols, "authority", STRING)?;
    let (separator, literal) = c.string(symbols, scope)?;
    if separator == owner || scope.strings[literal as usize].1 != ";" {
        return Err(Bad);
    }
    let split = c.invoke(0x6e, &[owner, separator])?;
    import(
        symbols,
        split,
        STRING,
        "split",
        "(Ljava/lang/String;)[Ljava/lang/String;",
    )?;
    let array = c.result()?;
    let zero = c.local(0x12)?;
    if zero == array {
        return Err(Bad);
    }
    c.ops.push(Op::Const(zero, 0));
    let first = c.local(0x46)?;
    if c.next()? != u16::from_le_bytes([array, zero]) {
        return Err(Bad);
    }
    c.ops.push(Op::GetObject(first, array, zero));

    let map = c.local(0x62)?;
    let cache = c.next()?;
    if map == first
        || !scope
            .fields
            .get(&cache)
            .is_some_and(|f| f.shared && f.kind == MAP)
    {
        return Err(Bad);
    }
    c.ops.push(Op::Startup(StartupOp::ReadStatic {
        dst: map,
        field: cache,
        opcode: 0x62,
    }));
    c.monitor(map, true)?;
    let protected = c.pc;
    let remove = c.invoke(0x6e, &[map, first])?;
    import(
        symbols,
        remove,
        MAP,
        "remove",
        "(Ljava/lang/Object;)Ljava/lang/Object;",
    )?;
    c.monitor(map, false)?;
    let released = c.pc;

    let (resource, field) = c.member(0x52, this)?;
    if resource == first
        || !scope
            .fields
            .get(&field)
            .is_some_and(|f| !f.shared && f.kind == "I")
    {
        return Err(Bad);
    }
    let strategy = c.invoke(0x71, &[this + 1, first, resource])?;
    let value = c.result()?;
    if c.take(0x5b)? != value | (this << 4) {
        return Err(Bad);
    }
    let field = c.next()?;
    let destination = scope.fields.get(&field).ok_or(Bad)?;
    if destination.shared || !valid_class(&destination.kind) {
        return Err(Bad);
    }
    c.ops.push(Op::ProviderField {
        register: value,
        field,
        store: true,
    });
    if c.next()? != 0x000e {
        return Err(Bad);
    }
    c.ops.push(Op::Return(None));

    // Binding an APK-local method is different from returning a synthetic
    // value. Validate its declaration and preserve the exact unresolved call.
    let row = symbols.methods.at(strategy as usize)?;
    let (strategy_name, proto) = symbols.signature(row)?;
    let signature = alloc::format!(
        "(Landroid/content/Context;Ljava/lang/String;I){}",
        destination.kind
    );
    let helper = class.method(&strategy_name, &signature).ok_or(Bad)?;
    if d.u16(row)? != d.word(def)?
        || helper.id != strategy
        || proto.descriptor != signature
        || helper.access != 0x0a
        || !helper.direct
        || helper.code_offset.is_none()
        || helper.code_units == 0
    {
        return Err(Bad);
    }

    let handler = c.pc;
    let caught = c.local(0x0d)?;
    if caught == map {
        return Err(Bad);
    }
    c.ops.push(Op::Startup(StartupOp::Catch(caught)));
    let cleanup = c.pc;
    c.monitor(map, false)?;
    let cleaned = c.pc;
    c.throw(caught)?;
    c.target(unsafe_grant)?;
    let (exception, exception_init) = c.denied(symbols, scope)?;
    c.target(unsafe_export)?;
    if c.denied(symbols, scope)? != (exception, exception_init) || c.pc != n {
        return Err(Bad);
    }
    let end = guarded(
        d,
        at + 16 + 2 * n,
        [(protected, released), (cleanup, cleaned)],
        handler,
    )?;
    isolated(class, method, end)?;
    let lookup = cache::compile(symbols, scope, class, helper, cache).ok();

    Ok((
        Method {
            guard: None,
            registers: registers as u8,
            params: 3,
            pairs: 0,
            ops: c.ops,
        },
        Override {
            exported,
            grants,
            authority,
            split,
            remove,
            strategy,
            strategy_name,
            exception,
            exception_init,
        },
        lookup,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_attach_monitor_must_release_on_the_exact_handler() {
        let mut bytes = vec![0u8; 23];
        for (i, n) in [
            (4, 8),
            (8, 3),
            (10, 1),
            (12, 15),
            (16, 1),
            (18, 1),
            (20, 1),
            (22, 14),
        ] {
            bytes[i] = n;
        }
        let check = |b: &[u8]| guarded(&File(b), 2, [(8, 11), (15, 16)], 14);
        assert_eq!(check(&bytes), Ok(bytes.len()));
        for i in 2..bytes.len() {
            let mut bad = bytes.clone();
            bad[i] ^= 1;
            assert!(check(&bad).is_err(), "{i}");
        }
        for n in 0..bytes.len() {
            assert!(check(&bytes[..n]).is_err());
        }
    }
}
