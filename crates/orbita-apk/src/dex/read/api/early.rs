//! Initialize the declaring class before a static Context call. The class,
//! helper, field names and property keys all come from authenticated DEX.
//! Private Context helpers are callable only from checked code.
use super::*;

#[path = "early_check.rs"]
mod check;
#[path = "installation.rs"]
mod installation;
use installation::{Boundary, Installer};

const HASH: &str = "Ljava/util/HashSet;";
const SET: &str = "Ljava/util/Set;";
const TOKENS: &str = "Ljava/util/StringTokenizer;";
const BUILDER: &str = "Ljava/lang/StringBuilder;";
const SYSTEM: &str = "Ljava/lang/System;";
const INT: &str = "Ljava/lang/Integer;";
const LOG: &str = "Landroid/util/Log;";
const NUMBER: &str = "Ljava/lang/NumberFormatException;";
const EXCEPTION: &str = "Ljava/lang/Exception;";
const FAILURE: &str = "Ljava/lang/RuntimeException;";
const FILE: &str = "Ljava/io/File;";
const INFO: &str = "Landroid/content/pm/ApplicationInfo;";
const VERSION: &str = "Landroid/os/Build$VERSION;";
const LOADER: &str = "(Landroid/content/Context;)Ljava/lang/ClassLoader;";
const LOOKUP: &str = "(Landroid/content/Context;)Landroid/content/pm/ApplicationInfo;";
const EXTEND: &str =
    "(Landroid/content/Context;Ljava/io/File;Ljava/io/File;Ljava/lang/String;Ljava/lang/String;Z)V";
const PREDICATE: &str = "(Ljava/lang/String;)Z";

const PLATFORM: &[&str] = &[
    HASH,
    SET,
    TOKENS,
    BUILDER,
    SYSTEM,
    INT,
    LOG,
    NUMBER,
    STRING,
    FAILURE,
    EXCEPTION,
    FILE,
    VERSION,
    INFO,
    "Ljava/lang/Throwable;",
];

pub(super) fn platform_classes() -> impl Iterator<Item = &'static str> {
    PLATFORM.iter().chain(installation::PLATFORM).copied()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ObjectKind {
    Set,
    Tokens,
    Builder,
    Failure,
    Path,
}

