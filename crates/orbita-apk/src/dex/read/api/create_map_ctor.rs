//! Bind the capacity constructor and its scalar table sizing helper in
//! their defining DEX. The original overflow and negative branches remain
//! in the native image even for a non-negative caller.
use super::*;

const INVALID: &str = "Ljava/lang/IllegalArgumentException;";

#[derive(Clone)]
pub(crate) struct Plan {
    pub file: u16,
    pub constructor: Body,
    pub size: Body,
    pub base: usize,
    pub field: u16,
}

impl Plan {
    pub(crate) fn keys(&self) -> [usize; 2] {
        [self.constructor.key(self.file), self.size.key(self.file)]
    }
    pub(in crate::dex::read::api::directory::bootstrap) fn append(
        &self,
        methods: &mut Vec<Option<Method>>,
        edges: &mut early::Edges,
    ) -> Result<()> {
        self.constructor.append(self.file, methods, edges)?;
        self.size.append(self.file, methods, edges)
    }
    pub(super) fn validate(&self, loader: &SignedClassPath, file: u16, map: &Link) -> Result<()> {
        if self.file != file
            || self.constructor.id == self.size.id
            || !loader.external_definition(INVALID)
            || map
                .layout
                .targets
                .first()
                .is_none_or(|m| m.owner != SELF || m.id != self.field)
        {
            return Err(Bad);
        }
        Ok(())
    }
}

pub(super) fn link(
    s: &mut Symbols<'_, '_>,
    class: &DexClass,
    targets: &[layout::Target],
) -> Result<Plan> {
    let ctor = class.method("<init>", "(I)V").ok_or(Bad)?;
    if ctor.access != 0x10001 || !ctor.direct {
        return Err(Bad);
    }
    let mut c = Decoder::plain(s, class, ctor, (3, 2, 1, 31))?;
    let base = c.invoke(0x70, &[1], ABSTRACT_MAP, "<init>", "()V")?;
    c.fixed(
        0x023a,
        Op::If {
            condition: 2,
            left: 2,
            right: None,
            target: 14,
        },
    )?;
    c.require(22)?;
    c.fixed(0x0015, Op::Const(0, 1 << 29))?;
    c.require(0x2000)?;
    c.fixed(
        0x0234,
        Op::If {
            condition: 2,
            left: 2,
            right: Some(0),
            target: 6,
        },
    )?;
    c.require(5)?;
    c.fixed(0x0015, Op::Const(0, 1 << 30))?;
    c.require(0x4000)?;
    c.fixed(0x0a28, Op::Goto(11))?;
    c.fixed(
        0x00e2,
        Op::Literal {
            operation: 10,
            dst: 0,
            left: 2,
            right: 1,
        },
    )?;
    c.require(0x0102)?;
    c.fixed(
        0x20b0,
        Op::Math {
            operation: 0,
            dst: 0,
            left: 0,
            right: 2,
        },
    )?;
    c.fixed(
        0x00d8,
        Op::Literal {
            operation: 0,
            dst: 0,
            left: 0,
            right: 1,
        },
    )?;
    c.require(0x0100)?;
    let reference = c.symbols.methods.at(File(c.code).u16(2 * c.pc + 2)?)?;
    let (name, proto) = c.symbols.signature(reference)?;
    let helper = class.method(&name, &proto.descriptor).ok_or(Bad)?;
    if helper.access != 0x1a
        || !helper.direct
        || !valid_identifier(&name)
        || c.invoke(0x71, &[0], &class.descriptor, &name, "(I)I")? != usize::from(helper.id)
    {
        return Err(Bad);
    }
    c.fixed(0x000a, Op::Result(0))?;
    c.fixed(0x0000, Op::Nop)?;
    c.require(0x1059)?;
    let field = c.word()?;
    if targets
        .first()
        .is_none_or(|m| m.owner != SELF || m.id != field)
    {
        return Err(Bad);
    }
    c.ops.push(Op::Field {
        store: true,
        register: 0,
        actor: 1,
        field,
    });
    c.fixed(0x000e, Op::Return(None))?;
    c.allocate(0, INVALID)?;
    c.invoke(0x70, &[0], INVALID, "<init>", "()V")?;
    c.fixed(0x0027, Op::Startup(StartupOp::Throw(0, 30)))?;
    let constructor = c.finish(ctor)?;
    let mut c = Decoder::plain(s, class, helper, (3, 1, 0, 29))?;
    c.fixed(
        0x00d8,
        Op::Literal {
            operation: 0,
            dst: 0,
            left: 2,
            right: -1,
        },
    )?;
    c.require(0xff02)?;
    for shift in [1, 2, 4, 8, 16] {
        c.fixed(
            0x01e2,
            Op::Literal {
                operation: 10,
                dst: 1,
                left: 0,
                right: shift,
            },
        )?;
        c.require((shift as u16) << 8)?;
        c.fixed(
            0x10b6,
            Op::Math {
                operation: 6,
                dst: 0,
                left: 0,
                right: 1,
            },
        )?;
    }
    c.fixed(0x0115, Op::Const(1, 1 << 30))?;
    c.require(0x4000)?;
    c.fixed(
        0x003b,
        Op::If {
            condition: 3,
            left: 0,
            right: None,
            target: 15,
        },
    )?;
    c.require(4)?;
    c.fixed(0x1112, Op::Const(1, 1))?;
    c.fixed(0x0628, Op::Goto(18))?;
    c.fixed(
        0x1034,
        Op::If {
            condition: 2,
            left: 0,
            right: Some(1),
            target: 17,
        },
    )?;
    c.require(3)?;
    c.fixed(0x0328, Op::Goto(18))?;
    c.fixed(
        0x01d8,
        Op::Literal {
            operation: 0,
            dst: 1,
            left: 0,
            right: 1,
        },
    )?;
    c.require(0x0100)?;
    c.fixed(0x010f, Op::Return(Some(1)))?;
    let size = c.finish(helper)?;
    Ok(Plan {
        file: u16::try_from(class.file).map_err(|_| Bad)?,
        constructor,
        size,
        base,
        field,
    })
}
