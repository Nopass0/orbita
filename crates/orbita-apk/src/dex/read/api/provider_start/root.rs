//! Link the concrete strategy's root insertion from its original class,
//! including the empty-name failure and its checked IOException handler.
use super::*;

const TEXT_UTILS: &str = "Landroid/text/TextUtils;";
const SEQUENCE: &str = "Ljava/lang/CharSequence;";
const IO: &str = "Ljava/io/IOException;";
const ARGUMENT: &str = "Ljava/lang/IllegalArgumentException;";
const BUILDER: &str = "Ljava/lang/StringBuilder;";

pub(crate) struct Root {
    pub id: u16,
    pub empty: u16,
    pub canonical: u16,
    pub put: u16,
    edges: early::Edges,
}

impl Root {
    pub(crate) fn allows(&self, from: usize, to: usize, cost: usize, changed: u64) -> bool {
        self.edges
            .allows(usize::from(self.id), from, to, cost, changed)
    }
    pub(in crate::dex::read::api::directory::bootstrap::provider_start) fn admitted(
        &self,
        lookup: impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) -> bool {
        [
            TEXT_UTILS,
            SEQUENCE,
            IO,
            ARGUMENT,
            BUILDER,
            "Ljava/lang/Throwable;",
        ]
        .into_iter()
        .all(|name| lookup(name).is_none())
    }
}

// Check the typed catch, the complete range of its try item and the
// destination of its move-exception. No catch-all or alias is accepted.
fn handler(
    d: &File<'_>,
    end: usize,
    first: usize,
    limit: usize,
    dst: usize,
) -> Result<(usize, usize)> {
    let start = try_items(d, end, [(first, limit, 1)])?;
    if d.at(start, 2)? != [1, 1] {
        return Err(Bad);
    }
    let mut p = start + 2;
    let ty = d.leb(&mut p)?;
    if d.leb(&mut p)? != dst {
        return Err(Bad);
    }
    Ok((p, ty))
}

impl Cursor<'_> {
    fn io_wrapper(
        &mut self,
        symbols: &mut Symbols<'_, '_>,
        scope: &mut Scope,
        file: u8,
    ) -> Result<()> {
        let caught = self.local(0x0d)?;
        self.ops.push(Op::Startup(StartupOp::Catch(caught)));
        let failure = self.allocate(symbols, ARGUMENT)?;
        let builder = self.allocate(symbols, BUILDER)?;
        if caught == failure || [caught, failure].contains(&builder) {
            return Err(Bad);
        }
        let init = self.invoke(0x70, &[builder])?;
        import(symbols, init, BUILDER, "<init>", "()V")?;
        let (text, _) = self.string(symbols, scope)?;
        if [caught, failure, builder].contains(&text) {
            return Err(Bad);
        }
        let append = self.invoke(0x6e, &[builder, text])?;
        import(
            symbols,
            append,
            BUILDER,
            "append",
            "(Ljava/lang/String;)Ljava/lang/StringBuilder;",
        )?;
        let other = self.invoke(0x6e, &[builder, file])?;
        import(
            symbols,
            other,
            BUILDER,
            "append",
            "(Ljava/lang/Object;)Ljava/lang/StringBuilder;",
        )?;
        let render = self.invoke(0x6e, &[builder])?;
        import(symbols, render, BUILDER, "toString", "()Ljava/lang/String;")?;
        let message = self.result()?;
        if [caught, failure].contains(&message) {
            return Err(Bad);
        }
        let construct = self.invoke(0x70, &[failure, message, caught])?;
        import(
            symbols,
            construct,
            ARGUMENT,
            "<init>",
            "(Ljava/lang/String;Ljava/lang/Throwable;)V",
        )?;
        self.throw(failure)
    }
}

