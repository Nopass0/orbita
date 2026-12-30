//! Process-private ContentProvider. Its optional class initializer, constructor and onCreate
//! are cold-start entry points. All abstract methods have to be present,
//! typed, compiled and inert. No URI authority can be called externally.
use super::*;
pub(super) mod authority;
pub(super) mod record;
const ATTACH: &str = "(Landroid/content/Context;Landroid/content/pm/ProviderInfo;)V";

pub(in crate::dex) const PROVIDER: &str = "Landroid/content/ContentProvider;";

pub(in crate::dex) fn provider_import(name: &str, p: &Proto) -> Result<Target> {
    let call = match (name, p.descriptor.as_str(), p.count) {
        ("<init>", "()V", 0) => Call::ProviderInit,
        ("attachInfo", ATTACH, 2) => Call::ProviderAttach,
        ("getContext", "()Landroid/content/Context;", 0) => Call::ProviderContext,
        _ => return Err(Error::Framework),
    };
    Ok(Target {
        call,
        argc: 1 + p.count,
        is_static: false,
        returns: call == Call::ProviderContext,
    })
}

pub(crate) struct Provider {
    pub name: String,
    pub init: usize,
    pub clinit: Option<usize>,
    pub attach: Option<usize>,
    pub authority: Option<String>,
    pub create: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Static,
    Init,
    Attach,
    Create,
    Query,
    Type,
    Insert,
    Delete,
    Update,
}

impl Role {
    fn parse(direct: bool, access: usize, name: &str, proto: &Proto) -> Result<Self> {
        let role = match (direct, access, name, proto.descriptor.as_str()) {
            (true, 0x10008, "<clinit>", "()V") => Self::Static,
            (true, 0x10001, "<init>", "()V") => Self::Init,
            (false, 1 | 0x11, "onCreate", "()Z") => Self::Create,
            (false, 1 | 0x11, "attachInfo", ATTACH) => Self::Attach,
            (
                false,
                1 | 0x11,
                "query",
                "(Landroid/net/Uri;[Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;Ljava/lang/String;)Landroid/database/Cursor;",
            ) => Self::Query,
            (false, 1 | 0x11, "getType", "(Landroid/net/Uri;)Ljava/lang/String;") => Self::Type,
            (
                false,
                1 | 0x11,
                "insert",
                "(Landroid/net/Uri;Landroid/content/ContentValues;)Landroid/net/Uri;",
            ) => Self::Insert,
            (
                false,
                1 | 0x11,
                "delete",
                "(Landroid/net/Uri;Ljava/lang/String;[Ljava/lang/String;)I",
            ) => Self::Delete,
            (
                false,
                1 | 0x11,
                "update",
                "(Landroid/net/Uri;Landroid/content/ContentValues;Ljava/lang/String;[Ljava/lang/String;)I",
            ) => Self::Update,
            _ => return Err(Error::Framework),
        };
        let count = match role {
            Self::Static | Self::Init | Self::Create => 0,
            Self::Type => 1,
            Self::Insert | Self::Attach => 2,
            Self::Delete => 3,
            Self::Update => 4,
            Self::Query => 5,
        };
        if proto.count != count {
            return Err(Bad);
        }
        Ok(role)
    }
}

pub(super) struct Definition {
    pub owner: usize,
    roles: BTreeMap<usize, Role>,
    record: Option<record::Fields>,
}

impl Definition {
    pub fn startup(&self, id: usize) -> bool {
        self.roles.get(&id) == Some(&Role::Attach)
            || (self.record.is_some()
                && matches!(self.roles.get(&id), Some(Role::Static | Role::Create)))
    }

    pub fn static_initializer(&self, id: usize) -> bool {
        self.record.is_some() && self.roles.get(&id) == Some(&Role::Static)
    }

    pub fn slots(&self) -> impl Iterator<Item = (u16, Field)> {
        self.record.into_iter().flat_map(record::Fields::slots)
    }

