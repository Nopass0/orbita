//! Verify the APK's synchronized strategy lookup, including its cache-hit
//! path and both exception wrappers. Never replace the private parse call.
use super::*;

const ARGUMENT: &str = "Ljava/lang/IllegalArgumentException;";
const IO: &str = "Ljava/io/IOException;";
const XML: &str = "Lorg/xmlpull/v1/XmlPullParserException;";

pub(crate) struct Cache {
    pub put: u16,
    edges: early::Edges,
    pub field: u16,
    pub get: u16,
    pub cast: u16,
    pub(super) interface: String,
    pub parse: u16,
    pub parse_name: String,
}

impl Cache {
    pub(crate) fn accepts(&self, kind: &str) -> bool {
        self.interface == kind
    }
    pub(crate) fn allows(
        &self,
        id: u16,
        from: usize,
        to: usize,
        cost: usize,
        changed: u64,
    ) -> bool {
        self.edges.allows(usize::from(id), from, to, cost, changed)
    }

    pub(in crate::dex::read::api::directory::bootstrap::provider_start) fn admitted(
        &self,
        file: usize,
        lookup: impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) -> bool {
        let Some((source, ty, flags)) = lookup(&self.interface) else {
            return false;
        };
        usize::from(source) == file
            && self.cast == ty
            && matches!(flags, 0x600 | 0x601)
            && [ARGUMENT, IO, XML, "Ljava/lang/Throwable;"]
                .into_iter()
                .all(|s| lookup(s).is_none())
    }
}

impl Cursor<'_> {
    fn wrapper(
        &mut self,
        symbols: &mut Symbols<'_, '_>,
        scope: &mut Scope,
        map: u8,
    ) -> Result<(u16, u16)> {
        let caught = self.local(0x0d)?;
        self.ops.push(Op::Startup(StartupOp::Catch(caught)));
        let dst = self.local(0x22)?;
        let kind = self.next()?;
        if symbols.ty(kind as usize)? != ARGUMENT || dst == caught || [dst, caught].contains(&map) {
            return Err(Bad);
        }
        self.ops
            .push(Op::Startup(StartupOp::Allocate { dst, kind }));
        let (msg, _) = self.string(symbols, scope)?;
        if [map, dst, caught].contains(&msg) {
            return Err(Bad);
        }
        let init = self.invoke(0x70, &[dst, msg, caught])?;
        import(
            symbols,
            init,
            ARGUMENT,
            "<init>",
            "(Ljava/lang/String;Ljava/lang/Throwable;)V",
        )?;
        if symbols.d.u16(symbols.methods.at(init as usize)?)? != kind as usize {
            return Err(Bad);
        }
        self.throw(dst)?;
        Ok((kind, init))
    }
}

// The first handler is a catch-all at offset 1. The second, at offset
// 3, has two typed catches and a final catch-all. Validate the encoded
// signed size (-2), destinations and exception types in declaration order.
fn handlers(
    d: &File<'_>,
    at: usize,
    io: usize,
    xml: usize,
    cleanup: usize,
) -> Result<(usize, [usize; 2])> {
    if cleanup >= 128 || d.at(at, 4)? != [2, 0, cleanup as u8, 0x7e] {
        return Err(Bad);
    }
    let mut pos = at + 4;
    let mut kinds = [0; 2];
    for (slot, destination) in kinds.iter_mut().zip([io, xml]) {
        *slot = d.leb(&mut pos)?;
        if d.leb(&mut pos)? != destination {
            return Err(Bad);
        }
    }
    if kinds[0] == kinds[1] || d.leb(&mut pos)? != cleanup {
        return Err(Bad);
    }
    Ok((pos, kinds))
}

