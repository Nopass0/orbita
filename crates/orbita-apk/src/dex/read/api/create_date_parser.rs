//! Link the active use of the parser separately. Only the signed parser's
//! own static fields can be written, and each strategy must implement its
//! declaring type through the same DEX's numeric strategy and abstract base.
use super::*;

#[path = "create_calendar.rs"]
mod calendar;
#[path = "create_date_emit.rs"]
mod emit;
#[path = "create_date_selector.rs"]
mod selector;
#[path = "create_date_strategies.rs"]
mod strategies;
#[path = "create_date_match.rs"]
mod tokenizer;

const PATTERN: &str = "Ljava/util/regex/Pattern;";
const INIT_LOCALE: &str = "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V";
const COMPILE: &str = "(Ljava/lang/String;)Ljava/util/regex/Pattern;";

#[derive(Clone)]
pub(crate) struct Strategy {
    pub kind: u16,
    pub ctor: u16,
    name: String,
}
#[derive(Clone)]
pub(crate) struct Parsing {
    pub file: u16,
    pub initializer: Body,
    pub locale: u16,
    pub constructor: usize,
    pub labels: BTreeMap<u16, String>,
    pub imperial: u16,
    pub expression: u16,
    pub compile: usize,
    pub pattern: u16,
    pub caches: u16,
    pub classes: [Strategy; 5],
    pub instance: Option<alloc::boxed::Box<calendar::Construction>>,
    pub tokenizer: Option<alloc::boxed::Box<tokenizer::Tokenizer>>,
    pub selector: Option<alloc::boxed::Box<selector::Selector>>,
    pub emit: Option<alloc::boxed::Box<emit::Assembly>>,
    pub constructors: Option<alloc::boxed::Box<strategies::Constructors>>,
    pub stores: Vec<(u16, u16)>,
    pub defaults: BTreeMap<u16, StaticValue>,
    base: (u16, String),
}
impl Parsing {
    pub(crate) fn key(&self) -> usize {
        self.initializer.key(self.file)
    }
    pub(crate) fn bodies(&self) -> impl Iterator<Item = &Body> + '_ {
        core::iter::once(&self.initializer)
            .chain(self.constructors.iter().flat_map(|c| c.bodies()))
            .chain(self.instance.iter().map(|c| &c.method))
            .chain(self.tokenizer.iter().map(|t| &t.method))
            .chain(self.selector.iter().flat_map(|s| [&s.select, &s.copy]))
            .chain(self.emit.iter().flat_map(|e| e.bodies()))
    }
    pub(crate) fn keys(&self) -> impl Iterator<Item = usize> + '_ {
        self.bodies().map(|m| m.key(self.file))
    }
    pub(crate) fn ops(&self) -> usize {
        self.initializer.ops.len()
    }
    pub(super) fn validate(&self, loader: &SignedClassPath, creation: &Creation) -> Result<()> {
        if self.file != creation.file
            || self.initializer.id != creation.parser.initializer
            || self
                .labels
                .get(&self.expression)
                .is_none_or(String::is_empty)
            || self.stores.len() != STRATEGIES.len()
            || self.defaults.len() != self.stores.len() + 4
            || !loader.external_definition(PATTERN)
            || !loader.external_definition(LOCALE)
            || !loader.external_definition(MAP)
            || self.constructor == self.compile
        {
            return Err(Bad);
        }
        if let Some(instance) = &self.instance {
            self.constructors.as_ref().ok_or(Bad)?;
            instance.validate(loader, creation)?;
        }
        if let Some(tokenizer) = &self.tokenizer {
            tokenizer.validate(loader, self, creation)?;
        }
        if let Some(selector) = &self.selector {
            selector.validate(loader, self, creation)?;
        }
        if let Some(emit) = &self.emit {
            emit.validate(loader, self)?;
        }
        if let Some(ctors) = &self.constructors {
            if ctors.object != creation.printing.as_ref().ok_or(Bad)?.object
                || self
                    .classes
                    .iter()
                    .zip(ctors.bodies())
                    .any(|(class, body)| class.ctor != body.id)
            {
                return Err(Bad);
            }
        }
        for (kind, name) in self
            .classes
            .iter()
            .map(|s| (s.kind, &s.name))
            .chain(core::iter::once((self.base.0, &self.base.1)))
        {
            let path = name
                .strip_prefix('L')
                .and_then(|s| s.strip_suffix(';'))
                .ok_or(Bad)?;
            let loc = loader.lookup(&path.replace('/', "."))?.ok_or(Bad)?;
            if loc.file != usize::from(self.file)
                || loc.type_id != usize::from(kind)
                || &loc.descriptor != name
            {
                return Err(Bad);
            }
        }
        Ok(())
    }
}

