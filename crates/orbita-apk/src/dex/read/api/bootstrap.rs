//! Closed, signed primary-DEX prologue. The manifest supplies the owners.
//! Every callable method has a checked declaration and a complete body in
//! this DEX. There is no fallback to another DEX, a stub or a host method.
use super::*;
use crate::SignatureError;
use alloc::vec;

#[cfg(feature = "stream-launch")]
#[path = "create_activation.rs"]
pub(super) mod activation;
#[path = "attach.rs"]
mod attach;
#[path = "create.rs"]
mod create;
pub(crate) use attach::{Attachment, Origin};
#[cfg(feature = "stream-launch")]
pub(crate) use create::Inherited;
#[path = "early.rs"]
mod early;
#[cfg(feature = "stream-launch")]
#[path = "provider_start.rs"]
mod provider_start;
pub(crate) use early::{Cell, Early, ObjectKind, Service};
#[cfg(feature = "stream-launch")]
pub(crate) use provider_start::ProviderStart;
#[cfg(feature = "stream-launch")]
pub(crate) use provider_start::{
    Discovery, DiscoveryDraft, FollowDraft, FollowKind, Following, Initial as ProviderValue,
    Override as ProviderAttach, PlainDraft, Service as ProviderService, XmlApi as ProviderXmlApi,
};
#[path = "bootstrap_checks.rs"]
mod checks;
#[cfg(test)]
#[path = "bootstrap_tests.rs"]
mod tests;

// Framework owners used by this prologue must stay external in every
// module. Do not reject unrelated support packages or annotation types.
pub(super) fn platform_classes() -> impl Iterator<Item = &'static str> {
    [
        FACTORY,
        APPLICATION,
        CONTEXT,
        "Landroid/content/ContextWrapper;",
        "Ljava/lang/Object;",
        "Ljava/lang/ClassLoader;",
        "Ldalvik/system/BaseDexClassLoader;",
        "Ldalvik/system/DexClassLoader;",
        "Ldalvik/system/PathClassLoader;",
    ]
    .into_iter()
    .chain(early::platform_classes())
}

const MAX_METHOD_IDS: usize = 16384;
const MAX_SLOTS: usize = 64;
const MAX_UNITS: usize = 256;
// A synchronized private helper and its direct loader query have a
// separate bounded code budget. This grants no additional event fuel.
const MAX_INSTALL_UNITS: usize = 256;
const SYMBOL_BYTES: usize = 1024 * 1024;

// Use actual DEX method ids for all calls. Only emitted bodies get dense
// slots in the native image.
pub(crate) struct Binding {
    pub owner_type: usize,
    pub id: usize,
    pub owner: String,
    pub name: String,
    pub offset: usize,
    pub units: usize,
    // Includes alignment, protected ranges and every encoded handler.
    end: usize,
}

pub(crate) struct AppClass {
    pub owner: String,
    pub constructor: usize,
    pub initializer: Option<usize>,
    pub interfaces: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StaticValue {
    Boolean(bool),
    Int(i32),
    Long(i64),
    Null,
    #[cfg(feature = "stream-launch")]
    Application,
}

pub(crate) struct Slot {
    pub owner: usize,
    pub field: u16,
    pub name: String,
    pub value: StaticValue,
}

pub(crate) struct Interface {
    pub id: u16,
    pub descriptor: String,
    pub method: u16,
}

pub(crate) struct Bootstrap {
    pub package: String,
    #[cfg(feature = "storage")]
    pub version_code: u64,
    pub attach: Option<Attachment>,
    loader: Option<SignedClassPath>,
    pub early: Option<Early>,
    pub verified: crate::VerifiedSignature,
    pub factory: Factory,
    pub classes: Vec<AppClass>,
    pub interface: Option<Interface>,
    pub fields: Vec<Slot>,
    pub bindings: Vec<Binding>,
    pub methods: Vec<Option<Method>>,
    #[cfg(feature = "stream-launch")]
    // Both tail lengths belong to the cached entry table.
    image: core::cell::OnceCell<(crate::native::Image, (usize, usize))>,
}

impl Bootstrap {
    // The plan owns fixed, linked methods. Only machine code and its
    // trusted service map are reusable. A new event must revalidate its
    // source and create a fresh process, even on an image hit.
    #[cfg(feature = "stream-launch")]
    pub(crate) fn native_image(&self) -> Result<&crate::native::Image> {
        let check = || -> Result<()> {
            if let Some(attachment) = &self.attach {
                attachment.file.as_ref().ok_or(Error::Storage)?.check()?;
            }
            Ok(())
        };
        check()?;
        let providers = self.provider_target()?;
        let tail = providers
            .map(ProviderStart::process_methods)
            .unwrap_or_default();
        let callbacks = providers
            .map(|p| self.inherited_target(p))
            .transpose()?
            .flatten()
            .map(|callback| callback.methods.as_slice())
            .unwrap_or_default();
        let layout = (tail.len(), callbacks.len());
        if let Some((image, linked)) = self.image.get() {
            return (*linked == layout).then_some(image).ok_or(Error::Changed);
        }
        let image = crate::native::Image::compile_linked(&self.methods, tail, callbacks)?;
        check()?;
        self.image.set((image, layout)).map_err(|_| Error::State)?;
        self.image.get().map(|(image, _)| image).ok_or(Error::State)
    }