pub(super) fn compile(
    symbols: &mut Symbols<'_, '_>,
    scope: &mut Scope,
    class: &DexClass,
    method: &DexMethod,
    field: u16,
) -> Result<(Method, Cache)> {
    let d = symbols.d;
    let at = method.code_offset.ok_or(Bad)?;
    let n = method.code_units;
    let registers = d.u16(at)?;
    let outs = d.u16(at + 4)?;
    if !(1..=128).contains(&n)
        || !(7..=16).contains(&registers)
        || d.u16(at + 2)? != 3
        || outs != 3
        || d.u16(at + 6)? != 3
        || d.word(at + 12)? != n
    {
        return Err(Bad);
    }
    let context = registers as u8 - 3;
    let name = context + 1;
    let mut c = Cursor {
        words: d.at(at + 16, n * 2)?.as_chunks::<2>().0,
        pc: 0,
        ops: Vec::new(),
        registers,
        outs,
        this: context,
    };
    let map = c.local(0x62)?;
    if c.next()? != field {
        return Err(Bad);
    }
    c.ops.push(Op::Startup(StartupOp::ReadStatic {
        dst: map,
        field,
        opcode: 0x62,
    }));
    c.monitor(map, true)?;
    let locked = c.pc;
    let get = c.invoke(0x6e, &[map, name])?;
    import(
        symbols,
        get,
        MAP,
        "get",
        "(Ljava/lang/Object;)Ljava/lang/Object;",
    )?;
    let strategy = c.result()?;
    if strategy == map || c.take(0x1f)? != strategy {
        return Err(Bad);
    }
    let cast = c.next()?;
    let interface = symbols.ty(cast as usize)?;
    let (_, result) = method.signature.split_once(')').ok_or(Bad)?;
    if interface != result || !valid_class(&interface) {
        return Err(Bad);
    }
    c.ops.push(Op::Startup(StartupOp::Cast {
        object: strategy,
        interface: cast,
    }));
    let checked = c.pc;
    let hit = c.branch(0x39, strategy)?;
    let absent = c.pc;
    let parse = c.invoke(0x71, &[context, name, context + 2])?;
    let row = symbols.methods.at(parse as usize)?;
    let (parse_name, proto) = symbols.signature(row)?;
    let callee = class.method(&parse_name, &method.signature).ok_or(Bad)?;
    if parse == method.id
        || callee.id != parse
        || !callee.direct
        || callee.access != 0x0a
        || callee.code_offset.is_none()
        || callee.code_units == 0
        || proto.descriptor != method.signature
        || d.u16(row)? != d.u16(symbols.methods.at(method.id as usize)?)?
    {
        return Err(Bad);
    }
    let parsed = c.result()?;
    let invoked = c.pc;
    if parsed == map || c.take(0x07)? != strategy | (parsed << 4) || c.next()? != 0 {
        return Err(Bad);
    }
    c.ops.push(Op::Move(strategy, parsed));
    c.ops.push(Op::Nop);
    let storing = c.pc;
    let put = c.invoke(0x6e, &[map, name, strategy])?;
    import(
        symbols,
        put,
        MAP,
        "put",
        "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
    )?;
    let jump = c.pc;
    let displacement = c.take(0x28)? as i8;
    if displacement <= 0 {
        return Err(Bad);
    }
    let added = (c.ops.len(), jump + displacement as usize);
    c.ops.push(Op::Goto(0));

    let xml = c.pc;
    let exception = c.wrapper(symbols, scope, map)?;
    let io = c.pc;
    if c.wrapper(symbols, scope, map)? != exception {
        return Err(Bad);
    }
    c.target(hit)?;
    c.target(added)?;
    c.monitor(map, false)?;
    if c.take(0x11)? != strategy {
        return Err(Bad);
    }
    c.ops.push(Op::Return(Some(strategy)));
    let cleanup = c.pc;
    let raised = c.local(0x0d)?;
    if raised == map {
        return Err(Bad);
    }
    c.ops.push(Op::Startup(StartupOp::Catch(raised)));
    c.monitor(map, false)?;
    let released = c.pc;
    c.throw(raised)?;
    if c.pc != n {
        return Err(Bad);
    }

    let table = try_items(
        d,
        at + 16 + n * 2,
        [
            (locked, checked, 1),
            (absent, invoked, 3),
            (storing, released, 1),
        ],
    )?;
    let (end, [io_type, xml_type]) = handlers(d, table, io, xml, cleanup)?;
    if symbols.ty(io_type)? != IO || symbols.ty(xml_type)? != XML {
        return Err(Bad);
    }
    isolated(class, method, end)?;
    let mut edges = early::Edges::default();
    edges.trace(usize::from(method.id), &c.ops, None)?;
    Ok((
        Method {
            registers: registers as u8,
            params: 3,
            pairs: 0,
            guard: None,
            ops: c.ops,
        },
        Cache {
            put,
            edges,
            field,
            get,
            cast,
            interface,
            parse,
            parse_name,
        },
    ))
}

#[cfg(test)]
impl Cache {
    pub(crate) fn fixture() -> Self {
        Self {
            put: 15,
            edges: early::Edges::default(),
            field: 1,
            get: 13,
            cast: 4,
            interface: "Lapp/Strategy;".into(),
            parse: 14,
            parse_name: "parse".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_cache_needs_one_real_interface_and_no_shadowed_exception_types() {
        let cache = Cache::fixture();
        for (file, ty, flags) in [(1, 4, 0x601), (2, 5, 0x600), (2, 4, 1), (2, 4, 0x620)] {
            assert!(!cache.admitted(2, |name| {
                (name == "Lapp/Strategy;").then_some((file, ty, flags))
            }));
        }
        for bad in [IO, XML, ARGUMENT, "Ljava/lang/Throwable;"] {
            assert!(!cache.admitted(2, |name| {
                (name == "Lapp/Strategy;" || name == bad).then_some((2, 4, 0x600))
            }));
        }
        for flags in [0x600, 0x601] {
            assert!(cache.admitted(2, |name| {
                (name == "Lapp/Strategy;").then_some((2, 4, flags))
            }));
        }
    }

    #[test]
    fn provider_cache_checks_the_two_typed_destinations_and_release_on_unwind() {
        let bytes = [2, 0, 50, 0x7e, 0xe0, 1, 38, 5, 27, 50];
        let check = |bytes: &[u8]| handlers(&File(bytes), 0, 38, 27, 50);
        assert_eq!(check(&bytes), Ok((10, [224, 5])));
        for i in [0, 1, 2, 3, 6, 8, 9] {
            let mut b = bytes;
            b[i] ^= 1;
            assert!(check(&b).is_err());
        }
        assert!(check(&[2, 0, 50, 0x7e, 5, 38, 5, 27, 50]).is_err());
        for i in 0..bytes.len() {
            assert!(check(&bytes[..i]).is_err());
        }
    }
}
