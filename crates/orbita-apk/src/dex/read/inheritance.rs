//! Bind the constructor and onCreate of an APK-local Activity chain.
//! Parents are ordinary native call targets, never independent screens. No
//! method is looked up at runtime, even when a parent lives in another DEX.
use super::*;
use alloc::collections::BTreeSet;

pub(super) const MAX_BASES: usize = 4;

#[derive(Clone, Copy, Default)]
pub(super) struct BaseAccess {
    // Any immediate subclass in a different Java package requires public
    // visibility, even if the same base has other, local children.
    pub needs_public: bool,
    outside_launcher: bool,
}

pub(super) fn namespace(owner: &str) -> &str {
    owner.rsplit_once('/').map_or("", |(name, _)| name)
}

pub(super) fn app_namespace(path: &str, separator: char) -> bool {
    !matches!(
        path.split(separator).next(),
        Some("android" | "java" | "javax" | "dalvik")
    )
}

pub(super) fn valid_base(name: &str) -> bool {
    let Some(path) = name.strip_prefix('L').and_then(|s| s.strip_suffix(';')) else {
        return false;
    };
    app_namespace(path, '/')
        && path.split('/').all(|part| {
            !part.is_empty()
                && part
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
        })
}

// Use the same opcode and incoming-register checks for a checked DEX
// directory and for the executable linker. This never resolves a target.
pub(super) fn super_arguments(op: u8, registers: usize, params: usize, args: &[u8]) -> bool {
    let Some(receiver) = registers.checked_sub(params) else {
        return false;
    };
    args.len() == params
        && match args {
            [this] => matches!(op, 0x70 | 0x76) && usize::from(*this) == receiver,
            [this, bundle] => {
                matches!(op, 0x6f | 0x75)
                    && usize::from(*this) == receiver
                    && usize::from(*bundle) == receiver + 1
            }
            _ => false,
        }
}

/// Names are the only shared identity between DEX files. No local type_id
/// is compared with a number in another file.
pub(super) struct Hierarchy<'a> {
    pub launcher: String,
    // Reuse the global uniqueness check when linking APK-local class names.
    pub definitions: BTreeMap<&'a str, &'a str>,
    pub declared: BTreeSet<String>,
    pub bases: BTreeMap<&'a str, BaseAccess>,
    pub instances: BTreeMap<&'a str, u8>,
    pub factory: Option<&'a str>,
    pub provider: Option<&'a str>,
    pub application: application::Chain<'a>,
}

