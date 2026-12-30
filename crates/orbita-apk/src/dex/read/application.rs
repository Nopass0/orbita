//! The Application is attached before the first Activity. Only the
//! manifest may choose its entry. Verify the entire chain before binding a
//! single super call to an APK method, even across different DEX files.
use super::*;

pub(super) mod numbers;
pub(super) mod owner;
use alloc::sync::Arc;
mod paths;
mod preferences;
pub(super) use preferences::guarded_preferences;

pub(crate) struct Application {
    pub name: String,
    pub init: usize,
    // Validated in superclass order, never callable through invoke-*.
    pub initializers: Vec<usize>,
    pub number_owner: Option<Arc<()>>,
    // (method, continuation after sput-wide) in actual execution order.
    // The superclass completes its writes before a child can proceed.
    pub clock_stores: Vec<(usize, usize)>,
    // Stores after the checked super calls, in base-to-child execution order.
    pub handler_stores: Vec<(usize, usize)>,
    pub settings: Option<usize>,
    pub attach: Option<usize>,
    pub create: Option<usize>,
    // Maximum event cost, including every invocation of a shared
    // helper. A forward null guard can only shorten the executed path.
    pub steps: usize,
    terminal: Methods,
    slot_prefixes: Vec<(usize, usize)>,
}

impl Application {
    // Only the last body of each phase may invoke its framework method.
    pub(crate) fn terminal(&self, call: Call, id: usize) -> bool {
        self.terminal.role(id) == Some(call)
    }

    pub(crate) fn owns_slot(
        &self,
        method: usize,
        ip: usize,
        after_super: bool,
        store: bool,
    ) -> bool {
        self.slot_prefixes.iter().any(|&(owner, len)| {
            method == owner
                && if after_super {
                    // The runtime also checks the exact operation, field and
                    // register at this continuation. The prefix is now closed.
                    !store && ip > len + 1
                } else {
                    (1..=len).contains(&ip)
                }
        })
    }

    pub(crate) fn super_ip(&self, call: Call) -> usize {
        self.terminal.prelude(call).ops + 1
    }
}

#[derive(Default)]
struct Methods {
    prefix: owner::Prefix,
    initializer: Option<usize>,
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
    final_create: bool,
    framework_create: bool,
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
                final_create: false,
                framework_create: false,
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

    pub fn descriptor(&self) -> Option<&'a str> {
        self.0.first().map(|level| level.name)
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
        // No static, private, native or abstract callbacks. Only the
        // manifest class must have a public parameterless constructor.
        let access = flags & 7;
        if direct {
            if name == "<clinit>" {
                return flags == 0x10008;
            }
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
        match name {
            "attachBaseContext" => flags & !(0x1000 | 7) == 0 && matches!(access, 1 | 4),
            "onCreate" => flags & !(0x1000 | 0x10 | 7) == 0 && access == 1,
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
        if name == "<clinit>" {
            if flags != 0x10008
                || proto.descriptor != "()V"
                || proto.count != 0
                || level.methods.initializer.replace(id).is_some()
            {
                return Err(Error::Framework);
            }
            return Ok(Target {
                call: Call::Initializer,
                argc: 0,
                returns: false,
                is_static: true,
            });
        }
        let target = Target::framework(APPLICATION, false, name, proto)?;
        let slot = match target.call {
            Call::AppInit => &mut level.methods.init,
            Call::AppAttach => {
                level.public_attach = flags & 1 != 0;
                &mut level.methods.attach
            }
            Call::AppCreate => {
                level.bridge_create = flags & 0x40 != 0;
                level.final_create = flags & 0x10 != 0;
                &mut level.methods.create
            }
            _ => return Err(Error::Framework),
        };
        if slot.replace(id).is_some() {
            return Err(Error::Framework);
        }
        Ok(target)
    }

    pub fn check_super(
        &mut self,
        unit: &Tables<'_>,
        index: usize,
        global: usize,
        code: &[u8],
        ops: &[Op],
    ) -> Result<()> {
        let current = &unit.methods[index];
        let name = unit.class(current.class)?;
        let Some(level) = self.0.iter_mut().find(|l| l.name == name) else {
            // No foreign body, including an Activity or helper in a second
            // DEX, may call the bootstrap. This includes framework methods.
            return Methods::ordinary(ops);
        };
        if level.methods.initializer == Some(global) {
            // The complete static body was checked by prepare_owner.
            return Ok(());
        }
        let kind = level.methods.role(global).ok_or(Bad)?;
        let code = code
            .get(level.methods.prelude(kind).words * 2..)
            .ok_or(Bad)?;
        let slot = u16::from_le_bytes(code.get(2..4).ok_or(Bad)?.try_into().unwrap()) as usize;
        let callee = unit.methods.get(slot).ok_or(Bad)?;
        if (kind == Call::AppCreate && level.bridge_create && ops.len() != 2)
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
        let owner = unit.class(callee.class)?;
        if owner != level.parent {
            // R8 can name Application directly through a passive parent.
            // Some parents are in later files. Reject a skipped override
            // in finish, when the whole chain has been decoded.
            if kind != Call::AppCreate || level.bridge_create || owner != APPLICATION {
                return Err(Error::Framework);
            }
            level.framework_create = true;
        }
        Ok(())
    }

    pub fn finish(
        self,
        methods: &mut [Option<Method>],
        links: &link::Links<'_>,
    ) -> Result<Option<Application>> {
        let Some(first) = self.0.first() else {
            return Ok(None);
        };
        let mut terminal = Methods::default();
        let mut slot_prefixes = Vec::new();
        let mut clock_stores = Vec::new();
        let mut handler_stores = Vec::new();
        let mut initializers = Vec::new();
        let mut entry = Methods::default();
        let mut public_attach = false;
        let mut steps = 0usize;
        let mut verified = BTreeSet::new();
        let mut reads_settings = false;
        let mut final_create = false;
        // Work from the framework towards the manifest class. An absent
        // override simply inherits the nearest verified parent callback.
        for level in self.0.iter().rev() {
            let m = &level.methods;
            if m.init.is_none() {
                return Err(Bad);
            }
            if let Some(id) = m.initializer {
                let body = methods.get(id).and_then(Option::as_ref).ok_or(Bad)?;
                if body.params != 0 || body.guard.is_some() || initializers.contains(&id) {
                    return Err(Bad);
                }
                steps = steps.checked_add(body.ops.len()).ok_or(Error::Limit)?;
                initializers.push(id);
            }
            if m.create.is_some() {
                if final_create || (level.framework_create && entry.create.is_some()) {
                    return Err(Error::Framework);
                }
                final_create = level.final_create;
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
                    // A helper body can occur in a later DEX. Check it only
                    // after relocation and before rewriting any super edge
                    // of this method to an ordinary local dispatch.
                    let method = methods.get(id).and_then(Option::as_ref).ok_or(Bad)?;
                    reads_settings |= method.ops.iter().any(is_settings_read);
                    steps = steps.checked_add(method.ops.len()).ok_or(Error::Limit)?;
                    if method.guard.is_some_and(|guard| {
                        !matches!(
                            guard.kind,
                            Fault::ContextSetup | Fault::OwnPackage | Fault::Io | Fault::Missing
                        )
                    }) {
                        if kind != Call::AppCreate || m.role(id) != Some(kind) {
                            return Err(Error::Framework);
                        }
                        guarded_preferences(method)?;
                    } else {
                        // The checked Java handler consists solely of a
                        // discard and return. Its body remains in the image.
                        let normal = if let Some(g) = method
                            .guard
                            .filter(|g| matches!(g.kind, Fault::Io | Fault::Missing))
                        {
                            paths::guarded_input(kind, m.prelude(kind).ops, &method.ops, g)?
                        } else if let Some(g) = method.guard.filter(|g| g.kind == Fault::OwnPackage)
                        {
                            if kind != Call::AppCreate {
                                return Err(Error::Framework);
                            }
                            method.ops.get(..usize::from(g.handler)).ok_or(Bad)?
                        } else {
                            &method.ops
                        };
                        m.validate(id, usize::from(method.registers), normal, |callee| {
                            let &(owner, scope) =
                                links.bootstrap.get(&callee).ok_or(Error::Framework)?;
                            if !scope.visible(owner, level.name) {
                                return Err(Error::Framework);
                            }
                            let helper = methods.get(callee).and_then(Option::as_ref).ok_or(Bad)?;
                            if verified.insert((callee, kind == Call::AppCreate)) {
                                let [body @ .., Op::Return(None)] = helper.ops.as_slice() else {
                                    return Err(Error::Framework);
                                };
                                if helper.guard.is_some() || helper.params != 1 {
                                    return Err(Error::Framework);
                                }
                                let registers = usize::from(helper.registers);
                                if !(kind == Call::AppCreate
                                    && guarded_context_store(registers, body))
                                {
                                    body_ops(kind, registers, 1, body, no_helpers)?;
                                }
                            }
                            reads_settings |= helper.ops.iter().any(is_settings_read);
                            steps = steps.checked_add(helper.ops.len()).ok_or(Error::Limit)?;
                            Ok(())
                        })?;
                    }
                    if kind == Call::AppCreate {
                        for (i, op) in method.ops.iter().enumerate() {
                            if matches!(op, Op::ApplicationNumber { store: true, .. }) {
                                clock_stores.push((id, i + 1));
                            } else if matches!(op, Op::StaticHandler { store: true, .. }) {
                                handler_stores.push((id, i + 1));
                            }
                        }
                    }
                    let method = methods[id].as_mut().ok_or(Bad)?;
                    let prefix = m.prelude(kind);
                    if prefix.ops != 0 {
                        slot_prefixes.push((id, prefix.ops));
                    }
                    let Some(Op::Invoke { target, .. }) = method.ops.get_mut(prefix.ops) else {
                        return Err(Bad);
                    };
                    if *target != kind {
                        return Err(Bad);
                    }
                    if let Some(parent) = next.replace(id) {
                        *target = Call::Local(parent);
                    } else {
                        *last = Some(id);
                        if kind == Call::AppCreate {
                            terminal.prefix = prefix;
                        }
                    }
                }
            }
        }
        // One class load per process, even with several reads across
        // Application callbacks. Do not charge Activity-only settings here.
        if reads_settings {
            let id = links.settings.ok_or(Bad)?;
            let method = methods.get(id).and_then(Option::as_ref).ok_or(Bad)?;
            if method.params != 0 || method.guard.is_some() {
                return Err(Bad);
            }
            steps = steps.checked_add(method.ops.len()).ok_or(Error::Limit)?;
        }
        let name = first
            .name
            .strip_prefix('L')
            .and_then(|n| n.strip_suffix(';'))
            .ok_or(Bad)?;
        Ok(Some(Application {
            name: name.replace('/', "."),
            init: entry.init.ok_or(Bad)?,
            settings: links.settings,
            number_owner: (!initializers.is_empty()
                || links.inherited.has_application_values()
                || links.settings.is_some())
            .then(|| Arc::new(())),
            initializers,
            clock_stores,
            handler_stores,
            attach: entry.attach,
            create: entry.create,
            steps,
            terminal,
            slot_prefixes,
        }))
    }
}

