//! A field-free Application is attached before the first Activity. Only the
//! manifest may choose its entry. Verify the entire chain before binding a
//! single super call to an APK method, even across different DEX files.
use super::*;

pub(crate) struct Application {
    pub name: String,
    pub init: usize,
    pub attach: Option<usize>,
    pub create: Option<usize>,
    // Exact event cost. Each verified body is straight-line and runs once.
    pub steps: usize,
    terminal: Methods,
}

impl Application {
    // Only the last body of each phase may invoke its framework method.
    pub(crate) fn terminal(&self, call: Call, id: usize) -> bool {
        self.terminal.role(id) == Some(call)
    }
}

#[derive(Default)]
struct Methods {
    init: Option<usize>,
    attach: Option<usize>,
    create: Option<usize>,
}

struct Level<'a> {
    name: &'a str,
    parent: &'a str,
    public: bool,
    public_attach: bool,
    bridge_create: bool,
    methods: Methods,
}

#[derive(Default)]
pub(super) struct Chain<'a>(Vec<Level<'a>>);

impl<'a> Chain<'a> {
    pub fn read(
        edges: &BTreeMap<&'a str, &'a str>,
        activities: &inheritance::Hierarchy<'_>,
        entry: &str,
    ) -> Result<Self> {
        let mut chain = Self::default();
        let mut owner = entry;
        let mut public = true;
        for _ in 0..=inheritance::MAX_BASES {
            let (&name, &parent) = edges.get_key_value(owner).ok_or(Error::Framework)?;
            if !inheritance::valid_base(name)
                || name == activities.launcher
                || activities.declared.contains(name)
                || activities.bases.contains_key(name)
                || chain.contains(name)
            {
                return Err(Error::Framework);
            }
            chain.0.push(Level {
                name,
                parent,
                public,
                public_attach: false,
                bridge_create: false,
                methods: Methods::default(),
            });
            if parent == APPLICATION {
                if edges.contains_key(APPLICATION) {
                    return Err(Error::Framework);
                }
                return Ok(chain);
            }
            public = inheritance::namespace(parent) != inheritance::namespace(name);
            owner = parent;
        }
        Err(Error::Framework)
    }

    pub fn contains(&self, name: &str) -> bool {
        self.0.iter().any(|l| l.name == name)
    }

    pub fn check_class(&self, name: &str, flags: usize) -> Result<()> {
        let level = self.0.iter().find(|l| l.name == name).ok_or(Bad)?;
        let allowed = 0x1000 | 1 | if self.0[0].name == name { 0x10 } else { 0x400 };
        if flags & !allowed != 0 || (level.public && flags & 1 == 0) {
            return Err(Error::Framework);
        }
        Ok(())
    }

    pub fn allows_method(&self, owner: &str, name: &str, direct: bool, flags: usize) -> bool {
        let Some(level) = self.0.iter().find(|l| l.name == owner) else {
            return false;
        };
        // No static, private, native, abstract or final callbacks. Only the
        // manifest class must have a public parameterless constructor.
        let access = flags & 7;
        if direct {
            return name == "<init>"
                && flags & !(0x10000 | 0x1000 | 7) == 0
                && if owner == self.0[0].name {
                    access == 1
                } else {
                    matches!(access, 1 | 4) || (access == 0 && !level.public)
                };
        }
        // javac emits a public synthetic bridge when a public subclass
        // inherits onCreate from a package-private Application. Its entire
        // body must be a single invoke-super and return-void.
        if flags & 0x40 != 0 {
            return flags == 0x1041 && name == "onCreate";
        }
        flags & !(0x1000 | 7) == 0
            && match name {
                "attachBaseContext" => matches!(access, 1 | 4),
                "onCreate" => access == 1,
                _ => false,
            }
    }