impl ObjectKind {
    fn of(name: &str) -> Result<Self> {
        Ok(match name {
            HASH => Self::Set,
            TOKENS => Self::Tokens,
            BUILDER => Self::Builder,
            FAILURE => Self::Failure,
            FILE => Self::Path,
            _ => return Err(Error::Framework),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Service {
    Init(ObjectKind),
    Property,
    More,
    Next,
    Decimal,
    Append,
    Text,
    Info,
    AppendInt,
    Detail,
    ErrorLog,
    // Lookup is a linked private method. It always re-enters native code.
    Lookup,
    Loader,
    PackageLoader,
    LogError,
    Owner,
    Warning,
    LogWarning,
    // The range caller must bind a complete checked method before entry.
    Install,
    // The declarations have checked signatures but no executable bodies.
    Unlinked(Boundary),
}
impl Service {
    fn exact(class: &str, name: &str, sig: &str) -> Option<Self> {
        use Service::*;
        Some(match (class, name, sig) {
            (HASH, "<init>", "()V") => Init(ObjectKind::Set),
            (TOKENS, "<init>", "(Ljava/lang/String;Ljava/lang/String;)V") => {
                Init(ObjectKind::Tokens)
            }
            (TOKENS, "hasMoreTokens", "()Z") => More,
            (TOKENS, "nextToken", "()Ljava/lang/String;") => Next,
            (SYSTEM, "getProperty", "(Ljava/lang/String;)Ljava/lang/String;") => Property,
            (INT, "parseInt", "(Ljava/lang/String;)I") => Decimal,
            (BUILDER, "<init>", "()V") => Init(ObjectKind::Builder),
            (BUILDER, "append", "(Ljava/lang/String;)Ljava/lang/StringBuilder;") => Append,
            (BUILDER, "toString", "()Ljava/lang/String;") => Text,
            (BUILDER, "append", "(I)Ljava/lang/StringBuilder;") => AppendInt,
            (FAILURE, "<init>", "(Ljava/lang/String;)V") => Init(ObjectKind::Failure),
            (FILE, "<init>", "(Ljava/lang/String;)V") => Init(ObjectKind::Path),
            (EXCEPTION, "getMessage", "()Ljava/lang/String;") => Detail,
            (LOG, "w", "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/Throwable;)I") => Warning,
            (LOG, "e", "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/Throwable;)I") => ErrorLog,
            (LOG, "i", "(Ljava/lang/String;Ljava/lang/String;)I") => Info,
            (LOG, "e", "(Ljava/lang/String;Ljava/lang/String;)I") => LogError,
            (LOG, "w", "(Ljava/lang/String;Ljava/lang/String;)I") => LogWarning,
            _ => return None,
        })
    }
    fn opcode(self) -> u8 {
        match self {
            Self::Init(_) => 0x70,
            Self::Info
            | Self::Decimal
            | Self::Property
            | Self::Lookup
            | Self::Loader
            | Self::LogError
            | Self::LogWarning
            | Self::ErrorLog
            | Self::Warning => 0x71,
            Self::Install => 0x77,
            Self::Unlinked(target) => target.opcode(),
            _ => 0x6e,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cell {
    Boolean(bool),
    Int(i32),
    Text(Option<u16>),
    Set(Option<u8>),
}
#[cfg_attr(test, derive(Clone))]
pub(crate) struct FieldCell {
    pub id: u16,
    pub name: String,
    pub value: Cell,
}
#[cfg_attr(test, derive(Clone))]
pub(crate) struct Catch {
    pub first: usize,
    pub limit: usize,
    pub handler: usize,
    end: usize,
}

// Method, continuation, destination service, charged steps. Different
// branches with the same key may have distinct register destinations.
type Span = (usize, usize, usize, usize);

// Shared by the Application path and checked provider loops. Only
// continuations up to the next mandatory native service are recorded.
#[derive(Default)]
#[cfg_attr(test, derive(Clone))]
pub(super) struct Edges(BTreeSet<(Span, u64)>);
impl Edges {
    pub(super) fn allows(
        &self,
        id: usize,
        entry: usize,
        trap: usize,
        cost: usize,
        changed: u64,
    ) -> bool {
        let key = (id, entry, trap, cost);
        self.0
            .range((key, 0)..=(key, u64::MAX))
            .any(|&(_, writes)| changed & !writes == 0)
    }
}

#[cfg_attr(test, derive(Default, Clone))]
pub(crate) struct Early {
    pub initializer: usize,
    pub predicate: usize,
    pub hook: usize,
    pub lookup: Option<usize>,
    pub loader: Option<usize>,
    pub installer: Option<Installer>,
    pub lookup_catch: Option<Catch>,
    pub members: BTreeMap<u16, Member>,
    pub sdk: Option<(u16, i32)>,
    pub fields: Vec<FieldCell>,
    pub literals: BTreeMap<u16, String>,
    pub objects: BTreeMap<u16, ObjectKind>,
    pub services: BTreeMap<usize, Service>,
    pub catch: Option<Catch>,
    pub handler: Option<Catch>,
    edges: Edges,
    writes: BTreeSet<u16>,
    called: bool,
}
impl Early {
    pub(crate) fn has(&self, id: usize) -> bool {
        id == self.initializer
            || id == self.predicate
            || id == self.hook
            || self.lookup == Some(id)
            || self.loader == Some(id)
            || self
                .installer
                .is_some_and(|plan| plan.id == id && plan.caller.is_some())
    }
    #[cfg(test)]
    pub(crate) fn permits(&self, id: usize, entry: usize, trap: usize, cost: usize) -> bool {
        self.allows(id, entry, trap, cost, 0)
    }
    pub(crate) fn allows(
        &self,
        id: usize,
        entry: usize,
        trap: usize,
        cost: usize,
        changed: u64,
    ) -> bool {
        self.edges.allows(id, entry, trap, cost, changed)
    }
    pub(super) fn loader_body(
        &self,
        index: &DexIndex<'_>,
        unit: &Tables<'_>,
        id: usize,
    ) -> Result<Body> {
        let reference = unit.methods.get(id).ok_or(Bad)?;
        if reference.class != unit.methods.get(self.hook).ok_or(Bad)?.class
            || self.services.get(&id) != Some(&Service::Loader)
            || unit.types.iter().any(|&slot| {
                let ty = &unit.strings[slot];
                LoaderClass::resolve(ty).is_some() && index.find(ty).is_some()
            })
        {
            return Err(Error::Framework);
        }
        let class = index.class(unit.class(reference.class)?)?.ok_or(Bad)?;
        let method = class
            .method(&unit.strings[reference.name], LOADER)
            .ok_or(Bad)?;
        if !callback_name(&method.name)
            || usize::from(method.id) != id
            || !method.direct
            || method.access != 0xa
        {
            return Err(Error::Framework);
        }
        Ok(Body {
            code: method.code_offset.ok_or(Bad)?,
            access: method.access,
            bootstrap: None,
        })
    }
    pub(super) fn complete(&self) -> Result<()> {
        if !self.called
            || self.lookup.is_none()
            || self.lookup_catch.is_none()
            || self.members.len() != 2
            || !self.members.values().any(|m| *m == Member::SourceDir)
            || !self.members.values().any(|m| *m == Member::DataDir)
            || self.catch.is_none()
            || self.handler.is_none()
            || self.writes.is_empty()
            || self.installer.is_some_and(|plan| {
                plan.caller.is_some()
                    && (plan.loader_site.is_none() || !self.writes.contains(&plan.field))
            })
        {
            Err(Error::Framework)
        } else {
            Ok(())
        }
    }
}

// Restrict the extension to a field-only utility class with one static
// String predicate. Neither Java library shadows nor ambiguous aliases are
// legal. Any other class initialization shape fails before code is mapped.
pub(super) fn select(
    index: &DexIndex<'_>,
    unit: &mut Tables<'_>,
    pending: &attach::Pending,
    bodies: &mut BTreeMap<usize, Body>,
    targets: &mut StartupTargets,
    left: usize,
) -> Result<Option<Early>> {
    let owner = pending.owner.as_str();
    let class = index.class(owner)?.ok_or(Bad)?;
    let Some(init) = class.method("<clinit>", "()V") else {
        return Ok(None);
    };
    if !init.direct
        || init.access != 0x10008
        || class.parent.as_deref() != Some("Ljava/lang/Object;")
        || class
            .methods
            .iter()
            .any(|m| m.name == "<clinit>" && m.signature != "()V")
        || PLATFORM.iter().any(|ty| index.find(ty).is_some())
    {
        return Err(Error::Framework);
    }
    let d = &unit.d;
    let mut work = TEXT;
    let mut symbols = Symbols::checked(d, &mut work)?;
    let mut services = BTreeMap::new();
    let mut initializer = None;
    let mut predicate = None;
    let mut lookup_id = None;
    let groups = method_groups(unit, |_, class_name| {
        class_name == owner
            || matches!(
                class_name,
                HASH | SET
                    | TOKENS
                    | BUILDER
                    | SYSTEM
                    | INT
                    | LOG
                    | EXCEPTION
                    | FAILURE
                    | FILE
                    | CONTEXT
            )
    });
    for id in groups.into_iter().flatten() {
        let m = &unit.methods[id];
        let class_name = unit.class(m.class)?;
        let (name, proto) = symbols.signature(symbols.methods.at(id)?)?;
        if class_name == SET {
            if let Some(target) = crate::dex::collections::resolve(SET, &name, &proto)
                && matches!(
                    target.call,
                    Call::Group(GroupOp::SetInterface(SetOp::Contains | SetOp::Add))
                )
            {
                if targets.get(id)?.call != Call::Initializer
                    || target.argc != 2
                    || target.is_static
                    || !target.returns
                {
                    return Err(Bad);
                }
                targets.bind(id, target)?;
            }
            continue;
        }
        if id == pending.id {
            let method = class.method(&name, &proto.descriptor).ok_or(Bad)?;
            if class_name != owner
                || name != pending.name
                || proto.descriptor != "(Landroid/content/Context;)V"
                || !method.direct
                || !matches!(method.access, 8 | 9)
                || method.code_offset != Some(pending.code)
                || bodies
                    .insert(
                        id,
                        Body {
                            code: pending.code,
                            access: method.access,
                            bootstrap: None,
                        },
                    )
                    .is_some()
            {
                return Err(Error::Framework);
            }
            unit.strings[m.name] = name;
            continue;
        }
        // Only a verified direct call may request this private body. A
        // declaration alone cannot enlarge the executable startup image.
        if class_name == owner && proto.descriptor == LOADER {
            if targets.get(id)?.call != Call::Initializer {
                return Err(Bad);
            }
            unit.strings[m.name] = name;
            services.insert(id, Service::Loader);
            targets.bind(
                id,
                Target {
                    call: Call::Local(id),
                    argc: 1,
                    is_static: true,
                    returns: true,
                },
            )?;
            continue;
        }
        if class_name == owner && matches!(proto.descriptor.as_str(), LOOKUP | EXTEND) {
            let method = class.method(&name, &proto.descriptor).ok_or(Bad)?;
            let lookup = proto.descriptor == LOOKUP;
            let kind = if lookup {
                Service::Lookup
            } else {
                Service::Install
            };
            if !callback_name(&name)
                || !method.direct
                || method.access != 0xa
                || method.code_offset.is_none()
                || services.values().any(|s| *s == kind)
                || targets.get(id)?.call != Call::Initializer
            {
                return Err(Error::Framework);
            }
            if lookup {
                if lookup_id.replace(id).is_some()
                    || bodies
                        .insert(
                            id,
                            Body {
                                code: method.code_offset.ok_or(Bad)?,
                                access: method.access,
                                bootstrap: None,
                            },
                        )
                        .is_some()
                {
                    return Err(Bad);
                }
            }
            unit.strings[m.name] = name;
            services.insert(id, kind);
            targets.bind(
                id,
                Target {
                    call: Call::Local(id),
                    argc: if lookup { 1 } else { 6 },
                    is_static: true,
                    returns: lookup,
                },
            )?;
            continue;
        }
        let (argc, is_static, returns) = if class_name == owner {
            let (slot, argc, result) = match (name.as_str(), proto.descriptor.as_str()) {
                ("<clinit>", "()V") => (&mut initializer, 0, false),
                (_, PREDICATE) if callback_name(&name) => (&mut predicate, 1, true),
                _ => continue,
            };
            let method = class.method(&name, &proto.descriptor).ok_or(Bad)?;
            let code = method.code_offset.ok_or(Bad)?;
            if !method.direct
                || (result && !matches!(method.access, 8..=10))
                || slot.replace(id).is_some()
                || bodies
                    .insert(
                        id,
                        Body {
                            code,
                            access: method.access,
                            bootstrap: None,
                        },
                    )
                    .is_some()
            {
                return Err(Error::Framework);
            }
            unit.strings[m.name] = name;
            (argc, true, result)
        } else {
            let kind = if class_name == CONTEXT {
                // Resolve both imports with the installed package's rules.
                let Ok(target) = Target::framework(class_name, false, &name, &proto) else {
                    continue;
                };
                let service = match target.call {
                    Call::Catalog(CatalogOp::Owner) => Service::Owner,
                    Call::GetClassLoader => Service::PackageLoader,
                    _ => continue,
                };
                if target.is_static || !target.returns || target.argc != 1 {
                    return Err(Bad);
                }
                service
            } else if let Some(kind) = Service::exact(class_name, &name, &proto.descriptor) {
                kind
            } else {
                continue;
            };
            if services.values().any(|k| *k == kind) {
                return Err(Bad);
            }
            services.insert(id, kind);
            let is_static = kind.opcode() == 0x71;
            (
                proto.count + u8::from(!is_static),
                is_static,
                !matches!(kind, Service::Init(_)),
            )
        };
        if targets.get(id)?.call != Call::Initializer {
            return Err(Bad);
        }
        targets.bind(
            id,
            Target {
                call: Call::Local(id),
                argc,
                is_static,
                returns,
            },
        )?;
    }
    let mut literals = BTreeMap::new();
    let def = index.find(owner).ok_or(Bad)?.offset(d)?;
    let fields = fields(unit, def, left, &mut symbols, &mut literals)?;
    let installer = installation::select(index, unit, &class, targets, &mut services)?;
    Ok(Some(Early {
        installer,
        initializer: initializer.ok_or(Bad)?,
        predicate: predicate.ok_or(Error::Framework)?,
        hook: pending.id,
        lookup: lookup_id,
        loader: None,
        lookup_catch: None,
        members: BTreeMap::new(),
        sdk: None,
        handler: None,
        services,
        fields,
        literals,
        objects: BTreeMap::new(),
        catch: None,
        edges: Edges::default(),
        writes: BTreeSet::new(),
        called: false,
    }))
}

fn literal(
    symbols: &mut Symbols<'_, '_>,
    literals: &mut BTreeMap<u16, String>,
    id: u16,
) -> Result<()> {
    if !literals.contains_key(&id) {
        if literals.len() >= 64 {
            return Err(Error::Limit);
        }
        let text = symbols.symbol(usize::from(id))?;
        if text.len() > 256 || text.chars().any(char::is_control) {
            return Err(Error::Framework);
        }
        literals.insert(id, text);
    }
    Ok(())
}

fn fields(
    unit: &Tables<'_>,
    def: usize,
    left: usize,
    symbols: &mut Symbols<'_, '_>,
    literals: &mut BTreeMap<u16, String>,
) -> Result<Vec<FieldCell>> {
    let d = &unit.d;
    let owner = d.word(def)?;
    let table = Table::read(d, 80, 8)?;
    let mut data = d.data(d.word(def + 24)?, 1)?;
    let count = d.leb(&mut data)?;
    if count > left || d.leb(&mut data)? != 0 {
        return Err(Error::Limit);
    }
    d.leb(&mut data)?;
    d.leb(&mut data)?;
    let mut at = d.word(def + 28)?;
    let encoded = if at == 0 {
        0
    } else {
        d.data(at, 1)?;
        d.leb(&mut at)?
    };
    if encoded > count {
        return Err(Bad);
    }
    let mut result = Vec::new();
    let mut names = BTreeSet::new();
    let mut id = 0;
    for i in 0..count {
        id = next_id(d, &mut data, id, i)?;
        let row = table.at(id)?;
        if d.u16(row)? != owner || !matches!(d.leb(&mut data)?, 0x18..=0x1a | 0x1c) {
            return Err(Error::Framework);
        }
        let name = symbols.symbol(d.word(row + 4)?)?;
        if !callback_name(&name) || !names.insert(name.clone()) {
            return Err(Error::Framework);
        }
        let kind = unit.class(d.u16(row + 2)?)?;
        let value = if i < encoded {
            encoded_value(d, &mut at, kind)?
        } else {
            match kind {
                "Z" => Cell::Boolean(false),
                "I" => Cell::Int(0),
                STRING => Cell::Text(None),
                SET => Cell::Set(None),
                _ => return Err(Error::Framework),
            }
        };
        if let Cell::Text(Some(s)) = value {
            literal(symbols, literals, s)?;
        }
        result.push(FieldCell {
            id: u16::try_from(id).map_err(|_| Bad)?,
            name,
            value,
        });
    }
    Ok(result)
}

pub(super) fn encoded_value(d: &File<'_>, at: &mut usize, kind: &str) -> Result<Cell> {
    let header = d.at(*at, 1)?[0];
    *at += 1;
    let arg = header >> 5;
    let mut bytes = |n: usize| -> Result<u32> {
        let mut data = [0u8; 4];
        data[..n].copy_from_slice(d.at(*at, n)?);
        *at += n;
        Ok(u32::from_le_bytes(data))
    };
    match (kind, header & 31) {
        ("Z", 0x1f) if arg < 2 => Ok(Cell::Boolean(arg == 1)),
        ("I", 0x04) if arg < 4 => {
            let shift = 24 - 8 * arg;
            Ok(Cell::Int(
                ((bytes(usize::from(arg) + 1)? << shift) as i32) >> shift,
            ))
        }
        (STRING, 0x17) if arg < 2 => Ok(Cell::Text(Some(bytes(usize::from(arg) + 1)? as u16))),
        (STRING, 0x1e) if arg == 0 => Ok(Cell::Text(None)),
        (SET, 0x1e) if arg == 0 => Ok(Cell::Set(None)),
        _ => Err(Error::Framework),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn encoded_fields_obey_width_and_type() {
        let parse = |kind: &str, bytes: &[u8]| {
            let mut n = 0;
            let value = encoded_value(&File(bytes), &mut n, kind)?;
            if n != bytes.len() {
                return Err(Bad);
            }
            Ok(value)
        };
        assert_eq!(parse("Z", &[0x1f]), Ok(Cell::Boolean(false)));
        assert_eq!(parse("Z", &[0x3f]), Ok(Cell::Boolean(true)));
        assert_eq!(parse("I", &[4, 0xff]), Ok(Cell::Int(-1)));
        assert_eq!(parse("I", &[0x24, 0, 0x80]), Ok(Cell::Int(-32768)));
        assert_eq!(parse("I", &[0x64, 0, 0, 0, 0x80]), Ok(Cell::Int(i32::MIN)));
        assert_eq!(
            parse(STRING, &[0x37, 0x12, 0x45]),
            Ok(Cell::Text(Some(0x4512)))
        );
        assert_eq!(parse(SET, &[0x1e]), Ok(Cell::Set(None)));
        for (kind, bytes) in [
            ("Z", &[0x5f][..]),
            ("I", &[0x44, 1]),
            (SET, &[0x3e]),
            (STRING, &[0x57, 0, 1, 2]),
            ("I", &[0x1f]),
        ] {
            assert!(parse(kind, bytes).is_err());
        }
    }
    #[test]
    fn library_signatures_include_owner_opcode_and_result() {
        assert_eq!(
            Service::exact(
                SYSTEM,
                "getProperty",
                "(Ljava/lang/String;)Ljava/lang/String;"
            ),
            Some(Service::Property)
        );
        assert_eq!(
            Service::exact(TOKENS, "hasMoreTokens", "()Z"),
            Some(Service::More)
        );
        assert_eq!(
            Service::exact(LOG, "i", "(Ljava/lang/String;Ljava/lang/String;)I"),
            Some(Service::Info)
        );
        assert_eq!(Service::Init(ObjectKind::Builder).opcode(), 0x70);
        assert_eq!(Service::Decimal.opcode(), 0x71);
        assert_eq!(
            Service::exact(LOG, "w", "(Ljava/lang/String;Ljava/lang/String;)I"),
            Some(Service::LogWarning)
        );
        assert_eq!(Service::LogWarning.opcode(), 0x71);
        assert_eq!(Service::More.opcode(), 0x6e);
        for (owner, name, sig) in [
            (TOKENS, "hasMoreTokens", "()I"),
            (
                SYSTEM,
                "setProperty",
                "(Ljava/lang/String;)Ljava/lang/String;",
            ),
            (SET, "<init>", "()V"),
            (LOG, "w", "(Ljava/lang/String;Ljava/lang/String;)V"),
            (LOG, "w", "(Ljava/lang/String;Ljava/lang/Object;)I"),
        ] {
            assert!(Service::exact(owner, name, sig).is_none());
        }
    }
}
