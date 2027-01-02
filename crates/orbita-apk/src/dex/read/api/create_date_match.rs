//! Verify the entire tokenizer, including its loop, failure blocks and
//! typed array conversion. Startup may enter only this decoded method.
use super::super::control::Control;
use super::*;

const BUILDER: &str = "Ljava/lang/StringBuilder;";
const STRING: &str = "Ljava/lang/String;";
const SEQUENCE: &str = "Ljava/lang/CharSequence;";
const LIST: &str = "Ljava/util/List;";
const ARRAY_LIST: &str = "Ljava/util/ArrayList;";
const MATCHER: &str = "Ljava/util/regex/Matcher;";
const ARGUMENT: &str = "Ljava/lang/IllegalArgumentException;";
const MATCH: &str = "(Ljava/lang/CharSequence;)Ljava/util/regex/Matcher;";
const GROUP: &str = "()Ljava/lang/String;";
const REGION: &str = "(II)Ljava/util/regex/Matcher;";
const APPEND: &str = "(Ljava/lang/String;)Ljava/lang/StringBuilder;";

#[derive(Clone)]
pub(crate) struct Tokenizer {
    pub method: Body,
    pub builder: u16,
    pub builder_init: usize,
    pub list: u16,
    pub list_init: usize,
    pub matcher: usize,
    pub looking_at: usize,
    pub group: usize,
    pub end: usize,
    pub region_end: usize,
    pub region_start: usize,
    pub region: usize,
    pub current: u16,
    pub next: u16,
    pub strategy: usize,
    pub add_regex: usize,
    pub insert: usize,
    pub size: usize,
    pub array_ty: u16,
    pub to_array: usize,
    pub to_string: usize,
    pub strategies: u16,
    pub parse_pattern: u16,
}

impl Tokenizer {
    pub(crate) fn key(&self, file: u16) -> usize {
        self.method.key(file)
    }
    pub(super) fn validate(
        &self,
        loader: &SignedClassPath,
        parser: &Parsing,
        creation: &Creation,
    ) -> Result<()> {
        let init = parser.instance.as_ref().ok_or(Bad)?;
        let printer = creation
            .printing
            .as_ref()
            .and_then(|p| p.pattern.as_deref())
            .ok_or(Bad)?;
        if init.init != usize::from(self.method.id)
            || init.members.contains(&self.current)
            || self.list != printer.list
            || self.list_init != printer.list_init
            || [
                BUILDER, STRING, SEQUENCE, LIST, ARRAY_LIST, MATCHER, ARGUMENT,
            ]
            .iter()
            .any(|n| !loader.external_definition(n))
        {
            return Err(Bad);
        }
        Ok(())
    }
}

fn read(c: &mut Decoder<'_, '_, '_>, dst: u8, field: u16) -> Result<()> {
    c.fixed(
        u16::from_le_bytes([0x54, 0x70 | dst]),
        Op::Startup(StartupOp::ReadMember {
            dst,
            receiver: 7,
            field,
        }),
    )?;
    c.require(field)
}

fn write(c: &mut Decoder<'_, '_, '_>, register: u8, field: u16) -> Result<()> {
    c.fixed(
        u16::from_le_bytes([0x5b, 0x70 | register]),
        Op::Field {
            store: true,
            actor: 7,
            register,
            field,
        },
    )?;
    c.require(field)
}

fn same(actual: usize, expected: usize) -> Result<()> {
    if actual != expected {
        return Err(Bad);
    }
    Ok(())
}

