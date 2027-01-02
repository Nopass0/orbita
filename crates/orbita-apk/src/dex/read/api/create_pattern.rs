//! Decode the pattern parser as a single native body. The sparse payload
//! is data, not an executable continuation. Link every number, text,
//! literal and time-zone rule before admitting the factory's call.
use super::*;

#[path = "create_pattern_cases.rs"]
mod cases;
#[path = "create_estimates.rs"]
mod estimates;
#[path = "create_literals.rs"]
mod literals;
#[path = "create_months.rs"]
mod months;
#[path = "create_numbers.rs"]
mod numbers;
#[path = "create_token.rs"]
mod token;
const SYMBOLS: &str = "Ljava/text/DateFormatSymbols;";
const ARRAY_LIST: &str = "Ljava/util/ArrayList;";
const ARGUMENT: &str = "Ljava/lang/IllegalArgumentException;";
const BUILDER: &str = "Ljava/lang/StringBuilder;";
const STRING: &str = "Ljava/lang/String;";
const ARRAYS: &str = "()[Ljava/lang/String;";
const TOKEN: &str = "(Ljava/lang/String;[I)Ljava/lang/String;";
const UNIT_LIMIT: usize = 630;

#[derive(Clone)]
pub(crate) struct Pattern {
    pub file: u16,
    pub method: Body,
    pub symbols: u16,
    pub symbols_init: usize,
    pub list: u16,
    pub list_init: usize,
    pub getters: [usize; 6],
    pub length: usize,
    pub token: usize,
    pub char_at: usize,
    pub scanner: Option<alloc::boxed::Box<token::Token>>,
    pub number: usize,
    pub numbers: Option<alloc::boxed::Box<numbers::Numbers>>,
    pub substring: usize,
    pub literals: [u16; 2],
    pub text_rules: Option<alloc::boxed::Box<[literals::Literal; 2]>>,
    pub months: [u16; 2],
    pub month_rules: Option<alloc::boxed::Box<[months::Month; 2]>>,
    pub estimates: Option<alloc::boxed::Box<[estimates::Estimate; 7]>>,
    pub add: usize,
    pub codes: usize,
    pub cases: usize,
    bindings: Vec<(u16, String)>,
}
impl Pattern {
    pub(crate) fn keys(&self) -> impl Iterator<Item = usize> + '_ {
        core::iter::once(self.key())
            .chain(self.scanner.iter().map(|s| s.key(self.file)))
            .chain(
                self.numbers
                    .iter()
                    .flat_map(|n| n.bodies())
                    .map(|m| m.key(self.file)),
            )
            .chain(
                self.text_rules
                    .iter()
                    .flat_map(|rules| rules.iter())
                    .map(|r| r.key(self.file)),
            )
            .chain(
                self.month_rules
                    .iter()
                    .flat_map(|rules| rules.iter())
                    .flat_map(|r| r.keys(self.file)),
            )
            .chain(
                self.estimates
                    .iter()
                    .flat_map(|rules| rules.iter())
                    .map(|r| r.key(self.file)),
            )
    }
    pub(crate) fn operations(&self) -> usize {
        self.method.ops.len()
    }
    pub(crate) fn key(&self) -> usize {
        self.method.key(self.file)
    }
    pub(super) fn validate(&self, loader: &SignedClassPath, printing: &Printing) -> Result<()> {
        if self.file != printing.state.definition.0
            || usize::from(self.method.id) != printing.parse
            || self.number == self.token
            || self.symbols == self.list
            || self.symbols_init == self.list_init
            || self.cases != cases::BRANCHES.len()
            || self.codes != UNIT_LIMIT
            || [SYMBOLS, ARRAY_LIST, ARGUMENT, BUILDER, STRING, LIST]
                .iter()
                .any(|s| !loader.external_definition(s))
        {
            return Err(Bad);
        }
        if let Some(scan) = &self.scanner
            && (usize::from(scan.method.id) != self.token
                || scan.init == scan.text
                || scan.builder == self.symbols
                || self.char_at == self.length)
        {
            return Err(Bad);
        }
        if let Some(numbers) = &self.numbers {
            numbers.validate(loader, printing, self)?;
        }
        if let Some(rules) = &self.text_rules {
            for (index, rule) in rules.iter().enumerate() {
                if rule.object != printing.object
                    || rule.kind != self.literals[index]
                    || rule.character != (index == 0)
                {
                    return Err(Bad);
                }
            }
        }
        if let Some(rules) = &self.month_rules {
            for (index, rule) in rules.iter().enumerate() {
                if rule.object != printing.object
                    || rule.member != self.months[index]
                    || rule.initializer.id == rule.constructor.id
                {
                    return Err(Bad);
                }
            }
        }
        if let Some(estimates) = &self.estimates {
            for (i, rule) in estimates.iter().enumerate() {
                if usize::from(rule.method.id) == printing.estimate
                    || estimates[..i]
                        .iter()
                        .any(|other| other.kind == rule.kind || other.method.id == rule.method.id)
                {
                    return Err(Bad);
                }
            }
        }
        for (ty, name) in &self.bindings {
            let path = name
                .strip_prefix('L')
                .and_then(|s| s.strip_suffix(';'))
                .ok_or(Bad)?;
            let loc = loader.lookup(&path.replace('/', "."))?.ok_or(Bad)?;
            if loc.type_id != usize::from(*ty)
                || loc.file != usize::from(self.file)
                || &loc.descriptor != name
            {
                return Err(Bad);
            }
        }
        Ok(())
    }
}

