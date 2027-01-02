//! Validate the printer's active class, constructor and rule-list setup.
//! All fields are declared in this class. Its static map uses the same
//! desugared implementation that the enclosing formatter cache selected.
use super::*;

#[path = "create_pattern.rs"]
mod pattern;
pub(crate) use pattern::Pattern;

const LIST: &str = "Ljava/util/List;";

#[derive(Clone)]
pub(crate) struct Printing {
    pub state: Entry,
    pub constructor: Body,
    pub init: Body,
    pub object: usize,
    pub fields: [u16; 3],
    pub parse: usize,
    pub pattern: Option<alloc::boxed::Box<Pattern>>,
    pub rule: u16,
    pub rules: u16,
    pub array: u16,
    pub size: usize,
    pub to_array: usize,
    pub estimate: usize,
    pub maximum: u16,
}

impl Printing {
    pub(crate) fn keys(&self) -> [usize; 3] {
        let file = self.state.definition.0;
        [
            self.state.key(),
            self.constructor.key(file),
            self.init.key(file),
        ]
    }
    pub(super) fn append(
        &self,
        methods: &mut Vec<Option<Method>>,
        edges: &mut early::Edges,
    ) -> Result<()> {
        let method = self.state.method();
        edges.trace(self.state.key(), &method.ops, None)?;
        methods.push(Some(method));
        let file = self.state.definition.0;
        self.constructor.append(file, methods, edges)?;
        self.init.append(file, methods, edges)
    }
    pub(super) fn validate(
        &self,
        creation: &Creation,
        link: &Dispatch,
        plan: &Plan,
        loader: &SignedClassPath,
    ) -> Result<()> {
        if let Some(pattern) = &self.pattern {
            pattern.validate(loader, self)?;
        }
        let map = &plan.entries[1];
        let part = &creation.printer;
        let entry = &self.state;
        if entry.definition != (creation.file, part.kind, part.initializer)
            || entry.owner != part.descriptor
            || self.constructor.id != part.constructor
            || self.object != link.object
            || entry.allocated != map.allocated
            || entry.allocation != map.allocation
            || entry.constructor != map.constructor
            || entry.field == map.field
            || entry.field_type != MAP
            || entry.capacity().is_none()
            || self.rules == self.maximum
            || self.parse == self.estimate
            || !loader.external_definition(LIST)
        {
            return Err(Bad);
        }
        let name = alloc::format!("{}$Rule;", part.descriptor.strip_suffix(';').ok_or(Bad)?);
        let path = name
            .strip_prefix('L')
            .and_then(|s| s.strip_suffix(';'))
            .ok_or(Bad)?;
        let loc = loader.lookup(&path.replace('/', "."))?.ok_or(Bad)?;
        if loc.file != usize::from(creation.file)
            || loc.type_id != usize::from(self.rule)
            || loc.descriptor != name
        {
            return Err(Bad);
        }
        Ok(())
    }
}

