//! Link only the allowed Activity declarations and static helper methods.
//! Descriptors are borrowed from already validated DEX tables. No class
//! loading, JNI, reflection, or resolution by name outside this package.
use super::*;
use alloc::collections::BTreeSet;

pub(crate) const SECTIONS: [(usize, usize, usize); 6] = [
    (56, 4, 2048),
    (64, 4, 512),
    (72, 12, 512),
    (80, 8, MAX_FIELDS),
    (88, 8, 512),
    (96, 32, classes::MAX_CLASSES),
];

#[derive(Default)]
pub(super) struct Budget {
    totals: [usize; SECTIONS.len()],
    pub text: usize,
    pub words: usize,
}

impl Budget {
    pub fn charge(&mut self, i: usize, n: usize) -> Result<()> {
        let total = self.totals[i].checked_add(n).ok_or(Error::Limit)?;
        if total > SECTIONS[i].2 {
            return Err(Error::Limit);
        }
        self.totals[i] = total;
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Links<'a> {
    pub screens: BTreeMap<&'a str, usize>,
    pub registry: registry::Registry<'a>,
    // Shared ordering for a helper's const-class and loader lookup. Only
    // descriptors from class_def declarations enter this table.
    pub definitions: BTreeMap<&'a str, &'a str>,
    names: core::cell::OnceCell<Vec<String>>,
    pub instances: BTreeMap<&'a str, u8>,
    pub members: BTreeMap<(&'a str, &'a str, &'a str), Target>,
    pub bootstrap: BTreeMap<usize, (&'a str, application::Scope)>,
    base_ids: BTreeSet<usize>,
    pub inherited: fields::Catalog<'a>,
    pub settings: Option<usize>,
    resources: BTreeMap<(&'a str, &'a str), (usize, i32)>,
    fields: usize,
    methods: usize,
    types: usize,
}

impl<'a> Links<'a> {
    // Most APKs ask for neither loadClass nor a helper literal. Reuse
    // the hierarchy's declarations and do no sorting for those packages.
    fn names(&self) -> &[String] {
        self.names.get_or_init(|| {
            let mut names: Vec<_> = self
                .definitions
                .keys()
                .filter(|s| inheritance::valid_base(s))
                .map(|s| s[1..s.len() - 1].replace('/', "."))
                .collect();
            names.sort_unstable();
            names
        })
    }

    pub fn finish_names(&mut self, requested: bool) -> Option<Vec<String>> {
        if requested {
            self.names();
        }
        self.definitions.clear();
        self.names.take()
    }

    pub fn literal(
        &self,
        module: registry::Module,
        types: &[&str],
        caller: &str,
        ty: usize,
    ) -> Result<ClassId> {
        let owner = *types.get(ty).ok_or(Bad)?;
        self.registry.owner(module, ty, owner)?;
        // Keep the existing Activity and Application paths separate. Only
        // an APK-local helper in the same package is eligible here.
        if inheritance::namespace(owner) != inheritance::namespace(caller)
            || self.base((owner, "<init>", "()V")).is_some()
            || types
                .iter()
                .enumerate()
                .any(|(other, &s)| other != ty && s == owner)
        {
            return Err(Error::Framework);
        }
        let path = owner
            .strip_prefix('L')
            .and_then(|s| s.strip_suffix(';'))
            .ok_or(Bad)?;
        let binary = path.bytes().map(|c| if c == b'/' { b'.' } else { c });
        let slot = self
            .names()
            .binary_search_by(|name| name.bytes().cmp(binary.clone()))
            .map_err(|_| Error::Framework)?;
        Ok(ClassId::Defined(u8::try_from(slot).map_err(|_| Bad)?))
    }

    pub fn resolve_fields<'b>(
        &'b self,
        unit: &'b Tables<'_>,
        fields: Vec<Option<Field>>,
        base: usize,
    ) -> Result<(Vec<Field>, fields::Bindings<'b>)> {
        let local = base..base + fields.len();
        let mut bindings = fields::Bindings::default();
        let mut kinds = Vec::with_capacity(fields.len());
        for (i, field) in fields.into_iter().enumerate() {
            let kind =
                if let Some(known) = self.inherited.bind(unit, i, field, base, &mut bindings)? {
                    known
                } else {
                    let key = unit.resource_key(i)?;
                    let &(id, value) = self.resources.get(&key).ok_or(Error::Framework)?;
                    if local.contains(&id) {
                        return Err(Bad);
                    }
                    Field::Static(value)
                };
            kinds.push(kind);
        }
        Ok((kinds, bindings))
    }

    pub fn base(&self, key: registry::Key<'_>) -> Option<usize> {
        let definition = self.registry.get(key)?;
        (definition.kind == registry::Kind::Base).then_some(definition.site.slot)
    }

    pub fn has_bases(&self) -> bool {
        !self.base_ids.is_empty()
    }

    /// Resolve onCreate from a *verified base*, including classes without
    /// an override. Constructors never use this search. A screen, helper,
    /// absent class or method_id alone cannot introduce a superclass.
    pub fn inherited_create<'b>(&'b self, mut owner: &'b str) -> Option<Call> {
        for _ in 0..inheritance::MAX_BASES {
            self.base((owner, "<init>", "()V"))?;
            if let Some(id) = self.base((owner, "onCreate", BUNDLE)) {
                return Some(Call::Local(id));
            }
            owner = self.inherited.parent(owner)?;
            if owner == ACTIVITY {
                return Some(Call::BaseCreate);
            }
        }
        None
    }

    pub fn is_base_method(&self, id: usize) -> bool {
        self.base_ids.contains(&id)
    }

    pub fn declare(
        &mut self,
        unit: &'a Tables<'_>,
        symbols: &classes::Symbols,
    ) -> Result<registry::Module> {
        let module = self.registry.module(unit.types.len(), unit.methods.len())?;
        // Hierarchy already rejected duplicate class definitions, including
        // non-screen classes, before checking the per-file declarations.
        for &id in symbols.screens.keys() {
            if self.screens.len() >= 8 {
                return Err(Error::Limit);
            }
            self.screens.insert(unit.class(id)?, self.types + id);
        }
        for (&id, &class) in &symbols.instances {
            if self.instances.insert(unit.class(id)?, class).is_some() {
                return Err(Bad);
            }
        }
        // Direct calls into another Activity are disallowed even if the
        // referenced method is static. Only a checked Intent may open it.
        for (&index, body) in &symbols.bodies {
            let m = &unit.methods[index];
            // No factory or provider method is a general helper
            // or an external DEX call target.
            if symbols.factory.as_ref().is_some_and(|f| m.class == f.owner)
                || symbols
                    .provider
                    .as_ref()
                    .is_some_and(|p| m.class == p.owner)
            {
                continue;
            }
            let method = unit.strings[m.name].as_str();
            let proto = unit.protos[m.signature].descriptor.as_str();
            let key = (unit.class(m.class)?, method, proto);
            let id = self.methods + index;
            if let Some(&class) = symbols.instances.get(&m.class) {
                let target =
                    instances::target(class, id, method, &unit.protos[m.signature], body.access)?;
                if self.members.insert(key, target).is_some() {
                    return Err(Bad);
                }
            } else if symbols.lineage.is_base(m.class) {
                // Only these two non-static methods may be bound by an
                // immediate child. Lineage checks each use after decoding.
                if !matches!((method, proto), ("<init>", "()V") | ("onCreate", BUNDLE))
                    || self
                        .registry
                        .declare(module, m.class, index, key, registry::Kind::Base)?
                        .slot
                        != id
                {
                    return Err(Error::Framework);
                }
                self.base_ids.insert(id);
            } else if body.access & (8 | 2) == 8
                && !symbols.screens.contains_key(&m.class)
                && !matches!(method, "<init>" | "<clinit>")
            {
                if self
                    .registry
                    .declare(module, m.class, index, key, registry::Kind::Helper)?
                    .slot
                    != id
                {
                    return Err(Bad);
                }
                if let Some(scope) = body.bootstrap {
                    self.bootstrap.insert(id, (key.0, scope));
                }
            }
        }
        if let Some(id) = symbols.settings
            && self.settings.replace(self.methods + id).is_some()
        {
            return Err(Error::Framework);
        }
        self.inherited.declare(unit, symbols, self.fields)?;
        for &i in &symbols.resource_ids {
            let Some(Field::Static(value)) = symbols.fields[i] else {
                return Err(Bad);
            };
            if self
                .resources
                .insert(unit.resource_key(i)?, (self.fields + i, value))
                .is_some()
            {
                return Err(Bad);
            }
        }
        self.fields += symbols.fields.len();
        self.types += unit.types.len();
        self.methods += unit.methods.len();
        Ok(module)
    }
}

impl Tables<'_> {
    // The caller supplies an index from this unit's already checked field_ids.
    fn resource_key(&self, i: usize) -> Result<(&str, &str)> {
        let at = self.d.word(84)? + i * 8;
        let name = self.strings.get(self.d.word(at + 4)?).ok_or(Bad)?;
        if self.class(self.d.u16(at + 2)?)? != "I"
            || name.is_empty()
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err(Error::Framework);
        }
        Ok((self.class(self.d.u16(at)?)?, name))
    }
}