pub(super) fn compile(
    symbols: &mut Symbols<'_, '_>,
    scope: &mut Scope,
    concrete: &DexClass,
    map_field: u16,
    bindings: &BTreeMap<usize, XmlApi>,
) -> Result<(Method, Root)> {
    let mut candidates = bindings.iter().filter_map(|(&id, api)| match api {
        XmlApi::AddRoot(name) => Some((id, name)),
        _ => None,
    });
    let (key, name) = candidates.next().ok_or(Bad)?;
    if candidates.next().is_some() {
        return Err(Bad);
    }
    let id = u16::try_from(key).map_err(|_| Bad)?;
    let method = concrete
        .method(name, "(Ljava/lang/String;Ljava/io/File;)V")
        .ok_or(Bad)?;
    if method.id != id || method.direct || !matches!(method.access, 0 | 1 | 0x10 | 0x11) {
        return Err(Bad);
    }
    let d = symbols.d;
    let at = method.code_offset.ok_or(Bad)?;
    let n = method.code_units;
    let registers = d.u16(at)?;
    if !(1..=96).contains(&n)
        || !(7..=16).contains(&registers)
        || d.u16(at + 2)? != 3
        || d.u16(at + 4)? != 3
        || d.u16(at + 6)? != 1
        || d.word(at + 12)? != n
    {
        return Err(Bad);
    }
    let actor = registers as u8 - 3;
    let label = actor + 1;
    let file = actor + 2;
    let mut c = Cursor {
        words: d.at(at + 16, n * 2)?.as_chunks::<2>().0,
        pc: 0,
        ops: Vec::new(),
        registers,
        outs: 3,
        this: actor,
    };

    let empty = c.invoke(0x71, &[label])?;
    import(
        symbols,
        empty,
        TEXT_UTILS,
        "isEmpty",
        "(Ljava/lang/CharSequence;)Z",
    )?;
    let check = c.local(0x0a)?;
    c.ops.push(Op::Result(check));
    let missing = c.branch(0x39, check)?;
    let first = c.pc;
    let canonical = c.invoke(0x6e, &[file])?;
    import(
        symbols,
        canonical,
        PATH,
        "getCanonicalFile",
        "()Ljava/io/File;",
    )?;
    let result = c.result()?;
    let limit = c.pc;
    if c.take(0x07)? != file | (result << 4) || c.next()? != 0 {
        return Err(Bad);
    }
    c.ops.push(Op::Move(file, result));
    c.ops.push(Op::Nop);
    let (map, field) = c.member(0x54, actor)?;
    if field != map_field {
        return Err(Bad);
    }
    let put = c.invoke(0x6e, &[map, label, file])?;
    import(
        symbols,
        put,
        MAP,
        "put",
        "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
    )?;
    if c.next()? != 0x000e {
        return Err(Bad);
    }
    c.ops.push(Op::Return(None));

    let catch_ip = c.ops.len();
    let catch_pc = c.pc;
    c.io_wrapper(symbols, scope, file)?;
    c.target(missing)?;
    let failure = c.allocate(symbols, ARGUMENT)?;
    let (text, _) = c.string(symbols, scope)?;
    if failure == text {
        return Err(Bad);
    }
    let init = c.invoke(0x70, &[failure, text])?;
    import(symbols, init, ARGUMENT, "<init>", "(Ljava/lang/String;)V")?;
    c.throw(failure)?;
    let (end, io) = handler(d, at + 16 + n * 2, first, limit, catch_pc)?;
    if symbols.ty(io)? != IO {
        return Err(Bad);
    }
    isolated(concrete, method, end)?;
    let body = c.finish(3)?;
    let mut edges = early::Edges::default();
    edges.trace(key, &body.ops, Some(catch_ip))?;
    Ok((
        body,
        Root {
            id,
            empty,
            canonical,
            put,
            edges,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_parser_root_requires_one_typed_exception_covering_only_the_canonical_file_call() {
        let raw = [6, 0, 0, 0, 4, 0, 1, 0, 1, 1, 0xe7, 0x42, 18];
        assert_eq!(handler(&File(&raw), 0, 6, 10, 18), Ok((13, 0x2167)));
        for size in 0..raw.len() {
            assert!(handler(&File(&raw[..size]), 0, 6, 10, 18).is_err());
        }
        for at in [0, 4, 6, 8, 9, 12] {
            let mut bad = raw;
            bad[at] ^= 1;
            assert!(handler(&File(&bad), 0, 6, 10, 18).is_err());
        }
        assert!(handler(&File(&raw), 0, 6, 11, 18).is_err());
        assert!(handler(&File(&raw), 0, 6, 10, 17).is_err());
    }
}