pub(super) fn link(s: &mut Symbols<'_, '_>, file: usize, part: &Part) -> Result<Printing> {
    let (def, class) = lookup(s, file, part.kind)?;
    if class.descriptor != part.descriptor || class.instance_fields != 5 {
        return Err(Bad);
    }
    let (state, _) = decode(s, def, &class, true)?;
    // The only two declared locals must be the distinct map and
    // capacity registers consumed by the constructor.
    if state.code.registers != 2 || state.code.capacity.is_none() || state.field_type != MAP {
        return Err(Bad);
    }
    let fields = members(s, def, &class)?;
    let owner = &part.descriptor;
    let rule_name = alloc::format!("{}$Rule;", owner.strip_suffix(';').ok_or(Bad)?);
    let array = alloc::format!("[{rule_name}");
    let mut select = |name: &str, ty: &str, flags| -> Result<u16> {
        let field = fields.get(name).ok_or(Bad)?;
        if field.flags != flags || s.ty(usize::from(field.ty))? != ty {
            return Err(Bad);
        }
        Ok(field.id)
    };
    let declared = [
        select("mPattern", "Ljava/lang/String;", 0x12)?,
        select("mTimeZone", ZONE, 0x12)?,
        select("mLocale", LOCALE, 0x12)?,
    ];
    let rules = select("mRules", &array, 0x82)?;
    let maximum = select("mMaxLengthEstimate", "I", 0x82)?;
    let init = class.method("init", "()V").ok_or(Bad)?;
    let parse = class
        .method("parsePattern", "()Ljava/util/List;")
        .ok_or(Bad)?;
    if init.access != 2
        || !init.direct
        || init.code_units != 37
        || parse.access != 4
        || parse.direct
        || parse.code_offset.is_none()
        || parse.code_units == 0
    {
        return Err(Bad);
    }
    let reference = s.d.u16(init.code_offset.ok_or(Bad)? + 16 + 2 * 29)?;
    let row = s.methods.at(reference)?;
    let rule = s.d.u16(row)? as u16;
    let (_, interface) = lookup(s, file, rule)?;
    let estimate = interface.method("estimateLength", "()I").ok_or(Bad)?;
    if interface.descriptor != rule_name
        || interface.access != 0x600
        || interface.parent.as_deref() != Some(OBJECT)
        || !interface.interfaces.is_empty()
        || interface.static_fields != 0
        || interface.instance_fields != 0
        || estimate.access != 0x401
        || estimate.direct
        || estimate.code_offset.is_some()
        || usize::from(estimate.id) != reference
    {
        return Err(Bad);
    }
    let ctor = constructor(&class, INIT)?;
    let mut c = Decoder::plain(s, &class, ctor, (4, 4, 1, 13))?;
    let object = c.invoke(0x70, &[0], OBJECT, "<init>", "()V")?;
    for (index, field) in declared.into_iter().enumerate() {
        let reg = 1 + index as u8;
        c.fixed(
            u16::from_le_bytes([0x5b, reg]),
            Op::Field {
                actor: 0,
                register: reg,
                store: true,
                field,
            },
        )?;
        c.require(field)?;
    }
    if c.invoke(0x70, &[0], owner, "init", "()V")? != usize::from(init.id) {
        return Err(Bad);
    }
    c.fixed(0x000e, Op::Return(None))?;
    let constructor = c.finish(ctor)?;
    let mut c = Decoder::plain(s, &class, init, (5, 1, 2, 37))?;
    if c.invoke(0x6e, &[4], owner, "parsePattern", "()Ljava/util/List;")? != usize::from(parse.id) {
        return Err(Bad);
    }
    c.fixed(0x000c, Op::Result(0))?;
    let size = c.invoke(0x72, &[0], LIST, "size", "()I")?;
    c.fixed(0x010a, Op::Result(1))?;
    c.fixed(0x1123, Op::NewArray(1, 1))?;
    if c.type_word()? != array {
        return Err(Bad);
    }
    let to_array = c.invoke(
        0x72,
        &[0, 1],
        LIST,
        "toArray",
        "([Ljava/lang/Object;)[Ljava/lang/Object;",
    )?;
    c.fixed(0x010c, Op::Result(1))?;
    let array = c.cast(1, &array)?;
    if array != fields.get("mRules").ok_or(Bad)?.ty {
        return Err(Bad);
    }
    c.fixed(
        0x415b,
        Op::Field {
            store: true,
            actor: 4,
            register: 1,
            field: rules,
        },
    )?;
    c.require(rules)?;
    c.fixed(0x0212, Op::Const(2, 0))?;
    c.fixed(0x1121, Op::ArrayLength(1, 1))?;
    c.fixed(
        0x01d8,
        Op::Literal {
            operation: 0,
            dst: 1,
            left: 1,
            right: -1,
        },
    )?;
    c.require(0xff01)?;
    c.fixed(
        0x013a,
        Op::If {
            condition: 2,
            left: 1,
            right: None,
            target: 19,
        },
    )?;
    c.require(12)?;
    c.fixed(
        0x4354,
        Op::Startup(StartupOp::ReadMember {
            dst: 3,
            receiver: 4,
            field: rules,
        }),
    )?;
    c.require(rules)?;
    c.fixed(0x0346, Op::GetObject(3, 3, 1))?;
    c.require(0x0103)?;
    if c.invoke(0x72, &[3], &rule_name, "estimateLength", "()I")? != reference {
        return Err(Bad);
    }
    c.fixed(0x030a, Op::Result(3))?;
    c.fixed(
        0x32b0,
        Op::Math {
            operation: 0,
            dst: 2,
            left: 2,
            right: 3,
        },
    )?;
    c.fixed(0xf328, Op::Goto(11))?;
    c.fixed(
        0x4259,
        Op::Field {
            actor: 4,
            register: 2,
            field: maximum,
            store: true,
        },
    )?;
    c.require(maximum)?;
    c.fixed(0x000e, Op::Return(None))?;
    Ok(Printing {
        state,
        constructor,
        init: c.finish(init)?,
        object,
        fields: declared,
        parse: usize::from(parse.id),
        pattern: pattern::link(s, &class, declared, parse)
            .ok()
            .map(alloc::boxed::Box::new),
        rule,
        rules,
        array,
        size,
        to_array,
        estimate: reference,
        maximum,
    })
}