/// Index bases for a single checked DEX. Each operand is checked against
/// its own file first, so it cannot alias a slot in a neighboring file.
pub(super) struct Bases {
    pub fields: u16,
    pub strings: u16,
    pub arrays: u8,
}

impl Bases {
    pub fn relocate(&self, ops: &mut [Op], inherited: &fields::Bindings<'_>) {
        for op in ops {
            match op {
                Op::Label(_, text) => *text += self.strings,
                Op::Field { field, .. }
                | Op::ApplicationNumber { field, .. }
                | Op::StaticHandler { field, .. }
                | Op::SettingsField { field, .. }
                | Op::SettingsContext { field, .. } => *field = inherited.slot(*field, self.fields),
                Op::Constant { field, .. }
                | Op::ReadListener { field, .. }
                | Op::StaticContext { field, .. }
                | Op::ProviderField { field, .. } => *field += self.fields,
                Op::StaticArray(_, slot) => *slot += self.arrays,
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helper_literals_require_a_unique_declared_owner_on_both_sides() {
        let mut links = Links::default();
        let a = links.registry.module(3, 3).unwrap();
        let b = links.registry.module(4, 3).unwrap();
        let mut idle = Links::default();
        idle.definitions.insert("Lorg/A;", "Ljava/lang/Object;");
        assert_eq!(idle.finish_names(false), None);
        let helper = "Lorg/Type;";
        let mut declarations = [
            helper,
            "Lorg/Type$More;",
            "Lorg/Caller;",
            "Ljava/lang/Math;",
        ];
        for name in declarations {
            links.definitions.insert(name, "Ljava/lang/Object;");
        }
        let key = (helper, "empty", "([I)Z");
        links
            .registry
            .declare(b, 2, 1, key, registry::Kind::Helper)
            .unwrap();
        let ty = ["Lorg/Caller;", helper, "I"];
        assert_eq!(links.literal(a, &ty, ty[0], 1), Ok(ClassId::Defined(1)));
        assert_eq!(links.registry.owner(a, 1, helper), Ok((2, 2)));
        assert_eq!(links.registry.owner(b, 2, helper), Ok((2, 2)));
        assert!(links.registry.owner(b, 1, helper).is_err());
        assert!(links.registry.owner(a, 3, helper).is_err());
        assert!(links.literal(a, &ty, "Lother/Caller;", 1).is_err());
        assert!(links.literal(a, &ty, ty[0], 0).is_err());
        declarations[1] = helper;
        assert!(links.literal(a, &declarations, ty[0], 1).is_err());
        let mut imports = links.registry.imports(a, 0, 3, 3).unwrap();
        let target = imports.resolve(1, 2, key).unwrap().unwrap();
        assert_eq!(
            (target.site.file, target.site.class, target.site.slot),
            (2, 2, 4)
        );
        assert_eq!(
            links.finish_names(false).unwrap(),
            ["org.Caller", "org.Type", "org.Type$More"]
        );
    }

    #[test]
    fn section_limits_do_not_grow_with_the_number_of_files() {
        let mut budget = Budget::default();
        for (i, (_, _, max)) in SECTIONS.into_iter().enumerate() {
            for _ in 0..4 {
                budget.charge(i, max / 4).unwrap();
            }
            assert_eq!(budget.charge(i, 1), Err(Error::Limit));
        }
    }
}