    #[cfg(any(
        test,
        all(
            feature = "startup-probe",
            any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64"))
        )
    ))]
    pub(crate) fn read_at(
        size: usize,
        read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
    ) -> core::result::Result<Self, SignatureError> {
        let (report, index) = SignedStartup::inspect(size, read)?;
        Ok(Self::link(&report, &index)?)
    }

    #[cfg(test)]
    pub(crate) fn read_attach_at(
        origin: Origin,
        read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
    ) -> core::result::Result<Self, SignatureError> {
        Self::read_attached_file(origin, read).map(|(plan, _)| plan)
    }

    #[cfg(any(
        test,
        all(
            feature = "startup-probe",
            any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64"))
        )
    ))]
    pub(crate) fn read_attached_file(
        origin: Origin,
        read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
    ) -> core::result::Result<(Self, crate::signature::PageSeal), SignatureError> {
        let (plan, loader, pages) =
            SignedClassPath::prepare_application(origin.size, read, |report, index, providers| {
                Self::link_profile(report, index, Some(origin), Some(providers))
            })?;
        plan.bind_loader(loader, pages)
    }

    #[cfg(feature = "stream-launch")]
    pub(crate) fn from_review(
        origin: Origin,
        proof: crate::signature::CheckedPages,
        read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
    ) -> core::result::Result<(Self, crate::signature::PageSeal), SignatureError> {
        let (plan, loader, pages) =
            SignedClassPath::reviewed_application(proof, read, |report, index, providers| {
                Self::link_profile(report, index, Some(origin), Some(providers))
            })?;
        plan.bind_loader(loader, pages)
    }

    fn bind_loader(
        mut self,
        loader: SignedClassPath,
        pages: crate::signature::PageSeal,
    ) -> core::result::Result<(Self, crate::signature::PageSeal), SignatureError> {
        let plan = &mut self;
        // The catalog never expands the set of executable methods.
        // Every bound owner must resolve to that exact primary class.
        for binding in &plan.bindings {
            loader.primary_class(&binding.owner, binding.owner_type)?;
        }
        if let Some(interface) = &plan.interface {
            loader.primary_class(&interface.descriptor, usize::from(interface.id))?;
        }
        #[cfg(feature = "stream-launch")]
        if let Some(body) = plan
            .attach
            .as_mut()
            .and_then(|a| a.lifecycle.as_mut())
            .and_then(|l| l.callback.as_mut())
            .and_then(|c| c.inherited.as_mut())
        {
            body.bind_delivery(&loader)?;
        }
        plan.loader = Some(loader);
        plan.application_class()?;
        Ok((self, pages))
    }

    pub(crate) fn loader(&self) -> Result<&SignedClassPath> {
        let path = self.loader.as_ref().ok_or(Bad)?;
        if self.attach.is_none() || path.verified != self.verified || path.package != self.package {
            return Err(Bad);
        }
        Ok(path)
    }

    pub(crate) fn application_class(&self) -> Result<ClassLocation<'_>> {
        let app = self.classes.first().ok_or(Bad)?;
        let ctor = self
            .bindings
            .iter()
            .find(|b| b.id == app.constructor)
            .ok_or(Bad)?;
        if ctor.owner != app.owner || ctor.name != "<init>" {
            return Err(Bad);
        }
        self.loader()?.primary_class(&app.owner, ctor.owner_type)
    }

    #[cfg(any(
        test,
        all(
            feature = "startup-probe",
            any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64"))
        )
    ))]
    fn link(report: &SignedStartup, index: &DexIndex<'_>) -> Result<Self> {
        Self::link_profile(report, index, None, None)
    }
    fn link_profile(
        report: &SignedStartup,
        index: &DexIndex<'_>,
        source: Option<Origin>,
        providers: Option<Vec<String>>,
    ) -> Result<Self> {
        let factory = report
            .entries
            .iter()
            .find(|entry| entry.role == "AppComponentFactory")
            .ok_or(Error::Framework)?;
        let chain: Vec<_> = report
            .entries
            .iter()
            .filter(|entry| entry.role == "Application")
            .collect();
        if index.parts.len() != 1
            || index.find(FACTORY).is_some()
            || index.find(APPLICATION).is_some()
            || index.find("Ljava/lang/Object;").is_some()
            || !factory.direct_constructor
            || factory.parent.as_deref() != Some(FACTORY)
            || chain.is_empty()
            || chain.len() > inheritance::MAX_BASES + 1
            || chain.last().and_then(|e| e.parent.as_deref()) != Some(APPLICATION)
        {
            return Err(Error::Framework);
        }
        let app = chain[0].owner.as_str();
        let mut unit = namespace(&index.parts[0], &factory.owner, &chain)?;
        let mut bodies = BTreeMap::new();
        let at = index.find(&factory.owner).ok_or(Bad)?.offset(&unit.d)?;
        let definition = factory::Definition::read(&unit, at, &mut bodies)?;
        let factory = definition.bind(0)?;
        factory.application.ok_or(Error::Framework)?;
        let mut targets = StartupTargets::new(unit.methods.len())?;
        let mut classes = Vec::new();
        let mut fields = Vec::new();
        for (n, entry) in chain.iter().enumerate() {
            let class = index.class(&entry.owner)?.ok_or(Bad)?;
            let expected = chain.get(n + 1).map_or(APPLICATION, |e| e.owner.as_str());
            if !entry.direct_constructor
                || class.parent.as_deref() != Some(expected)
                || !(class.access == 1 || (n == 0 && class.access == 0x11))
                || !class.interfaces.is_empty()
                || class.instance_fields != 0
                || class.methods.iter().any(|m| {
                    matches!(m.name.as_str(), "<init>" | "<clinit>") && m.signature != "()V"
                })
            {
                return Err(Error::Framework);
            }
            let at = index.find(&entry.owner).ok_or(Bad)?.offset(&unit.d)?;
            let owner = unit.d.word(at)?;
            select_fields(&unit, at, &mut fields)?;
            let mut add = |name: &str, access: usize| -> Result<usize> {
                let method = class.method(name, "()V").ok_or(Bad)?;
                let id = method_range(&unit.methods, owner)
                    .find(|&id| {
                        let m = &unit.methods[id];
                        unit.strings[m.name] == name && unit.protos[m.signature].descriptor == "()V"
                    })
                    .ok_or(Bad)?;
                let code = method.code_offset.ok_or(Bad)?;
                if !method.direct
                    || method.access != access
                    || bodies
                        .insert(
                            id,
                            Body {
                                code,
                                access,
                                bootstrap: None,
                            },
                        )
                        .is_some()
                {
                    return Err(Bad);
                }
                Ok(id)
            };
            let constructor = add("<init>", 0x10001)?;
            let initializer = if class.method("<clinit>", "()V").is_some() {
                Some(add("<clinit>", 0x10008)?)
            } else {
                None
            };
            targets.bind(
                constructor,
                Target {
                    call: Call::Local(constructor),
                    argc: 1,
                    is_static: false,
                    returns: false,
                },
            )?;
            classes.push(AppClass {
                owner: class.descriptor,
                constructor,
                initializer,
                interfaces: class.interfaces,
            });
        }
        let groups = method_groups(&unit, |id, name| {
            id == definition.owner || matches!(name, FACTORY | APPLICATION)
        });
        for id in groups.into_iter().flatten() {
            let m = &unit.methods[id];
            let owner = unit.class(m.class)?;
            let name = &unit.strings[m.name];
            let proto = &unit.protos[m.signature];
            if m.class == definition.owner {
                targets.bind(id, definition.target(id, 0)?)?;
            } else if owner == FACTORY
                || (owner == APPLICATION && name == "<init>" && proto.descriptor == "()V")
            {
                targets.bind(id, Target::framework(owner, false, name, proto)?)?;
            }
        }
        let attach = source
            .map(|origin| attach::select(origin, index, &chain, &unit, &mut bodies, &mut targets))
            .transpose()?;
        let early = match attach.as_ref().and_then(|a| a.pending.as_ref()) {
            Some(pending) => early::select(
                index,
                &mut unit,
                pending,
                &mut bodies,
                &mut targets,
                MAX_SLOTS - fields.len(),
            )?,
            None => None,
        };
        let mut plan = Self {
            early,
            attach,
            loader: None,
            package: report.package.clone(),
            #[cfg(feature = "storage")]
            version_code: report.version_code,
            verified: crate::VerifiedSignature {
                certificate_sha256: report.verified.certificate_sha256,
                file_sha256: report.verified.file_sha256,
            },
            factory,
            classes,
            interface: None,
            fields,
            bindings: Vec::new(),
            methods: Vec::new(),
            #[cfg(feature = "stream-launch")]
            image: core::cell::OnceCell::new(),
        };
        let types = unit.type_names();
        let mut remaining = MAX_UNITS;
        let mut install_remaining = MAX_INSTALL_UNITS;
        while let Some((id, body)) = bodies.pop_first() {
            let m = &unit.methods[id];
            let code = body.code;
            let d = &unit.d;
            let registers = d.u16(code)?;
            let params = d.u16(code + 2)?;
            let outs = d.u16(code + 4)?;
            let units = d.word(code + 12)?;
            let hook = plan.early.as_ref().is_some_and(|e| e.hook == id);
            let selected = plan
                .early
                .as_ref()
                .and_then(|e| e.installer)
                .filter(|p| p.caller.is_some());
            let installer = selected.filter(|p| p.id == id);
            let query = plan.early.as_ref().is_some_and(|e| e.loader == Some(id));
            // One extra Context hook has its own bounded code item. The
            // factory budget and the total native event fuel stay fixed.
            if hook {
                if units > 160 {
                    return Err(Error::Limit);
                }
            } else if installer.is_some() || (selected.is_some() && query) {
                install_remaining = install_remaining.checked_sub(units).ok_or(Error::Limit)?;
            } else {
                remaining = remaining.checked_sub(units).ok_or(Error::Limit)?;
            }
            let mut end = code + 16 + units * 2;
            if units == 0
                || !(params..=MAX_REGISTERS).contains(&registers)
                || params != usize::from(targets.get(id)?.argc)
                || d.u16(code + 6)?
                    != installer.map_or_else(
                        || {
                            usize::from(
                                hook || query
                                    || plan
                                        .early
                                        .as_ref()
                                        .is_some_and(|e| e.predicate == id || e.lookup == Some(id)),
                            )
                        },
                        |p| p.tries,
                    )
                || outs > if hook { 6 } else { 4 }
            {
                return Err(Bad);
            }
            let words = d.at(code + 16, units * 2)?;
            let ops = decode(&unit, app, &types, &targets, id, words, (registers, outs))?;
            if Some(id) == plan.factory.helper && ops.len() > 1 {
                plan.interface = Some(checks::wrapper(index, &unit, registers, words, &ops)?);
            } else if let Some(attach) = plan.attach.as_ref().filter(|a| a.method == Some(id)) {
                attach.validate(registers, words, &ops)?;
            } else if let Some(early) = plan.early.as_mut().filter(|e| e.has(id)) {
                end = early.verify(&unit, id, code, registers, words, &ops)?;
                if hook
                    && let Some(p) = early.installer.filter(|p| p.caller.is_some())
                    && bodies.insert(p.id, p.body()).is_some()
                {
                    return Err(Bad);
                }
                if (hook || installer.is_some())
                    && let Some(loader) = early.loader
                {
                    let body = early.loader_body(index, &unit, loader)?;
                    if bodies.insert(loader, body).is_some() {
                        return Err(Bad);
                    }
                }
            } else if m.class == definition.owner {
                factory::validate(Some(&definition), id, registers, words, &ops, false)?;
            } else if let Some(n) = plan
                .classes
                .iter()
                .position(|class| class.constructor == id)
            {
                let expected = plan
                    .classes
                    .get(n + 1)
                    .map_or(Call::AppInit, |parent| Call::Local(parent.constructor));
                if !matches!(ops.as_slice(),[Op::Invoke{target,argc:1,args},Op::Return(None)] if *target==expected && inheritance::super_arguments(words[0],registers,params,&args[..1]))
                {
                    return Err(Error::Framework);
                }
            } else if plan
                .classes
                .iter()
                .any(|class| class.initializer == Some(id))
            {
                checks::initializer(&plan.fields, m.class, &ops)?;
            } else {
                return Err(Error::Framework);
            }
            if plan.bindings.iter().any(|b| code < b.end && b.offset < end) {
                return Err(Bad);
            }
            plan.bindings.push(Binding {
                owner_type: m.class,
                id,
                owner: unit.class(m.class)?.into(),
                name: unit.strings[m.name].clone(),
                offset: code,
                units,
                end,
            });
            plan.methods.push(Some(Method {
                registers: registers as u8,
                params: params as u8,
                pairs: 0,
                ops,
                guard: None,
            }));
        }
        if let Some(early) = &plan.early {
            early.complete()?;
        }
        if let Some(names) = providers {
            create::link(&mut plan, &chain, names, index, &unit, remaining)?;
        }
        Ok(plan)
    }
}