    pub fn read(
        unit: &Tables<'_>,
        at: usize,
        bodies: &mut BTreeMap<usize, Body>,
        instances: &BTreeMap<&str, u8>,
    ) -> Result<Self> {
        let d = &unit.d;
        let owner = d.word(at)?;
        if !inheritance::valid_base(unit.class(owner)?)
            || !matches!(d.word(at + 4)?, 1 | 0x11)
            || unit.class(d.word(at + 8)?)? != PROVIDER
            || d.word(at + 12)? != 0
            || d.word(at + 28)? != 0
        {
            return Err(Error::Framework);
        }
        let mut p = d.data(d.word(at + 24)?, 1)?;
        let counts = (
            d.leb(&mut p)?,
            d.leb(&mut p)?,
            d.leb(&mut p)?,
            d.leb(&mut p)?,
        );
        // The optional pair must be final, owned, and initialized together.
        // attachInfo may accompany the six mandatory overrides. No other
        // method can replace one of them or introduce another entry point.
        let record = match counts {
            (0, 0, 1, 6 | 7) => None,
            (2, 0, 2, 6 | 7) => Some(record::Fields::read(unit, owner, &mut p, instances)?),
            _ => return Err(Error::Framework),
        };
        let mut roles = BTreeMap::new();
        for (direct, count) in [(true, counts.2), (false, counts.3)] {
            let mut id = 0usize;
            for _ in 0..count {
                id = id.checked_add(d.leb(&mut p)?).ok_or(Bad)?;
                let access = d.leb(&mut p)?;
                let code = d.data(d.leb(&mut p)?, 4)?;
                let m = unit.methods.get(id).ok_or(Bad)?;
                if m.class != owner || d.u16(code + 6)? != 0 {
                    return Err(Error::Framework);
                }
                let role = Role::parse(
                    direct,
                    access,
                    unit.strings.get(m.name).ok_or(Bad)?,
                    unit.protos.get(m.signature).ok_or(Bad)?,
                )?;
                if (role == Role::Static && record.is_none())
                    || roles.values().any(|&r| r == role)
                    || roles.insert(id, role).is_some()
                    || bodies
                        .insert(
                            id,
                            Body {
                                code,
                                access,
                                bootstrap: None,
                            },
                        )
                        .is_some()
                {
                    return Err(Error::Framework);
                }
            }
        }
        if roles.values().any(|&r| r == Role::Attach) != (counts.3 == 7) {
            return Err(Error::Framework);
        }
        Ok(Self {
            owner,
            roles,
            record,
        })
    }

    pub fn bind(&self, unit: &Tables<'_>, base: usize) -> Result<Provider> {
        let descriptor = unit.class(self.owner)?;
        let name = descriptor[1..descriptor.len() - 1].replace('/', ".");
        let find = |role| {
            self.roles
                .iter()
                .find_map(|(&id, &r)| (r == role).then_some(base + id))
                .ok_or(Error::Framework)
        };
        Ok(Provider {
            name,
            init: find(Role::Init)?,
            clinit: self.record.map(|_| find(Role::Static)).transpose()?,
            attach: self
                .roles
                .iter()
                .find_map(|(&i, &role)| (role == Role::Attach).then_some(base + i)),
            authority: None,
            create: find(Role::Create)?,
        })
    }
    pub fn target(&self, id: usize, name: &str, p: &Proto) -> Result<Target> {
        if let Some(role) = self.roles.get(&id) {
            return Ok(Target {
                call: Call::Initializer,
                argc: p.count + u8::from(*role != Role::Static),
                is_static: *role == Role::Static,
                returns: !matches!(role, Role::Static | Role::Init | Role::Attach),
            });
        }
        // javac may name the local owner of an inherited final method.
        if name != "getContext" {
            return Err(Error::Framework);
        }
        provider_import(name, p)
    }
}

pub(super) fn validate(
    definition: Option<&Definition>,
    id: usize,
    registers: usize,
    code: &[u8],
    ops: &[Op],
    guarded: bool,
) -> Result<()> {
    let Some(role) = definition.and_then(|d| d.roles.get(&id)).copied() else {
        if ops.iter().any(|op| {
            matches!(
                op,
                Op::NewFailure(..)
                    | Op::ThrowFailure(_)
                    | Op::Invoke {
                        target: Call::FailureInit(_),
                        ..
                    }
            )
        }) {
            if guarded {
                return Err(Bad);
            }
            return authority::failure(registers, ops).map(|_| ());
        }
        return if ops.iter().any(|op| {
            matches!(
                op,
                Op::Invoke {
                    target: Call::ProviderInit | Call::ProviderContext | Call::ProviderAttach,
                    ..
                } | Op::ProviderField { .. }
                    | Op::ProviderAuthority { .. }
                    | Op::RecordInit { .. }
            )
        }) {
            Err(Error::Framework)
        } else {
            Ok(())
        };
    };
    if guarded {
        return Err(Error::Framework);
    }
    if role == Role::Attach {
        return authority::attach(registers, ops).map(|_| ());
    }
    if let Some(record) = definition.and_then(|d| d.record) {
        match role {
            Role::Static => return record.initialize(code, ops),
            Role::Create => return record.create(code, ops),
            _ => {}
        }
    }
    validate_body(role, registers, code, ops)
}