// Calendar constants are loaded by the original instructions. None
// means the argument is still in the register from a previous rule.
const STRATEGIES: [(&str, usize, u8, Option<u8>); 15] = [
    ("ABBREVIATED_YEAR_STRATEGY", 1, 1, Some(1)),
    ("NUMBER_MONTH_STRATEGY", 2, 2, Some(2)),
    ("LITERAL_YEAR_STRATEGY", 0, 1, None),
    ("WEEK_OF_YEAR_STRATEGY", 0, 1, Some(3)),
    ("WEEK_OF_MONTH_STRATEGY", 0, 1, Some(4)),
    ("DAY_OF_YEAR_STRATEGY", 0, 1, Some(6)),
    ("DAY_OF_MONTH_STRATEGY", 0, 1, Some(5)),
    ("DAY_OF_WEEK_IN_MONTH_STRATEGY", 0, 1, Some(8)),
    ("HOUR_OF_DAY_STRATEGY", 0, 1, Some(11)),
    ("MODULO_HOUR_OF_DAY_STRATEGY", 3, 1, None),
    ("MODULO_HOUR_STRATEGY", 4, 1, Some(10)),
    ("HOUR_STRATEGY", 0, 1, None),
    ("MINUTE_STRATEGY", 0, 1, Some(12)),
    ("SECOND_STRATEGY", 0, 1, Some(13)),
    ("MILLISECOND_STRATEGY", 0, 1, Some(14)),
];

fn strategy(
    s: &mut Symbols<'_, '_>,
    file: usize,
    code: &File<'_>,
    pc: usize,
    name: String,
    parent: &str,
    number: bool,
) -> Result<Strategy> {
    let kind = code.u16(2 * (pc + 1))? as u16;
    let (_, class) = lookup(s, file, kind)?;
    let ctor = class.method("<init>", "(I)V").ok_or(Bad)?;
    if class.descriptor != name
        || class.parent.as_deref() != Some(parent)
        || class.access != 0
        || class.static_fields != 0
        || class.instance_fields != usize::from(number)
        || !class.interfaces.is_empty()
        || class.method("<clinit>", "()V").is_some()
        || !ctor.direct
        || ctor.access != 0x10000
        || ctor.code_offset.is_none()
        || ctor.code_units == 0
    {
        return Err(Bad);
    }
    Ok(Strategy {
        kind,
        ctor: ctor.id,
        name,
    })
}

fn store(
    c: &mut Decoder<'_, '_, '_>,
    fields: &mut BTreeMap<String, u16>,
    name: &str,
) -> Result<u16> {
    let field = fields.remove(name).ok_or(Bad)?;
    c.fixed(
        0x0069,
        Op::Startup(StartupOp::Store {
            src: 0,
            field,
            opcode: 0x69,
        }),
    )?;
    c.require(field)?;
    Ok(field)
}

