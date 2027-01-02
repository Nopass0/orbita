//! Bind the parser's sparse character switch and the subclass used for
//! literal runs. Every key, destination and field comes from this DEX.
use super::super::control::Control;
use super::*;

const STRING: &str = "Ljava/lang/String;";
const COPY: &str = "(Ljava/lang/String;)V";
const BRANCHES: [(u8, usize); 21] = [
    (39, 98),
    (b'D', 95),
    (b'E', 89),
    (b'F', 86),
    (b'G', 81),
    (b'H', 78),
    (b'K', 75),
    (b'L', 60),
    (b'M', 60),
    (b'S', 57),
    (b'W', 54),
    (b'Z', 47),
    (b'a', 40),
    (b'd', 37),
    (b'h', 34),
    (b'k', 31),
    (b'm', 28),
    (b's', 25),
    (b'w', 22),
    (b'y', 10),
    (b'z', 47),
];

#[derive(Clone)]
pub(crate) struct Selector {
    pub select: Body,
    pub copy: Body,
    pub kind: u16,
    pub member: u16,
    pub char_at: usize,
    pub length: usize,
    pub substring: usize,
    pub(super) descriptor: String,
}

impl Selector {
    pub(crate) fn keys(&self, file: u16) -> [usize; 2] {
        [self.select.key(file), self.copy.key(file)]
    }
    pub(super) fn validate(
        &self,
        loader: &SignedClassPath,
        parser: &Parsing,
        creation: &Creation,
    ) -> Result<()> {
        let method = parser.tokenizer.as_ref().ok_or(Bad)?;
        let printer = creation
            .printing
            .as_ref()
            .and_then(|p| p.pattern.as_deref())
            .ok_or(Bad)?;
        let path = self
            .descriptor
            .strip_prefix('L')
            .and_then(|s| s.strip_suffix(';'))
            .ok_or(Bad)?;
        let location = loader.lookup(&path.replace('/', "."))?.ok_or(Bad)?;
        if self.char_at != printer.char_at
            || self.length != printer.length
            || self.substring == printer.substring
            || method.strategy != usize::from(self.select.id)
            || location.type_id != usize::from(self.kind)
            || location.file != usize::from(parser.file)
            || location.descriptor != self.descriptor
            || parser.classes.iter().any(|c| c.kind == self.kind)
        {
            return Err(Bad);
        }
        Ok(())
    }
}

fn field(c: &mut Decoder<'_, '_, '_>, parser: &Parsing, index: usize) -> Result<()> {
    let field = parser.stores.get(index).ok_or(Bad)?.0;
    c.fixed(
        0x0062,
        Op::Startup(StartupOp::ReadStatic {
            dst: 0,
            field,
            opcode: 0x62,
        }),
    )?;
    c.require(field)
}

fn fields(
    c: &mut Decoder<'_, '_, '_>,
    flow: &mut Control,
    parser: &Parsing,
    mut pc: usize,
    ids: &[usize],
) -> Result<()> {
    for &index in ids {
        flow.mark(c, pc)?;
        field(c, parser, index)?;
        c.fixed(0x0011, Op::Return(Some(0)))?;
        pc += 3;
    }
    Ok(())
}