// Application creation has no general package lookup capability. The
// typed verifier separately proves the name and flags after relocation.
pub(in crate::dex::read) fn bind_package(ops: &mut [Op]) {
    for op in ops {
        if let Op::Invoke { target, .. } = op
            && *target == Call::Catalog(CatalogOp::FindPackage)
        {
            *target = Call::Catalog(CatalogOp::OwnPackage);
        }
    }
}

pub(super) fn context(name: &str, proto: &Proto) -> Result<Target> {
    // D8 can name an intermediate class even if it inherited the method.
    let target = Target::framework(APPLICATION, false, name, proto)?;
    if matches!(
        target.call,
        Call::Preferences(Access::Open)
            | Call::Catalog(CatalogOp::Owner | CatalogOp::Manager)
            | Call::File(
                FileOp::DataDir
                    | FileOp::Files
                    | FileOp::Cache
                    | FileOp::CodePath
                    | FileOp::StreamPath
                    | FileOp::OpenInput
            )
            | Call::ApplicationContext
            | Call::GetClassLoader
            | Call::GetPackageName
            | Call::AppInit
            | Call::AppAttach
            | Call::AppCreate
            | Call::Looper(LooperOp::Context)
    ) {
        Ok(target)
    } else {
        Err(Error::Framework)
    }
}

impl Methods {
    fn prelude(&self, kind: Call) -> owner::Prefix {
        if kind == Call::AppCreate {
            self.prefix
        } else {
            owner::Prefix::default()
        }
    }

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

