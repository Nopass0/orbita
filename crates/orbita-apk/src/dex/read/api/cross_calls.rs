//! Primary DEX references to task, queue and format operations require
//! separate definitions. While each secondary DEX is still borrowed,
//! retain only matching public declarations. No bytecode survives here.
use super::*;

const TASK: &str = "Ljava/lang/Runnable;";
const CONSTRUCT: &str = "(Ljava/lang/String;)V";
const POST: &str = "(Ljava/lang/Runnable;)Z";
const FORMAT: &str = "(J)Ljava/lang/String;";
const PREPARE: &str = "(Ljava/lang/String;Ljava/util/Locale;)";
const LOCALE: &str = "Ljava/util/Locale;";
const THREAD: &str = "Ljava/lang/Thread;";
const LIMIT: usize = 128;
const WORK: usize = 512 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Task,
    Post,
    Prepare,
    Format,
}
impl Kind {
    fn of(owner: &str, name: &str, descriptor: &str) -> Option<Self> {
        match (name, descriptor) {
            ("<init>", CONSTRUCT) => Some(Self::Task),
            (_, POST) if valid_identifier(name) => Some(Self::Post),
            (_, FORMAT) if valid_identifier(name) => Some(Self::Format),
            (_, sig) if valid_identifier(name) && sig.strip_prefix(PREPARE) == Some(owner) => {
                Some(Self::Prepare)
            }
            _ => None,
        }
    }
    fn accepts(self, class: &DexClass, name: &str) -> Option<u16> {
        let owned;
        let signature = match self {
            Self::Task => CONSTRUCT,
            Self::Post => POST,
            Self::Format => FORMAT,
            Self::Prepare => {
                owned = alloc::format!("{PREPARE}{}", class.descriptor);
                &owned
            }
        };
        let m = class.method(name, signature)?;
        if m.code_offset.is_none()
            || m.code_units == 0
            || class.access & 1 == 0
            || class.access & 0x600 != 0
        {
            return None;
        }
        match self {
            Self::Task
                if (class.interfaces.iter().any(|s| s == TASK)
                    || class.parent.as_deref() == Some(THREAD))
                    && m.direct
                    && matches!(m.access, 0x10001 | 0x11001)
                    && class.method("run", "()V").is_some_and(|f| {
                        !f.direct
                            && matches!(f.access, 1 | 0x11 | 0x1001 | 0x1011)
                            && f.code_offset.is_some()
                            && f.code_units != 0
                    }) =>
            {
                Some(m.id)
            }
            Self::Post | Self::Format if !m.direct && matches!(m.access, 1 | 0x11) => Some(m.id),
            Self::Prepare if m.direct && matches!(m.access, 9 | 0x19) => Some(m.id),
            _ => None,
        }
    }
}
struct Reference {
    source_type: u16,
    source_method: u16,
    name: String,
    kind: Kind,
    target: Option<(u16, u16, u16)>,
}

#[derive(Default)]
pub(in crate::dex::read::api::directory::modules) struct Imports {
    wanted: BTreeMap<String, Vec<Reference>>,
    work: usize,
    activation: bootstrap::activation::Catalog,
}