// Keep original method IDs in every call and binding. Slot zero denotes a
// non-callable entry. An explicit initializer may also be non-callable, but
// it gets its own slot and must retain its checked argument and result shape.
struct StartupTargets {
    slots: Vec<u16>,
    entries: Vec<Target>,
}

impl StartupTargets {
    fn new(count: usize) -> Result<Self> {
        if count > MAX_METHOD_IDS {
            return Err(Error::Limit);
        }
        Ok(Self {
            slots: vec![0; count],
            entries: vec![Target {
                call: Call::Initializer,
                argc: 0,
                is_static: false,
                returns: false,
            }],
        })
    }

    fn get(&self, id: usize) -> Result<&Target> {
        let slot = *self.slots.get(id).ok_or(Bad)?;
        self.entries.get(usize::from(slot)).ok_or(Bad)
    }

    fn bind(&mut self, id: usize, target: Target) -> Result<()> {
        let slot = self.slots.get_mut(id).ok_or(Bad)?;
        if *slot != 0 {
            return Err(Bad);
        }
        *slot = u16::try_from(self.entries.len()).map_err(|_| Error::Limit)?;
        self.entries.push(target);
        Ok(())
    }
}

fn decode(
    unit: &Tables<'_>,
    app: &str,
    types: &[&str],
    targets: &StartupTargets,
    id: usize,
    words: &[u8],
    (registers, outs): (usize, usize),
) -> Result<Vec<Op>> {
    let (ops, guard) = code::Compiler {
        owner: unit.methods[id].class,
        application: Some(app),
        listeners: &Default::default(),
        instances: &Default::default(),
        method: id,
        client: None,
        client_init: None,
        launcher: usize::MAX,
        file_callback: false,
        screens: &Default::default(),
        methods: &unit.methods,
        field_owners: &[],
        inherited: None,
        words,
        registers: registers as u8,
        outs: outs as u8,
        types,
        targets: &targets.entries,
        fields: &[],
        strings: &unit.strings,
        returns: targets.get(id)?.returns,
        wide_return: false,
        widths: &unit.widths,
    }
    .startup(&targets.slots)?;
    if guard.is_some() {
        return Err(Bad);
    }
    Ok(ops)
}