    pub fn declare(
        &mut self,
        owner: &str,
        id: usize,
        name: &str,
        proto: &Proto,
        flags: usize,
    ) -> Result<Target> {
        let level = self.0.iter_mut().find(|l| l.name == owner).ok_or(Bad)?;
        let target = Target::framework(APPLICATION, false, name, proto)?;
        let slot = match target.call {
            Call::AppInit => &mut level.methods.init,
            Call::AppAttach => {
                level.public_attach = flags & 1 != 0;
                &mut level.methods.attach
            }
            Call::AppCreate => {
                level.bridge_create = flags & 0x40 != 0;
                &mut level.methods.create
            }
            _ => return Err(Error::Framework),
        };
        if slot.replace(id).is_some() {
            return Err(Error::Framework);
        }
        Ok(target)
    }

    pub fn validate(
        &self,
        unit: &Tables<'_>,
        index: usize,
        global: usize,
        code: &[u8],
        registers: usize,
        ops: &[Op],
    ) -> Result<()> {
        let current = &unit.methods[index];
        let name = unit.class(current.class)?;
        let Some(level) = self.0.iter().find(|l| l.name == name) else {
            // No foreign body, including an Activity or helper in a second
            // DEX, may call the bootstrap. This includes framework methods.
            return Methods::ordinary(ops);
        };
        let kind = level.methods.role(global).ok_or(Bad)?;
        let slot = u16::from_le_bytes(code.get(2..4).ok_or(Bad)?.try_into().unwrap()) as usize;
        let callee = unit.methods.get(slot).ok_or(Bad)?;
        if (kind == Call::AppCreate && level.bridge_create && ops.len() != 2)
            || unit.class(callee.class)? != level.parent
            || current.name != callee.name
            || current.signature != callee.signature
            || if kind == Call::AppInit {
                !matches!(code[0], 0x70 | 0x76)
            } else {
                !matches!(code[0], 0x6f | 0x75)
            }
        {
            return Err(Error::Framework);
        }
        level.methods.validate(global, registers, ops)
    }

    pub fn finish(self, methods: &mut [Option<Method>]) -> Result<Option<Application>> {
        let Some(first) = self.0.first() else {
            return Ok(None);
        };
        let mut terminal = Methods::default();
        let mut entry = Methods::default();
        let mut public_attach = false;
        let mut steps = 0usize;
        // Work from the framework towards the manifest class. An absent
        // override simply inherits the nearest verified parent callback.
        for level in self.0.iter().rev() {
            let m = &level.methods;
            if m.init.is_none() {
                return Err(Bad);
            }
            // Once a superclass exposes attach publicly, an override may
            // not narrow that visibility, even through a passive parent.
            if m.attach.is_some() {
                if public_attach && !level.public_attach {
                    return Err(Error::Framework);
                }
                public_attach = level.public_attach;
            }
            for (body, next, last, kind) in [
                (m.init, &mut entry.init, &mut terminal.init, Call::AppInit),
                (
                    m.attach,
                    &mut entry.attach,
                    &mut terminal.attach,
                    Call::AppAttach,
                ),
                (
                    m.create,
                    &mut entry.create,
                    &mut terminal.create,
                    Call::AppCreate,
                ),
            ] {
                if let Some(id) = body {
                    let method = methods.get_mut(id).and_then(Option::as_mut).ok_or(Bad)?;
                    steps = steps.checked_add(method.ops.len()).ok_or(Error::Limit)?;
                    let Some(Op::Invoke { target, .. }) = method.ops.first_mut() else {
                        return Err(Bad);
                    };
                    if *target != kind {
                        return Err(Bad);
                    }
                    if let Some(parent) = next.replace(id) {
                        *target = Call::Local(parent);
                    } else {
                        *last = Some(id);
                    }
                }
            }
        }
        let name = first
            .name
            .strip_prefix('L')
            .and_then(|n| n.strip_suffix(';'))
            .ok_or(Bad)?;
        Ok(Some(Application {
            name: name.replace('/', "."),
            init: entry.init.ok_or(Bad)?,
            attach: entry.attach,
            create: entry.create,
            steps,
            terminal,
        }))
    }
}