pub(super) fn link(
    s: &mut Symbols<'_, '_>,
    class: &DexClass,
    parser: &Parsing,
) -> Result<Selector> {
    let owner = &class.descriptor;
    let base = &parser.base.1;
    let method = class
        .method(
            "getStrategy",
            &alloc::format!("({STRING}Ljava/util/Calendar;){base}"),
        )
        .ok_or(Bad)?;
    let local = alloc::format!("(ILjava/util/Calendar;){base}");
    let locale = class
        .method("getLocaleSpecificStrategy", &local)
        .ok_or(Bad)?;
    let name = alloc::format!(
        "{}$CopyQuotedStrategy;",
        owner.strip_suffix(';').ok_or(Bad)?
    );
    if !locale.direct
        || locale.access != 2
        || locale.code_offset.is_none()
        || locale.code_units == 0
        || !method.direct
        || method.access != 2
        || usize::from(method.id) != parser.tokenizer.as_ref().ok_or(Bad)?.strategy
    {
        return Err(Bad);
    }
    let mut c = Decoder::plain(s, class, method, (6, 3, 3, 212))?;
    let mut flow = Control::default();
    let locale_call = |c: &mut Decoder<'_, '_, '_>, reg: u8| -> Result<()> {
        if c.invoke(
            0x70,
            &[3, reg, 5],
            owner,
            "getLocaleSpecificStrategy",
            &local,
        )? != usize::from(locale.id)
        {
            return Err(Bad);
        }
        c.fixed(0x000c, Op::Result(0))
    };
    c.fixed(0x0012, Op::Const(0, 0))?;
    let char_at = c.invoke(0x6e, &[4, 0], STRING, "charAt", "(I)C")?;
    c.fixed(0x010a, Op::Result(1))?;
    c.fixed(0x2212, Op::Const(2, 2))?;
    flow.sparse(&mut c, 1, 126, &BRANCHES)?;
    flow.jump(&mut c, 120, false)?;
    flow.mark(&c, 10)?;
    let length = c.invoke(0x6e, &[4], STRING, "length", "()I")?;
    let read_length = |c: &mut Decoder<'_, '_, '_>, result: u8| -> Result<()> {
        if c.invoke(0x6e, &[4], STRING, "length", "()I")? != length {
            return Err(Bad);
        }
        c.fixed(u16::from_le_bytes([0x0a, result]), Op::Result(result))
    };
    c.fixed(0x000a, Op::Result(0))?;
    flow.branch(&mut c, 0x2037, 19)?;
    field(&mut c, parser, 2)?;
    flow.jump(&mut c, 21, false)?;
    flow.mark(&c, 19)?;
    field(&mut c, parser, 0)?;
    flow.mark(&c, 21)?;
    c.fixed(0x0011, Op::Return(Some(0)))?;
    fields(&mut c, &mut flow, parser, 22, &[3, 13, 12, 8, 10, 6])?;
    for (pc, n) in [(40, 9), (47, 15)] {
        flow.mark(&c, pc)?;
        c.fixed(0x0013, Op::Const(0, n))?;
        c.require(n as u16)?;
        locale_call(&mut c, 0)?;
        c.fixed(0x0011, Op::Return(Some(0)))?;
    }
    fields(&mut c, &mut flow, parser, 54, &[4, 14])?;
    flow.mark(&c, 60)?;
    read_length(&mut c, 0)?;
    c.fixed(0x3112, Op::Const(1, 3))?;
    flow.branch(&mut c, 0x1034, 72)?;
    locale_call(&mut c, 2)?;
    flow.jump(&mut c, 74, false)?;
    flow.mark(&c, 72)?;
    field(&mut c, parser, 1)?;
    flow.mark(&c, 74)?;
    c.fixed(0x0011, Op::Return(Some(0)))?;
    fields(&mut c, &mut flow, parser, 75, &[11, 9])?;
    flow.mark(&c, 81)?;
    locale_call(&mut c, 0)?;
    c.fixed(0x0011, Op::Return(Some(0)))?;
    fields(&mut c, &mut flow, parser, 86, &[7])?;
    flow.mark(&c, 89)?;
    c.fixed(0x7012, Op::Const(0, 7))?;
    locale_call(&mut c, 0)?;
    c.fixed(0x0011, Op::Return(Some(0)))?;
    fields(&mut c, &mut flow, parser, 95, &[5])?;
    flow.mark(&c, 98)?;
    read_length(&mut c, 0)?;
    flow.branch(&mut c, 0x2037, 120)?;
    let kind = c.allocate(0, &name)?;
    read_length(&mut c, 1)?;
    c.fixed(0x1212, Op::Const(2, 1))?;
    c.fixed(
        0x21b1,
        Op::Math {
            operation: 1,
            dst: 1,
            left: 1,
            right: 2,
        },
    )?;
    let substring = c.invoke(
        0x6e,
        &[4, 2, 1],
        STRING,
        "substring",
        "(II)Ljava/lang/String;",
    )?;
    c.fixed(0x010c, Op::Result(1))?;
    let init = c.invoke(0x70, &[0, 1], &name, "<init>", COPY)?;
    c.fixed(0x0011, Op::Return(Some(0)))?;
    flow.mark(&c, 120)?;
    if c.allocate(0, &name)? != kind || c.invoke(0x70, &[0, 4], &name, "<init>", COPY)? != init {
        return Err(Bad);
    }
    c.fixed(0x0011, Op::Return(Some(0)))?;
    if c.pc != 126 {
        return Err(Bad);
    }
    flow.payload(&mut c, 6, &BRANCHES)?;
    let select = c.finish(method)?;
    let (def, literal) = lookup(s, usize::from(parser.file), kind)?;
    let ctor = literal.method("<init>", COPY).ok_or(Bad)?;
    let data = members(s, def, &literal)?;
    let text = data.get("formatField").ok_or(Bad)?;
    if literal.descriptor != name
        || literal.parent.as_ref() != Some(base)
        || literal.access != 0
        || literal.static_fields != 0
        || literal.instance_fields != 1
        || !literal.interfaces.is_empty()
        || literal.method("<clinit>", "()V").is_some()
        || usize::from(ctor.id) != init
        || !ctor.direct
        || ctor.access != 0x10000
        || text.flags != 0x12
        || s.ty(usize::from(text.ty))? != STRING
    {
        return Err(Bad);
    }
    let member = text.id;
    let mut c = Decoder::plain(s, &literal, ctor, (3, 2, 2, 7))?;
    c.fixed(0x0012, Op::Const(0, 0))?;
    let sig = alloc::format!("({})V", parser.classes[1].name);
    let bridge = parser.constructors.as_ref().ok_or(Bad)?.keys(parser.file)[5] & 65535;
    if c.invoke(0x70, &[1, 0], base, "<init>", &sig)? != bridge {
        return Err(Bad);
    }
    c.fixed(
        0x125b,
        Op::Field {
            store: true,
            actor: 1,
            register: 2,
            field: member,
        },
    )?;
    c.require(member)?;
    c.fixed(0x000e, Op::Return(None))?;
    let copy = c.finish(ctor)?;
    Ok(Selector {
        select,
        copy,
        kind,
        member,
        char_at,
        length,
        substring,
        descriptor: name,
    })
}
