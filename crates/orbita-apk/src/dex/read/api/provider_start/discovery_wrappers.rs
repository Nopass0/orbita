//! Link the real SDK read, conditional call and API wrapper. Keep all
//! branches in native code, including the pre-18 return.
use super::*;

pub(crate) struct Begin {
    pub sdk: u16,
    pub api: u16,
    pub service: u16,
    pub tag: (u16, String),
    pub end_name: String,
}

fn static_fields(
    symbols: &mut Symbols<'_, '_>,
    def: usize,
    class: &DexClass,
) -> Result<(u16, String)> {
    let d = symbols.d;
    let mut code = d.word(def + 24)?;
    let mut values = d.word(def + 28)?;
    if class.static_fields != 6
        || class.instance_fields != 0
        || code == 0
        || values == 0
        || d.leb(&mut values)? != 1
        || d.leb(&mut code)? != 6
        || d.leb(&mut code)? != 0
        || class.methods.iter().any(|m| m.name == "<clinit>")
    {
        return Err(Bad);
    }
    d.leb(&mut code)?;
    d.leb(&mut code)?;
    let id = Scope::encoded_string(d, &mut values)?;
    let text = symbols.symbol(id as usize)?;
    if !crate::xml::visible(&text, 256) {
        return Err(Bad);
    }
    let table = Table::read(d, 80, 8)?;
    let mut names = BTreeSet::new();
    let mut key = 0;
    let mut tag = None;
    let mut long = false;
    for i in 0..6 {
        key = next_id(d, &mut code, key, i)?;
        let row = table.at(key)?;
        let flags = d.leb(&mut code)?;
        if d.u16(row)? != d.word(def)? || !names.insert(symbols.symbol(d.word(row + 4)?)?) {
            return Err(Bad);
        }
        match (flags, symbols.ty(d.u16(row + 2)?)?.as_str()) {
            (0x18, STRING) if i == 0 => tag = Some(u16::try_from(key).map_err(|_| Bad)?),
            (0xa, REFLECT) => (),
            (0xa, "J") if !long => long = true,
            _ => return Err(Bad),
        }
    }
    if !long {
        return Err(Bad);
    }
    Ok((tag.ok_or(Bad)?, text))
}

fn bridge_class(
    symbols: &mut Symbols<'_, '_>,
    file: usize,
    name: &str,
    trace: &str,
    ordinal: usize,
) -> Result<(usize, DexClass)> {
    let d = symbols.d;
    if ordinal >= d.word(96)?
        || name.rsplit_once('/').map(|s| s.0) != trace.rsplit_once('/').map(|s| s.0)
    {
        return Err(Bad);
    }
    let def = d.word(100)? + 32 * ordinal;
    let access = d.word(def + 4)?;
    if !matches!(access, 0 | 1 | 0x10 | 0x11)
        || d.word(def + 28)? != 0
        || symbols.ty(d.word(def)?)? != name
        || symbols.parent(def, name)?.as_deref() != Some(OBJECT)
    {
        return Err(Bad);
    }
    let mut class = DexClass {
        file,
        descriptor: name.into(),
        parent: Some(OBJECT.into()),
        access,
        interfaces: Vec::new(),
        static_fields: 0,
        instance_fields: 0,
        methods: Vec::new(),
    };
    symbols.members(def, &mut class)?;
    if !class.interfaces.is_empty()
        || class.static_fields != 0
        || class.instance_fields != 0
        || class.methods.iter().any(|m| m.name == "<clinit>")
    {
        return Err(Bad);
    }
    Ok((def, class))
}

impl Cursor<'_> {
    fn begin_if_supported(&mut self) -> Result<(u16, u16)> {
        let dst = self.local(0x60)?;
        let field = self.next()?;
        self.ops.push(Op::Startup(StartupOp::ReadStatic {
            dst,
            field,
            opcode: 0x60,
        }));
        let level = self.local(0x13)?;
        let threshold = i32::from(self.next()? as i16);
        if threshold != 18 || level == dst {
            return Err(Bad);
        }
        self.ops.push(Op::Const(level, threshold));
        let pc = self.pc;
        if self.take(0x34)? != dst | (level << 4) {
            return Err(Bad);
        }
        let offset = self.next()? as i16;
        if offset <= 0 {
            return Err(Bad);
        }
        let branch = (self.ops.len(), pc + offset as usize);
        self.ops.push(Op::If {
            condition: 2,
            left: dst,
            right: Some(level),
            target: 0,
        });
        let api = self.invoke(0x71, &[self.this])?;
        self.target(branch)?;
        if self.next()? != 0xe {
            return Err(Bad);
        }
        self.ops.push(Op::Return(None));
        Ok((field, api))
    }
}

pub(super) fn read(
    symbols: &mut Symbols<'_, '_>,
    file: usize,
    sites: &lookup::Sites,
    locate: &impl Fn(&str) -> Option<usize>,
) -> Result<(Method, Method, Begin, [(String, u16); 2])> {
    let d = symbols.d;
    let (def, class) = local(symbols, d, file, &sites.trace, OBJECT, locate)?;
    let tag = static_fields(symbols, def, &class)?;
    let outer = declared(&class, sites.begin, &[9, 0x19])?;
    let end = declared(&class, sites.end, &[9, 0x19])?;
    if !outer.direct || !end.direct {
        return Err(Bad);
    }
    let mut c = Cursor::straight(d, &class, outer, 1, 1, 16)?;
    let (sdk, api) = c.begin_if_supported()?;
    let first = c.finish(1)?;
    let row = Table::read(d, 80, 8)?.at(usize::from(sdk))?;
    if symbols.ty(d.u16(row)?)? != VERSION
        || symbols.ty(d.u16(row + 2)?)? != "I"
        || symbols.symbol(d.word(row + 4)?)? != "SDK_INT"
    {
        return Err(Bad);
    }
    let owner = body::owner(symbols, api)?;
    body::ordinary(symbols, api, "(Ljava/lang/String;)V")?;
    let (base, helper) = bridge_class(
        symbols,
        file,
        &owner,
        &sites.trace,
        locate(&owner).ok_or(Bad)?,
    )?;
    let inner = declared(&helper, api, &[9, 0x19])?;
    let at = inner.code_offset.ok_or(Bad)?;
    if !inner.direct
        || inner.code_units != 4
        || d.u16(at)? != 1
        || d.u16(at + 2)? != 1
        || d.u16(at + 4)? != 1
        || d.u16(at + 6)? != 0
        || d.word(at + 12)? != 4
    {
        return Err(Bad);
    }
    isolated(&helper, inner, at + 24)?;
    let mut c = Cursor {
        words: d.at(at + 16, 8)?.as_chunks::<2>().0,
        pc: 0,
        ops: Vec::new(),
        registers: 1,
        outs: 1,
        this: 0,
    };
    let service = c.invoke(0x71, &[0])?;
    import(
        symbols,
        service,
        TRACE,
        "beginSection",
        "(Ljava/lang/String;)V",
    )?;
    if c.next()? != 0xe {
        return Err(Bad);
    }
    c.ops.push(Op::Return(None));
    let owners = [
        (
            sites.trace.clone(),
            u16::try_from(d.word(def)?).map_err(|_| Bad)?,
        ),
        (owner, u16::try_from(d.word(base)?).map_err(|_| Bad)?),
    ];
    Ok((
        first,
        c.finish(1)?,
        Begin {
            end_name: end.name.clone(),
            sdk,
            api,
            service,
            tag,
        },
        owners,
    ))
}