// Check an individual complete entry for the signed diagnostic. It cannot
// produce Definition, bind an object, or satisfy the seven-method contract.
pub(super) fn check_entry(
    method: &DexMethod,
    proto: &Proto,
    registers: usize,
    code: &[u8],
    ops: &[Op],
) -> Result<()> {
    let role = Role::parse(method.direct, method.access, &method.name, proto)?;
    if !matches!(role, Role::Init | Role::Create) {
        return Err(Error::Framework);
    }
    validate_body(role, registers, code, ops)
}

fn validate_body(role: Role, registers: usize, code: &[u8], ops: &[Op]) -> Result<()> {
    let valid = match (role, ops) {
        (
            Role::Init,
            [
                Op::Invoke {
                    target: Call::ProviderInit,
                    argc: 1,
                    args,
                },
                Op::Return(None),
            ],
        ) => code.len() == 8 && inheritance::super_arguments(code[0], registers, 1, &args[..1]),
        (Role::Create, [body @ .., Op::Const(dst, 0 | 1), Op::Return(Some(out))]) if dst == out => {
            code.len() >= 4
                && code[code.len() - 4] == 0x12
                && code[code.len() - 2] == 0x0f
                && bootstrap(registers, &code[..code.len() - 4], body)?
        }
        (Role::Type | Role::Query | Role::Insert, [Op::Const(dst, 0), Op::Return(Some(out))]) => {
            dst == out && code.len() == 4 && code[0] == 0x12 && code[2] == 0x11
        }
        (Role::Delete | Role::Update, [Op::Const(dst, 0), Op::Return(Some(out))]) => {
            dst == out && code.len() == 4 && code[0] == 0x12 && code[2] == 0x0f
        }
        _ => false,
    };
    if valid { Ok(()) } else { Err(Error::Framework) }
}

// Straight-line startup only. Keep object and integer roles separate even
// where decoded DEX operations share the same one-word representation.
fn bootstrap(registers: usize, code: &[u8], ops: &[Op]) -> Result<bool> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Kind {
        Unknown,
        This,
        Context,
        Text,
        Private,
        Preferences,
        Editor,
    }
    use Kind::*;
    let mut kinds = [Unknown; MAX_REGISTERS];
    *kinds
        .get_mut(registers.checked_sub(1).ok_or(Bad)?)
        .ok_or(Bad)? = This;
    let mut pending = Unknown;
    let mut pc = 0;
    for &op in ops {
        let opcode = *code.get(pc).ok_or(Bad)?;
        let prior = core::mem::replace(&mut pending, Unknown);
        pc += match op {
            Op::Const(dst, 0) if opcode == 0x12 => {
                kinds[usize::from(dst)] = Private;
                2
            }
            Op::Label(dst, _) if matches!(opcode, 0x1a | 0x1b) => {
                kinds[usize::from(dst)] = Text;
                if opcode == 0x1a { 4 } else { 6 }
            }
            Op::Result(dst) if prior != Unknown && opcode == 0x0c => {
                kinds[usize::from(dst)] = prior;
                2
            }
            Op::Invoke { target, argc, args } => {
                let [a, b, c, ..] =
                    args.map(|r| kinds.get(usize::from(r)).copied().unwrap_or(Unknown));
                let virtual_call = matches!(opcode, 0x6e | 0x74);
                let interface = matches!(opcode, 0x72 | 0x78);
                pending = match (target, argc, a) {
                    (Call::ProviderContext, 1, This) if virtual_call => Context,
                    (Call::GetPackageName, 1, Context) if virtual_call => Text,
                    (Call::Preferences(Access::DefaultStore), 1, Context)
                        if matches!(opcode, 0x71 | 0x77) =>
                    {
                        Preferences
                    }
                    (Call::Preferences(Access::DefaultName), 1, Context)
                        if matches!(opcode, 0x71 | 0x77) =>
                    {
                        Text
                    }
                    (Call::Preferences(Access::Open), 3, Context)
                        if virtual_call && b == Text && c == Private =>
                    {
                        Preferences
                    }
                    (Call::Preferences(Access::Edit), 1, Preferences) if interface => Editor,
                    (Call::Preferences(Access::PutText), 3, Editor)
                        if interface && b == Text && c == Text =>
                    {
                        Editor
                    }
                    (Call::Preferences(Access::Apply), 1, Editor) if interface => Unknown,
                    _ => return Ok(false),
                };
                6
            }
            _ => return Ok(false),
        };
    }
    Ok(pc == code.len())
}