// namespace validates strict method-id order, including every row that
// will not be linked. Equal class IDs therefore occupy one exact interval.
fn method_range(methods: &[Ref], owner: usize) -> core::ops::Range<usize> {
    let start = methods.partition_point(|m| m.class < owner);
    let count = methods[start..].partition_point(|m| m.class == owner);
    start..start + count
}

fn method_groups(
    unit: &Tables<'_>,
    matches: impl Fn(usize, &str) -> bool,
) -> Vec<core::ops::Range<usize>> {
    unit.types
        .iter()
        .enumerate()
        .filter(|&(id, &name)| matches(id, &unit.strings[name]))
        .map(|(id, _)| method_range(&unit.methods, id))
        .collect()
}

// Retain the original table indices while resolving only the owners that
// may participate. Unselected method ids keep the uncallable Initializer
// target. Sizes are independent of the normal installation budgets.
fn namespace<'a>(bytes: &'a [u8], factory: &str, chain: &[&StartupClass]) -> Result<Tables<'a>> {
    let d = File(bytes);
    let mut work = SYMBOL_BYTES;
    let mut symbols = Symbols::checked(&d, &mut work)?;
    if symbols.strings.count > 32768
        || symbols.types.count > 8192
        || symbols.protos.count > 8192
        || symbols.methods.count > MAX_METHOD_IDS
    {
        return Err(Error::Limit);
    }
    let mut strings = Vec::with_capacity(symbols.strings.count);
    strings.resize_with(symbols.strings.count, String::new);
    let mut types = Vec::with_capacity(symbols.types.count);
    for i in 0..symbols.types.count {
        let string = d.word(symbols.types.at(i)?)?;
        if types.last().is_some_and(|&prev| prev >= string) {
            return Err(Bad);
        }
        let name = symbols.ty(i)?;
        type_letter(&name, true)?;
        strings[string] = name;
        types.push(string);
    }
    let mut unique: Vec<_> = types.iter().map(|&i| strings[i].as_str()).collect();
    unique.sort_unstable();
    if unique.windows(2).any(|w| w[0] == w[1]) {
        return Err(Bad);
    }
    drop(unique);
    let mut methods = Vec::with_capacity(symbols.methods.count);
    let mut protos = Vec::new();
    protos.resize_with(symbols.protos.count, || Proto {
        descriptor: String::new(),
        count: 0,
    });
    let mut prev = None;
    let mut selected = BTreeSet::new();
    let mut current = None;
    let mut eligible = false;
    // Check the entire eight-byte method_id_item table before reading its
    // rows. Name and prototype references still have independent checks.
    let bytes = symbols.methods.count.checked_mul(8).ok_or(Bad)?;
    let rows = d.at(symbols.methods.start, bytes)?.as_chunks::<8>().0;
    for (id, row) in rows.iter().enumerate() {
        let class = usize::from(u16::from_le_bytes([row[0], row[1]]));
        let signature = usize::from(u16::from_le_bytes([row[2], row[3]]));
        let name = u32::from_le_bytes([row[4], row[5], row[6], row[7]]) as usize;
        symbols.strings.at(name)?;
        symbols.protos.at(signature)?;
        let key = (class, name, signature);
        if prev.is_some_and(|prev| prev >= key) {
            return Err(Bad);
        }
        prev = Some(key);
        if current != Some(class) {
            let owner = &strings[*types.get(class).ok_or(Bad)?];
            eligible = owner == factory
                || matches!(owner.as_str(), FACTORY | APPLICATION)
                || chain.iter().any(|e| e.owner == *owner);
            current = Some(class);
        }
        if eligible {
            let (member, proto) = symbols.signature(symbols.methods.at(id)?)?;
            if !selected.insert((class, member.clone(), proto.descriptor.clone())) {
                return Err(Bad);
            }
            strings[name] = member;
            protos[signature] = proto;
        }
        methods.push(Ref {
            class,
            name,
            signature,
        });
    }
    let widths = vec![Widths::default(); protos.len()];
    Ok(Tables {
        d,
        strings,
        types,
        protos,
        widths,
        methods,
    })
}