    fn validate(
        &self,
        id: usize,
        registers: usize,
        ops: &[Op],
        helper: impl FnMut(usize) -> Result<()>,
    ) -> Result<()> {
        use Call::*;
        let Some(expected) = self.role(id) else {
            return Self::ordinary(ops);
        };
        let params = if expected == AppAttach { 2 } else { 1 };
        let prefix = self.prelude(expected);
        let ops = ops.get(prefix.ops..).ok_or(Bad)?;
        // After any verified local stores, require invoke-direct/super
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
        body_with_contexts(
            expected,
            registers,
            params,
            body,
            prefix.contexts,
            expected == AppCreate,
            helper,
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Scope {
    Public,
    Package,
}

impl Scope {
    pub fn helper(
        owner: &str,
        class: usize,
        name: &str,
        access: usize,
        proto: &Proto,
        abstract_holder: bool,
    ) -> Option<Self> {
        // Only classes with validated Context slots may use the abstract form.
        let allowed = 0x1000 | 1 | if abstract_holder { 0x400 } else { 0x10 };
        if proto.descriptor != "(Landroid/content/Context;)V"
            || proto.count != 1
            || !inheritance::valid_base(owner)
            || !callback_name(name)
            || class & !allowed != 0
            || access & !(0x1000 | 0x10 | 8 | 7) != 0
            || access & 8 == 0
            || !matches!(access & 7, 0 | 1 | 4)
        {
            return None;
        }
        Some(if class & access & 1 != 0 {
            Self::Public
        } else {
            Self::Package
        })
    }

    fn visible(self, owner: &str, caller: &str) -> bool {
        self == Self::Public || inheritance::namespace(owner) == inheritance::namespace(caller)
    }
}

// D8 lowers "if (owner == null && app != null) owner = app" to
// two forward skips to the final return. No instruction can clobber
// the parameter, skip a lifecycle call or extend the phase step bound.
fn guarded_context_store(registers: usize, body: &[Op]) -> bool {
    let end = body.len();
    // Optional discarded null check on the incoming Context. Keep the
    // original branch destinations, which include this first instruction.
    let body = match body {
        [
            Op::Invoke {
                target: Call::GetClass,
                argc: 1,
                args,
            },
            tail @ ..,
        ] if usize::from(args[0]) + 1 == registers => tail,
        _ => body,
    };
    let [
        Op::StaticContext {
            store: false,
            register: temp,
            field: source,
        },
        Op::If {
            condition: 1,
            left,
            right: None,
            target: first,
        },
        Op::If {
            condition: 0,
            left: input,
            right: None,
            target: second,
        },
        Op::StaticContext {
            store: true,
            register,
            field: destination,
        },
    ] = body
    else {
        return false;
    };
    *temp == *left
        && *temp != *input
        && usize::from(*input) + 1 == registers
        && *register == *input
        && source == destination
        && first == second
        && usize::from(*first) == end
}

fn is_settings_read(op: &Op) -> bool {
    matches!(op, Op::SettingsField { store: false, .. })
}

// Reuse the ordinary Application verifier in a source-bound event.
// No static prefix, helper, receiver substitution or skipped super call.
#[cfg(any(test, feature = "stream-launch"))]
pub(in crate::dex::read) fn checked_creation(
    id: usize,
    registers: usize,
    ops: &[Op],
) -> Result<()> {
    Methods {
        create: Some(id),
        ..Methods::default()
    }
    .validate(id, registers, ops, no_helpers)
}

fn no_helpers(_: usize) -> Result<()> {
    Err(Error::Framework)
}

/// Straight-line bootstrap code has no merging paths. Keep application
/// contexts, class loaders and classes distinct across moves and results.
/// Only actual Context values may reach the existing private helpers.
fn body_ops(
    kind: Call,
    registers: usize,
    params: usize,
    body: &[Op],
    helper: impl FnMut(usize) -> Result<()>,
) -> Result<()> {
    body_with_contexts(kind, registers, params, body, 0, false, helper)
}

fn body_with_contexts(
    kind: Call,
    registers: usize,
    params: usize,
    body: &[Op],
    initialized: u64,
    primary_create: bool,
    mut helper: impl FnMut(usize) -> Result<()>,
) -> Result<()> {
    use Call::*;
    use paths::Kind;
    let mut values = [Kind::Other; MAX_REGISTERS];
    let mut mask = initialized;
    while mask != 0 {
        *values.get_mut(mask.trailing_zeros() as usize).ok_or(Bad)? = Kind::Context;
        mask &= mask - 1;
    }
    let first = registers.checked_sub(params).ok_or(Bad)?;
    values
        .get_mut(first..registers)
        .ok_or(Bad)?
        .fill(Kind::Context);
    let mut result = Kind::Other;
    let mut checked = 0;
    for (index, &op) in body.iter().enumerate() {
        if index < checked {
            continue;
        }
        let previous = core::mem::take(&mut result);
        match op {
            Op::Invoke {
                target: Millis(_) | Nanos(_),
                ..
            } if primary_create => {
                let (reg, _) = numbers::clock_store(&body[index..])?;
                let lo = usize::from(reg);
                // A pair may reuse locals but never the receiver. Neither
                // word can retain a Context, class loader or path proof.
                if lo + 2 > first {
                    return Err(Error::Framework);
                }
                values[lo..lo + 2].fill(Kind::Other);
                checked = index + 3;
            }
            // prepare_owner has bound each read to the very same
            // Context slot written in this method before the super call.
            Op::StaticContext {
                store: false,
                register,
                ..
            } if primary_create && initialized != 0 => {
                values[usize::from(register)] = Kind::Context
            }
            Op::Invoke {
                target: Catalog(CatalogOp::Manager),
                argc: 1,
                args,
            } if primary_create && values[usize::from(args[0])] == Kind::Context => {
                result = Kind::Manager
            }
            Op::Invoke {
                target: GetPackageName,
                argc: 1,
                args,
            } if primary_create && values[usize::from(args[0])] == Kind::Context => {
                result = Kind::OwnName
            }
            Op::Invoke {
                target: Catalog(CatalogOp::OwnPackage),
                argc: 3,
                args,
            } if primary_create
                && values[usize::from(args[0])] == Kind::Manager
                && values[usize::from(args[1])] == Kind::OwnName
                && values[usize::from(args[2])] == Kind::Null =>
            {
                result = Kind::OwnPackage
            }
            Op::PackageRead {
                dst,
                actor,
                member: Member::Code,
            } if primary_create && values[usize::from(actor)] == Kind::OwnPackage => {
                values[usize::from(dst)] = Kind::Other
            }
            // A Handler can be published only by an onCreate body after its
            // verified super call. Keep the uninitialized handle local.
            Op::NewHandler(dst) if primary_create && usize::from(dst) < first => {
                values[usize::from(dst)] = Kind::NewHandler
            }
            Op::Move(_, src) if values[usize::from(src)] == Kind::NewHandler => {
                return Err(Error::Framework);
            }
            Op::Invoke {
                target: Looper(op),
                argc,
                args,
            } if primary_create => {
                let actor = usize::from(args[0]);
                match (op, argc) {
                    (LooperOp::Main | LooperOp::Current, 0) => result = Kind::MainLooper,
                    (LooperOp::Context, 1) if values[actor] == Kind::Context => {
                        result = Kind::MainLooper
                    }
                    (LooperOp::Get, 1) if values[actor] == Kind::Handler => {
                        result = Kind::MainLooper
                    }
                    (LooperOp::Construct, 1) if values[actor] == Kind::NewHandler => {
                        values[actor] = Kind::Handler
                    }
                    (LooperOp::OnLooper, 2)
                        if values[actor] == Kind::NewHandler
                            && values[usize::from(args[1])] == Kind::MainLooper =>
                    {
                        values[actor] = Kind::Handler
                    }
                    _ => return Err(Error::Framework),
                }
            }
            Op::StaticHandler {
                store: true,
                register,
                ..
            } if primary_create && values[usize::from(register)] == Kind::Handler => {}
            // A settings field never supplies the proof of a literal, a live
            // Context or an authorized path required by bootstrap services.
            Op::SettingsField {
                store: false,
                register,
                ..
            } if kind == AppCreate => values[usize::from(register)] = Kind::Other,
            Op::Label(dst, _) => values[usize::from(dst)] = Kind::Literal,
            Op::Const(dst, 0) => values[usize::from(dst)] = Kind::Null,
            Op::Const(dst, n) if n > 0 => values[usize::from(dst)] = Kind::Count,
            Op::Const(dst, _) | Op::Literal { dst, .. } | Op::Math { dst, .. } => {
                values[usize::from(dst)] = Kind::Other
            }
            Op::Move(dst, src)
                if !matches!(
                    values[usize::from(src)],
                    Kind::NewFile | Kind::NewInput | Kind::Input
                ) =>
            {
                values[usize::from(dst)] = values[usize::from(src)]
            }
            Op::Result(dst) if previous != Kind::Length => values[usize::from(dst)] = previous,
            Op::WideResult(dst) if previous == Kind::Length => {
                let lo = usize::from(dst);
                if lo + 2 > first {
                    return Err(Error::Framework);
                }
                values[lo..lo + 2].fill(Kind::Other);
            }
            Op::Nop => {}
            Op::PackageRead { .. }
            | Op::NewPrivate(..)
            | Op::NewBytes(..)
            | Op::GetByte(..)
            | Op::GetObject(..)
            | Op::ArrayLength(..)
            | Op::Invoke {
                target: Catalog(_) | File(_) | Drop(_),
                ..
            } if matches!(kind, AppAttach | AppCreate) => {
                result = paths::verify(op, &mut values)?;
            }
            Op::StaticContext {
                store: true,
                register,
                ..
            } if kind == AppCreate && values[usize::from(register)] == Kind::Context => {}
            // The exact super call was checked by Methods::validate.
            // No constructor or helper can manufacture a loader reference.
            Op::Invoke {
                target: GetClassLoader,
                argc: 1,
                args,
            } if matches!(kind, AppAttach | AppCreate)
                && values[usize::from(args[0])] == Kind::Context =>
            {
                result = Kind::Loader
            }
            Op::Invoke {
                target: LoadClass,
                argc: 2,
                args,
            } if values[usize::from(args[0])] == Kind::Loader
                && values[usize::from(args[1])] == Kind::Literal =>
            {
                result = Kind::Class
            }
            Op::Invoke {
                target: ClassName,
                argc: 1,
                args,
            } if values[usize::from(args[0])] == Kind::Class => {}
            Op::Invoke {
                target:
                    GetPackageName
                    | Preferences(Access::Open | Access::DefaultStore | Access::DefaultName),
                args,
                ..
            } if values[usize::from(args[0])] == Kind::Context => {}
            Op::Invoke {
                target:
                    Preferences(
                        Access::Open
                        | Access::DefaultStore
                        | Access::DefaultName
                        | Access::Register
                        | Access::Unregister,
                    ),
                ..
            } => return Err(Error::Framework),
            Op::Invoke {
                target: Preferences(_),
                ..
            } => {}
            // Keep bootstrap logging literal-only. A Context, Class or
            // loader handle must never reach the string service.
            Op::Invoke {
                target: DebugLog,
                argc: 2,
                args,
            } if matches!(values[usize::from(args[0])], Kind::Literal | Kind::Null)
                && values[usize::from(args[1])] == Kind::Literal => {}
            // R8 uses Object.getClass() with a discarded result to
            // check the receiver for null. It cannot yield a Context.
            Op::Invoke {
                target: GetClass,
                args,
                argc: 1,
            } if kind == AppCreate
                && values[usize::from(args[0])] == Kind::Context
                && !matches!(body.get(index + 1), Some(Op::Result(_))) => {}
            Op::Invoke {
                target: ApplicationContext,
                args,
                ..
            } if kind == AppCreate && values[usize::from(args[0])] == Kind::Context => {
                result = Kind::Context
            }
            Op::Invoke {
                target: Local(id),
                argc: 1,
                args,
            } if values[usize::from(args[0])] == Kind::Context => helper(id)?,
            _ => return Err(Error::Framework),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn call(target: Call, receiver: u8) -> Op {
        Op::Invoke {
            target,
            argc: 1,
            args: [receiver, 0, 0, 0, 0],
        }
    }

    #[test]
    fn application_version_requires_the_own_name_and_zero_flags() {
        let create = Methods {
            create: Some(0),
            ..Default::default()
        };
        let read = |member| Op::PackageRead {
            dst: 2,
            actor: 2,
            member,
        };
        let mut body = [
            call(Call::AppCreate, 4),
            call(Call::Catalog(CatalogOp::Manager), 4),
            Op::Result(2),
            call(Call::GetPackageName, 4),
            Op::Result(3),
            Op::Const(1, 0),
            Op::Invoke {
                target: Call::Catalog(CatalogOp::FindPackage),
                argc: 3,
                args: [2, 3, 1, 0, 0],
            },
            Op::Result(2),
            read(Member::Code),
            Op::Return(None),
        ];
        let check = |ops: &[Op]| create.validate(0, 5, ops, no_helpers);
        assert!(check(&body).is_err());
        bind_package(&mut body);
        check(&body).unwrap();
        assert!(body_ops(Call::AppCreate, 5, 1, &body[1..9], no_helpers).is_err());
        for (i, bad) in [
            (1, call(Call::Catalog(CatalogOp::Manager), 0)),
            (3, call(Call::GetPackageName, 2)),
            (4, Op::Label(3, 0)),
            (5, Op::Const(1, 1)),
            (5, Op::Move(1, 3)),
            (
                6,
                Op::Invoke {
                    target: Call::Catalog(CatalogOp::FindApplication),
                    argc: 3,
                    args: [2, 3, 1, 0, 0],
                },
            ),
            (7, Op::Result(0)),
            (8, read(Member::Version)),
            (8, read(Member::DataDir)),
        ] {
            let mut wrong = body;
            wrong[i] = bad;
            assert!(check(&wrong).is_err());
        }
    }

    #[test]
    fn static_handler_requires_a_completed_main_constructor_after_super() {
        let app = Methods {
            init: Some(1),
            attach: Some(2),
            create: Some(3),
            ..Default::default()
        };
        let base = call(Call::AppCreate, 3);
        let new = Op::NewHandler(0);
        let get = call(Call::Looper(LooperOp::Context), 3);
        let main = Op::Result(1);
        let init = Op::Invoke {
            target: Call::Looper(LooperOp::OnLooper),
            argc: 2,
            args: [0, 1, 0, 0, 0],
        };
        let plain = call(Call::Looper(LooperOp::Construct), 0);
        let store = |register| Op::StaticHandler {
            field: 5,
            register,
            store: true,
        };
        let end = Op::Return(None);
        let verify = |ops: &[Op]| app.validate(3, 4, ops, no_helpers);
        let body = [base, new, get, main, init, store(0), end];
        verify(&body).unwrap();
        verify(&[base, new, plain, Op::Move(2, 0), store(2), end]).unwrap();
        for op in [LooperOp::Main, LooperOp::Current] {
            let current = Op::Invoke {
                target: Call::Looper(op),
                argc: 0,
                args: [0; 5],
            };
            verify(&[base, new, current, main, init, store(0), end]).unwrap();
        }
        for denied in [
            &[new, plain, store(0), base, end][..],
            &[base, new, store(0), end],
            &[base, new, init, store(0), end],
            &[base, new, plain, plain, store(0), end],
            &[base, new, Op::Move(2, 0), plain, store(2), end],
            &[base, new, get, main, init, store(1), end],
            &[base, new, get, main, Op::Const(1, 0), init, store(0), end],
            &[base, Op::Const(0, 1), store(0), end],
            &[
                base,
                new,
                call(Call::Looper(LooperOp::Context), 0),
                main,
                init,
                store(0),
                end,
            ],
            &[base, new, plain, call(Call::GetClassLoader, 0), end],
        ] {
            assert!(verify(denied).is_err());
        }
        assert!(body_ops(Call::AppCreate, 4, 1, &body[1..6], no_helpers).is_err());
        assert!(
            app.validate(
                1,
                4,
                &[call(Call::AppInit, 3), new, plain, store(0), end],
                no_helpers
            )
            .is_err()
        );
        let attach = Op::Invoke {
            target: Call::AppAttach,
            argc: 2,
            args: [2, 3, 0, 0, 0],
        };
        assert!(
            app.validate(2, 4, &[attach, new, plain, store(0), end], no_helpers)
                .is_err()
        );
    }

    #[test]
    fn static_handler_exports_require_a_public_class_and_mutable_static_declaration() {
        for bad in [0, 1, 5, 7, 11, 13, 14, 15, 0x19, 0x109, 0x1009] {
            assert!(owner::handler(1, bad).is_err());
        }
        for class in [0, 1, 0x11] {
            for visibility in [0, 1, 2, 4] {
                for extra in [0, 0x40] {
                    assert_eq!(
                        owner::handler(class, 8 | visibility | extra),
                        Ok(Field::ApplicationHandler(class & visibility & 1 != 0))
                    );
                }
            }
        }
    }

    #[test]
    fn application_clock_is_only_available_after_super_in_the_real_create_callback() {
        let callbacks = Methods {
            init: Some(1),
            attach: Some(2),
            create: Some(3),
            ..Default::default()
        };
        let read = Op::Invoke {
            target: Call::Millis(Clock::Elapsed),
            argc: 0,
            args: [0; 5],
        };
        let store = |register| Op::ApplicationNumber {
            register,
            field: 0,
            store: true,
        };
        let base = call(Call::AppCreate, 3);
        let end = Op::Return(None);
        let pair = Op::WideResult(1);
        let valid = [base, read, pair, store(1), end];
        let verify = |body: &[Op]| callbacks.validate(3, 4, body, no_helpers);
        verify(&valid).unwrap();
        for code in [
            &[base, read, pair, end][..],
            &[base, read, Op::Result(1), store(1), end],
            &[base, read, pair, store(0), end],
            &[base, read, Op::WideResult(2), store(2), end],
            &[base, read, pair, Op::Nop, store(1), end],
            &[read, pair, store(1), base, end],
            &[base, read, pair, store(1), store(1), end],
            &[
                base,
                Op::Move(2, 3),
                read,
                pair,
                store(1),
                call(Call::GetClassLoader, 2),
                end,
            ],
        ] {
            assert!(verify(code).is_err());
        }
        assert!(body_ops(Call::AppCreate, 4, 1, &valid[1..4], no_helpers).is_err());
        assert!(
            callbacks
                .validate(
                    1,
                    4,
                    &[call(Call::AppInit, 3), read, pair, store(1), end],
                    no_helpers
                )
                .is_err()
        );
        let attach = Op::Invoke {
            target: Call::AppAttach,
            argc: 2,
            args: [3, 4, 0, 0, 0],
        };
        assert!(
            callbacks
                .validate(2, 5, &[attach, read, pair, store(1), end], no_helpers)
                .is_err()
        );
        let fields = |ty: &str, create| {
            numbers::check_clock_fields(
                &owner::Input {
                    code: &[],
                    ops: &valid,
                    fields: &[numbers::field(ty, 1, 9).unwrap()],
                    registers: 4,
                    guard: None,
                },
                create,
            )
        };
        fields("J", true).unwrap();
        assert!(fields("J", false).is_err());
        assert!(fields("I", true).is_err());
        assert!(fields("Z", true).is_err());
    }

    #[test]
    fn application_rejects_forged_callbacks_or_startup_side_effects() {
        let app = Methods {
            init: Some(1),
            attach: None,
            create: Some(4),
            ..Methods::default()
        };
        let end = || Op::Return(None);
        assert!(
            app.validate(1, 1, &[call(Call::AppInit, 0), end()], no_helpers)
                .is_ok()
        );
        assert!(
            app.validate(4, 3, &[call(Call::AppCreate, 2), end()], no_helpers)
                .is_ok()
        );
        for (method, receiver, target) in [
            (1, 1, Call::AppCreate),
            (4, 1, Call::AppInit),
            (2, 1, Call::AppCreate),
            (4, 0, Call::AppCreate),
        ] {
            assert!(
                app.validate(method, 2, &[call(target, receiver), end()], no_helpers)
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
                app.validate(
                    4,
                    1,
                    &[call(Call::AppCreate, 0), side_effect, end()],
                    no_helpers
                ),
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
        assert_eq!(
            methods.validate(1, 3, &[attach(1, 2), end], no_helpers),
            Ok(())
        );
        for wrong in [
            attach(0, 2),
            attach(1, 0),
            attach(2, 1),
            call(Call::AppAttach, 1),
        ] {
            assert_eq!(
                methods.validate(1, 3, &[wrong, end], no_helpers),
                Err(Error::Framework)
            );
        }
        for op in [
            attach(1, 2),
            call(Call::ApplicationContext, 1),
            call(Call::GetService, 1),
            call(Call::Local(1), 1),
        ] {
            assert_eq!(
                methods.validate(1, 3, &[attach(1, 2), op, end], no_helpers),
                Err(Error::Framework)
            );
        }
        assert_eq!(
            methods.validate(2, 3, &[attach(1, 2), end], no_helpers),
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
        let mut tree = inheritance::Hierarchy::package(
            &units,
            LAUNCHER,
            &[],
            Startup {
                application: Some(ENTRY),
                ..Default::default()
            },
        )
        .unwrap();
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
        let mut validate =
            |code: &[u8], ops: &[Op]| tree.application.check_super(unit, index, id, code, ops);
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

    #[test]
    fn context_helpers_require_a_visible_static_declaration_with_the_exact_signature() {
        let helper = |owner, class, name, access, descriptor: &str| {
            Scope::helper(
                owner,
                class,
                name,
                access,
                &Proto {
                    descriptor: descriptor.into(),
                    count: 1,
                },
                false,
            )
        };
        let signature = "(Landroid/content/Context;)V";
        assert_eq!(
            helper(READING, 0x11, "M", 0x19, signature),
            Some(Scope::Public)
        );
        for (class, access) in [(0x10, 9), (1, 8), (1, 12)] {
            assert_eq!(
                helper(READING, class, "M", access, signature),
                Some(Scope::Package)
            );
        }
        assert!(Scope::Package.visible(READING, LEAF));
        assert!(!Scope::Package.visible(READING, SESSION));
        assert!(Scope::Public.visible(READING, SESSION));
        for access in [0, 1, 10, 11, 0x29, 0x109, 0x409, 0x10009] {
            assert_eq!(helper(READING, 1, "M", access, signature), None);
        }
        for descriptor in [
            "(I)V",
            "(Ljava/lang/String;)V",
            "(Landroid/content/Context;)I",
            "()V",
        ] {
            assert_eq!(helper(READING, 1, "M", 9, descriptor), None);
        }
        for (owner, class, name) in [
            (APPLICATION, 1, "M"),
            (LEAF, 0x201, "M"),
            (LEAF, 1, "<init>"),
        ] {
            assert_eq!(helper(owner, class, name, 9, signature), None);
        }
    }

    #[test]
    fn signed_loader_bootstrap_tracks_context_loader_literal_and_result_separately() {
        use Call::*;
        let load = Op::Invoke {
            target: LoadClass,
            argc: 2,
            args: [0, 1, 0, 0, 0],
        };
        let mut path = [
            call(GetClassLoader, 3),
            Op::Result(0),
            Op::Label(1, 7),
            load,
            Op::Result(2),
            call(ClassName, 2),
        ];
        let check = |ops: &[Op]| body_ops(AppAttach, 5, 2, ops, no_helpers);
        assert!(check(&path).is_ok());
        path[0] = call(GetClassLoader, 4);
        assert!(check(&path).is_ok());
        assert!(body_ops(AppCreate, 5, 1, &path, no_helpers).is_ok());
        assert!(body_ops(AppInit, 5, 1, &path, no_helpers).is_err());
        for (index, bad) in [
            (0, call(GetClassLoader, 0)),
            (1, Op::Const(0, 0)),
            (1, Op::Move(0, 3)),
            (2, Op::Const(1, 0)),
            (2, Op::Move(1, 0)),
            (3, call(GetClassLoader, 0)),
            (3, call(ApplicationContext, 0)),
            (4, Op::Move(2, 0)),
            (5, call(ClassName, 1)),
        ] {
            let mut wrong = path;
            wrong[index] = bad;
            assert!(check(&wrong).is_err());
        }
        for forged in [0, 1, 2] {
            let mut extra = path.to_vec();
            extra.push(call(Local(22), forged));
            assert!(body_ops(AppAttach, 5, 2, &extra, |_| Ok(())).is_err());
        }
    }

    #[test]
    fn only_a_live_context_can_be_passed_to_a_bootstrap_helper() {
        let invoke = call(Call::Local(7), 0);
        let test = |body: &[Op]| {
            body_ops(Call::AppCreate, 3, 1, body, |id| {
                assert_eq!(id, 7);
                Ok(())
            })
        };
        assert_eq!(
            test(&[
                Op::Move(1, 2),
                call(Call::ApplicationContext, 1),
                Op::Result(0),
                invoke
            ]),
            Ok(())
        );
        let deny = Err(Error::Framework);
        assert_eq!(test(&[invoke]), deny);
        assert_eq!(
            test(&[
                Op::Const(2, 0),
                call(Call::ApplicationContext, 2),
                Op::Result(0),
                invoke
            ]),
            deny
        );
        assert_eq!(
            test(&[call(Call::GetPackageName, 2), Op::Result(0), invoke]),
            deny
        );
        for overwrite in [
            Op::Move(0, 1),
            Op::Const(0, 0),
            Op::Label(0, 0),
            Op::Math {
                operation: 0,
                dst: 0,
                left: 1,
                right: 1,
            },
            Op::Literal {
                operation: 0,
                dst: 0,
                left: 1,
                right: 0,
            },
        ] {
            assert_eq!(test(&[Op::Move(0, 2), overwrite, invoke]), deny);
        }
        let each = |arg| {
            body_ops(Call::AppAttach, 3, 2, &[call(Call::Local(7), arg)], |_| {
                Ok(())
            })
        };
        assert_eq!(each(1), Ok(()));
        assert_eq!(each(2), Ok(()));
        assert_eq!(each(0), deny);
    }

    fn method(ops: Vec<Op>) -> Option<Method> {
        Some(Method {
            pairs: 0,
            guard: None,
            registers: 1,
            params: 1,
            ops,
        })
    }

    #[test]
    fn context_helper_body_is_checked_once_but_charged_on_every_call() {
        let check = |helper: Option<Method>, bind: bool| {
            let tree = inheritance::Hierarchy::read(&[], LAUNCHER, &[]).unwrap();
            let edges = BTreeMap::from([(LEAF, APPLICATION)]);
            let mut chain = Chain::read(&edges, &tree, LEAF).unwrap();
            chain.0[0].methods.init = Some(0);
            chain.0[0].methods.create = Some(1);
            let mut links = link::Links::default();
            if bind {
                links.bootstrap.insert(2, (READING, Scope::Package));
            }
            let invoke = call(Call::Local(2), 0);
            let mut methods = [
                method(vec![call(Call::AppInit, 0), Op::Return(None)]),
                method(vec![
                    call(Call::AppCreate, 0),
                    invoke,
                    invoke,
                    Op::Return(None),
                ]),
                helper,
            ];
            chain
                .finish(&mut methods, &links)
                .map(|app| app.unwrap().steps)
        };
        let good = || method(vec![call(Call::GetPackageName, 0), Op::Return(None)]);
        assert_eq!(check(good(), true), Ok(2 + 4 + 2 * 2));
        assert_eq!(check(good(), false), Err(Error::Framework));
        assert_eq!(check(None, true), Err(Bad));
        for forbidden in [
            Op::Goto(0),
            Op::Return(None),
            call(Call::Local(2), 0),
            call(Call::Local(1), 0),
            call(Call::GetService, 0),
            call(Call::SetContent, 0),
            call(Call::AppCreate, 0),
        ] {
            assert_eq!(
                check(method(vec![forbidden, Op::Return(None)]), true),
                Err(Error::Framework)
            );
        }
        let mut bad = good().unwrap();
        bad.params = 0;
        assert_eq!(check(Some(bad), true), Err(Error::Framework));
    }

    #[test]
    fn final_on_create_can_be_inherited_but_cannot_be_overridden() {
        let tree = inheritance::Hierarchy::read(&[], LAUNCHER, &[]).unwrap();
        let edges = BTreeMap::from([(LEAF, READING), (READING, JOURNAL), (JOURNAL, APPLICATION)]);
        for override_it in [false, true] {
            let mut chain = Chain::read(&edges, &tree, LEAF).unwrap();
            assert!(chain.allows_method(JOURNAL, "onCreate", false, 0x11));
            assert!(!chain.allows_method(JOURNAL, "onCreate", false, 0x14));
            let mut methods = Vec::new();
            for level in &mut chain.0 {
                level.methods.init = Some(methods.len());
                methods.push(method(vec![call(Call::AppInit, 0), Op::Return(None)]));
            }
            for (owner, flags) in [(JOURNAL, 0x11), (LEAF, 1)] {
                if !override_it && owner == LEAF {
                    continue;
                }
                let proto = Proto {
                    descriptor: "()V".into(),
                    count: 0,
                };
                chain
                    .declare(owner, methods.len(), "onCreate", &proto, flags)
                    .unwrap();
                methods.push(method(vec![call(Call::AppCreate, 0), Op::Return(None)]));
            }
            let result = chain.finish(&mut methods, &link::Links::default());
            assert_eq!(result.err(), override_it.then_some(Error::Framework));
        }
    }

    #[test]
    fn context_helpers_resolve_in_both_dex_orders_and_require_the_second_dex() {
        let archive =
            crate::Archive::open(include_bytes!("../../../tests/launchcount/LaunchCount.apk"))
                .unwrap();
        let [app, helpers] =
            ["classes.dex", "classes2.dex"].map(|n| archive.extract(n, 65_536).unwrap().unwrap());
        let parse = |files: &[&[u8]]| {
            Program::parse_package(
                files,
                "dev.orbita.launchcount.CountActivity",
                &[],
                &[],
                "dev.orbita.launchcount",
                Some("dev.orbita.launchcount.CountApplication"),
            )
        };
        for files in [[app.as_slice(), helpers.as_slice()], [&helpers, &app]] {
            let program = parse(&files).unwrap();
            assert_eq!(program.application.as_ref().unwrap().steps, 37);
        }
        assert_eq!(parse(&[&app]).err(), Some(Error::Framework));
        assert_eq!(
            parse(&[&app, &helpers, &helpers]).err(),
            Some(Error::Multidex)
        );
    }

    #[test]
    fn framework_on_create_can_only_resolve_through_passive_parents() {
        let [_, second] = dex();
        let unit = Tables::read(&second, &mut link::Budget::default()).unwrap();
        let at = |owner: &str| {
            unit.methods
                .iter()
                .position(|m| {
                    unit.class(m.class).unwrap() == owner && unit.strings[m.name] == "onCreate"
                })
                .unwrap()
        };
        let caller = at(SESSION);
        let framework = at(APPLICATION) as u16;
        let proto = &unit.protos[unit.methods[caller].signature];
        let code = [
            0x6f,
            0x10,
            framework as u8,
            (framework >> 8) as u8,
            0,
            0,
            0x0e,
            0,
        ];
        let tree = inheritance::Hierarchy::read(&[], LAUNCHER, &[]).unwrap();
        let edges = BTreeMap::from([(SESSION, JOURNAL), (JOURNAL, APPLICATION)]);
        for parent_override in [false, true] {
            let mut chain = Chain::read(&edges, &tree, SESSION).unwrap();
            let mut methods = Vec::new();
            for level in &mut chain.0 {
                level.methods.init = Some(methods.len());
                methods.push(method(vec![call(Call::AppInit, 0), Op::Return(None)]));
            }
            chain.declare(SESSION, 2, "onCreate", proto, 1).unwrap();
            let ops = vec![call(Call::AppCreate, 0), Op::Return(None)];
            chain.check_super(&unit, caller, 2, &code, &ops).unwrap();
            methods.push(method(ops.clone()));
            if parent_override {
                // Simulate a parent declaration encountered in a later DEX.
                chain.declare(JOURNAL, 3, "onCreate", proto, 1).unwrap();
                methods.push(method(ops));
            }
            let result = chain.finish(&mut methods, &link::Links::default());
            assert_eq!(result.err(), parent_override.then_some(Error::Framework));
        }
    }

    #[cfg(any(unix, windows))]
    #[test]
    #[ignore = "requires original ORBITA_TELEGRAM_X_APK and ORBITA_TELEGRAM_X_1752_APK"]
    fn telegram_x_application_context_declarations_without_execution() {
        extern crate std;
        let base = "Lorg/thunderdog/challegram/BaseApplication;";
        let context = "(Landroid/content/Context;)V";
        for (source, flags, units, descriptors) in [
            (
                "ORBITA_TELEGRAM_X_APK",
                0x11,
                50,
                &[("Lia0;", "b", 0x19, 78)][..],
            ),
            (
                "ORBITA_TELEGRAM_X_1752_APK",
                1,
                11,
                &[("Ll2/a;", "l", 9, 98), ("LX7/T;", "M", 9, 43)][..],
            ),
        ] {
            let bytes = std::fs::read(std::env::var_os(source).unwrap()).unwrap();
            let index = crate::DexIndex::inspect(&bytes).unwrap();
            let application = index.class(base).unwrap().unwrap();
            let create = application.method("onCreate", "()V").unwrap();
            assert_eq!((create.access, create.code_units), (flags, units));
            for &(owner, name, access, words) in descriptors {
                let class = index.class(owner).unwrap().unwrap();
                let method = class.method(name, context).unwrap();
                assert!(method.direct);
                assert_eq!((method.access, method.code_units), (access, words));
                // Real helpers are abstract classes with shared static state.
                // A matching method shape cannot make the classes executable.
                assert_eq!(class.access, 0x401);
                assert!(class.static_fields > 0);
                let proto = Proto {
                    descriptor: context.into(),
                    count: 1,
                };
                assert_eq!(
                    Scope::helper(owner, class.access, name, access, &proto, false),
                    None
                );
                std::println!(
                    "{source} {owner}->{name}{context} units={words} static_fields={}",
                    class.static_fields
                );
            }
        }
    }

    #[test]
    fn settings_read_is_limited_to_creation_and_does_not_supply_a_context() {
        let read = Op::SettingsField {
            store: false,
            register: 1,
            field: 0,
        };
        let check = |kind, ops: &[Op]| body_ops(kind, 2, 1, ops, no_helpers);
        assert!(check(Call::AppCreate, &[read]).is_ok());
        for kind in [Call::AppInit, Call::AppAttach] {
            assert!(check(kind, &[read]).is_err());
        }
        let query = Op::Invoke {
            target: Call::GetPackageName,
            argc: 1,
            args: [1, 0, 0, 0, 0],
        };
        assert!(check(Call::AppCreate, &[read, query]).is_err());
        let store = Op::SettingsField {
            store: true,
            register: 1,
            field: 0,
        };
        assert!(check(Call::AppCreate, &[store]).is_err());
    }

    #[test]
    fn logbook_bootstrap_accepts_only_literal_messages_and_literal_or_null_tags() {
        let check = |ops: &[Op]| body_ops(Call::AppCreate, 3, 1, ops, no_helpers);
        let debug = Op::Invoke {
            target: Call::DebugLog,
            argc: 2,
            args: [0, 1, 0, 0, 0],
        };
        assert!(check(&[Op::Label(0, 1), Op::Label(1, 2), debug]).is_ok());
        assert!(check(&[Op::Const(0, 0), Op::Label(1, 2), debug]).is_ok());
        assert!(check(&[Op::Const(0, 5), Op::Label(1, 2), debug]).is_err());
        assert!(check(&[Op::Label(0, 1), Op::Const(1, 0), debug]).is_err());
        assert!(check(&[Op::Move(0, 2), Op::Label(1, 2), debug]).is_err());
        assert!(check(&[Op::Label(0, 1), Op::Move(1, 2), debug]).is_err());
        assert!(
            check(&[
                Op::Label(0, 1),
                Op::Label(1, 2),
                debug,
                Op::Result(0),
                debug
            ])
            .is_err()
        );
    }

    #[test]
    fn default_preferences_in_application_require_an_original_context() {
        let check = |body: &[Op]| body_ops(Call::AppCreate, 2, 1, body, no_helpers);
        for access in [Access::DefaultStore, Access::DefaultName] {
            let query = call(Call::Preferences(access), 1);
            assert!(check(&[query]).is_ok());
            assert!(check(&[Op::Const(1, 0), query]).is_err());
            assert!(check(&[query, Op::Result(1), query]).is_err());
            assert!(check(&[Op::Label(1, 0), query]).is_err());
        }
    }

    #[test]
    fn application_class_check_must_use_a_proven_context_and_discard_the_result() {
        let check = |kind, body: &[Op]| body_ops(kind, 2, 1, body, no_helpers);
        let query = call(Call::GetClass, 1);
        assert!(check(Call::AppCreate, &[query]).is_ok());
        assert!(
            check(
                Call::AppCreate,
                &[
                    call(Call::ApplicationContext, 1),
                    Op::Result(0),
                    call(Call::GetClass, 0)
                ]
            )
            .is_ok()
        );
        for kind in [Call::AppAttach, Call::AppInit] {
            assert!(check(kind, &[query]).is_err());
        }
        assert!(check(Call::AppCreate, &[call(Call::GetClass, 0)]).is_err());
        assert!(check(Call::AppCreate, &[Op::Const(1, 0), query]).is_err());
        assert!(check(Call::AppCreate, &[query, Op::Result(1)]).is_err());
    }

    #[test]
    fn context_null_checks_must_skip_exactly_the_store_and_reach_the_final_return() {
        let read = Op::StaticContext {
            store: false,
            register: 0,
            field: 9,
        };
        let write = Op::StaticContext {
            store: true,
            register: 1,
            field: 9,
        };
        let branch = |condition, left, target| Op::If {
            condition,
            left,
            right: None,
            target,
        };
        let good = [read, branch(1, 0, 4), branch(0, 1, 4), write];
        assert!(guarded_context_store(2, &good));
        assert!(!guarded_context_store(3, &good));
        let mut checked = [
            call(Call::GetClass, 1),
            read,
            branch(1, 0, 5),
            branch(0, 1, 5),
            write,
        ];
        assert!(guarded_context_store(2, &checked));
        checked[0] = call(Call::GetClass, 0);
        assert!(!guarded_context_store(2, &checked));
        checked[0] = call(Call::GetClass, 1);
        checked[2] = branch(1, 0, 4);
        assert!(!guarded_context_store(2, &checked));
        for (index, wrong) in [
            (
                0,
                Op::StaticContext {
                    store: false,
                    register: 1,
                    field: 9,
                },
            ),
            (
                0,
                Op::StaticContext {
                    store: false,
                    register: 0,
                    field: 8,
                },
            ),
            (1, branch(0, 0, 4)),
            (1, branch(1, 0, 0)),
            (1, branch(1, 1, 4)),
            (2, branch(0, 1, 3)),
            (2, branch(1, 1, 4)),
            (2, branch(0, 0, 4)),
            (
                2,
                Op::If {
                    condition: 0,
                    left: 1,
                    right: Some(0),
                    target: 4,
                },
            ),
            (
                3,
                Op::StaticContext {
                    store: true,
                    register: 0,
                    field: 9,
                },
            ),
            (
                3,
                Op::StaticContext {
                    store: true,
                    register: 1,
                    field: 10,
                },
            ),
            (3, call(Call::Local(3), 1)),
        ] {
            let mut bad = good;
            bad[index] = wrong;
            assert!(!guarded_context_store(2, &bad));
        }
        assert_eq!(
            body_ops(Call::AppCreate, 2, 1, &[write], no_helpers),
            Ok(())
        );
        for (kind, params, body) in [
            (Call::AppAttach, 2, &[write][..]),
            (Call::AppCreate, 1, &[Op::Const(1, 0), write][..]),
            (Call::AppCreate, 1, &[read, write][..]),
        ] {
            assert_eq!(
                body_ops(kind, 2, params, body, no_helpers),
                Err(Error::Framework)
            );
        }
    }

    #[test]
    fn static_context_survives_relocation_in_either_dex_order() {
        let zip = crate::Archive::open(include_bytes!(
            "../../../tests/sessionowner/SessionOwner.apk"
        ))
        .unwrap();
        let [main, helper] =
            ["classes.dex", "classes2.dex"].map(|n| zip.extract(n, 65_536).unwrap().unwrap());
        for files in [[&main, &helper], [&helper, &main]] {
            let program = Program::parse_package(
                &files,
                "dev.orbita.sessionowner.HomeActivity",
                &["dev.orbita.sessionowner.SessionActivity".into()],
                &[],
                "dev.orbita.sessionowner",
                Some("dev.orbita.sessionowner.SessionApplication"),
            )
            .unwrap();
            let slots: Vec<_> = program
                .fields
                .iter()
                .enumerate()
                .filter_map(|(i, f)| (*f == Field::AppContext).then_some(i))
                .collect();
            assert_eq!(slots.len(), 1);
            let operations = program
                .methods
                .iter()
                .flatten()
                .flat_map(|m| &m.ops)
                .filter_map(|op| match op {
                    Op::StaticContext { field, .. } => Some(usize::from(*field)),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(operations, [slots[0]; 4]);
            assert_eq!(program.application.unwrap().steps, 12);
        }
    }
}