pub(super) fn link(s: &mut Symbols<'_, '_>, file: usize, part: &Part) -> Result<Parsing> {
    let (def, class) = lookup(s, file, part.kind)?;
    let init = clinit(&class)?;
    if class.descriptor != part.descriptor || init.id != part.initializer || init.code_units != 149
    {
        return Err(Bad);
    }
    let prefix = class.descriptor.strip_suffix(';').ok_or(Bad)?;
    let base = alloc::format!("{prefix}$Strategy;");
    let number = alloc::format!("{prefix}$NumberStrategy;");
    let at = init.code_offset.ok_or(Bad)?;
    let code = File(s.d.at(at + 16, 2 * init.code_units)?);
    let values = static_values(
        s,
        def,
        &class,
        part.kind,
        (at, at + 16 + init.code_units * 2),
        true,
    )?;
    let mut fields = BTreeMap::new();
    let mut base_id = None;
    let mut defaults = BTreeMap::new();
    let table = Table::read(s.d, 80, 8)?;
    let maps = alloc::format!("[{MAP}");
    for (field, (ty, flags, value)) in values {
        let name = s.symbol(s.d.word(table.at(usize::from(field))? + 4)?)?;
        let descriptor = s.ty(usize::from(ty))?;
        defaults.insert(field, value);
        if name == "serialVersionUID" {
            if flags != 0x1a || descriptor != "J" || !matches!(value, StaticValue::Long(_)) {
                return Err(Bad);
            }
            continue;
        }
        let (expected, access) = match name.as_str() {
            "JAPANESE_IMPERIAL" => (LOCALE, 0x18),
            "formatPattern" => (PATTERN, 0x1a),
            "caches" => (maps.as_str(), 0x1a),
            _ => {
                if base_id.replace(ty).is_some_and(|prior| prior != ty) {
                    return Err(Bad);
                }
                (base.as_str(), 0x1a)
            }
        };
        if flags != access
            || descriptor != expected
            || value != StaticValue::Null
            || fields.insert(name, field).is_some()
        {
            return Err(Bad);
        }
    }
    let base_id = base_id.ok_or(Bad)?;
    let (_, strategy_base) = lookup(s, file, base_id)?;
    if strategy_base.descriptor != base
        || strategy_base.access != 0x400
        || strategy_base.static_fields != 0
        || strategy_base.instance_fields != 0
        || !strategy_base.interfaces.is_empty()
        || strategy_base.parent.as_deref() != Some(OBJECT)
        || strategy_base.method("<clinit>", "()V").is_some()
    {
        return Err(Bad);
    }
    let classes = [
        strategy(s, file, &code, 41, number.clone(), &base, true)?,
        strategy(
            s,
            file,
            &code,
            25,
            alloc::format!("{prefix}$1;"),
            &number,
            false,
        )?,
        strategy(
            s,
            file,
            &code,
            33,
            alloc::format!("{prefix}$2;"),
            &number,
            false,
        )?,
        strategy(
            s,
            file,
            &code,
            98,
            alloc::format!("{prefix}$3;"),
            &number,
            false,
        )?,
        strategy(
            s,
            file,
            &code,
            105,
            alloc::format!("{prefix}$4;"),
            &number,
            false,
        )?,
    ];

    let mut c = Decoder::plain(s, &class, init, (3, 0, 4, 149))?;
    let locale = c.allocate(0, LOCALE)?;
    c.label(1)?;
    c.label(2)?;
    let constructor = c.invoke(0x70, &[0, 1, 2, 2], LOCALE, "<init>", INIT_LOCALE)?;
    let imperial = store(&mut c, &mut fields, "JAPANESE_IMPERIAL")?;
    let expression = c.label(0)?;
    let compile = c.invoke(0x71, &[0], PATTERN, "compile", COMPILE)?;
    c.fixed(0x000c, Op::Result(0))?;
    let pattern = store(&mut c, &mut fields, "formatPattern")?;
    c.fixed(0x0013, Op::Const(0, 17))?;
    c.require(17)?;
    c.fixed(0x0023, Op::NewArray(0, 0))?;
    if c.type_word()? != maps {
        return Err(Bad);
    }
    let caches = store(&mut c, &mut fields, "caches")?;
    let mut stores = Vec::with_capacity(STRATEGIES.len());
    for (name, index, reg, load) in STRATEGIES {
        let class = &classes[index];
        if c.allocate(0, &class.name)? != class.kind {
            return Err(Bad);
        }
        if let Some(value) = load {
            let op = Op::Const(reg, i32::from(value));
            if value < 8 {
                c.fixed(u16::from_le_bytes([0x12, (value << 4) | reg]), op)?;
            } else {
                c.fixed(u16::from_le_bytes([0x13, reg]), op)?;
                c.require(u16::from(value))?;
            }
        }
        if c.invoke(0x70, &[0, reg], &class.name, "<init>", "(I)V")? != usize::from(class.ctor) {
            return Err(Bad);
        }
        let field = store(&mut c, &mut fields, name)?;
        stores.push((field, class.kind));
    }
    if !fields.is_empty() {
        return Err(Bad);
    }
    c.fixed(0x000e, Op::Return(None))?;
    let labels = core::mem::take(&mut c.labels);
    let mut parser = Parsing {
        instance: None,
        tokenizer: None,
        selector: None,
        emit: None,
        constructors: None,
        file: u16::try_from(file).map_err(|_| Bad)?,
        initializer: c.finish(init)?,
        locale,
        constructor,
        labels,
        imperial,
        expression,
        compile,
        pattern,
        caches,
        classes,
        stores,
        defaults,
        base: (base_id, base),
    };
    parser.constructors = strategies::link(s, &parser)
        .ok()
        .map(alloc::boxed::Box::new);
    if parser.constructors.is_some() {
        parser.instance = calendar::bind(s, def, &class, part, imperial)
            .ok()
            .map(alloc::boxed::Box::new);
    }
    if parser.instance.is_some() {
        parser.tokenizer = tokenizer::link(s, def, &class, &parser)
            .ok()
            .map(alloc::boxed::Box::new);
    }
    if parser.tokenizer.is_some() {
        parser.selector = selector::link(s, &class, &parser)
            .ok()
            .map(alloc::boxed::Box::new);
    }
    if parser.selector.is_some() {
        parser.emit = emit::link(s, &class, &parser)
            .ok()
            .map(alloc::boxed::Box::new);
    }
    Ok(parser)
}