pub(super) fn link(
    s: &mut Symbols<'_, '_>,
    def: usize,
    class: &DexClass,
    parser: &Parsing,
) -> Result<Tokenizer> {
    let owner = &class.descriptor;
    let ctor = parser.instance.as_ref().ok_or(Bad)?;
    let init = class.method("init", "(Ljava/util/Calendar;)V").ok_or(Bad)?;
    let strategy_ty = &parser.base.1;
    let array = alloc::format!("[{strategy_ty}");
    let select = alloc::format!("({STRING}Ljava/util/Calendar;){strategy_ty}");
    let add = alloc::format!("({owner}{BUILDER})Z");
    let strategy = class.method("getStrategy", &select).ok_or(Bad)?;
    let (_, base) = lookup(s, usize::from(parser.file), parser.base.0)?;
    let method = base.method("addRegex", &add).ok_or(Bad)?;
    if usize::from(init.id) != ctor.init
        || !strategy.direct
        || strategy.access != 2
        || strategy.code_offset.is_none()
        || strategy.code_units == 0
        || strategy.id == init.id
        || base.descriptor != *strategy_ty
        || method.direct
        || method.access != 0x400
        || method.code_offset.is_some()
    {
        return Err(Bad);
    }
    let fields = members(s, def, class)?;
    let mut field = |name: &str, descriptor: &str| -> Result<u16> {
        let f = fields.get(name).ok_or(Bad)?;
        if f.flags != 0x82 || s.ty(usize::from(f.ty))? != descriptor {
            return Err(Bad);
        }
        Ok(f.id)
    };
    let current = field("currentFormatField", STRING)?;
    let next = field("nextStrategy", strategy_ty)?;
    let strategies = field("strategies", &array)?;
    let pattern = field("parsePattern", PATTERN)?;
    let array_ty = fields.get("strategies").ok_or(Bad)?.ty;
    let strategy = usize::from(strategy.id);
    let add_regex = usize::from(method.id);
    let mut c = Decoder::plain(s, class, init, (9, 2, 3, 202))?;
    let mut flow = Control::default();
    let builder = c.allocate(0, BUILDER)?;
    let builder_init = c.invoke(0x70, &[0], BUILDER, "<init>", "()V")?;
    let list = c.allocate(1, ARRAY_LIST)?;
    let list_init = c.invoke(0x70, &[1], ARRAY_LIST, "<init>", "()V")?;
    c.fixed(
        0x0262,
        Op::Startup(StartupOp::ReadStatic {
            dst: 2,
            field: parser.pattern,
            opcode: 0x62,
        }),
    )?;
    c.require(parser.pattern)?;
    read(&mut c, 3, ctor.members[0])?;
    let matcher = c.invoke(0x6e, &[2, 3], PATTERN, "matcher", MATCH)?;
    c.fixed(0x020c, Op::Result(2))?;
    let looking_at = c.invoke(0x6e, &[2], MATCHER, "lookingAt", "()Z")?;
    c.fixed(0x030a, Op::Result(3))?;
    flow.branch(&mut c, 0x0338, 162)?;
    let group = c.invoke(0x6e, &[2], MATCHER, "group", GROUP)?;
    c.fixed(0x030c, Op::Result(3))?;
    write(&mut c, 3, current)?;
    same(
        c.invoke(0x70, &[7, 3, 8], owner, "getStrategy", &select)?,
        strategy,
    )?;
    c.fixed(0x030c, Op::Result(3))?;
    flow.mark(&c, 34)?;
    let end = c.invoke(0x6e, &[2], MATCHER, "end", "()I")?;
    c.fixed(0x040a, Op::Result(4))?;
    let region_end = c.invoke(0x6e, &[2], MATCHER, "regionEnd", "()I")?;
    c.fixed(0x050a, Op::Result(5))?;
    let region = c.invoke(0x6e, &[2, 4, 5], MATCHER, "region", REGION)?;
    same(
        c.invoke(0x6e, &[2], MATCHER, "lookingAt", "()Z")?,
        looking_at,
    )?;
    c.fixed(0x040a, Op::Result(4))?;
    flow.branch(&mut c, 0x0439, 138)?;
    c.fixed(0x0412, Op::Const(4, 0))?;
    write(&mut c, 4, next)?;
    c.fixed(0, Op::Nop)?;
    let region_start = c.invoke(0x6e, &[2], MATCHER, "regionStart", "()I")?;
    c.fixed(0x050a, Op::Result(5))?;
    same(
        c.invoke(0x6e, &[2], MATCHER, "regionEnd", "()I")?,
        region_end,
    )?;
    c.fixed(0x060a, Op::Result(6))?;
    flow.branch(&mut c, 0x6533, 101)?;
    same(
        c.invoke(0x6e, &[3, 7, 0], strategy_ty, "addRegex", &add)?,
        add_regex,
    )?;
    c.fixed(0x050a, Op::Result(5))?;
    flow.branch(&mut c, 0x0538, 74)?;
    let insert = c.invoke(0x72, &[1, 3], LIST, "add", "(Ljava/lang/Object;)Z")?;
    flow.mark(&c, 74)?;
    write(&mut c, 4, current)?;
    let size = c.invoke(0x72, &[1], LIST, "size", "()I")?;
    c.fixed(0x040a, Op::Result(4))?;
    c.fixed(0x4423, Op::NewArray(4, 4))?;
    c.require(array_ty)?;
    let to_array = c.invoke(
        0x72,
        &[1, 4],
        LIST,
        "toArray",
        "([Ljava/lang/Object;)[Ljava/lang/Object;",
    )?;
    c.fixed(0x040c, Op::Result(4))?;
    if c.cast(4, &array)? != array_ty {
        return Err(Bad);
    }
    write(&mut c, 4, strategies)?;
    let to_string = c.invoke(0x6e, &[0], BUILDER, "toString", GROUP)?;
    c.fixed(0x040c, Op::Result(4))?;
    same(
        c.invoke(0x71, &[4], PATTERN, "compile", COMPILE)?,
        parser.compile,
    )?;
    c.fixed(0x040c, Op::Result(4))?;
    write(&mut c, 4, pattern)?;
    c.fixed(0x000e, Op::Return(None))?;

    // A partial parse throws with the first unconsumed UTF-16 offset.
    flow.mark(&c, 101)?;
    let exception = c.allocate(4, ARGUMENT)?;
    if c.allocate(5, BUILDER)? != builder {
        return Err(Bad);
    }
    same(
        c.invoke(0x70, &[5], BUILDER, "<init>", "()V")?,
        builder_init,
    )?;
    c.label(6)?;
    let append = c.invoke(0x6e, &[5, 6], BUILDER, "append", APPEND)?;
    read(&mut c, 6, ctor.members[0])?;
    same(c.invoke(0x6e, &[5, 6], BUILDER, "append", APPEND)?, append)?;
    c.label(6)?;
    same(c.invoke(0x6e, &[5, 6], BUILDER, "append", APPEND)?, append)?;
    same(
        c.invoke(0x6e, &[2], MATCHER, "regionStart", "()I")?,
        region_start,
    )?;
    c.fixed(0x060a, Op::Result(6))?;
    c.invoke(
        0x6e,
        &[5, 6],
        BUILDER,
        "append",
        "(I)Ljava/lang/StringBuilder;",
    )?;
    same(c.invoke(0x6e, &[5], BUILDER, "toString", GROUP)?, to_string)?;
    c.fixed(0x050c, Op::Result(5))?;
    let exception_init = c.invoke(0x70, &[4, 5], ARGUMENT, "<init>", "(Ljava/lang/String;)V")?;
    c.fixed(0x0427, Op::Startup(StartupOp::Throw(4, 137)))?;

    flow.mark(&c, 138)?;
    same(c.invoke(0x6e, &[2], MATCHER, "group", GROUP)?, group)?;
    c.fixed(0x040c, Op::Result(4))?;
    same(
        c.invoke(0x70, &[7, 4, 8], owner, "getStrategy", &select)?,
        strategy,
    )?;
    c.fixed(0x050c, Op::Result(5))?;
    write(&mut c, 5, next)?;
    same(
        c.invoke(0x6e, &[3, 7, 0], strategy_ty, "addRegex", &add)?,
        add_regex,
    )?;
    c.fixed(0x050a, Op::Result(5))?;
    flow.branch(&mut c, 0x0538, 157)?;
    same(
        c.invoke(0x72, &[1, 3], LIST, "add", "(Ljava/lang/Object;)Z")?,
        insert,
    )?;
    flow.mark(&c, 157)?;
    write(&mut c, 4, current)?;
    read(&mut c, 3, next)?;
    flow.jump(&mut c, 34, false)?;

    // Invalid first token. Both gotos must target real instructions.
    flow.mark(&c, 162)?;
    if c.allocate(3, ARGUMENT)? != exception || c.allocate(4, BUILDER)? != builder {
        return Err(Bad);
    }
    same(
        c.invoke(0x70, &[4], BUILDER, "<init>", "()V")?,
        builder_init,
    )?;
    c.label(5)?;
    same(c.invoke(0x6e, &[4, 5], BUILDER, "append", APPEND)?, append)?;
    read(&mut c, 5, ctor.members[0])?;
    same(
        c.invoke(0x6e, &[2], MATCHER, "regionStart", "()I")?,
        region_start,
    )?;
    c.fixed(0x060a, Op::Result(6))?;
    c.invoke(0x6e, &[5, 6], STRING, "charAt", "(I)C")?;
    c.fixed(0x050a, Op::Result(5))?;
    c.invoke(
        0x6e,
        &[4, 5],
        BUILDER,
        "append",
        "(C)Ljava/lang/StringBuilder;",
    )?;
    c.label(5)?;
    same(c.invoke(0x6e, &[4, 5], BUILDER, "append", APPEND)?, append)?;
    same(c.invoke(0x6e, &[4], BUILDER, "toString", GROUP)?, to_string)?;
    c.fixed(0x040c, Op::Result(4))?;
    same(
        c.invoke(0x70, &[3, 4], ARGUMENT, "<init>", "(Ljava/lang/String;)V")?,
        exception_init,
    )?;
    flow.jump(&mut c, 201, false)?;
    flow.mark(&c, 200)?;
    c.fixed(0x0327, Op::Startup(StartupOp::Throw(3, 200)))?;
    flow.mark(&c, 201)?;
    flow.jump(&mut c, 200, false)?;
    flow.resolve(&mut c)?;
    Ok(Tokenizer {
        method: c.finish(init)?,
        builder,
        builder_init,
        list,
        list_init,
        matcher,
        looking_at,
        group,
        end,
        region_end,
        region_start,
        region,
        current,
        next,
        strategy,
        add_regex,
        insert,
        size,
        array_ty,
        to_array,
        to_string,
        strategies,
        parse_pattern: pattern,
    })
}