fn select_fields(unit: &Tables<'_>, at: usize, slots: &mut Vec<Slot>) -> Result<()> {
    let d = &unit.d;
    if d.word(at + 28)? != 0 {
        return Err(Error::Framework);
    }
    let owner = d.word(at)?;
    let mut data = d.data(d.word(at + 24)?, 1)?;
    let count = d.leb(&mut data)?;
    if count > MAX_SLOTS - slots.len() || d.leb(&mut data)? != 0 {
        return Err(Error::Limit);
    }
    d.leb(&mut data)?;
    d.leb(&mut data)?;
    let mut field = 0;
    let table = Table::read(d, 80, 8)?;
    let mut work = TEXT;
    let mut symbols = Symbols::checked(d, &mut work)?;
    for i in 0..count {
        field = next_id(d, &mut data, field, i)?;
        let row = table.at(field)?;
        let access = d.leb(&mut data)?;
        if d.u16(row)? != owner || !matches!(access & !0x40, 8..=10 | 12) {
            return Err(Error::Framework);
        }
        let name = symbols.symbol(d.word(row + 4)?)?;
        if !callback_name(&name) || slots.iter().any(|s| s.owner == owner && s.name == name) {
            return Err(Error::Framework);
        }
        let value = match unit.class(d.u16(row + 2)?)? {
            "Z" => StaticValue::Boolean(false),
            "I" => StaticValue::Int(0),
            "J" => StaticValue::Long(0),
            s if type_letter(s, false)? == b'L' => StaticValue::Null,
            _ => return Err(Error::Framework),
        };
        slots.push(Slot {
            owner,
            field: u16::try_from(field).map_err(|_| Bad)?,
            name,
            value,
        });
    }
    Ok(())
}