impl<'a> Hierarchy<'a> {
    #[cfg(test)]
    pub fn read(units: &'a [Tables<'_>], launcher: &str, activities: &[String]) -> Result<Self> {
        Self::package(units, launcher, activities, Startup::default())
    }

    pub fn package(
        units: &'a [Tables<'_>],
        launcher: &str,
        activities: &[String],
        startup: Startup<'_>,
    ) -> Result<Self> {
        let descriptor = |name: &str| format!("L{};", name.replace('.', "/"));
        let mut tree = Self {
            launcher: descriptor(launcher),
            definitions: BTreeMap::new(),
            declared: activities.iter().map(|s| descriptor(s)).collect(),
            bases: BTreeMap::new(),
            instances: BTreeMap::new(),
            factory: None,
            provider: None,
            application: application::Chain::default(),
        };
        let mut edges = BTreeMap::new();
        for unit in units {
            let mut local = BTreeSet::new();
            for at in unit.d.section(96, 32, classes::MAX_CLASSES)? {
                let name = unit.class(unit.d.word(at)?)?;
                let parent = unit.class(unit.d.word(at + 8)?)?;
                if !local.insert(name) {
                    return Err(Bad);
                }
                if edges.insert(name, parent).is_some() {
                    return Err(Error::Multidex);
                }
                // Reserve identifiers by class descriptor, never by a file's
                // type_idx. All declarations still pass classes::read below.
                if name != tree.launcher
                    && !tree.declared.contains(name)
                    && namespace(name) == namespace(&tree.launcher)
                    && instances::candidate(&unit.d, at, name, parent)?
                {
                    tree.instances
                        .insert(name, u8::try_from(tree.instances.len()).map_err(|_| Bad)?);
                }
            }
        }
        for (&name, &parent) in &edges {
            if (name == tree.launcher || tree.declared.contains(name))
                && !matches!(parent, ACTIVITY | LIST_ACTIVITY)
            {
                tree.connect(name, &edges)?;
            }
        }
        if let Some(name) = startup.application {
            tree.application = application::Chain::read(&edges, &tree, &descriptor(name))?;
        }
        for (name, required) in [(startup.factory, FACTORY), (startup.provider, PROVIDER)] {
            let Some(name) = name else { continue };
            let (&owner, &parent) = edges
                .get_key_value(descriptor(name).as_str())
                .ok_or(Error::Framework)?;
            if !valid_base(owner)
                || parent != required
                || edges.contains_key(required)
                || owner == tree.launcher
                || tree.declared.contains(owner)
                || tree.application.contains(owner)
                || tree.bases.contains_key(owner)
                || tree.instances.contains_key(owner)
            {
                return Err(Error::Framework);
            }
            if required == FACTORY {
                tree.factory = Some(owner);
            } else {
                tree.provider = Some(owner);
            }
        }
        tree.definitions = edges;
        Ok(tree)
    }

    fn connect(&mut self, leaf: &'a str, edges: &BTreeMap<&'a str, &'a str>) -> Result<()> {
        let mut owner = leaf;
        let mut seen = BTreeSet::new();
        for depth in 0..=MAX_BASES {
            let parent = *edges.get(owner).ok_or(Error::Framework)?;
            if parent == ACTIVITY {
                return Ok(());
            }
            if depth == MAX_BASES
                || parent == self.launcher
                || self.declared.contains(parent)
                || !valid_base(parent)
                || !seen.insert(parent)
            {
                return Err(Error::Framework);
            }
            let access = self.bases.entry(parent).or_default();
            access.needs_public |= namespace(owner) != namespace(parent);
            access.outside_launcher = namespace(&self.launcher) != namespace(parent);
            owner = parent;
        }
        Err(Error::Framework)
    }
}

#[derive(Default)]
pub(super) struct Lineage {
    // Local class_def owners, original superclass_idx and class visibility.
    pub(super) next: BTreeMap<usize, (usize, bool)>,
    bases: BTreeMap<usize, BaseAccess>,
}

impl Lineage {
    pub fn record(
        &mut self,
        owner: usize,
        parent: usize,
        public: bool,
        access: Option<BaseAccess>,
    ) {
        self.next.insert(owner, (parent, public));
        if let Some(access) = access {
            self.bases.insert(owner, access);
        }
    }

    pub fn is_base(&self, id: usize) -> bool {
        self.bases.contains_key(&id)
    }

