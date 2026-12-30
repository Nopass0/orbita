//! Manifest-selected AppComponentFactory. Decode ordinary DEX with the
//! shared compiler, then prove that every override calls the framework once
//! with all original arguments and returns only its constructed component.
//! A field-free local identity helper may carry the value through erasure.
use super::*;

pub(in crate::dex) const FACTORY: &str = "Landroid/app/AppComponentFactory;";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Component {
    Application,
    Activity,
    Provider,
    Receiver,
    Service,
}

impl Component {
    pub(in crate::dex) fn from_class(name: &str) -> Option<Self> {
        Some(match name {
            APPLICATION => Self::Application,
            ACTIVITY => Self::Activity,
            "Landroid/content/ContentProvider;" => Self::Provider,
            "Landroid/content/BroadcastReceiver;" => Self::Receiver,
            "Landroid/app/Service;" => Self::Service,
            _ => return None,
        })
    }

    fn resolve(name: &str, proto: &Proto) -> Result<Self> {
        let (inputs, result) = proto.descriptor.split_once(')').ok_or(Bad)?;
        let kind = Self::from_class(result).ok_or(Error::Framework)?;
        let (method, intent) = match kind {
            Self::Application => ("instantiateApplication", false),
            Self::Activity => ("instantiateActivity", true),
            Self::Provider => ("instantiateProvider", false),
            Self::Receiver => ("instantiateReceiver", true),
            Self::Service => ("instantiateService", true),
        };
        let expected = if intent {
            "(Ljava/lang/ClassLoader;Ljava/lang/String;Landroid/content/Intent;"
        } else {
            "(Ljava/lang/ClassLoader;Ljava/lang/String;"
        };
        if name != method || inputs != expected || proto.count != 2 + u8::from(intent) {
            return Err(Error::Framework);
        }
        Ok(kind)
    }

    fn count(self) -> u8 {
        match self {
            Self::Application | Self::Provider => 3,
            Self::Activity | Self::Receiver | Self::Service => 4,
        }
    }
}

pub(in crate::dex) fn factory_import(name: &str, proto: &Proto) -> Result<Target> {
    let (call, argc) = if name == "<init>" && proto.descriptor == "()V" && proto.count == 0 {
        (Call::FactoryInit, 1)
    } else {
        let kind = Component::resolve(name, proto)?;
        (Call::FactorySuper(kind), kind.count())
    };
    Ok(Target {
        call,
        argc,
        is_static: false,
        returns: call != Call::FactoryInit,
    })
}