pub(super) fn context(name: &str, proto: &Proto) -> Result<Target> {
    // D8 can name an intermediate class even if it inherited the method.
    let target = Target::framework(APPLICATION, false, name, proto)?;
    if matches!(
        target.call,
        Call::Preferences(Access::Open)
            | Call::ApplicationContext
            | Call::GetPackageName
            | Call::AppInit
            | Call::AppAttach
            | Call::AppCreate
    ) {
        Ok(target)
    } else {
        Err(Error::Framework)
    }
}

impl Methods {
    fn role(&self, id: usize) -> Option<Call> {
        if Some(id) == self.init {
            Some(Call::AppInit)
        } else if Some(id) == self.attach {
            Some(Call::AppAttach)
        } else if Some(id) == self.create {
            Some(Call::AppCreate)
        } else {
            None
        }
    }

    fn ordinary(ops: &[Op]) -> Result<()> {
        if ops.iter().any(|op| {
            matches!(
                op,
                Op::Invoke {
                    target: Call::AppInit | Call::AppAttach | Call::AppCreate,
                    ..
                }
            )
        }) {
            Err(Error::Framework)
        } else {
            Ok(())
        }
    }

    fn validate(&self, id: usize, registers: usize, ops: &[Op]) -> Result<()> {
        use Call::*;
        let Some(expected) = self.role(id) else {
            return Self::ordinary(ops);
        };
        let params = if expected == AppAttach { 2 } else { 1 };
        // The first instruction is the corresponding invoke-direct/super
        // on the unmodified receiver and, for attach, the original Context.
        let [
            Op::Invoke { target, argc, args },
            body @ ..,
            Op::Return(None),
        ] = ops
        else {
            return Err(Error::Framework);
        };
        if *target != expected
            || usize::from(*argc) != params
            || usize::from(args[0]) + params != registers
            || (params == 2 && usize::from(args[1]) + 1 != registers)
            || (expected == AppInit && !body.is_empty())
        {
            return Err(Error::Framework);
        }
        for op in body {
            match op {
                Op::Const(..)
                | Op::Label(..)
                | Op::Move(..)
                | Op::Result(..)
                | Op::Literal { .. }
                | Op::Math { .. }
                | Op::Nop
                | Op::Invoke {
                    target: Preferences(_) | GetPackageName,
                    ..
                } => {}
                Op::Invoke {
                    target: ApplicationContext,
                    ..
                } if expected == AppCreate => {}
                _ => return Err(Error::Framework),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(target: Call, receiver: u8) -> Op {
        Op::Invoke {
            target,
            argc: 1,
            args: [receiver, 0, 0, 0, 0],
        }
    }

    #[test]
    fn application_rejects_forged_callbacks_or_startup_side_effects() {
        let app = Methods {
            init: Some(1),
            attach: None,
            create: Some(4),
        };
        let end = || Op::Return(None);
        assert!(app.validate(1, 1, &[call(Call::AppInit, 0), end()]).is_ok());
        assert!(
            app.validate(4, 3, &[call(Call::AppCreate, 2), end()])
                .is_ok()
        );
        for (method, receiver, target) in [
            (1, 1, Call::AppCreate),
            (4, 1, Call::AppInit),
            (2, 1, Call::AppCreate),
            (4, 0, Call::AppCreate),
        ] {
            assert!(
                app.validate(method, 2, &[call(target, receiver), end()])
                    .is_err()
            );
        }
        for side_effect in [
            call(Call::AppCreate, 0),
            Op::Goto(0),
            call(Call::GetService, 0),
            call(Call::Local(3), 0),
            call(Call::SetContent, 0),
        ] {
            assert_eq!(
                app.validate(4, 1, &[call(Call::AppCreate, 0), side_effect, end()]),
                Err(Error::Framework)
            );
        }
    }

    const LAUNCHER: &str = "dev.orbita.launchbase.PageActivity";
    const ENTRY: &str = "dev.orbita.launchbase.LaunchApplication";
    const LEAF: &str = "Ldev/orbita/launchbase/LaunchApplication;";
    const READING: &str = "Ldev/orbita/launchbase/ReadingApplication;";
    const SESSION: &str = "Ldev/orbita/bootstrap/SessionApplication;";
    const JOURNAL: &str = "Ldev/orbita/bootstrap/JournalApplication;";

    fn dex() -> [Vec<u8>; 2] {
        let archive =
            crate::Archive::open(include_bytes!("../../../tests/launchbase/LaunchBase.apk"))
                .unwrap();
        ["classes.dex", "classes2.dex"].map(|n| archive.extract(n, 65_536).unwrap().unwrap())
    }

    #[test]
    fn application_linkage_is_independent_of_dex_order_and_rejects_ambiguous_owners() {
        let [first, second] = dex();
        let parse = |files: &[&[u8]], app| {
            Program::parse_package(files, LAUNCHER, &[], &[], "dev.orbita.launchbase", app)
        };
        for files in [[first.as_slice(), second.as_slice()], [&second, &first]] {
            let p = parse(&files, Some(ENTRY)).unwrap();
            let app = p.application.as_ref().unwrap();
            assert_eq!(app.name, ENTRY);
            for (id, kind, depth) in [
                (app.init, Call::AppInit, 4),
                (app.attach.unwrap(), Call::AppAttach, 2),
                (app.create.unwrap(), Call::AppCreate, 3),
            ] {
                let mut at = id;
                for i in 1..=depth {
                    let method = p.methods[at].as_ref().unwrap();
                    let Op::Invoke { target, .. } = method.ops[0] else {
                        panic!()
                    };
                    assert_eq!(app.terminal(kind, at), i == depth);
                    if i == depth {
                        assert_eq!(target, kind);
                    } else {
                        let Call::Local(parent) = target else {
                            panic!()
                        };
                        at = parent;
                    }
                }
            }
        }
        assert_eq!(parse(&[&first], Some(ENTRY)).err(), Some(Error::Framework));
        assert_eq!(
            parse(&[&first, &second, &second], Some(ENTRY)).err(),
            Some(Error::Multidex)
        );
        for app in [
            None,
            Some(LAUNCHER),
            Some("dev.orbita.bootstrap.SessionApplication"),
        ] {
            assert!(parse(&[&first, &second], app).is_err());
        }
    }

    #[test]
    fn application_class_and_constructor_visibility_follow_the_immediate_caller() {
        let tree = inheritance::Hierarchy::read(&[], LAUNCHER, &[]).unwrap();
        let mut edges = BTreeMap::from([
            (LEAF, READING),
            (READING, SESSION),
            (SESSION, JOURNAL),
            (JOURNAL, APPLICATION),
        ]);
        let chain = Chain::read(&edges, &tree, LEAF).unwrap();
        for (owner, public) in [
            (LEAF, true),
            (READING, false),
            (SESSION, true),
            (JOURNAL, false),
        ] {
            assert_eq!(chain.check_class(owner, 0).is_err(), public);
            assert!(chain.check_class(owner, 1).is_ok());
            assert_eq!(chain.allows_method(owner, "<init>", true, 0x10000), !public);
            assert!(chain.allows_method(owner, "<init>", true, 0x10001));
            assert_eq!(
                chain.allows_method(owner, "<init>", true, 0x10004),
                owner != LEAF
            );
            for flags in [2, 8, 0x10, 0x100, 0x400] {
                assert!(!chain.allows_method(owner, "attachBaseContext", false, flags | 1));
                assert!(!chain.allows_method(owner, "<init>", true, flags | 1));
            }
            assert!(chain.allows_method(owner, "attachBaseContext", false, 4));
            assert!(chain.allows_method(owner, "onCreate", false, 0x1041));
            assert!(!chain.allows_method(owner, "onCreate", false, 0x41));
            assert!(!chain.allows_method(owner, "onCreate", false, 4));
        }
        assert!(chain.check_class(LEAF, 0x401).is_err());
        assert!(chain.check_class(READING, 0x11).is_err());
        for forbidden in [
            "Landroid/Foo;",
            "Ldev/orbita/app.Bad;",
            "Ljava/lang/Object;",
            "Ldev/orbita/launchbase/PageActivity;",
        ] {
            edges.insert(JOURNAL, forbidden);
            edges.insert(forbidden, APPLICATION);
            assert!(Chain::read(&edges, &tree, LEAF).is_err());
            edges.remove(forbidden);
        }
        edges.insert(JOURNAL, LEAF);
        assert!(Chain::read(&edges, &tree, LEAF).is_err());
        edges.insert(JOURNAL, "Ldev/One;");
        edges.insert("Ldev/One;", "Ldev/Two;");
        edges.insert("Ldev/Two;", APPLICATION);
        assert!(Chain::read(&edges, &tree, LEAF).is_err());
    }

    #[test]
    fn application_requires_the_original_base_context_only_on_the_first_super_call() {
        let attach = |receiver, base| Op::Invoke {
            target: Call::AppAttach,
            argc: 2,
            args: [receiver, base, 0, 0, 0],
        };
        let methods = Methods {
            attach: Some(1),
            ..Methods::default()
        };
        let end = Op::Return(None);
        assert_eq!(methods.validate(1, 3, &[attach(1, 2), end]), Ok(()));
        for wrong in [
            attach(0, 2),
            attach(1, 0),
            attach(2, 1),
            call(Call::AppAttach, 1),
        ] {
            assert_eq!(methods.validate(1, 3, &[wrong, end]), Err(Error::Framework));
        }
        for op in [
            attach(1, 2),
            call(Call::ApplicationContext, 1),
            call(Call::GetService, 1),
            call(Call::Local(1), 1),
        ] {
            assert_eq!(
                methods.validate(1, 3, &[attach(1, 2), op, end]),
                Err(Error::Framework)
            );
        }
        assert_eq!(
            methods.validate(2, 3, &[attach(1, 2), end]),
            Err(Error::Framework)
        );
    }

    #[test]
    fn application_bridge_accepts_only_an_exact_forwarder_to_the_immediate_parent() {
        let files = dex();
        let mut budget = link::Budget::default();
        let units = files
            .each_ref()
            .map(|b| Tables::read(b, &mut budget).unwrap());
        let mut tree = inheritance::Hierarchy::package(&units, LAUNCHER, &[], Some(ENTRY)).unwrap();
        let unit = &units[1];
        let syms = classes::read(unit, &tree, "dev.orbita.launchbase").unwrap();
        let on_create = |owner: &str| {
            unit.methods
                .iter()
                .position(|m| {
                    unit.class(m.class).unwrap() == owner && unit.strings[m.name] == "onCreate"
                })
                .unwrap()
        };
        let index = on_create(SESSION);
        let id = units[0].methods.len() + index;
        let body = &syms.bodies[&index];
        assert_eq!(body.access, 0x1041);
        let proto = &unit.protos[unit.methods[index].signature];
        tree.application
            .declare(SESSION, id, "onCreate", proto, body.access)
            .unwrap();
        let regs = unit.d.u16(body.code).unwrap();
        let original = unit.d.at(body.code + 16, 8).unwrap();
        let forward = call(Call::AppCreate, (regs - 1) as u8);
        let ops = [forward, Op::Return(None)];
        let validate =
            |code: &[u8], ops: &[Op]| tree.application.validate(unit, index, id, code, regs, ops);
        assert_eq!(validate(original, &ops), Ok(()));
        assert_eq!(
            validate(original, &[forward, Op::Nop, Op::Return(None)]),
            Err(Error::Framework)
        );
        let mut wrong = original.to_vec();
        wrong[0] = 0x6e; // invoke-virtual would enter the override again
        assert_eq!(validate(&wrong, &ops), Err(Error::Framework));
        for owner in [SESSION, APPLICATION] {
            let mut code = original.to_vec();
            code[2..4].copy_from_slice(&(on_create(owner) as u16).to_le_bytes());
            assert_eq!(validate(&code, &ops), Err(Error::Framework));
        }
    }
}