impl Imports {
    pub(in crate::dex::read::api::directory::modules) fn primary(d: &File<'_>) -> Result<Self> {
        let mut work = WORK;
        let mut symbols = Symbols::checked(d, &mut work)?;
        if symbols.protos.count > 8192 || symbols.methods.count > 16384 {
            return Err(Error::Limit);
        }
        // Most prototypes cannot match any of these calls. Resolve the
        // full name and shorty only after this inexpensive table filter.
        let mut selected = alloc::vec![false;symbols.protos.count];
        for (index, keep) in selected.iter_mut().enumerate() {
            let at = symbols.protos.at(index)?;
            let list = d.word(at + 8)?;
            if list == 0 || !matches!(d.word(list)?, 1 | 2) {
                continue;
            }
            let result = symbols.ty(d.word(at + 4)?)?;
            let argument = symbols.ty(d.u16(list + 4)?)?;
            *keep = match d.word(list)? {
                1 => matches!(
                    (result.as_str(), argument.as_str()),
                    ("V", STRING) | ("Z", TASK) | (STRING, "J")
                ),
                2 => {
                    argument == STRING
                        && valid_class(&result)
                        && symbols.ty(d.u16(list + 6)?)? == LOCALE
                }
                _ => false,
            };
        }
        let mut wanted = BTreeMap::<String, Vec<Reference>>::new();
        let mut count = 0;
        for i in 0..symbols.methods.count {
            let row = symbols.methods.at(i)?;
            if !selected.get(d.u16(row + 2)?).copied().ok_or(Bad)? {
                continue;
            }
            let (name, proto) = symbols.signature(row)?;
            let source_type = d.u16(row)? as u16;
            let owner = symbols.ty(usize::from(source_type))?;
            let Some(kind) = Kind::of(&owner, &name, &proto.descriptor) else {
                continue;
            };
            if !valid_class(&owner) || !inheritance::app_namespace(&owner[1..owner.len() - 1], '/')
            {
                continue;
            }
            if count >= LIMIT {
                return Err(Error::Limit);
            }
            count += 1;
            wanted.entry(owner).or_default().push(Reference {
                source_type,
                source_method: i as u16,
                name,
                kind,
                target: None,
            });
        }
        let activation = if wanted.values().flatten().any(|m| m.kind == Kind::Prepare) {
            bootstrap::activation::Catalog::new()
        } else {
            bootstrap::activation::Catalog::default()
        };
        Ok(Self {
            wanted,
            work,
            activation,
        })
    }

    pub(in crate::dex::read::api::directory::modules) fn capture(
        &mut self,
        d: &File<'_>,
        def: usize,
        owner: &str,
        parent: &str,
        file: usize,
    ) -> Result<()> {
        self.activation.observe_map(d, def, owner, parent, file);
        let Some(requests) = self.wanted.get_mut(owner) else {
            return Ok(());
        };
        let mut members = DexClass {
            file,
            descriptor: owner.into(),
            parent: Some(parent.into()),
            access: d.word(def + 4)?,
            interfaces: Vec::new(),
            static_fields: 0,
            instance_fields: 0,
            methods: Vec::new(),
        };
        let mut symbols = Symbols::checked(d, &mut self.work)?;
        symbols.members(def, &mut members)?;
        if requests
            .iter()
            .any(|r| r.kind == Kind::Prepare && r.kind.accepts(&members, &r.name).is_some())
        {
            self.activation.observe_factory(d, def, &members);
        }
        for request in requests {
            if let Some(method) = request.kind.accepts(&members, &request.name) {
                if request
                    .target
                    .replace((
                        file as u16,
                        u16::try_from(d.word(def)?).map_err(|_| Bad)?,
                        method,
                    ))
                    .is_some()
                {
                    return Err(Bad);
                }
            }
        }
        Ok(())
    }

    pub(in crate::dex::read::api::directory::modules) fn resolve(
        &self,
        owner: &str,
        ty: u16,
        id: u16,
        name: &str,
        descriptor: &str,
    ) -> Result<(u16, u16, u16)> {
        let kind = Kind::of(owner, name, descriptor).ok_or(Bad)?;
        self.wanted
            .get(owner)
            .ok_or(Bad)?
            .iter()
            .find(|m| {
                m.source_type == ty && m.source_method == id && m.name == name && m.kind == kind
            })
            .and_then(|m| m.target)
            .ok_or(Error::Framework)
    }
}

impl SignedClassPath {
    pub(in crate::dex::read::api::directory) fn activate_format(
        &self,
        source: (u16, u16, u16),
    ) -> Result<bootstrap::activation::Plan> {
        self.directory.cross.activation.bind(self, source)
    }
    pub(in crate::dex::read::api::directory) fn secondary_call(
        &self,
        owner: &str,
        ty: u16,
        id: u16,
        name: &str,
        descriptor: &str,
    ) -> Result<(u16, u16, u16)> {
        let directory = &self.directory;
        let target = directory.cross.resolve(owner, ty, id, name, descriptor)?;
        let def = directory.get(owner).ok_or(Bad)?;
        if target.0 <= 1
            || (def.file, def.ty) != (target.0, target.1)
            || [TASK, STRING, OBJECT, THREAD, LOCALE]
                .iter()
                .any(|s| directory.get(s).is_some())
        {
            return Err(Bad);
        }
        Ok(target)
    }
}
