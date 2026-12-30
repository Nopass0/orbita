//! Select private Context and file helpers only by verified declarations.
//! A native call may reach the loader query. Operations that would open
//! another DEX, delete a directory, or edit a loader remain unavailable.
use super::*;

const CLEAR: &str = "(Landroid/content/Context;)V";
const DIRECTORY: &str = "(Landroid/content/Context;Ljava/io/File;Ljava/lang/String;)Ljava/io/File;";
const APPLY: &str = "(Ljava/lang/ClassLoader;Ljava/io/File;Ljava/util/List;)V";
const OPEN: &str = "(Ljava/io/File;Ljava/io/File;)V";
const LOAD: &str = "(Landroid/content/Context;Ljava/lang/String;Z)Ljava/util/List;";
const CLOSEABLE: &str = "Ljava/io/Closeable;";
pub(super) const IO: &str = "Ljava/io/IOException;";
pub(super) const MAX_TRIES: usize = 16;
pub(super) const PLATFORM: &[&str] = &[IO, CLOSEABLE, "Ljava/util/List;"];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Boundary {
    Clear,
    Directory,
    Apply,
    Open,
    Load,
    Close,
}
impl Boundary {
    pub(super) fn opcode(self) -> u8 {
        match self {
            Self::Open => 0x70,
            Self::Load | Self::Close => 0x6e,
            Self::Clear | Self::Directory | Self::Apply => 0x71,
        }
    }

    fn declare(
        self,
        class: &DexClass,
        method: &DexMethod,
        unit: &Tables<'_>,
        targets: &mut StartupTargets,
        services: &mut BTreeMap<usize, Service>,
    ) -> Result<()> {
        let id = usize::from(method.id);
        let reference = unit.methods.get(id).ok_or(Bad)?;
        let (access, argc, returns) = match self {
            Self::Clear => (0xa, 1, false),
            Self::Directory => (0xa, 3, true),
            Self::Apply => (0xa, 3, false),
            Self::Open => (0x10000, 3, false),
            Self::Load => (0, 4, true),
            Self::Close => (1, 1, false),
        };
        let target = targets.get(id)?;
        if unit.class(reference.class)? != class.descriptor
            || method.access != access
            || method.direct != (self.opcode() != 0x6e)
            || (self != Self::Open && !callback_name(&method.name))
            || method.code_offset.is_none()
            || target.call != Call::Initializer
            || services.insert(id, Service::Unlinked(self)).is_some()
        {
            return Err(Error::Framework);
        }
        targets.bind(
            id,
            Target {
                call: Call::Local(id),
                is_static: self.opcode() == 0x71,
                argc,
                returns,
            },
        )
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Installer {
    pub id: usize,
    pub field: u16,
    pub extractor: Option<u16>,
    pub caller: Option<usize>,
    pub loader_site: Option<usize>,
    pub tries: usize,
    code: usize,
}

impl Installer {
    pub(in super::super) fn body(self) -> Body {
        Body {
            code: self.code,
            access: 0xa,
            bootstrap: None,
        }
    }
}

pub(super) fn select(
    index: &DexIndex<'_>,
    unit: &Tables<'_>,
    owner: &DexClass,
    targets: &mut StartupTargets,
    services: &mut BTreeMap<usize, Service>,
) -> Result<Option<Installer>> {
    let Some((&id, _)) = services
        .iter()
        .find(|(_, service)| **service == Service::Install)
    else {
        return Ok(None);
    };
    let reference = unit.methods.get(id).ok_or(Bad)?;
    let method = owner
        .method(&unit.strings[reference.name], EXTEND)
        .ok_or(Bad)?;
    let code = method.code_offset.ok_or(Bad)?;
    let d = &unit.d;
    // Unrelated private declarations stay unlinked. Once selected, every
    // instruction and handler, including unused branches, must validate.
    if method.code_units < 4 || d.u16(code + 16)? & 255 != 0x62 || d.u16(code + 20)? & 255 != 0x1d {
        return Ok(None);
    }
    let tries = d.u16(code + 6)?;
    if usize::from(method.id) != id
        || !method.direct
        || method.access != 0xa
        || !(1..=MAX_TRIES).contains(&tries)
        || PLATFORM.iter().any(|s| index.find(s).is_some())
    {
        return Err(Error::Framework);
    }

    for local in &owner.methods {
        if local.access != 0xa {
            continue;
        }
        let stage = match local.signature.as_str() {
            CLEAR => Boundary::Clear,
            DIRECTORY => Boundary::Directory,
            APPLY => Boundary::Apply,
            _ => continue,
        };
        stage.declare(owner, local, unit, targets, services)?;
    }

    // A local final Closeable with this constructor can be mentioned in
    // checked code. No instance of this type can be issued by the OS.
    let mut extractor = None;
    let mut work = TEXT;
    let mut symbols = Symbols::checked(d, &mut work)?;
    let mut candidates = 0;
    for (id, m) in unit.methods.iter().enumerate() {
        let ty = unit.class(m.class)?;
        if unit.strings[m.name] != "<init>"
            || ty == owner.descriptor
            || inheritance::namespace(ty) != inheritance::namespace(&owner.descriptor)
            || !inheritance::valid_base(ty)
        {
            continue;
        }
        let (name, proto) = symbols.signature(symbols.methods.at(id)?)?;
        if name != "<init>" || proto.descriptor != OPEN {
            continue;
        }
        candidates += 1;
        if candidates > 8 {
            return Err(Error::Limit);
        }
        let Some(class) = index.class(ty)? else {
            continue;
        };
        if class.parent.as_deref() != Some("Ljava/lang/Object;")
            || !matches!(class.access, 0x10 | 0x11)
            || !matches!(class.interfaces.as_slice(), [iface] if iface == CLOSEABLE)
        {
            continue;
        }
        if extractor
            .replace(u16::try_from(m.class).map_err(|_| Bad)?)
            .is_some()
        {
            return Err(Error::Framework);
        }
        let constructor = class.method("<init>", OPEN).ok_or(Bad)?;
        if usize::from(constructor.id) != id {
            return Err(Bad);
        }
        Boundary::Open.declare(&class, constructor, unit, targets, services)?;
        for local in &class.methods {
            let stage = match (local.name.as_str(), local.signature.as_str()) {
                ("close", "()V") => Boundary::Close,
                (_, LOAD) => Boundary::Load,
                _ => continue,
            };
            stage.declare(&class, local, unit, targets, services)?;
        }
    }
    Ok(Some(Installer {
        id,
        field: d.u16(code + 18)? as u16,
        extractor,
        caller: None,
        loader_site: None,
        tries,
        code,
    }))
}