struct Bound {
    symbols: Vec<(u16, String)>,
    classes: BTreeMap<&'static str, (u16, String, usize)>,
    constants: BTreeMap<&'static str, u16>,
    number: String,
}

impl Bound {
    fn read(s: &mut Symbols<'_, '_>, owner: &DexClass, method: &DexMethod) -> Result<Self> {
        let d = s.d;
        let prefix = owner.descriptor.strip_suffix(';').ok_or(Bad)?;
        let rule = alloc::format!("{prefix}$Rule;");
        let number = alloc::format!("{prefix}$NumberRule;");
        let mut symbols = Vec::new();
        let mut classes = BTreeMap::new();
        let mut constants = BTreeMap::new();
        let code = File(d.at(method.code_offset.ok_or(Bad)? + 16, 2 * UNIT_LIMIT)?);
        let mut numeric = None;
        let numeric_ctor = alloc::format!("({number})V");
        let table = Table::read(d, 80, 8)?;
        for (pc, suffix, sig, uses_number) in [
            (
                110,
                "TimeZoneNameRule",
                "(Ljava/util/TimeZone;Ljava/util/Locale;I)V",
                false,
            ),
            (153, "TwoDigitYearField", "", true),
            (217, "TwentyFourHourField", numeric_ctor.as_str(), true),
            (236, "TwelveHourField", numeric_ctor.as_str(), true),
            (268, "TextField", "(I[Ljava/lang/String;)V", false),
            (286, "TimeZoneNumberRule", "", false),
            (355, "TwoDigitMonthField", "", true),
            (361, "UnpaddedMonthField", "", true),
            (509, "CharacterLiteral", "(C)V", false),
            (520, "StringLiteral", "(Ljava/lang/String;)V", false),
        ] {
            let reference = code.u16(2 * (pc + 1))?;
            let ty = if sig.is_empty() {
                d.u16(table.at(reference)?)? as u16
            } else {
                reference as u16
            };
            let (def, class) = lookup(s, owner.file, ty)?;
            let name = alloc::format!("{prefix}${suffix};");
            let interface = if uses_number { &number } else { &rule };
            if class.descriptor != name
                || class.access != 0
                || class.parent.as_deref() != Some(OBJECT)
                || class.interfaces.as_slice() != core::slice::from_ref(interface)
            {
                return Err(Bad);
            }
            if uses_number {
                let at = d.data(d.word(def + 12)?, 4)?;
                if d.word(at)? != 1 {
                    return Err(Bad);
                }
                let id = d.u16(at + 4)? as u16;
                if numeric.replace(id).is_some_and(|prior| prior != id) {
                    return Err(Bad);
                }
            }
            if sig.is_empty() {
                let init = clinit(&class)?;
                let at = init.code_offset.ok_or(Bad)?;
                let mut fields = static_values(
                    s,
                    def,
                    &class,
                    ty,
                    (at, at + 16 + init.code_units * 2),
                    false,
                )?;
                let single = [("INSTANCE", suffix)];
                let expected: &[(&str, &str)] = if suffix == "TimeZoneNumberRule" {
                    &[
                        ("INSTANCE_NO_COLON", "NoColon"),
                        ("INSTANCE_COLON", "Colon"),
                    ]
                } else {
                    &single
                };
                if fields.len() != expected.len() {
                    return Err(Bad);
                }
                for &(field, key) in expected {
                    let id = fields
                        .iter()
                        .find_map(|(&id, (_, _, _))| {
                            let row = table.at(usize::from(id)).ok()?;
                            (s.symbol(d.word(row + 4).ok()?).ok()? == field).then_some(id)
                        })
                        .ok_or(Bad)?;
                    if fields.remove(&id) != Some((ty, 0x18, StaticValue::Null))
                        || constants.insert(key, id).is_some()
                    {
                        return Err(Bad);
                    }
                }
            } else {
                let ctor = class.method("<init>", sig).ok_or(Bad)?;
                if !ctor.direct
                    || ctor.access != 0x10000
                    || ctor.code_offset.is_none()
                    || ctor.code_units == 0
                    || class.method("<clinit>", "()V").is_some()
                {
                    return Err(Bad);
                }
                classes.insert(suffix, (ty, name.clone(), usize::from(ctor.id)));
            }
            symbols.push((ty, name));
        }
        let ty = numeric.ok_or(Bad)?;
        let (_, interface) = lookup(s, owner.file, ty)?;
        if interface.descriptor != number
            || interface.parent.as_deref() != Some(OBJECT)
            || interface.access != 0x600
            || interface.interfaces != [rule]
            || interface
                .methods
                .iter()
                .any(|m| m.direct || m.access != 0x401 || m.code_offset.is_some())
        {
            return Err(Bad);
        }
        symbols.push((ty, number.clone()));
        Ok(Self {
            symbols,
            classes,
            constants,
            number,
        })
    }
}

