//! A primary method_id for a one-string Runnable constructor or a queue
//! method is not a definition. While each secondary DEX is still borrowed,
//! retain only matching public declarations. No bytecode survives here.
use super::*;

const TASK: &str = "Ljava/lang/Runnable;";
const CONSTRUCT: &str = "(Ljava/lang/String;)V";
const POST: &str = "(Ljava/lang/Runnable;)Z";
const LIMIT: usize = 128;
const WORK: usize = 512 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Task,
    Post,
}
impl Kind {
    fn of(name: &str, descriptor: &str) -> Option<Self> {
        match (name, descriptor) {
            ("<init>", CONSTRUCT) => Some(Self::Task),
            (_, POST) if valid_identifier(name) => Some(Self::Post),
            _ => None,
        }
    }
    fn signature(self) -> &'static str {
        match self {
            Self::Task => CONSTRUCT,
            Self::Post => POST,
        }
    }
    fn accepts(self, class: &DexClass, name: &str) -> Option<u16> {
        let m = class.method(name, self.signature())?;
        if m.code_offset.is_none()
            || m.code_units == 0
            || class.access & 1 == 0
            || class.access & 0x600 != 0
        {
            return None;
        }
        match self {
            Self::Task
                if class.interfaces.iter().any(|s| s == TASK)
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
            Self::Post if !m.direct && matches!(m.access, 1 | 0x11) => Some(m.id),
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
}

impl Imports {
    pub(in crate::dex::read::api::directory::modules) fn primary(d: &File<'_>) -> Result<Self> {
        let mut work = WORK;
        let mut symbols = Symbols::checked(d, &mut work)?;
        if symbols.protos.count > 8192 || symbols.methods.count > 16384 {
            return Err(Error::Limit);
        }
        // Most prototypes have no single reference parameter. Resolve the
        // full name and shorty only after this inexpensive table filter.
        let mut selected = alloc::vec![false;symbols.protos.count];
        for (index, keep) in selected.iter_mut().enumerate() {
            let at = symbols.protos.at(index)?;
            let list = d.word(at + 8)?;
            if list == 0 || d.word(list)? != 1 {
                continue;
            }
            let result = symbols.ty(d.word(at + 4)?)?;
            let argument = symbols.ty(d.u16(list + 4)?)?;
            *keep = matches!(
                (result.as_str(), argument.as_str()),
                ("V", STRING) | ("Z", TASK)
            );
        }
        let mut wanted = BTreeMap::<String, Vec<Reference>>::new();
        let mut count = 0;
        for i in 0..symbols.methods.count {
            let row = symbols.methods.at(i)?;
            if !selected.get(d.u16(row + 2)?).copied().ok_or(Bad)? {
                continue;
            }
            let (name, proto) = symbols.signature(row)?;
            let Some(kind) = Kind::of(&name, &proto.descriptor) else {
                continue;
            };
            let source_type = d.u16(row)? as u16;
            let owner = symbols.ty(usize::from(source_type))?;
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
        Ok(Self { wanted, work })
    }

    pub(in crate::dex::read::api::directory::modules) fn capture(
        &mut self,
        d: &File<'_>,
        def: usize,
        owner: &str,
        parent: &str,
        file: usize,
    ) -> Result<()> {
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
        let kind = Kind::of(name, descriptor).ok_or(Bad)?;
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
            || [TASK, STRING, OBJECT, "Ljava/lang/Thread;"]
                .iter()
                .any(|s| directory.get(s).is_some())
        {
            return Err(Bad);
        }
        Ok(target)
    }
}