    /// Check the original opcode and the decoded receiver before relocation.
    /// No ordinary helper, callback or different screen can call into a base.
    pub fn validate(
        &self,
        unit: &Tables<'_>,
        links: &link::Links<'_>,
        i: usize,
        code: &[u8],
        registers: usize,
        ops: &[Op],
    ) -> Result<()> {
        if !links.has_bases() && self.next.is_empty() {
            return Ok(());
        }
        let current = &unit.methods[i];
        let name = unit.strings[current.name].as_str();
        let proto = unit.protos[current.signature].descriptor.as_str();
        let role = match (name, proto) {
            ("<init>", "()V") => Some((1, Call::BaseInit)),
            ("onCreate", BUNDLE) => Some((2, Call::BaseCreate)),
            _ if self.is_base(current.class) => return Err(Error::Framework),
            _ => None,
        };
        let parent = self.next.get(&current.class).map(|(id, _)| id);
        let mut rest = ops;
        if let (Some(&owner), Some((params, framework))) = (parent, role) {
            let Some((Op::Invoke { target, argc, args }, tail)) = ops.split_first() else {
                return Err(Error::Framework);
            };
            let op = *code.first().ok_or(Bad)?;
            let slot = u16::from_le_bytes(code.get(2..4).ok_or(Bad)?.try_into().unwrap()) as usize;
            let callee = unit.methods.get(slot).ok_or(Bad)?;
            let descriptor = unit.class(owner)?;
            let expected = if descriptor == ACTIVITY {
                framework
            } else if framework == Call::BaseCreate {
                links.inherited_create(descriptor).ok_or(Error::Framework)?
            } else {
                let key = (descriptor, name, proto);
                Call::Local(links.base(key).ok_or(Error::Framework)?)
            };
            if callee.class != owner
                || current.name != callee.name
                || current.signature != callee.signature
                || *target != expected
                || !super_arguments(
                    op,
                    registers,
                    params,
                    args.get(..usize::from(*argc)).ok_or(Bad)?,
                )
            {
                return Err(Error::Framework);
            }
            // The first instruction cannot be reached again through an
            // otherwise valid backwards branch in either method.
            if tail.iter().any(|op| op.branch_target() == Some(0)) {
                return Err(Error::Framework);
            }
            rest = tail;
        }
        // Outside the launcher package only the first, already checked
        // super call can enter APK code. Other helpers may be package-private.
        let outside = self
            .bases
            .get(&current.class)
            .is_some_and(|a| a.outside_launcher);
        for item in rest {
            if let Op::Invoke { target, .. } = item {
                match *target {
                    Call::Local(id) if outside || links.is_base_method(id) => {
                        return Err(Error::Framework);
                    }
                    Call::BaseInit | Call::BaseCreate if parent.is_some() => {
                        return Err(Error::Framework);
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    const LAUNCHER: &str = "dev.orbita.inherited.StepActivity";
    const PARENT: &str = "dev.orbita.inherited.BaseActivity";

    fn dex() -> Vec<u8> {
        crate::Archive::open(include_bytes!("../../../tests/inherited/Steps.apk"))
            .unwrap()
            .extract("classes.dex", 65_536)
            .unwrap()
            .unwrap()
    }

    fn tables(bytes: &[u8]) -> (Tables<'_>, classes::Symbols) {
        let unit = Tables::read(bytes, &mut link::Budget::default()).unwrap();
        let tree = Hierarchy::read(core::slice::from_ref(&unit), LAUNCHER, &[]).unwrap();
        let symbols = classes::read(&unit, &tree, "dev.orbita.inherited").unwrap();
        (unit, symbols)
    }

    // Exercise the standalone DEX reader. Never install a modified APK.
    fn refresh_header(bytes: &mut [u8]) {
        let hash = Sha1::digest(&bytes[32..]);
        bytes[12..32].copy_from_slice(&hash);
        let adler = adler2::adler32_slice(&bytes[12..]);
        bytes[8..12].copy_from_slice(&adler.to_le_bytes());
    }

    fn parse(mut bytes: Vec<u8>) -> Result<Program> {
        refresh_header(&mut bytes);
        Program::parse(&[bytes], LAUNCHER, &[])
    }

    fn split() -> [Vec<u8>; 2] {
        let archive =
            crate::Archive::open(include_bytes!("../../../tests/inherited/StepsMulti.apk"))
                .unwrap();
        ["classes.dex", "classes2.dex"].map(|n| archive.extract(n, 65_536).unwrap().unwrap())
    }

    #[test]
    fn multidex_requires_one_non_screen_parent_with_an_accessible_constructor() {
        let [child, parent] = split();
        let parse = |files: &[Vec<u8>]| Program::parse(files, LAUNCHER, &[]).err();
        assert_eq!(parse(core::slice::from_ref(&child)), Some(Error::Framework));
        assert_eq!(
            parse(&[child.clone(), parent.clone(), parent.clone()]),
            Some(Error::Multidex)
        );
        assert!(matches!(
            Program::parse(
                &[child.clone(), parent.clone()],
                LAUNCHER,
                &[PARENT.to_string()]
            ),
            Err(Error::Framework)
        ));
        let d = File(&parent);
        let mut pos = d.word(d.word(100).unwrap() + 24).unwrap();
        for expected in [0, 0, 1, 1] {
            assert_eq!(d.leb(&mut pos).unwrap(), expected);
        }
        d.leb(&mut pos).unwrap(); // constructor method_idx_diff
        for flag in [2, 8, 16] {
            let mut changed = parent.clone();
            changed[pos] |= flag; // private, static, final
            refresh_header(&mut changed);
            assert_eq!(parse(&[child.clone(), changed]), Some(Error::Framework));
        }
    }

    #[test]
    fn multidex_cycle_between_two_base_definitions_is_rejected() {
        let [child, parent] = split();
        let mut budget = link::Budget::default();
        let mut units =
            [&child, &parent, &parent].map(|data| Tables::read(data, &mut budget).unwrap());
        let base = "Ldev/orbita/inherited/BaseActivity;";
        let other = "Ldev/orbita/inherited/OtherActivity;";
        // Model the second and third declarations using their own local IDs.
        // Both dictionary assignments are valid in isolation.
        let rename = |unit: &mut Tables<'_>, old: &str, new: &str| {
            *unit.strings.iter_mut().find(|s| *s == old).unwrap() = new.into();
        };
        rename(&mut units[1], ACTIVITY, other);
        rename(&mut units[2], base, other);
        assert!(Hierarchy::read(&units, LAUNCHER, &[]).is_ok());
        rename(&mut units[2], ACTIVITY, base);
        assert!(matches!(
            Hierarchy::read(&units, LAUNCHER, &[]),
            Err(Error::Framework)
        ));
    }

    #[test]
    fn multidex_super_calls_check_local_operands_and_reject_reentry_in_either_order() {
        let files = split();
        let mut budget = link::Budget::default();
        let units = files
            .each_ref()
            .map(|data| Tables::read(data, &mut budget).unwrap());
        let tree = Hierarchy::read(&units, LAUNCHER, &[]).unwrap();
        let child = &units[0];
        let symbols = classes::read(child, &tree, "dev.orbita.inherited").unwrap();
        let entry = |name: &str| {
            let (&id, body) = symbols
                .bodies
                .iter()
                .find(|(id, _)| child.strings[child.methods[**id].name] == name)
                .unwrap();
            assert_eq!(child.methods[id].class, symbols.owner);
            body.code + 16
        };
        let create = entry("onCreate");
        let check = |mut changed: Vec<u8>, error| {
            refresh_header(&mut changed);
            let mut pair = [changed, files[1].clone()];
            for _ in 0..2 {
                assert_eq!(Program::parse(&pair, LAUNCHER, &[]).err(), Some(error));
                pair.reverse();
            }
        };
        let mut bad = files[0].clone();
        bad[create] = 0x6e; // invoke-virtual instead of invoke-super
        check(bad, Error::Framework);
        let mut bad = files[0].clone();
        bad[create + 4] = bad[create + 4].rotate_left(4);
        check(bad, Error::Framework);
        let mut bad = files[0].clone();
        // A valid number in a combined array is out of bounds in this DEX.
        bad[create + 2..create + 4].copy_from_slice(&(child.methods.len() as u16).to_le_bytes());
        check(bad, Bad);
        // Replace the last two-argument invoke in each body with another
        // invoke-super to the same base, retaining valid register operands.
        for start in [create, entry("onClick")] {
            let words = child.d.word(start - 4).unwrap();
            let last = start + (words - 4) * 2;
            let mut bad = files[0].clone();
            assert_eq!(&bad[last..last + 2], &[0x6e, 0x20]);
            bad.copy_within(create..create + 4, last);
            check(bad, Error::Framework);
        }
    }

    fn entry(bytes: &[u8], name: &str) -> usize {
        let (unit, syms) = tables(bytes);
        let id = unit
            .methods
            .iter()
            .position(|m| m.class == syms.owner && unit.strings[m.name] == name)
            .unwrap();
        syms.bodies[&id].code + 16
    }

    #[test]
    fn bases_are_never_screens_and_cannot_be_final_or_interfaces() {
        let bytes = dex();
        assert!(parse(bytes.clone()).is_ok());
        assert!(matches!(
            Program::parse(
                core::slice::from_ref(&bytes),
                LAUNCHER,
                &[PARENT.to_string()]
            ),
            Err(Error::Framework)
        ));
        let (unit, syms) = tables(&bytes);
        let pos = unit
            .d
            .section(96, 32, 2)
            .unwrap()
            .find(|&at| syms.lineage.is_base(unit.d.word(at).unwrap()))
            .unwrap();
        for flag in [0x10u32, 0x200, 0x600, 0x410, 2, 4] {
            let mut changed = bytes.clone();
            changed[pos + 4..pos + 8].copy_from_slice(&flag.to_le_bytes());
            assert!(parse(changed).is_err());
        }
        let mut cycle = bytes.clone();
        cycle[pos + 8..pos + 12].copy_from_slice(&(syms.owner as u32).to_le_bytes());
        assert!(matches!(parse(cycle), Err(Error::Framework)));
    }

    #[test]
    fn only_a_direct_constructor_and_a_super_lifecycle_call_on_this_are_accepted() {
        let bytes = dex();
        let init = entry(&bytes, "<init>");
        let create = entry(&bytes, "onCreate");
        assert_eq!((bytes[init], bytes[create]), (0x70, 0x6f));
        for (at, opcode) in [(init, 0x6f), (create, 0x70), (create, 0x6e)] {
            let mut changed = bytes.clone();
            changed[at] = opcode;
            assert!(parse(changed).is_err());
        }
        // Both receiver registers are in range. Swapping them still breaks super.
        let mut changed = bytes.clone();
        changed[create + 4] = changed[create + 4].rotate_left(4);
        assert!(matches!(parse(changed), Err(Error::Framework)));
        let mut changed = bytes.clone();
        changed[create + 4] &= 0xf;
        assert!(matches!(parse(changed), Err(Error::Framework)));
        let mut changed = bytes.clone();
        changed[create + 2..create + 4].copy_from_slice(&bytes[init + 2..init + 4]);
        assert!(parse(changed).is_err());
    }

    #[test]
    fn constructor_only_base_inherits_the_framework_callback_without_borrowing_a_body() {
        // A class may declare the constructor alone. Leave the onCreate
        // method_id referenced by the child, but remove the declaration
        // from the standalone DEX's class_data (no signed APK is changed).
        for mut files in [alloc::vec![dex()], Vec::from(split())] {
            let mut budget = link::Budget::default();
            let units: Vec<_> = files
                .iter()
                .map(|bytes| Tables::read(bytes, &mut budget).unwrap())
                .collect();
            let tree = Hierarchy::read(&units, LAUNCHER, &[]).unwrap();
            let symbols = classes::read(&units[0], &tree, "dev.orbita.inherited").unwrap();
            let pos = symbols
                .bodies
                .iter()
                .find_map(|(&id, body)| {
                    let method = &units[0].methods[id];
                    (method.class == symbols.owner && units[0].strings[method.name] == "onCreate")
                        .then_some(body.code + 16)
                })
                .unwrap();
            drop(units);
            let bytes = files.last_mut().unwrap();
            let unit = Tables::read(bytes, &mut link::Budget::default()).unwrap();
            let at = unit
                .d
                .section(96, 32, 2)
                .unwrap()
                .find(|&at| {
                    unit.class(unit.d.word(at).unwrap()).unwrap()
                        == "Ldev/orbita/inherited/BaseActivity;"
                })
                .unwrap();
            let data = unit.d.word(at + 24).unwrap();
            assert_eq!(&bytes[data..data + 4], &[0, 0, 1, 1]);
            bytes[data + 3] = 0;
            refresh_header(bytes);
            for _ in 0..files.len() {
                let mut app = crate::Activity::new(
                    Program::parse(&files, LAUNCHER, &[]).unwrap(),
                    crate::Preferences::default(),
                )
                .unwrap();
                assert_ne!(app.title(), "Reading log");
                assert_eq!(app.views()[1].text, "0");
                app.click(2).unwrap();
                assert_eq!(app.views()[1].text, "1");
                files.reverse();
            }
            // Even when the resulting target is the framework method,
            // the invoke must still be an exact super call on this.
            let child = &mut files[0];
            assert_eq!(child[pos], 0x6f);
            child[pos] = 0x6e;
            refresh_header(child);
            assert_eq!(
                Program::parse(&files, LAUNCHER, &[]).err(),
                Some(Error::Framework)
            );
        }
    }

    #[test]
    fn contiguous_register_ranges_bind_to_the_same_parent() {
        let bytes = dex();
        let init = entry(&bytes, "<init>");
        let create = entry(&bytes, "onCreate");
        let mut ranged = bytes;
        for (at, opcode, count) in [(init, 0x76, 1), (create, 0x75, 2)] {
            ranged[at] = opcode;
            ranged[at + 1] = count;
            ranged[at + 4] &= 0xf;
            ranged[at + 5] = 0;
        }
        assert!(parse(ranged.clone()).is_ok());
        ranged[create + 4] = 0;
        assert!(parse(ranged).is_err());
    }

    #[test]
    fn only_the_first_invoke_can_bind_to_the_exact_immediate_base() {
        let bytes = dex();
        let (unit, syms) = tables(&bytes);
        let pos = entry(&bytes, "onCreate");
        let i = unit
            .methods
            .iter()
            .position(|m| m.class == syms.owner && unit.strings[m.name] == "onCreate")
            .unwrap();
        let other = unit
            .methods
            .iter()
            .position(|m| m.class == syms.owner && unit.strings[m.name] == "onClick")
            .unwrap();
        let slot = unit.d.u16(pos + 2).unwrap();
        let mut links = link::Links::default();
        links.declare(&unit, &syms).unwrap();
        let call = Op::Invoke {
            target: Call::Local(slot),
            argc: 2,
            args: [2, 3, 0, 0, 0],
        };
        let check = |method, code: &[u8], ops: &[Op]| {
            syms.lineage.validate(&unit, &links, method, code, 4, ops)
        };
        let code = &bytes[pos..pos + 6];
        assert!(check(i, code, &[call]).is_ok());
        assert!(check(i, code, &[Op::Nop, call]).is_err());
        assert!(check(i, code, &[call, call]).is_err());
        assert!(check(i, code, &[call, Op::Goto(0)]).is_err());
        let again = Op::If {
            condition: 0,
            left: 0,
            right: None,
            target: 0,
        };
        assert!(check(i, code, &[call, again]).is_err());
        let case = Op::Case {
            register: 1,
            key: -1,
            target: 0,
        };
        assert!(check(i, code, &[call, case]).is_err());
        assert!(check(other, code, &[call]).is_err());
        assert!(check(i, &code[..2], &[call]).is_err());
        let bad = Op::Invoke {
            target: Call::Local(i),
            argc: 2,
            args: [2, 3, 0, 0, 0],
        };
        assert!(check(i, code, &[bad]).is_err());
    }

    // Move only the standalone DEX fixture's base descriptor. Equal-length
    // names preserve all section offsets. Neither signed APK is modified.
    fn moved_base(bytes: &mut [u8], new: &[u8], flags: u32, constructor: u8) {
        const OLD: &[u8] = b"Ldev/orbita/inherited/BaseActivity;";
        let unit = Tables::read(bytes, &mut link::Budget::default()).unwrap();
        let def = unit
            .d
            .section(96, 32, 2)
            .unwrap()
            .find(|&at| unit.class(unit.d.word(at).unwrap()).unwrap().as_bytes() == OLD);
        if let Some(at) = def {
            let mut cursor = unit.d.word(at + 24).unwrap();
            for count in [0, 0, 1, 1] {
                assert_eq!(unit.d.leb(&mut cursor).unwrap(), count);
            }
            unit.d.leb(&mut cursor).unwrap();
            bytes[cursor] |= constructor;
            bytes[at + 4..at + 8].copy_from_slice(&flags.to_le_bytes());
        }
        let at = bytes.windows(OLD.len()).position(|s| s == OLD).unwrap();
        bytes[at..at + OLD.len()].copy_from_slice(new);
        refresh_header(bytes);
    }

    #[test]
    fn public_bases_in_other_packages_run_both_bodies_on_the_same_activity() {
        for name in [
            b"Lapp_orbita_inherited_BaseActivity;",
            b"Landroidx/activity/TheBaseActivity;",
        ] {
            for (flags, constructor) in [(0x401, 1), (1, 4)] {
                let mut single = dex();
                moved_base(&mut single, name, flags, constructor);
                let mut pair = split();
                for bytes in &mut pair {
                    moved_base(bytes, name, flags, constructor);
                }
                let check = |files: &[Vec<u8>]| {
                    let program = Program::parse(files, LAUNCHER, &[]).unwrap();
                    let mut app =
                        crate::Activity::new(program, crate::Preferences::default()).unwrap();
                    assert_eq!(app.title(), "Reading log");
                    app.click(2).unwrap();
                    assert_eq!(app.views()[1].text, "1");
                    assert_eq!(app.depth(), 1);
                };
                check(&[single]);
                check(&pair);
                pair.reverse();
                check(&pair);
            }
        }
    }

    #[test]
    fn a_cross_package_base_and_its_constructor_must_both_be_accessible() {
        let name = b"Lapp_orbita_inherited_BaseActivity;";
        for (flags, constructor) in [(0, 1), (0x400, 4), (1, 0), (0x401, 2), (1, 8), (1, 16)] {
            let mut pair = split();
            for bytes in &mut pair {
                moved_base(bytes, name, flags, constructor);
            }
            for _ in 0..2 {
                assert_eq!(
                    Program::parse(&pair, LAUNCHER, &[]).err(),
                    Some(Error::Framework)
                );
                pair.reverse();
            }
        }
    }

    #[test]
    fn a_base_outside_the_launcher_package_cannot_call_local_helpers() {
        let mut bytes = dex();
        moved_base(&mut bytes, b"Lapp_orbita_inherited_BaseActivity;", 0x401, 1);
        let (unit, syms) = tables(&bytes);
        let mut links = link::Links::default();
        links.declare(&unit, &syms).unwrap();
        let (&id, body) = syms
            .bodies
            .iter()
            .find(|(id, _)| {
                let m = &unit.methods[**id];
                syms.lineage.is_base(m.class) && unit.strings[m.name] == "<init>"
            })
            .unwrap();
        let invoke = |target| Op::Invoke {
            target,
            argc: 1,
            args: [0; 5],
        };
        let init = invoke(Call::BaseInit);
        let check = |ops: &[Op]| {
            syms.lineage
                .validate(&unit, &links, id, &bytes[body.code + 16..], 1, ops)
        };
        assert!(check(&[init]).is_ok());
        let helper = unit.methods.len();
        assert_eq!(
            check(&[init, invoke(Call::Local(helper))]),
            Err(Error::Framework)
        );
    }

    #[test]
    fn package_boundaries_are_checked_for_each_immediate_child() {
        let edges = BTreeMap::from([
            ("Lx/Entry;", "Ljo;"),
            ("Ljo;", "Lf52;"),
            ("Lf52;", "Landroidx/activity/ComponentActivity;"),
            ("Landroidx/activity/ComponentActivity;", "Lx/Back;"),
            ("Lx/Sibling;", "Lx/Back;"),
            ("Lx/Back;", ACTIVITY),
        ]);
        let mut tree = Hierarchy::read(&[], "x.Entry", &[]).unwrap();
        tree.connect("Lx/Entry;", &edges).unwrap();
        tree.connect("Lx/Sibling;", &edges).unwrap();
        assert!(tree.bases["Ljo;"].needs_public);
        assert!(!tree.bases["Lf52;"].needs_public);
        assert!(tree.bases["Landroidx/activity/ComponentActivity;"].needs_public);
        assert!(tree.bases["Lx/Back;"].needs_public);
        for malformed in [
            "L;",
            "L/Name;",
            "Lx//Name;",
            "Lx/;",
            "Lbad.name;",
            "Lx;Z;",
            "[Lx;",
            "I",
            "Landroid/app/Other;",
            "Ljava/lang/Object;",
            "Ljavax/io/Other;",
            "Ldalvik/system/Other;",
        ] {
            let edges = BTreeMap::from([("Lx/Entry;", malformed), (malformed, ACTIVITY)]);
            assert_eq!(tree.connect("Lx/Entry;", &edges), Err(Error::Framework));
        }
    }

    #[test]
    fn bounded_ancestry_is_order_independent_and_requires_an_activity_root() {
        let leaf = "Lx/Screen;";
        let connect = |edges: BTreeMap<&'static str, &'static str>| {
            let mut tree = Hierarchy::read(&[], "x.Screen", &[])?;
            tree.connect(leaf, &edges)?;
            Ok::<_, Error>(tree)
        };
        let mut edges = BTreeMap::from([
            (leaf, "Lx/C;"),
            ("Lx/C;", "Lx/A;"),
            ("Lx/A;", "Lx/D;"),
            ("Lx/D;", "Lx/B;"),
            ("Lx/B;", ACTIVITY),
        ]);
        let tree = connect(edges.clone()).unwrap();
        assert_eq!(tree.bases.len(), 4);
        assert!(!tree.bases.contains_key(leaf) && !tree.bases.contains_key(ACTIVITY));
        edges.insert("Lx/E;", ACTIVITY);
        for next in [
            leaf,
            "Lx/A;",
            "Lx/B;",
            "Lx/E;",
            "Ljava/lang/Object;",
            "Lx/Missing;",
        ] {
            edges.insert("Lx/B;", next);
            assert!(connect(edges.clone()).is_err());
        }
        edges.remove("Lx/B;");
        assert!(connect(edges).is_err());
    }
}
