//! Scoped references for a single APK. A method number only names a row
//! in its own DEX. The same checked mapping is used before native lowering
//! and in the signed module inspector. No lookup can load another package.
use super::*;

pub(super) type Key<'a> = (&'a str, &'a str, &'a str);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Module {
    pub file: usize,
    first: usize,
    types: usize,
    methods: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Site {
    pub file: usize,
    pub class: usize,
    pub method: usize,
    pub slot: usize,
}
impl Module {
    fn site(self, class: usize, method: usize) -> Result<Site> {
        if class >= self.types || method >= self.methods {
            return Err(Bad);
        }
        Ok(Site {
            file: self.file,
            class,
            method,
            slot: self.first.checked_add(method).ok_or(Bad)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Helper,
    Base,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Definition {
    pub site: Site,
    pub kind: Kind,
}

#[derive(Default)]
pub(super) struct Registry<'a> {
    modules: Vec<Module>,
    by_name: BTreeMap<Key<'a>, Definition>,
    slots: BTreeSet<usize>,
    owners: BTreeMap<&'a str, (usize, usize)>,
    types: BTreeMap<(usize, usize), &'a str>,
}

impl<'a> Registry<'a> {
    // Only needed for the three statically bounded provider checks. Match
    // the linked APK-wide slot, never an unqualified method name or DEX id.
    pub fn helper(&self, slot: usize, signature: &str) -> bool {
        self.by_name.iter().any(|(key, def)| {
            def.kind == Kind::Helper && def.site.slot == slot && key.2 == signature
        })
    }

    pub fn module(&mut self, types: usize, methods: usize) -> Result<Module> {
        if self.modules.len() >= 32 || types > 1 << 16 || methods > 1 << 16 {
            return Err(Error::Limit);
        }
        let first = self.modules.last().map_or(0, |m| m.first + m.methods);
        let module = Module {
            file: self.modules.len() + 1,
            first,
            types,
            methods,
        };
        self.modules.push(module);
        Ok(module)
    }
    pub fn declare(
        &mut self,
        module: Module,
        class: usize,
        method: usize,
        key: Key<'a>,
        kind: Kind,
    ) -> Result<Site> {
        let site = module.site(class, method)?;
        let owner = (site.file, class);
        if self.modules.get(module.file.checked_sub(1).ok_or(Bad)?) != Some(&module)
            || self.by_name.contains_key(&key)
            || self.slots.contains(&site.slot)
            || self.owners.get(key.0).is_some_and(|id| *id != owner)
            || self.types.get(&owner).is_some_and(|s| *s != key.0)
        {
            return Err(Bad);
        }
        self.by_name.insert(key, Definition { site, kind });
        self.slots.insert(site.slot);
        self.owners.insert(key.0, owner);
        self.types.insert(owner, key.0);
        Ok(site)
    }
    // The owner of a literal must be the very class that declares the
    // method. A local type number has meaning only in the source module.
    pub fn owner(&self, module: Module, ty: usize, descriptor: &str) -> Result<(usize, usize)> {
        let site = *self.owners.get(descriptor).ok_or(Error::Framework)?;
        let source = (module.file, ty);
        if self.modules.get(module.file.checked_sub(1).ok_or(Bad)?) != Some(&module)
            || ty >= module.types
            || self.types.get(&site) != Some(&descriptor)
            || (site.0 == module.file && source != site)
            || (source != site && self.types.contains_key(&source))
        {
            return Err(Bad);
        }
        Ok(site)
    }

    pub fn get(&self, key: Key<'_>) -> Option<Definition> {
        self.by_name.get(&key).copied()
    }
    pub fn imports(
        &self,
        module: Module,
        first: usize,
        types: usize,
        methods: usize,
    ) -> Result<Imports<'_, 'a>> {
        if self.modules.get(module.file.checked_sub(1).ok_or(Bad)?) != Some(&module)
            || (module.first, module.types, module.methods) != (first, types, methods)
        {
            return Err(Bad);
        }
        Ok(Imports {
            registry: self,
            module,
            seen: BTreeSet::new(),
            references: BTreeMap::new(),
            sources: BTreeMap::new(),
            rows: BTreeSet::new(),
        })
    }
}

// Each referenced class must have a unique local type id. A second
// method_id spelling the same external declaration is also ambiguous.
pub(super) struct Imports<'r, 'a> {
    registry: &'r Registry<'a>,
    module: Module,
    references: BTreeMap<(usize, usize), usize>,
    seen: BTreeSet<usize>,
    sources: BTreeMap<usize, (usize, usize)>,
    rows: BTreeSet<usize>,
}
impl Imports<'_, '_> {
    pub fn resolve(
        &mut self,
        class: usize,
        method: usize,
        key: Key<'_>,
    ) -> Result<Option<Definition>> {
        let source = self.module.site(class, method)?;
        let Some(target) = self.registry.get(key) else {
            return Ok(None);
        };
        let owner = self.registry.owner(self.module, class, key.0)?;
        if source.file == target.site.file
            || owner != (target.site.file, target.site.class)
            || self
                .references
                .get(&owner)
                .is_some_and(|&known| known != class)
            || self
                .sources
                .get(&class)
                .is_some_and(|&known| known != owner)
            || self.rows.contains(&source.method)
            || !self.seen.insert(target.site.slot)
        {
            return Err(Bad);
        }
        self.references.insert(owner, class);
        self.sources.insert(class, owner);
        self.rows.insert(source.method);
        Ok(Some(target))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const OPEN: Key<'static> = ("Lapp/Ledger;", "open", "(Landroid/content/Context;)V");
    const RECORD: Key<'static> = ("Lapp/Ledger;", "record", "(Landroid/content/Context;)V");
    #[test]
    fn same_local_method_and_type_ids_from_other_modules_do_not_alias() {
        let mut reg = Registry::default();
        let a = reg.module(5, 8).unwrap();
        let b = reg.module(5, 8).unwrap();
        let left = reg
            .declare(a, 2, 4, ("Lapp/Owner;", "open", "()V"), Kind::Base)
            .unwrap();
        let right = reg.declare(b, 2, 4, OPEN, Kind::Helper).unwrap();
        reg.declare(b, 2, 5, RECORD, Kind::Helper).unwrap();
        assert_eq!((left.slot, right.slot), (4, 12));
        assert!(reg.declare(a, 1, 5, OPEN, Kind::Helper).is_err());
        assert!(
            reg.declare(b, 2, 6, ("Lapp/Fake;", "open", "()V"), Kind::Helper)
                .is_err()
        );
        assert!(
            reg.declare(b, 1, 7, ("Lapp/Ledger;", "open", "()V"), Kind::Helper)
                .is_err()
        );
        assert!(
            reg.declare(b, 1, 4, ("Lapp/Other;", "open", "()V"), Kind::Helper)
                .is_err()
        );
        assert_eq!(reg.get(OPEN).unwrap().site, right);
        let mut imports = reg.imports(a, 0, 5, 8).unwrap();
        assert!(imports.resolve(2, 0, OPEN).is_err());
        assert_eq!(imports.resolve(3, 1, OPEN).unwrap().unwrap().site, right);
        assert!(imports.resolve(3, 2, OPEN).is_err());
        assert!(imports.resolve(4, 2, RECORD).is_err());
        assert!(imports.resolve(3, 1, RECORD).is_err());
        assert!(imports.resolve(3, 2, RECORD).is_ok());
        assert!(
            reg.imports(b, 8, 5, 8)
                .unwrap()
                .resolve(2, 4, OPEN)
                .is_err()
        );
    }
    #[test]
    fn exact_owner_name_descriptor_and_bounds_are_required() {
        let mut reg = Registry::default();
        let a = reg.module(2, 3).unwrap();
        let b = reg.module(1, 1).unwrap();
        reg.declare(b, 0, 0, OPEN, Kind::Helper).unwrap();
        assert!(reg.imports(a, 0, 3, 2).is_err());
        let mut refs = reg.imports(a, 0, 2, 3).unwrap();
        assert!(refs.resolve(2, 1, OPEN).is_err());
        assert!(refs.resolve(1, 3, OPEN).is_err());
        for key in [
            ("Lapp/Other;", OPEN.1, OPEN.2),
            RECORD,
            (OPEN.0, OPEN.1, "(Ljava/lang/Object;)V"),
        ] {
            assert_eq!(refs.resolve(1, 2, key).unwrap(), None);
        }
        assert_eq!(refs.resolve(1, 2, OPEN).unwrap().unwrap().site.slot, 3);
        assert!(reg.module(65537, 1).is_err());
        for _ in 2..32 {
            reg.module(0, 0).unwrap();
        }
        assert!(reg.module(0, 1).is_err());
    }

    #[test]
    fn verified_application_calls_bind_to_second_module_native_slots() {
        const SOURCE: &[u8] = include_bytes!("../../../tests/launchcount/LaunchCount.apk");
        let apk = crate::Package::inspect(SOURCE.to_vec()).unwrap();
        assert!(matches!(apk.signature(), crate::Signature::V2(_)));
        apk.installable().unwrap();
        let program = apk.program.as_ref().unwrap();
        let app = program.application.as_ref().unwrap();
        // CountApplication: 29 method_id rows. Ledger.open and record
        // refer to type 14 in the first file, type 4 in the second.
        assert_eq!(program.methods.len(), 29 + 11);
        for (caller, reference, definition) in [(app.attach, 22, 8), (app.create, 23, 9)] {
            let body = program.methods[caller.unwrap()].as_ref().unwrap();
            let slot = 29 + definition;
            assert!(program.methods[reference].is_none());
            assert!(program.methods[slot].is_some());
            let targets: Vec<usize> = body
                .ops
                .iter()
                .filter_map(|op| match op {
                    Op::Invoke {
                        target: Call::Local(i),
                        ..
                    } => Some(*i),
                    _ => None,
                })
                .collect();
            assert_eq!(targets, [slot]);
        }
        let activity = apk.launch().unwrap();
        assert_eq!(activity.views()[1].text, "1");
    }
}