// Only the supported component types have a runtime entry. Resolving
// another callback never causes the corresponding component to be started.
pub(crate) struct Factory {
    pub init: usize,
    pub application: Option<usize>,
    pub activity: Option<usize>,
    pub provider: Option<usize>,
    pub helper: Option<usize>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Role {
    Init,
    Helper,
    Override(Component),
}

pub(super) struct Definition {
    pub owner: usize,
    roles: BTreeMap<usize, Role>,
}

impl Definition {
    pub fn read(unit: &Tables<'_>, at: usize, bodies: &mut BTreeMap<usize, Body>) -> Result<Self> {
        let d = &unit.d;
        let owner = d.word(at)?;
        if !inheritance::valid_base(unit.class(owner)?)
            || !matches!(d.word(at + 4)?, 1 | 0x11)
            || unit.class(d.word(at + 8)?)? != FACTORY
            || d.word(at + 12)? != 0
            || d.word(at + 28)? != 0
        {
            return Err(Error::Framework);
        }
        let mut data = d.data(d.word(at + 24)?, 1)?;
        if d.leb(&mut data)? != 0 || d.leb(&mut data)? != 0 {
            return Err(Error::Framework);
        }
        let direct = d.leb(&mut data)?;
        let virtuals = d.leb(&mut data)?;
        if !(1..=2).contains(&direct) || virtuals > 5 {
            return Err(Error::Framework);
        }
        let mut roles = BTreeMap::new();
        for (is_direct, count) in [(true, direct), (false, virtuals)] {
            let mut index = 0usize;
            for _ in 0..count {
                index = index.checked_add(d.leb(&mut data)?).ok_or(Bad)?;
                let access = d.leb(&mut data)?;
                let code = d.data(d.leb(&mut data)?, 4)?;
                let m = unit.methods.get(index).ok_or(Bad)?;
                if m.class != owner || d.u16(code + 6)? != 0 {
                    return Err(Error::Framework);
                }
                let name = unit.strings.get(m.name).ok_or(Bad)?.as_str();
                let proto = unit.protos.get(m.signature).ok_or(Bad)?;
                let role = match (is_direct, access, name, proto.descriptor.as_str()) {
                    (true, 0x10001, "<init>", "()V") if proto.count == 0 => Role::Init,
                    (true, 8..=10, _, "(Ljava/lang/Object;)Ljava/lang/Object;")
                        if callback_name(name) && proto.count == 1 =>
                    {
                        Role::Helper
                    }
                    (false, 1 | 0x11, _, _) => Role::Override(Component::resolve(name, proto)?),
                    _ => return Err(Error::Framework),
                };
                if roles.values().any(|&r| r == role)
                    || roles.insert(index, role).is_some()
                    || bodies
                        .insert(
                            index,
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
        Ok(Self { owner, roles })
    }

    pub fn bind(&self, base: usize) -> Result<Factory> {
        let find = |role| {
            self.roles
                .iter()
                .find_map(|(&id, &r)| (r == role).then_some(base + id))
        };
        Ok(Factory {
            init: find(Role::Init).ok_or(Error::Framework)?,
            application: find(Role::Override(Component::Application)),
            activity: find(Role::Override(Component::Activity)),
            provider: find(Role::Override(Component::Provider)),
            helper: find(Role::Helper),
        })
    }

    pub fn target(&self, id: usize, base: usize) -> Result<Target> {
        // Initializer is an entry-only target. Ordinary DEX invokes cannot
        // call a factory constructor or manufacture a component callback.
        let (call, argc, is_static, returns) = match self.roles.get(&id).ok_or(Error::Framework)? {
            Role::Init => (Call::Initializer, 1, false, false),
            Role::Override(kind) => (Call::Initializer, kind.count(), false, true),
            Role::Helper => (Call::FactoryHelper(base + id), 1, true, true),
        };
        Ok(Target {
            call,
            argc,
            is_static,
            returns,
        })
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
        return if ops.iter().any(|op| {
            matches!(
                op,
                Op::ComponentCast(..)
                    | Op::Invoke {
                        target: Call::FactoryInit | Call::FactorySuper(_) | Call::FactoryHelper(_),
                        ..
                    }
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
    // The normal decoder has checked every register, signature, invoke
    // variant, result, branch and instruction boundary. Require object
    // moves and returns where the general one-word IR erases the type.
    let valid = match (role, ops) {
        (
            Role::Init,
            [
                Op::Invoke {
                    target: Call::FactoryInit,
                    argc: 1,
                    args,
                },
                Op::Return(None),
            ],
        ) => usize::from(args[0]) + 1 == registers && code.len() == 8,
        (Role::Helper, [Op::Return(Some(source))]) => {
            code.len() == 2 && code[0] == 0x11 && usize::from(*source) + 1 == registers
        }
        (
            Role::Override(expected),
            [
                Op::Invoke {
                    target: Call::FactorySuper(actual),
                    argc,
                    args,
                },
                Op::Result(result),
                rest @ ..,
                Op::Return(Some(out)),
            ],
        ) if *actual == expected && *argc == expected.count() => {
            let incoming = args[..usize::from(*argc)]
                .iter()
                .enumerate()
                .all(|(i, &r)| usize::from(r) + usize::from(*argc) == registers + i);
            incoming
                && code.get(6) == Some(&0x0c)
                && code.get(code.len().saturating_sub(2)) == Some(&0x11)
                && match rest {
                    [] => code.len() == 10 && result == out,
                    [
                        Op::Invoke {
                            target: Call::FactoryHelper(_),
                            argc: 1,
                            args,
                        },
                        Op::Result(moved),
                        Op::ComponentCast(checked, cast),
                    ] => {
                        code.len() == 22
                            && code[14] == 0x0c
                            && args[0] == *result
                            && moved == checked
                            && checked == out
                            && *cast == expected
                    }
                    _ => false,
                }
        }
        _ => false,
    };
    if valid { Ok(()) } else { Err(Error::Framework) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWNER: &str = "dev.orbita.application.JournalFactory";
    const APP: &str = "dev.orbita.application.JournalApplication";

    fn dex() -> Vec<u8> {
        crate::Archive::open(include_bytes!("../../../tests/application/Application.apk"))
            .unwrap()
            .extract("classes.dex", 65536)
            .unwrap()
            .unwrap()
    }

    // Standalone DEX reader only. No modified or unsigned APK is launched.
    fn parse(mut bytes: Vec<u8>) -> Result<Program> {
        let hash = Sha1::digest(&bytes[32..]);
        bytes[12..32].copy_from_slice(&hash);
        let checksum = adler2::adler32_slice(&bytes[12..]);
        bytes[8..12].copy_from_slice(&checksum.to_le_bytes());
        Program::parse_manifest(
            &[bytes],
            "dev.orbita.application.StartActivity",
            &["dev.orbita.application.NextActivity".into()],
            &[],
            "dev.orbita.application",
            Startup {
                application: Some(APP),
                factory: Some(OWNER),
                provider: Some("dev.orbita.application.JournalProvider"),
            },
        )
    }

    #[test]
    fn provider_needs_a_real_private_initializer_and_six_typed_overrides() {
        let bytes = dex();
        let unit = Tables::read(&bytes, &mut link::Budget::default()).unwrap();
        let d = &unit.d;
        let def = d
            .section(96, 32, classes::MAX_CLASSES)
            .unwrap()
            .find(|&at| {
                unit.class(d.word(at).unwrap()).unwrap()
                    == "Ldev/orbita/application/JournalProvider;"
            })
            .unwrap();
        let mut bodies = BTreeMap::new();
        let definition =
            provider::Definition::read(&unit, def, &mut bodies, &Default::default()).unwrap();
        let binding = definition.bind(&unit, 0).unwrap();
        let ctor = bodies[&binding.init].code;
        let create = bodies[&binding.create].code;
        let query = bodies
            .iter()
            .find_map(|(&i, b)| (unit.strings[unit.methods[i].name] == "query").then_some(b.code))
            .unwrap();
        assert_eq!(d.word(create + 12).unwrap(), 30);
        assert_eq!(d.u16(query + 2).unwrap(), 6);
        assert!(parse(bytes.clone()).is_ok());
        let at = create + 16;
        // No grant, registration, or provider lookup can be inferred from
        // an erased return, a wrong receiver, or an arbitrary Context.
        for (where_, value) in [
            (def + 4, 0x401),
            (def + 12, 4),
            (def + 28, 4),
            (ctor + 16, 0x106e),
            (ctor + 20, 1),
            (query + 2, 5),
            (query + 16, 0x1112),
            (query + 18, 0x010f),
            (create + 6, 1),
            (at, 0x1070),
            (at + 4, 0),
            (at + 6, 0x000a),
            (at + 12, 0x1212),
            (at + 14, 0x3072),
            (at + 18, 0x2101),
            (at + 22, 0x106e),
            (at + 24, binding.create),
            (at + 34, 0x1072),
            (at + 40, 0x000a),
            (at + 56, 0x2012),
            (at + 58, 0x0011),
        ] {
            let mut bad = bytes.clone();
            let change = u16::try_from(value).unwrap().to_le_bytes();
            assert_ne!(bad[where_..where_ + 2], change);
            bad[where_..where_ + 2].copy_from_slice(&change);
            assert!(parse(bad).is_err(), "accepted {value:#x} at {where_:#x}");
        }
        for id in [binding.init, binding.create] {
            let p = parse(bytes.clone()).unwrap();
            let m = p.methods[id].as_ref().unwrap();
            assert!(
                provider::validate(None, id, usize::from(m.registers), &[], &m.ops, false).is_err()
            );
        }
    }

    #[test]
    fn factory_requires_exact_typed_invokes_moves_casts_and_returns() {
        let bytes = dex();
        let unit = Tables::read(&bytes, &mut link::Budget::default()).unwrap();
        let d = &unit.d;
        let def = d
            .section(96, 32, classes::MAX_CLASSES)
            .unwrap()
            .find(|&at| {
                unit.class(d.word(at).unwrap()).unwrap()
                    == "Ldev/orbita/application/JournalFactory;"
            })
            .unwrap();
        let mut bodies = BTreeMap::new();
        let f = Definition::read(&unit, def, &mut bodies)
            .unwrap()
            .bind(0)
            .unwrap();
        let code = |id: usize| bodies[&id].code;
        let ctor = code(f.init);
        let app = code(f.application.unwrap());
        let activity = code(f.activity.unwrap());
        let helper = code(f.helper.unwrap());
        let first = activity + 16;
        assert!(parse(bytes.clone()).is_ok());
        // A plain return of the superclass result needs no helper or cast.
        let mut direct = bytes.clone();
        direct[activity + 12..activity + 16].copy_from_slice(&5u32.to_le_bytes());
        direct[first + 8..first + 10].copy_from_slice(&0x0111u16.to_le_bytes());
        let linked = parse(direct).unwrap();
        let slot = linked.factory.as_ref().unwrap().activity.unwrap();
        assert_eq!(linked.methods[slot].as_ref().unwrap().ops.len(), 3);
        // Both valid range invokes must use the original incoming registers.
        let mut range = bytes.clone();
        for (at, word) in [
            (first, 0x0475u16),
            (first + 4, 0),
            (first + 8, 0x0177),
            (first + 12, 1),
        ] {
            range[at..at + 2].copy_from_slice(&word.to_le_bytes());
        }
        assert!(parse(range.clone()).is_ok());
        range[first + 4] = 1;
        assert!(parse(range).is_err());
        let wrong_cast = d.u16(app + 34).unwrap();
        let wrong_parent = d.u16(app + 18).unwrap();
        for (at, word) in [
            (def + 4, 0x401),
            (def + 12, 4),
            (def + 28, 4),
            (activity + 2, 3),
            (activity + 4, 3),
            (activity + 6, 1),
            (ctor + 16, 0x106e),
            (ctor + 20, 1),
            (helper + 16, 0x000f),
            (first, 0x406e),
            (first + 2, wrong_parent),
            (first + 4, 0x3120),
            (first + 4, 0x2210),
            (first + 6, 0x010a),
            (first + 8, 0x106e),
            (first + 10, f.init),
            (first + 12, 0),
            (first + 14, 0x010a),
            (first + 16, 0x021f),
            (first + 18, wrong_cast),
            (first + 20, 0x010f),
            (first + 20, 0x0211),
        ] {
            let mut bad = bytes.clone();
            let new = u16::try_from(word).unwrap().to_le_bytes();
            assert_ne!(bad[at..at + 2], new);
            bad[at..at + 2].copy_from_slice(&new);
            assert!(parse(bad).is_err(), "accepted {word:#x} at {at:#x}");
        }
    }

    #[test]
    fn factory_privileged_operations_do_not_escape_to_ordinary_bodies() {
        for op in [
            Op::ComponentCast(0, Component::Activity),
            Op::Invoke {
                target: Call::FactoryInit,
                argc: 1,
                args: [0; 5],
            },
            Op::Invoke {
                target: Call::FactoryHelper(1),
                argc: 1,
                args: [0; 5],
            },
            Op::Invoke {
                target: Call::FactorySuper(Component::Application),
                argc: 3,
                args: [0, 1, 2, 0, 0],
            },
        ] {
            assert_eq!(
                validate(None, 0, 3, &[], &[op], false),
                Err(Error::Framework)
            );
        }
        let mut proto = Proto {
            descriptor: "(Ljava/lang/ClassLoader;Ljava/lang/String;)Landroid/app/Application;"
                .into(),
            count: 2,
        };
        assert!(factory_import("instantiateApplication", &proto).is_ok());
        assert!(factory_import("instantiateClassLoader", &proto).is_err());
        assert!(factory_import("instantiateProvider", &proto).is_err());
        proto.descriptor = "(Ljava/lang/Object;Ljava/lang/String;)Landroid/app/Application;".into();
        assert!(factory_import("instantiateApplication", &proto).is_err());
    }
}