fn member(c: &mut Decoder<'_, '_, '_>, reg: u8, field: u16) -> Result<()> {
    c.fixed(
        u16::from_le_bytes([0x54, reg]),
        Op::Startup(StartupOp::ReadMember {
            dst: reg,
            receiver: 0,
            field,
        }),
    )?;
    c.require(field)
}

pub(super) fn link(
    s: &mut Symbols<'_, '_>,
    class: &DexClass,
    fields: [u16; 3],
    method: &DexMethod,
) -> Result<Pattern> {
    if method.code_units != UNIT_LIMIT
        || method.signature != "()Ljava/util/List;"
        || method.access != 4
        || method.direct
    {
        return Err(Bad);
    }
    let bound = Bound::read(s, class, method)?;
    let owner = &class.descriptor;
    let token = class.method("parseToken", TOKEN).ok_or(Bad)?;
    let number_sig = alloc::format!("(II){}", bound.number);
    let number = class.method("selectNumberRule", &number_sig).ok_or(Bad)?;
    if [token, number]
        .iter()
        .any(|m| m.access != 4 || m.direct || m.code_offset.is_none() || m.code_units == 0)
    {
        return Err(Bad);
    }
    let mut c = Decoder::plain(s, class, method, (20, 1, 4, UNIT_LIMIT))?;
    c.fixed(0x0008, Op::Move(0, 19))?;
    c.require(19)?;
    let symbols = c.allocate(1, SYMBOLS)?;
    member(&mut c, 2, fields[2])?;
    let symbols_init = c.invoke(0x70, &[1, 2], SYMBOLS, "<init>", "(Ljava/util/Locale;)V")?;
    let list = c.allocate(2, ARRAY_LIST)?;
    let list_init = c.invoke(0x70, &[2], ARRAY_LIST, "<init>", "()V")?;
    let mut getters = [0; 6];
    for (i, name) in [
        "getEras",
        "getMonths",
        "getShortMonths",
        "getWeekdays",
        "getShortWeekdays",
        "getAmPmStrings",
    ]
    .into_iter()
    .enumerate()
    {
        getters[i] = c.invoke(0x6e, &[1], SYMBOLS, name, ARRAYS)?;
        let dst = 3 + i as u8;
        c.fixed(u16::from_le_bytes([0x0c, dst]), Op::Result(dst))?;
    }
    member(&mut c, 9, fields[0])?;
    let length = c.invoke(0x6e, &[9], STRING, "length", "()I")?;
    c.fixed(0x090a, Op::Result(9))?;
    c.fixed(0x1a12, Op::Const(10, 1))?;
    c.fixed(0xab23, Op::NewIntArray(11, 10))?;
    if c.type_word()? != "[I" {
        return Err(Bad);
    }
    c.fixed(0x0c12, Op::Const(12, 0))?;
    let (char_at, add, substring) = cases::decode(
        &mut c,
        &bound,
        owner,
        fields,
        length,
        usize::from(token.id),
        usize::from(number.id),
    )?;
    let codes = method.code_units;
    let method = c.finish(method)?;
    let scanner = token::link(s, class, token, length, char_at)
        .ok()
        .map(alloc::boxed::Box::new);
    let numbers = scanner
        .as_ref()
        .and_then(|_| numbers::link(s, class, number, &bound).ok())
        .map(alloc::boxed::Box::new);
    let text_rules = scanner
        .as_ref()
        .and_then(|_| literals::link(s, class, &bound).ok())
        .map(alloc::boxed::Box::new);
    let month_rules = scanner
        .as_ref()
        .and_then(|_| months::link(s, class, &bound).ok())
        .map(alloc::boxed::Box::new);
    let mut pattern = Pattern {
        estimates: None,
        file: class.file as u16,
        method,
        symbols,
        symbols_init,
        list,
        list_init,
        getters,
        length,
        token: usize::from(token.id),
        char_at,
        scanner,
        numbers,
        text_rules,
        month_rules,
        months: [
            *bound.constants.get("TwoDigitMonthField").ok_or(Bad)?,
            *bound.constants.get("UnpaddedMonthField").ok_or(Bad)?,
        ],
        literals: [
            bound.classes.get("CharacterLiteral").ok_or(Bad)?.0,
            bound.classes.get("StringLiteral").ok_or(Bad)?.0,
        ],
        substring,
        number: usize::from(number.id),
        add,
        codes,
        cases: cases::BRANCHES.len(),
        bindings: bound.symbols,
    };
    pattern.estimates = estimates::link(s, &pattern)
        .ok()
        .map(alloc::boxed::Box::new);
    Ok(pattern)
}
