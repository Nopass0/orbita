//! Bind the signed date parser constructor against its own fields and
//! the platform Calendar/Date contracts. Validate all branches, including
//! the explicit Date and imperial locale paths, before publishing a body.
use super::*;

const CALENDAR: &str = "Ljava/util/Calendar;";
const INSTANCE: &str = "(Ljava/util/TimeZone;Ljava/util/Locale;)Ljava/util/Calendar;";
const INIT: &str = "(Ljava/util/Calendar;)V";

#[derive(Clone)]
pub(crate) struct Construction {
    pub method: Body,
    pub members: [u16; 5],
    pub object: usize,
    pub get_instance: usize,
    pub set_time: usize,
    pub get: usize,
    pub equals: usize,
    pub date_kind: u16,
    pub date_init: usize,
    pub init: usize,
}
impl Construction {
    pub(crate) fn key(&self, file: u16) -> usize {
        self.method.key(file)
    }
    pub(super) fn validate(&self, loader: &SignedClassPath, creation: &Creation) -> Result<()> {
        if self.method.id != creation.parser.constructor
            || self.object != creation.printing.as_ref().ok_or(Bad)?.object
            || ![DATE, CALENDAR, LOCALE, ZONE, "Ljava/lang/String;"]
                .iter()
                .all(|n| loader.external_definition(n))
        {
            return Err(Bad);
        }
        Ok(())
    }
}

fn put(c: &mut Decoder<'_, '_, '_>, register: u8, field: u16, object: bool) -> Result<()> {
    let opcode = if object { 0x5b } else { 0x59 };
    c.fixed(
        u16::from_le_bytes([opcode, 0x30 | register]),
        Op::Field {
            store: true,
            actor: 3,
            register,
            field,
        },
    )?;
    c.require(field)
}

fn branch(c: &mut Decoder<'_, '_, '_>, reg: u8, delta: u16, target: u16) -> Result<()> {
    c.fixed(
        u16::from_le_bytes([0x38, reg]),
        Op::If {
            condition: 0,
            left: reg,
            right: None,
            target,
        },
    )?;
    c.require(delta)
}

fn read_year(c: &mut Decoder<'_, '_, '_>, date: u8) -> Result<(usize, usize)> {
    let set = c.invoke(0x6e, &[0, date], CALENDAR, "setTime", "(Ljava/util/Date;)V")?;
    let get = c.invoke(0x6e, &[0, 1], CALENDAR, "get", "(I)I")?;
    c.fixed(0x010a, Op::Result(1))?;
    Ok((set, get))
}

pub(super) fn bind(
    s: &mut Symbols<'_, '_>,
    def: usize,
    class: &DexClass,
    part: &Part,
    imperial: u16,
) -> Result<Construction> {
    let method = constructor(class, WITH_DATE)?;
    let init = class.method("init", INIT).ok_or(Bad)?;
    if method.id != part.constructor
        || !init.direct
        || init.access != 2
        || init.code_offset.is_none()
        || init.code_units == 0
    {
        return Err(Bad);
    }
    let fields = members(s, def, class)?;
    let mut member = |name: &str, desc: &str| -> Result<u16> {
        let field = fields.get(name).ok_or(Bad)?;
        if field.flags != 0x12 || s.ty(usize::from(field.ty))? != desc {
            return Err(Bad);
        }
        Ok(field.id)
    };
    let members = [
        member("pattern", "Ljava/lang/String;")?,
        member("timeZone", ZONE)?,
        member("locale", LOCALE)?,
        member("century", "I")?,
        member("startYear", "I")?,
    ];
    let mut c = Decoder::plain(s, class, method, (8, 5, 2, 62))?;
    let object = c.invoke(0x70, &[3], OBJECT, "<init>", "()V")?;
    for (i, &field) in members[..3].iter().enumerate() {
        put(&mut c, 4 + i as u8, field, true)?;
    }
    let get_instance = c.invoke(0x71, &[5, 6], CALENDAR, "getInstance", INSTANCE)?;
    c.fixed(0x000c, Op::Result(0))?;
    c.fixed(0x1112, Op::Const(1, 1))?;
    branch(&mut c, 7, 10, 12)?;
    let (set_time, get) = read_year(&mut c, 7)?;
    c.fixed(0x1928, Op::Goto(24))?;
    c.fixed(
        0x0262,
        Op::Startup(StartupOp::ReadStatic {
            dst: 2,
            field: imperial,
            opcode: 0x62,
        }),
    )?;
    c.require(imperial)?;
    let equals = c.invoke(0x6e, &[6, 2], LOCALE, "equals", "(Ljava/lang/Object;)Z")?;
    c.fixed(0x020a, Op::Result(2))?;
    branch(&mut c, 2, 4, 18)?;
    c.fixed(0x0112, Op::Const(1, 0))?;
    c.fixed(0x0f28, Op::Goto(24))?;
    let date_kind = c.allocate(2, DATE)?;
    let date_init = c.invoke(0x70, &[2], DATE, "<init>", "()V")?;
    if read_year(&mut c, 2)? != (set_time, get) {
        return Err(Bad);
    }
    // Execute the signed DEX arithmetic on the guest CPU. No precomputed
    // pivot year is injected into the application.
    for (operation, dst, left, right) in [(0u8, 1u8, 1u8, -80i8), (3, 2, 1, 100), (2, 2, 2, 100)] {
        c.fixed(
            u16::from_le_bytes([0xd8 + operation, dst]),
            Op::Literal {
                operation,
                dst,
                left,
                right: i32::from(right),
            },
        )?;
        c.require(u16::from_le_bytes([left, right as u8]))?;
    }
    put(&mut c, 2, members[3], false)?;
    c.fixed(
        0x0291,
        Op::Math {
            operation: 1,
            dst: 2,
            left: 1,
            right: 2,
        },
    )?;
    c.require(0x0201)?;
    put(&mut c, 2, members[4], false)?;
    if c.invoke(0x70, &[3, 0], &part.descriptor, "init", INIT)? != usize::from(init.id) {
        return Err(Bad);
    }
    c.fixed(0x000e, Op::Return(None))?;
    Ok(Construction {
        method: c.finish(method)?,
        members,
        object,
        get_instance,
        set_time,
        get,
        equals,
        date_kind,
        date_init,
        init: usize::from(init.id),
    })
}
