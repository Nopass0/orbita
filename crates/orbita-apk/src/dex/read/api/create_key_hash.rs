//! A virtual hashCode override on the verified key class. The loop and
//! its overflow arithmetic belong to the APK. Only the virtual calls on
//! individual platform objects are served by the operating system.
use super::*;

#[derive(Clone)]
pub(crate) struct HashMethod {
    pub file: u16,
    pub method: Body,
    pub element: usize,
    pub equal: Option<Equality>,
}
#[derive(Clone)]
pub(crate) struct Equality {
    pub method: Body,
    pub owner: u16,
    pub arrays: usize,
}
impl HashMethod {
    pub(crate) fn key(&self) -> usize {
        self.method.key(self.file)
    }
    pub(crate) fn equality_key(&self) -> Option<usize> {
        Some(self.equal.as_ref()?.method.key(self.file))
    }
}

fn equality(s: &mut Symbols<'_, '_>, component: &DexClass, keys: u16) -> Result<Equality> {
    let m = component
        .method("equals", "(Ljava/lang/Object;)Z")
        .ok_or(Bad)?;
    if m.direct || m.access != 1 {
        return Err(Bad);
    }
    let mut c = Decoder::plain(s, component, m, (4, 2, 2, 12))?;
    c.fixed(
        0x2054,
        Op::Startup(StartupOp::ReadMember {
            dst: 0,
            receiver: 2,
            field: keys,
        }),
    )?;
    c.require(keys)?;
    c.fixed(0x3107, Op::Move(1, 3))?;
    let owner = c.cast(1, &component.descriptor)?;
    c.fixed(
        0x1154,
        Op::Startup(StartupOp::ReadMember {
            dst: 1,
            receiver: 1,
            field: keys,
        }),
    )?;
    c.require(keys)?;
    let arrays = c.invoke(
        0x71,
        &[0, 1],
        "Ljava/util/Arrays;",
        "equals",
        "([Ljava/lang/Object;[Ljava/lang/Object;)Z",
    )?;
    c.fixed(0x000a, Op::Result(0))?;
    c.fixed(0x000f, Op::Return(Some(0)))?;
    Ok(Equality {
        method: c.finish(m)?,
        owner,
        arrays,
    })
}

pub(super) fn link(
    s: &mut Symbols<'_, '_>,
    component: &DexClass,
    hash: u16,
    keys: u16,
) -> Result<HashMethod> {
    let method = component.method("hashCode", "()I").ok_or(Bad)?;
    if method.direct || method.access != 1 {
        return Err(Bad);
    }
    let mut c = Decoder::plain(s, component, method, (8, 1, 1, 31))?;
    let cached = Op::Startup(StartupOp::ReadMember {
        dst: 0,
        receiver: 7,
        field: hash,
    });
    c.fixed(0x7052, cached)?;
    c.require(hash)?;
    c.fixed(
        0x0039,
        Op::If {
            condition: 1,
            left: 0,
            right: None,
            target: 17,
        },
    )?;
    c.require(26)?;
    c.fixed(0x0012, Op::Const(0, 0))?;
    c.fixed(
        0x7154,
        Op::Startup(StartupOp::ReadMember {
            dst: 1,
            receiver: 7,
            field: keys,
        }),
    )?;
    c.require(keys)?;
    c.fixed(0x1221, Op::ArrayLength(2, 1))?;
    c.fixed(0x0312, Op::Const(3, 0))?;
    c.fixed(
        0x2335,
        Op::If {
            condition: 3,
            left: 3,
            right: Some(2),
            target: 16,
        },
    )?;
    c.require(17)?;
    c.fixed(0x0446, Op::GetObject(4, 1, 3))?;
    c.require(0x0301)?;
    c.fixed(
        0x0438,
        Op::If {
            condition: 0,
            left: 4,
            right: None,
            target: 14,
        },
    )?;
    c.require(10)?;
    c.fixed(
        0x05da,
        Op::Literal {
            operation: 2,
            dst: 5,
            left: 0,
            right: 7,
        },
    )?;
    c.require(0x0700)?;
    let element = c.invoke(0x6e, &[4], OBJECT, "hashCode", "()I")?;
    c.fixed(0x060a, Op::Result(6))?;
    c.fixed(
        0x65b0,
        Op::Math {
            operation: 0,
            dst: 5,
            left: 5,
            right: 6,
        },
    )?;
    c.fixed(0x5001, Op::Move(0, 5))?;
    c.fixed(
        0x03d8,
        Op::Literal {
            operation: 0,
            dst: 3,
            left: 3,
            right: 1,
        },
    )?;
    c.require(0x0103)?;
    c.fixed(0xf028, Op::Goto(6))?;
    c.fixed(
        0x7059,
        Op::Field {
            store: true,
            actor: 7,
            register: 0,
            field: hash,
        },
    )?;
    c.require(hash)?;
    c.fixed(0x7052, cached)?;
    c.require(hash)?;
    c.fixed(0x000f, Op::Return(Some(0)))?;
    Ok(HashMethod {
        file: u16::try_from(component.file).map_err(|_| Bad)?,
        method: c.finish(method)?,
        element,
        equal: equality(s, component, keys).ok(),
    })
}
