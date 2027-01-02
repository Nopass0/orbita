mod api;
#[cfg(any(test, feature = "stream-launch"))]
pub(crate) use api::bootstrap;
mod application;
mod arrays;
#[cfg(any(unix, windows))]
pub use api::AndroidApi;
pub use api::{
    ActivityLinks, ArrayCall, ArrayLinks, ArrayMethod, ClassLocation, ConstructorLink, DexClass,
    DexIndex, DexMethod, InitialField, ModuleClass, ModuleLink, ProviderCode, SignedClassPath,
    SignedModules, SignedStartup, StartupClass,
};
pub(crate) use application::Application;
mod fragments;
pub(super) use fragments::fragment_import;
pub(crate) use fragments::{Fragment, FragmentOp};
mod factory;
pub(crate) use factory::{Component, Factory};
pub(super) use factory::{FACTORY, factory_import};
mod provider;
pub(crate) use provider::Provider;
pub(super) use provider::{PROVIDER, provider_import};
mod checksum;
mod classes;
mod clicks;
mod constants;
pub(super) mod fields;
mod inheritance;
mod instances;
pub(super) mod io;
mod link;
pub(super) mod monitor;
mod registry;
mod resource_ids;
mod settings;
use super::*;
use Error::Dex as Bad;
use alloc::{
    collections::{BTreeMap, BTreeSet},
    format,
};
pub(crate) use link::SECTIONS;
use sha1::{Digest, Sha1};

struct File<'a>(&'a [u8]);
impl<'a> File<'a> {
    fn at(&self, p: usize, n: usize) -> Result<&'a [u8]> {
        self.0.get(p..p.checked_add(n).ok_or(Bad)?).ok_or(Bad)
    }
    fn u16(&self, p: usize) -> Result<usize> {
        let b = self.at(p, 2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]) as usize)
    }
    fn word(&self, p: usize) -> Result<usize> {
        let b = self.at(p, 4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    }
    fn leb(&self, p: &mut usize) -> Result<usize> {
        let mut value = 0;
        for shift in [0, 7, 14, 21, 28] {
            let byte = *self.0.get(*p).ok_or(Bad)? as usize;
            if shift == 28 && byte >= 16 {
                return Err(Bad);
            }
            *p += 1;
            value |= (byte & 127) << shift;
            if byte < 128 {
                return Ok(value);
            }
        }
        Err(Bad)
    }
    fn section(
        &self,
        p: usize,
        width: usize,
        limit: usize,
    ) -> Result<core::iter::StepBy<core::ops::Range<usize>>> {
        let count = self.word(p)?;
        if count > limit {
            return Err(Error::Limit);
        }
        let start = self.word(p + 4)?;
        if (count == 0 && start != 0) || (count > 0 && (start < 112 || start % 4 != 0)) {
            return Err(Bad);
        }
        self.at(start, count * width)?;
        Ok((start..start + count * width).step_by(width))
    }
    fn data(&self, p: usize, align: usize) -> Result<usize> {
        if p < self.word(108)? || p >= self.0.len() || !p.is_multiple_of(align) {
            return Err(Bad);
        }
        Ok(p)
    }
    fn string(&self, offset: usize) -> Result<String> {
        self.bounded_string(offset, 1024)
    }
    fn bounded_string(&self, offset: usize, limit: usize) -> Result<String> {
        let mut p = self.data(offset, 1)?;
        let units = self.leb(&mut p)?;
        if units > limit {
            return Err(Error::Limit);
        }
        // Every modified UTF-8 code unit consumes at least one byte. If
        // the terminator is already there, only nonzero ASCII is valid.
        // The encoded NUL and surrogate pairs take the general path.
        let prefix = self.at(p, units + 1)?;
        if prefix[units] == 0 {
            let raw = &prefix[..units];
            if !raw.is_ascii() || raw.contains(&0) {
                return Err(Bad);
            }
            return Ok(core::str::from_utf8(raw).map_err(|_| Bad)?.into());
        }
        // Dalvik modified UTF-8 stores UTF-16 surrogate units separately.
        let mut chars = Vec::with_capacity(units);
        for _ in 0..units {
            let b = *self.0.get(p).ok_or(Bad)?;
            p += 1;
            let continuation = |index| -> Result<u16> {
                match self.0.get(index) {
                    Some(&(b @ 0x80..=0xbf)) => Ok(u16::from(b & 63)),
                    _ => Err(Bad),
                }
            };
            let ch = match b {
                1..=127 => u16::from(b),
                0xc0..=0xdf => {
                    let ch = (u16::from(b & 31) << 6) | continuation(p)?;
                    p += 1;
                    if ch < 128 && ch != 0 {
                        return Err(Bad);
                    }
                    ch
                }
                0xe0..=0xef => {
                    let ch =
                        (u16::from(b & 15) << 12) | (continuation(p)? << 6) | continuation(p + 1)?;
                    p += 2;
                    if ch < 2048 {
                        return Err(Bad);
                    }
                    ch
                }
                _ => return Err(Bad),
            };
            chars.push(ch);
        }
        if self.0.get(p) != Some(&0) {
            return Err(Bad);
        }
        String::from_utf16(&chars).map_err(|_| Bad)
    }
    fn check_header(&self, limit: usize) -> Result<()> {
        let bytes = self.0;
        if bytes.len() < 112
            || bytes.len() > limit
            || !bytes.starts_with(b"dex\n")
            || self.word(32)? != bytes.len()
            || self.word(36)? != 112
            || self.word(40)? != 0x12345678
            || self.word(108)?.checked_add(self.word(104)?) != Some(bytes.len())
            || self.word(108)? < 112
            || self.word(108)? % 4 != 0
        {
            return Err(Bad);
        }
        if !supported_version(&bytes[4..8]) {
            return Err(Error::Version);
        }
        // These two Android file-format checks detect corruption. Publisher
        // trust is independent and is never inferred from a DEX checksum.
        if checksum::adler(&bytes[12..]) != self.word(8)? as u32
            || Sha1::digest(&bytes[32..])[..] != bytes[12..32]
        {
            return Err(Error::Integrity);
        }
        if self.word(96)? == 0 || self.word(44)? != 0 || self.word(48)? != 0 {
            return Err(Error::Version);
        }
        Ok(())
    }

    fn check(&self, budget: &mut link::Budget) -> Result<()> {
        self.check_header(crate::DEX_LIMIT)?;
        let mut end = 112;
        for (i, (pos, width, limit)) in link::SECTIONS.into_iter().enumerate() {
            budget.charge(i, self.word(pos)?)?;
            let mut r = self.section(pos, width, limit)?;
            if let Some(start) = r.next() {
                if start < end {
                    return Err(Bad);
                }
                end = start + (r.len() + 1) * width;
            }
        }
        if end > self.word(108)? {
            return Err(Bad);
        }
        self.data(self.word(52)?, 4)?;
        Ok(())
    }
}

struct Body {
    code: usize,
    access: usize,
    bootstrap: Option<application::Scope>,
}

struct Tables<'a> {
    d: File<'a>,
    strings: Vec<String>,
    types: Vec<usize>,
    protos: Vec<Proto>,
    widths: Vec<Widths>,
    methods: Vec<Ref>,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Startup<'a> {
    pub application: Option<&'a str>,
    pub factory: Option<&'a str>,
    pub provider: Option<&'a str>,
}

impl Program {
    #[cfg(test)]
    pub(crate) fn parse(files: &[Vec<u8>], launcher: &str, activities: &[String]) -> Result<Self> {
        Self::parse_package(files, launcher, activities, &[], "", None)
    }

    #[cfg(test)]
    pub(crate) fn parse_package(
        files: &[impl AsRef<[u8]>],
        launcher: &str,
        activities: &[String],
        changes: &[u32],
        package: &str,
        application: Option<&str>,
    ) -> Result<Self> {
        Self::parse_manifest(
            files,
            launcher,
            activities,
            changes,
            package,
            Startup {
                application,
                ..Default::default()
            },
        )
    }

    pub(crate) fn parse_manifest(
        files: &[impl AsRef<[u8]>],
        launcher: &str,
        activities: &[String],
        changes: &[u32],
        package: &str,
        startup: Startup<'_>,
    ) -> Result<Self> {
        if !(1..=crate::DEX_NAMES.len()).contains(&files.len()) {
            return Err(Error::Multidex);
        }
        let mut budget = link::Budget::default();
        let mut tables = Vec::with_capacity(files.len());
        let mut symbols = Vec::with_capacity(files.len());
        let mut remaining = crate::DEX_LIMIT;
        for bytes in files {
            let bytes = bytes.as_ref();
            remaining = remaining.checked_sub(bytes.len()).ok_or(Error::Limit)?;
            tables.push(Tables::read(bytes, &mut budget)?);
        }
        // A superclass can be declared in a later file. Check all local
        // tables before looking up its descriptor anywhere in the package.
        let hierarchy = inheritance::Hierarchy::package(&tables, launcher, activities, startup)?;
        let Startup {
            application,
            factory,
            provider,
        } = startup;
        let mut links = link::Links::default();
        for unit in &tables {
            let syms = classes::read(unit, &hierarchy, package)?;
            let module = links.declare(unit, &syms)?;
            symbols.push((module, syms));
        }
        links.definitions = hierarchy.definitions;
        let mut app = hierarchy.application;
        let mut out = Self {
            #[cfg(any(
                test,
                target_os = "uefi",
                all(target_os = "none", target_arch = "aarch64")
            ))]
            image: None,
            device: Default::default(),
            zone: Default::default(),
            zone_lookup: None,
            viewport: None,
            custom_view: None,
            drawing_font: None,
            battery: None,
            vibration_declared: false,
            vibrator: None,
            sensor_source: None,
            network: None,
            network_access: false,
            browser_callback: None,
            target_before_28: false,
            arrays: Vec::new(),
            doubles: Vec::new(),
            entry: usize::MAX,
            factory: None,
            provider: None,
            fragment: None,
            fragment_name: None,
            application: None,
            screens: BTreeMap::new(),
            screen_names: None,
            loader_names: None,
            xml_clicks: BTreeMap::new(),
            persistent: false,
            reads_source: false,
            #[cfg(feature = "storage")]
            source: None,
            requires_internet: false,
            camera_declared: false,
            notices_declared: false,
            web_alert: None,
            package_name: package.into(),
            catalog: Vec::new(),
            reads_catalog: false,
            reads_owner: false,
            install_declared: false,
            listeners: BTreeMap::new(),
            strings: Vec::new(),
            fields: Vec::new(),
            methods: Vec::new(),
            data_initializers: BTreeMap::new(),
            array_inputs: BTreeMap::new(),
            resources: Default::default(),
        };
        let mut string_base = 0;
        for (unit, syms) in tables.iter().zip(symbols) {
            unit.compile(syms, &links, &mut out, string_base, &mut budget, &mut app)?;
            string_base += unit.strings.len();
        }
        // Share the literal's checked binary-name slot with the live loader.
        out.loader_names = links.finish_names(out.loader_names.is_some());
        instances::chains(links.members.values().map(|t| t.call), &out.methods)?;
        out.application = app.finish(&mut out.methods, &links)?;
        if application != out.application.as_ref().map(|app| app.name.as_str()) {
            return Err(Error::Framework);
        }
        if factory.is_some() != out.factory.is_some()
            || provider != out.provider.as_ref().map(|p| p.name.as_str())
        {
            return Err(Error::Framework);
        }
        let attach_steps = provider::authority::verify(
            out.provider.as_ref().and_then(|p| p.attach),
            &out.methods,
            &links.registry,
        )?;
        // Include the whole factory prologue in the short bootstrap's
        // shared fuel bound. No helper may be counted once and called twice.
        if let Some(app) = &mut out.application {
            let method = |id: usize| out.methods.get(id).and_then(Option::as_ref).ok_or(Bad);
            if let Some(provider) = &out.provider {
                app.steps += method(provider.init)?.ops.len()
                    + method(provider.create)?.ops.len()
                    + attach_steps;
                if let Some(id) = provider.clinit {
                    let init = &method(id)?.ops;
                    app.steps += init.len();
                    // The record constructor and the predicate are bounded,
                    // forward-only and have no further APK-local callees.
                    for op in init.iter().chain(&method(provider.create)?.ops) {
                        if let Op::RecordInit { method: slot, .. }
                        | Op::Invoke {
                            target: Call::Instance(_, slot, _),
                            ..
                        } = op
                        {
                            app.steps += method(usize::from(*slot))?.ops.len();
                        }
                    }
                }
            }
            if let Some(factory) = &out.factory {
                app.steps += method(factory.init)?.ops.len();
                for id in [
                    factory.application,
                    out.provider.as_ref().and(factory.provider),
                ]
                .into_iter()
                .flatten()
                {
                    let body = method(id)?;
                    app.steps += body.ops.len();
                    for op in &body.ops {
                        if let Op::Invoke {
                            target: Call::FactoryHelper(id),
                            ..
                        } = op
                        {
                            app.steps += method(*id)?.ops.len();
                        }
                    }
                }
            }
        }
        if out.factory.as_ref().is_some_and(|f| f.activity.is_some()) {
            out.screen_names.get_or_insert_with(BTreeMap::new);
        }
        if out.entry == usize::MAX {
            return Err(Error::Launcher);
        }
        // Bind to each resolved class. An alias or another class with a
        // handler cannot lend its configChanges declaration to this screen.
        for (&descriptor, &id) in &links.screens {
            let screen = out.screens.get_mut(&id).ok_or(Bad)?;
            let name = descriptor
                .strip_prefix('L')
                .and_then(|s| s.strip_suffix(';'))
                .ok_or(Bad)?
                .replace('/', ".");
            screen.manifest_slot = activities.iter().position(|a| a == &name);
            if screen.configuration.is_some() {
                let slot = screen.manifest_slot.ok_or(Bad)?;
                screen.changes = changes.get(slot).copied().unwrap_or(0);
            }
            if let Some(names) = &mut out.screen_names {
                names.insert(id, name);
            }
        }
        drop(links);
        out.strings.reserve_exact(string_base);
        for unit in tables {
            out.strings.extend(unit.strings);
        }
        #[cfg(any(
            test,
            target_os = "uefi",
            all(target_os = "none", target_arch = "aarch64")
        ))]
        {
            out.image = Some(crate::native::Image::compile(&out.methods)?);
        }
        Ok(out)
    }
}

impl<'a> Tables<'a> {
    fn read(bytes: &'a [u8], budget: &mut link::Budget) -> Result<Self> {
        let d = File(bytes);
        d.check(budget)?;
        let mut strings = Vec::new();
        for p in d.section(56, 4, 2048)? {
            let s = d.string(d.word(p)?)?;
            budget.text += s.len();
            if budget.text > 256 * 1024 {
                return Err(Error::Limit);
            }
            strings.push(s);
        }
        let string = |i: usize| strings.get(i).map(String::as_str).ok_or(Bad);
        let mut types = Vec::new();
        let mut indices = Vec::new();
        for p in d.section(64, 4, SECTIONS[1].2)? {
            let index = d.word(p)?;
            let descriptor = string(index)?;
            if descriptor.is_empty()
                || descriptor.len() > 256
                || descriptor.chars().any(char::is_control)
            {
                return Err(Bad);
            }
            types.push(descriptor);
            indices.push(index);
        }
        let class = |i: usize| types.get(i).copied().ok_or(Bad);
        let mut protos = Vec::new();
        let mut widths = Vec::new();
        for p in d.section(72, 12, SECTIONS[2].2)? {
            let shorty = string(d.word(p)?)?.as_bytes();
            let result = class(d.word(p + 4)?)?;
            if shorty.first() != Some(&api::type_letter(result, true)?) {
                return Err(Bad);
            }
            let mut descriptor = String::from("(");
            let mut count = 0;
            let mut width = Widths::new(result);
            let mut parameters = 0;
            let start = d.word(p + 8)?;
            if start != 0 {
                let at = d.data(start, 4)?;
                parameters = d.word(at)?;
                if parameters > 7 || (parameters > 5 && result != "V") {
                    return Err(Error::Version);
                }
                for i in 0..parameters {
                    let ty = class(d.u16(at + 4 + i * 2)?)?;
                    if shorty.get(i + 1) != Some(&api::type_letter(ty, false)?) {
                        return Err(Bad);
                    }
                    // Extended Canvas overloads consist of single-word
                    // arguments only. Do not widen the application ABI.
                    if parameters > 5 {
                        if !graphics::extended_argument(parameters, i, ty) {
                            return Err(Error::Version);
                        }
                        count += 1;
                    } else {
                        count = width.argument(count, ty)?;
                    }
                    descriptor.push_str(ty);
                }
            }
            descriptor.push(')');
            descriptor.push_str(result);
            if count > 5 && parameters <= 5 && descriptor != "(JJJ)V" {
                return Err(Error::Version);
            }
            if shorty.len() != parameters + 1 {
                return Err(Bad);
            }
            widths.push(width);
            if descriptor.len() > 512 {
                return Err(Error::Limit);
            }
            protos.push(Proto { descriptor, count });
        }
        let mut methods = Vec::new();
        for p in d.section(88, 8, SECTIONS[4].2)? {
            let m = Ref {
                class: d.u16(p)?,
                name: d.word(p + 4)?,
                signature: d.u16(p + 2)?,
            };
            class(m.class)?;
            string(m.name)?;
            protos.get(m.signature).ok_or(Bad)?;
            methods.push(m);
        }

        Ok(Self {
            d,
            strings,
            types: indices,
            protos,
            widths,
            methods,
        })
    }

    fn class(&self, id: usize) -> Result<&str> {
        Ok(self.strings[*self.types.get(id).ok_or(Bad)?].as_str())
    }

    fn type_names(&self) -> Vec<&str> {
        self.types
            .iter()
            .map(|&i| self.strings[i].as_str())
            .collect()
    }

    fn compile(
        &self,
        (module, symbols): (registry::Module, classes::Symbols),
        links: &link::Links<'_>,
        out: &mut Program,
        string_base: usize,
        budget: &mut link::Budget,
        app: &mut application::Chain<'_>,
    ) -> Result<()> {
        let Self {
            d,
            strings,
            types: _,
            protos,
            widths,
            methods,
        } = self;
        let types = self.type_names();
        let string = |i: usize| strings.get(i).map(String::as_str).ok_or(Bad);
        let class = |i: usize| types.get(i).copied().ok_or(Bad);
        let classes::Symbols {
            custom,
            lineage,
            factory,
            provider,
            fragment,
            owner,
            client,
            listeners,
            selections,
            fields,
            base_fields: _,
            public_contexts: _,
            settings,
            data,
            instances: _,
            resource_ids: _,
            resource_inits,
            mut bodies,
            mut screens,
            field_owners,
        } = symbols;
        let (mut fields, inherited) = links.resolve_fields(self, fields, out.fields.len())?;
        let screen_ids: BTreeMap<usize, usize> = types
            .iter()
            .enumerate()
            .filter_map(|(i, name)| links.screens.get(*name).map(|&id| (i, id)))
            .collect();
        if owner != usize::MAX {
            out.entry = screen_ids[&owner];
        }
        let method_base = out.methods.len();
        if let Some(definition) = &custom {
            if owner == usize::MAX || links.screens.len() != 1 || out.custom_view.is_some() {
                return Err(Error::Framework);
            }
            out.custom_view = Some(definition.bind(method_base, out.fields.len())?);
        }
        if let Some(definition) = &fragment {
            if owner == usize::MAX || links.screens.len() != 1 || out.fragment.is_some() {
                return Err(Error::Framework);
            }
            let buttons = listeners.values().any(|h| h.kind == ListenerKind::Document);
            out.fragment = Some(definition.bind(method_base, buttons)?);
            let name = class(definition.owner)?;
            out.fragment_name = Some(name[1..name.len() - 1].replace('/', "."));
        }
        let mut imports =
            links
                .registry
                .imports(module, method_base, types.len(), methods.len())?;
        if let Some(definition) = &factory
            && out.factory.replace(definition.bind(method_base)?).is_some()
        {
            return Err(Error::Framework);
        }
        if let Some(definition) = &provider
            && out
                .provider
                .replace(definition.bind(self, method_base)?)
                .is_some()
        {
            return Err(Error::Framework);
        }
        let bases = link::Bases {
            fields: out.fields.len() as u16,
            strings: string_base as u16,
            arrays: out.arrays.len() as u8,
        };
        let mut handlers = listeners;
        for (&id, listener) in &mut handlers {
            let total = field_owners.iter().filter(|&&i| i == id).count();
            listener.capture_count(total)?;
            if !listener.kind.screen() {
                let settings = listener.kind == ListenerKind::Preference;
                if listener.fields != 1
                    || fragment.as_ref().map(|page| (page.owner, page.settings))
                        != Some((listener.owner, settings))
                {
                    return Err(Error::Framework);
                }
            } else if !screens.contains_key(&listener.owner) {
                return Err(Error::Framework);
            }
        }
        let mut targets = Vec::new();
        let mut clinit = None;
        let mut chrome = web::Client::default();
        let mut activity_result = None;
        if client.is_some() && owner == usize::MAX {
            return Err(Error::Framework);
        }
        let mut app_ids = BTreeSet::new();
        for (i, m) in methods.iter().enumerate() {
            let name = string(m.name)?;
            let proto = &protos[m.signature];
            let owner_name = class(m.class)?;
            if proto.count > 5
                && !(name == "<init>" && proto.descriptor == "(JJJ)V"
                    && links.instances.contains_key(owner_name))
                && graphics::resolve(owner_name, name, proto).is_none()
            {
                return Err(Error::Version);
            }
            if let Some(base) = selections.get(&m.class) {
                targets.push(base.target(i)?);
                continue;
            }
            if let Some(definition) = &custom
                && let Some(target) = definition.target(i, m, owner_name, name, proto, method_base)?
            {
                targets.push(target);
                continue;
            }
            if let Some(definition) = &fragment
                && m.class == definition.owner
            {
                targets.push(definition.target(i, name, proto)?);
                continue;
            }
            if let Some(definition) = &factory
                && m.class == definition.owner
            {
                targets.push(definition.target(i, method_base)?);
                continue;
            }
            if let Some(definition) = &provider
                && m.class == definition.owner
            {
                targets.push(definition.target(i, name, proto)?);
                continue;
            }
            if app.contains(owner_name) {
                // One symbolic method has one slot per DEX, independent
                // of whether it names a declaration or an inherited call.
                if !app_ids.insert((owner_name, name, proto.descriptor.as_str())) {
                    return Err(Bad);
                }
                targets.push(if let Some(body) = bodies.get(&i) {
                    app.declare(owner_name, method_base + i, name, proto, body.access)?
                } else {
                    application::context(name, proto)?
                });
                continue;
            }
            if links.instances.contains_key(owner_name) {
                let key = (owner_name, name, proto.descriptor.as_str());
                let &target = links.members.get(&key).ok_or(Error::Framework)?;
                let Call::Instance(_, slot, _) = target.call else {
                    return Err(Bad);
                };
                let slot = usize::from(slot);
                if bodies.contains_key(&i) {
                    if slot != method_base + i {
                        return Err(Bad);
                    }
                } else if (method_base..method_base + methods.len()).contains(&slot) {
                    return Err(Bad);
                }
                targets.push(target);
                continue;
            }
            let Some(body) = bodies.get(&i) else {
                let key = (class(m.class)?, name, proto.descriptor.as_str());
                if let Some(definition) = imports.resolve(m.class, i, key)? {
                    let is_static = definition.kind == registry::Kind::Helper;
                    targets.push(Target {
                        call: Call::Local(definition.site.slot),
                        argc: proto.count + u8::from(!is_static),
                        is_static,
                        returns: is_static && !proto.descriptor.ends_with(")V"),
                    });
                    continue;
                }
                if name == "onCreate"
                    && proto.descriptor == BUNDLE
                    && let Some(call) = links.inherited_create(key.0)
                {
                    // The reference names the immediate base. Its inherited
                    // body may be in this DEX, even in a different class.
                    targets.push(Target {
                        call,
                        argc: 2,
                        is_static: false,
                        returns: false,
                    });
                    continue;
                }
                let target = Target::framework(
                    class(m.class)?,
                    screens.contains_key(&m.class) || lineage.is_base(m.class),
                    name,
                    proto,
                )?;
                if let Call::Fragment(op) = target.call
                    && fragment.as_ref().is_none_or(|f| !f.permits(owner_name, op))
                {
                    return Err(Error::Framework);
                }
                if target.call == Call::LoadClass {
                    out.loader_names.get_or_insert_with(Vec::new);
                }
                if matches!(target.call, Call::ClassName | Call::LoadClass) {
                    out.screen_names.get_or_insert_with(BTreeMap::new);
                }
                targets.push(target);
                continue;
            };
            if let Some(listener) = handlers.get_mut(&m.class) {
                let call = listener.declare(name, proto, body.access, method_base + i)?;
                targets.push(Target {
                    call,
                    is_static: body.access & 8 != 0,
                    argc: proto.count + u8::from(body.access & 8 == 0),
                    returns: listener.kind == ListenerKind::Preference && call == Call::Initializer,
                });
                continue;
            }
            let is_static = body.access & 8 != 0;
            if Some(m.class) == client {
                chrome.declare(name, &proto.descriptor, class(owner)?, body.access, i)?;
            } else if client.is_some()
                && m.class == owner
                && name == "onActivityResult"
                && proto.descriptor == web::RESULT
                && (is_static || activity_result.replace(i).is_some())
            {
                return Err(Error::Framework);
            }
            let argc = proto.count + u8::from(!is_static);
            // XML cannot name private, static, synthetic or framework
            // methods. Resolve only public void callbacks in this Activity
            // that accept precisely one android.view.View parameter.
            if body.access & (0x1000 | 0x40 | 15) == 1
                && proto.descriptor == ONE_VIEW
                && callback_name(name)
                && let Some(screen) = screens.get_mut(&m.class)
                && screen
                    .xml_clicks
                    .insert(name.into(), method_base + i)
                    .is_some()
            {
                return Err(Bad);
            }
            let handler = screens.get_mut(&m.class);
            let list_handler = handler.as_ref().is_some_and(|h| h.list)
                && name == "onListItemClick"
                && proto.descriptor == LIST_HANDLER;
            let item_handler = proto.descriptor == ITEM_HANDLER
                && handler.as_ref().is_some_and(|h| {
                    h.has_selected && name == "onItemSelected"
                        || h.has_item && name == "onItemClick"
                });
            if resource_inits.contains(&i)
                || data.get(&m.class).is_some_and(|h| h.init == i || name == "<init>")
                || settings.is_some_and(|id| methods[id].class == m.class)
            {
                // Neither the settings holder nor its empty constructor
                // provides an invoke target. Only a linked read can enter it.
                targets.push(Target {
                    call: Call::Initializer,
                    argc,
                    is_static,
                    returns: false,
                });
                continue;
            }
            let static_literals = name == "<clinit>";
            if (argc > 5 && !list_handler && !item_handler)
                || (static_literals
                    && (handler.is_none()
                        || !is_static
                        || proto.descriptor != "()V"
                        || clinit.replace(i).is_some()))
            {
                return Err(Error::Version);
            }
            // Android dispatches these methods. In particular, an invoke
            // must never be able to fabricate a user-granted result.
            let key_callback = handler.is_some()
                && matches!(name, "onKeyDown" | "onKeyUp")
                && proto.descriptor == keys::CALLBACK;
            let phase = Phase::from_method(name, &proto.descriptor).filter(|_| handler.is_some());
            let sensor_callback = sensors::callback(name, &proto.descriptor)
                .filter(|_| handler.as_ref().is_some_and(|h| h.has_sensors));
            let config_callback = handler.is_some()
                && name == "onConfigurationChanged"
                && proto.descriptor == display::CALLBACK;
            let preference_callback = handler.as_ref().is_some_and(|h| h.has_preferences)
                && name == "onSharedPreferenceChanged"
                && proto.descriptor == preferences::CALLBACK;
            if (key_callback || config_callback || preference_callback || sensor_callback.is_some())
                && body.access & 7 != 1
            {
                return Err(Error::Framework);
            }
            let camera_callback = handler.is_some()
                && matches!(
                    (name, proto.descriptor.as_str()),
                    ("onRequestPermissionsResult", camera::PERMISSIONS)
                        | ("onActivityResult", web::RESULT)
                );
            if (phase.is_some() || camera_callback) && !matches!(body.access & 7, 1 | 4) {
                return Err(Error::Framework);
            }
            let special = handler.and_then(|h| match (name, proto.descriptor.as_str()) {
                ("<init>", "()V") => Some(&mut h.init),
                ("onCreate", BUNDLE) => Some(&mut h.create),
                _ if let Some(event) = phase => Some(&mut h.phases[event as usize]),
                ("onConfigurationChanged", display::CALLBACK) => Some(&mut h.configuration),
                _ if preference_callback => Some(&mut h.preference_change),
                _ if let Some(index) = sensor_callback => Some(&mut h.sensor_callbacks[index]),
                ("onKeyDown", keys::CALLBACK) => Some(&mut h.key_handlers[0]),
                ("onKeyUp", keys::CALLBACK) => Some(&mut h.key_handlers[1]),
                ("onRequestPermissionsResult", camera::PERMISSIONS) => {
                    Some(&mut h.permission_result)
                }
                ("onActivityResult", web::RESULT) if client.is_none() => {
                    Some(&mut h.activity_result)
                }
                _ if list_handler => Some(&mut h.list_click),
                ("onItemClick", ITEM_HANDLER) if h.has_item => Some(&mut h.item_click),
                ("onItemSelected", ITEM_HANDLER) if h.has_selected => Some(&mut h.selected),
                ("onNothingSelected", "(Landroid/widget/AdapterView;)V") if h.has_selected => {
                    Some(&mut h.nothing)
                }
                ("onCheckedChanged", CHANGE_RADIO) if h.has_radio => Some(&mut h.radio),
                ("onStartTrackingTouch", TRACK_SEEK) if h.has_seek => Some(&mut h.seek[0]),
                ("onProgressChanged", CHANGE_SEEK) if h.has_seek => Some(&mut h.seek[1]),
                ("onStopTrackingTouch", TRACK_SEEK) if h.has_seek => Some(&mut h.seek[2]),
                ("beforeTextChanged", CHANGE_TEXT) if h.has_watcher => Some(&mut h.watcher[0]),
                ("onTextChanged", CHANGE_TEXT) if h.has_watcher => Some(&mut h.watcher[1]),
                ("afterTextChanged", "(Landroid/text/Editable;)V") if h.has_watcher => {
                    Some(&mut h.watcher[2])
                }
                ("onClick", ONE_VIEW) if h.has_click => Some(&mut h.click),
                ("onCheckedChanged", ONE_CHANGE) if h.has_change => Some(&mut h.change),
                ("onDrag", "(Landroid/view/View;Landroid/view/DragEvent;)Z") if h.has_drag => {
                    Some(&mut h.drag)
                }
                ("onLongClick", "(Landroid/view/View;)Z") if h.has_long => Some(&mut h.long_click),
                _ => None,
            });
            if let Some(role) = special
                && (is_static || role.replace(method_base + i).is_some())
            {
                return Err(Bad);
            }
            targets.push(Target {
                // Platform callbacks are dispatched only by trusted events.
                // A DEX invoke cannot manufacture a result or file grant.
                call: if static_literals
                    || key_callback
                    || config_callback
                    || phase.is_some()
                    || sensor_callback.is_some()
                    || preference_callback
                    || camera_callback
                    || [chrome.alert, chrome.chooser, activity_result].contains(&Some(i))
                {
                    Call::Initializer
                } else {
                    Call::Local(method_base + i)
                },
                argc,
                is_static,
                returns: !proto.descriptor.ends_with(")V"),
            });
        }
        if handlers.values().any(|h| !h.complete()) {
            return Err(Error::Framework);
        }
        if client.is_some() && chrome.init.is_none() {
            return Err(Error::Framework);
        }
        out.web_alert = out.web_alert.or(chrome.alert.map(|i| method_base + i));
        out.requires_internet |= targets.iter().any(|t| {
            matches!(
                t.call,
                Call::Web(WebCall::Load) | Call::Download(DownloadOp::Enqueue)
            )
        });
        let screens = screens
            .into_iter()
            .map(|(id, mut h)| {
                let clicks = core::mem::take(&mut h.xml_clicks);
                // Android dispatches the closest declaration on the same
                // instance. A bare framework callback cannot supply a UI.
                if h.create.is_none()
                    && let Some(&(parent, _)) = lineage.next.get(&id)
                    && let Some(Call::Local(target)) = links.inherited_create(class(parent)?)
                {
                    h.create = Some(target);
                }
                let screen = h.resolve()?;
                if !clicks.is_empty() && out.xml_clicks.insert(screen.init, clicks).is_some() {
                    return Err(Bad);
                }
                Ok((screen_ids[&id], screen))
            })
            .collect::<Result<BTreeMap<_, _>>>()?;
        let mut fragment_linked = fragment.is_none();
        let mut query_helpers = BTreeSet::new();
        let mut compiled: Vec<Option<Method>> = (0..methods.len()).map(|_| None).collect();
        let mut arrays = Vec::new();
        let literals = clinit.and_then(|k| bodies.remove_entry(&k));
        let first = literals.as_ref().map(|(index, body)| (index, body));
        for (&i, body) in first.into_iter().chain(&bodies) {
            let p = body.code;
            let registers = d.u16(p)?;
            let params = d.u16(p + 2)?;
            let outs = d.u16(p + 4)?;
            let count = d.word(p + 12)?;
            let tries = d.u16(p + 6)?;
            let synchronized = if tries == 2 {
                // Resolve the local class index into this DEX's linked
                // Activity. A same-numbered class in another DEX cannot
                // grant permission to enter an event-scoped monitor.
                let m = &methods[i];
                let name = string(m.name)?;
                let id = method_base + i;
                !targets[i].is_static
                    && protos[m.signature].descriptor == ONE_VIEW
                    && !resource_inits.contains(&i)
                    && clinit != Some(i)
                    && screen_ids
                        .get(&m.class)
                        .and_then(|key| screens.get(key))
                        .is_some_and(|screen| {
                            screen.click == Some(id)
                                || out
                                    .xml_clicks
                                    .get(&screen.init)
                                    .and_then(|table| table.get(name))
                                    == Some(&id)
                        })
            } else {
                false
            };
            let provider_start = provider.as_ref().is_some_and(|d| d.startup(i));
            let record_initializer = outs == 7
                && provider.as_ref().is_some_and(|d| d.static_initializer(i));
            if (tries > 1 && !synchronized)
                || outs > 8
                || (outs >= 6 && !record_initializer
                    && (resource_inits.contains(&i) || clinit == Some(i)))
                || registers > MAX_REGISTERS
            {
                return Err(Error::Version);
            }
            if targets[i].call == Call::Initializer
                && app.contains(class(methods[i].class)?)
                && (outs != 0 || tries != 0 || count > 128)
            {
                return Err(Error::Framework);
            }
            if settings == Some(i) && (outs > 3 || tries != 0 || count > settings::MAX_WORDS) {
                return Err(Error::Framework);
            }
            if params != usize::from(targets[i].argc) || params > registers || count == 0 {
                return Err(Bad);
            }
            budget.words = budget.words.checked_add(count).ok_or(Error::Limit)?;
            if budget.words > 32768 {
                return Err(Error::Limit);
            }
            if resource_inits.contains(&i) {
                // Include the full initializer in the shared code budget.
                continue;
            }
            let code = d.at(p + 16, count * 2)?;
            let fragment_result = out
                .fragment
                .is_some_and(|f| f.result == Some(method_base + i));
            let guard = if tries == 1
                && code.first() == Some(&0x69)
                && targets[i].call == Call::AppCreate
                && !targets[i].is_static
                && app.contains(class(methods[i].class)?)
                && protos[methods[i].signature].descriptor == "()V"
            {
                Some(io::Pending::context_setup(d, p + 16, count)?)
            } else if tries == 1 {
                let on_create = screens.get(&methods[i].class)
                    .is_some_and(|screen|screen.create == method_base + i);
                let mut guard = if on_create {
                    io::parse_screen(d, p + 16, count, &types)?
                } else {
                    io::parse(d, p + 16, count, &types)?
                };
                // A manifest callback may catch a private file error only
                // after super. Verify its protected stream and both returns
                // after decoding, before binding the Application chain.
                let startup_input = guard.file_io()
                    && matches!(targets[i].call, Call::AppAttach | Call::AppCreate)
                    && !targets[i].is_static
                    && app.contains(class(methods[i].class)?);
                if guard.finish() {
                    if !on_create { return Err(Error::Framework); }
                } else if guard.uri() {
                    let result = protos[methods[i].signature].descriptor.rsplit_once(')').ok_or(Bad)?.1;
                    if !matches!(targets[i].call, Call::Local(_))
                        || !matches!(result.as_bytes().first(),Some(b'L' | b'['))
                        || code.get(code.len().saturating_sub(2)) != Some(&0x11) {
                        return Err(Error::Framework);
                    }
                } else if guard.decimal() {
                    let m = &methods[i];
                    if targets[i].call != Call::AppCreate
                        || targets[i].is_static
                        || !app.contains(class(m.class)?)
                        || protos[m.signature].descriptor != "()V"
                    {
                        return Err(Error::Version);
                    }
                } else if guard.lookup()
                    && targets[i].call == Call::AppCreate
                    && !targets[i].is_static
                    && app.contains(class(methods[i].class)?)
                    && protos[methods[i].signature].descriptor == "()V"
                {
                    guard = guard.own_package()?;
                } else if guard.lookup() {
                    let m = &methods[i];
                    let result = protos[m.signature]
                        .descriptor
                        .rsplit_once(')')
                        .ok_or(Bad)?
                        .1;
                    if !screens.contains_key(&m.class)
                        || !matches!(result, catalog::INFO | catalog::APP)
                    {
                        return Err(Error::Version);
                    }
                } else if guard.dispatch()
                    || !startup_input
                        && !fragment_result
                        && !screens.values().any(|screen| {
                            [screen.drag, screen.activity_result].contains(&Some(method_base + i))
                        })
                {
                    let m = &methods[i];
                    if !screens.contains_key(&m.class)
                        || !protos[m.signature].descriptor.ends_with(")Z")
                    {
                        return Err(Error::Version);
                    }
                    // An ordinary helper may handle IOException only for
                    // app-private stream calls. Restrict it after decoding.
                    // The drag/content stream path retains its old rules.
                }
                Some(guard)
            } else {
                None
            };
            if clinit == Some(i) {
                if fields.iter().zip(&field_owners).any(|(field, &owner)| {
                    matches!(field, Field::Doubles(_) | Field::Strings(_)) && owner != methods[i].class
                }) {
                    return Err(Error::Framework);
                }
                arrays = arrays::decode(
                    code, registers, outs, &types, strings, &mut fields, &mut out.doubles,
                )?;
                continue;
            }
            let compiler = code::Compiler {
                owner: methods[i].class,
                listeners: &handlers,
                instances: &links.instances,
                method: method_base + i,
                client,
                client_init: chrome.init,
                launcher: owner,
                file_callback: [chrome.chooser, activity_result].contains(&Some(i)),
                methods,
                field_owners: &field_owners,
                inherited: Some(links.inherited.access(
                    &inherited,
                    (body.access & 8 == 0).then_some(class(methods[i].class)?),
                )),
                screens: &screen_ids,
                application: app.descriptor(),
                words: code,
                registers: registers as u8,
                outs: outs as u8,
                types: &types,
                targets: &targets,
                fields: &fields,
                strings,
                returns: targets[i].returns,
                wide_return: widths[methods[i].signature].result,
                widths,
            };
            let callback = handlers
                .get(&methods[i].class)
                .filter(|h| !h.kind.screen() && h.click == Some(method_base + i));
            let preference = callback.is_some_and(|h| h.kind == ListenerKind::Preference);
            let literal = |ty| links.literal(module, &types, class(methods[i].class)?, ty);
            let (mut ops, guard) =
                if preference || fragment.as_ref().is_some_and(|f| f.is_selection(i)) {
                    if synchronized || guard.is_some() {
                        return Err(Error::Framework);
                    }
                    compiler.selector()?
                } else if synchronized {
                    let region = monitor::parse(d, p + 16, count, registers)?;
                    compiler.linked(None, Some(region), &literal)?
                } else {
                    compiler.linked(guard, None, &literal)?
                };
            if outs >= 6 && !record_initializer
                && !ops.iter().any(|op| match op {
                    Op::Query(_) | Op::OpenWrite(_) => outs == 6,
                    Op::DrawRange(_, drawing) => drawing.range().map(usize::from) == Some(outs),
                    _ => false,
                })
            {
                return Err(Error::Version);
            }
            if let Some(g) = guard
                && matches!(g.kind, Fault::Io | Fault::Missing)
                && !fragment_result
                && !screens.values().any(|screen| {
                    [screen.drag, screen.activity_result].contains(&Some(method_base + i))
                })
                && !io::private_streams(&ops[usize::from(g.first)..usize::from(g.limit)])
            {
                return Err(Error::Version);
            }
            if let Some(listener) = handlers.get(&methods[i].class)
                && listener.class_init() == Some(method_base + i)
            {
                listener.validate_initializer(&ops, guard.is_some())?;
            }
            if let Some(definition) = &custom {
                definition.validate(i, methods[i].class, registers, params, &ops, guard.is_some())?;
            }
            provider::validate(provider.as_ref(), i, registers, code, &ops, guard.is_some())?;
            // Each supported provider startup method has a separate,
            // stricter check for its complete control flow and handles.
            if !links.instances.is_empty() && !provider_start {
                let current = &methods[i];
                let constructor = string(current.name)? == "<init>"
                    && protos[current.signature].descriptor == "()V";
                let activity = screen_ids.get(&current.class).and_then(|id| screens.get(id));
                let screen = activity.is_some() && body.access & 8 == 0;
                instances::Check {
                    target: targets[i],
                    constructor: screen && constructor,
                    creation: screen && activity.is_some_and(|s| s.create == method_base + i),
                    local_parent: lineage.next.contains_key(&current.class),
                    screen,
                    owner: current.class,
                    field_owners: &field_owners,
                    fields: &fields,
                    registers,
                    params,
                    code,
                    guarded: guard.is_some(),
                }
                .validate(&ops)?;
            }
            if let Some(holder) = data.get(&methods[i].class).filter(|h| h.init == i) {
                if tries != 0 || outs > 3 || count > constants::MAX_WORDS {
                    return Err(Error::Framework);
                }
                let marker = holder.validate(&ops, &fields)?;
                for (slot, entry) in methods.iter().enumerate() {
                    if entry.class == methods[i].class && targets[slot].is_static &&
                        matches!(targets[slot].call, Call::Local(_)) {
                        out.data_initializers.insert(method_base + slot,
                            (method_base + i, bases.fields.checked_add(marker).ok_or(Error::Limit)?));
                    }
                }
            } else if ops.iter().any(|op| matches!(op, Op::Constant {store:true,..})) {
                return Err(Error::Framework);
            }
            if settings == Some(i) {
                settings::validate(code, &ops, &fields, |field| inherited.public_context(field))?;
            } else if ops.iter().any(|op| {
                matches!(
                    op,
                    Op::SettingsContext { .. } | Op::SettingsField { store: true, .. }
                )
            }) {
                return Err(Error::Framework);
            }
            lineage.validate(self, links, i, code, registers, &ops)?;
            if app.contains(class(methods[i].class)?) {
                app.prepare_owner(
                    self,
                    i,
                    method_base + i,
                    application::owner::Input {
                        code,
                        ops: &ops,
                        fields: &fields,
                        registers,
                        guard,
                    },
                )?;
                if targets[i].call == Call::AppCreate {
                    application::bind_package(&mut ops);
                }
            }
            app.check_super(self, i, method_base + i, code, &ops)?;
            factory::validate(factory.as_ref(), i, registers, code, &ops, guard.is_some())?;
            // A typed helper stays local to the result receiver's DEX.
            // Unrelated static methods do not become document capabilities.
            if fragment.is_some()
                && body.access == 0x9
                && guard.is_none()
                && !screens.contains_key(&methods[i].class)
                && targets[i].call == Call::Local(method_base + i)
                && protos[methods[i].signature].descriptor == fragments::query::SIGNATURE
                && fragments::query::verify(&ops, registers, params, strings).is_ok()
            {
                query_helpers.insert(method_base + i);
            }
            if let Some(definition) = &fragment {
                let launcher = screens
                    .get(&out.entry)
                    .is_some_and(|s| s.create == method_base + i);
                if launcher && methods[i].class != owner {
                    return Err(Error::Framework);
                }
                if let Some(button) = callback {
                    if guard.is_some() || button.owner != definition.owner || launcher {
                        return Err(Error::Framework);
                    }
                    if preference {
                        button.preference(&ops, registers, params, &fields, strings)?;
                    } else {
                        button.document(&ops, registers, params, &fields, strings)?;
                    }
                } else if fragment_result {
                    if launcher || methods[i].class != definition.owner {
                        return Err(Error::Framework);
                    }
                    out.fragment.as_mut().ok_or(Bad)?.document_name =
                        definition.result(i, &ops, registers, params)?;
                } else {
                    definition.verify(i, launcher, &ops, registers, params, guard.is_some())?;
                }
                fragment_linked |= launcher;
            }
            bases.relocate(&mut ops, &inherited);
            if let Call::ListenerInit(id) = targets[i].call {
                let listener = handlers.get(&methods[i].class).ok_or(Bad)?;
                let binding = listener.constructor(&ops, registers, params)?;
                // A cast or mismatched capture must not convert the class
                // of the parent Activity or another typed DEX reference.
                let mut descriptor = String::from("(");
                for arg in 1..params {
                    let (field, _) = binding
                        .captures
                        .iter()
                        .find(|(_, index)| usize::from(*index) == arg)
                        .ok_or(Bad)?;
                    let local = usize::from(field.checked_sub(bases.fields).ok_or(Bad)?);
                    let at = d.word(84)? + local * 8;
                    descriptor.push_str(class(d.u16(at + 2)?)?);
                }
                descriptor.push_str(")V");
                if guard.is_some()
                    || descriptor != protos[methods[i].signature].descriptor
                    || out.listeners.insert(id, binding).is_some()
                {
                    return Err(Bad);
                }
                continue;
            }
            let inputs = widths[methods[i].signature].arrays(targets[i].is_static);
            if inputs != (0, 0, 0) && matches!(targets[i].call, Call::Local(_)) {
                out.array_inputs.insert(method_base + i, inputs);
            }
            compiled[i] = Some(Method {
                guard,
                registers: registers as u8,
                params: params as u8,
                pairs: widths[methods[i].signature].pairs(targets[i].is_static),
                ops,
            });
        }
        clicks::link(
            self,
            method_base,
            &bodies,
            &compiled,
            &handlers,
            &mut out.listeners,
        );
        if fragment.is_some()
            && let Some(helper) = out.fragment.and_then(|page| page.document_name)
            && !query_helpers.contains(&helper)
        {
            return Err(Error::Framework);
        }
        if !fragment_linked || fields.contains(&Field::Strings(None))
            || fields.contains(&Field::Doubles(None))
        {
            return Err(Error::Framework);
        }
        if out.arrays.len() + arrays.len() > 4 {
            return Err(Error::Limit);
        }
        for field in &mut fields {
            if let Field::Strings(Some(slot)) = field {
                *slot += bases.arrays;
            }
        }
        for text in arrays.iter_mut().flatten() {
            *text += bases.strings;
        }
        // An unused table entry alone must never request access to the
        // installed source. Check the same decoded sites as the catalogue.
        if fields
            .iter()
            .any(|f| matches!(f, Field::Package(Member::SourceDir)))
            || targets
                .iter()
                .any(|t| matches!(t.call, Call::Catalog(_) | Call::File(FileOp::CodePath)))
        {
            for op in compiled.iter().flatten().flat_map(|method| &method.ops) {
                match op {
                    Op::Invoke {
                        target: Call::Catalog(kind),
                        ..
                    } => {
                        out.reads_catalog |= *kind == CatalogOp::Installed || kind.lookup();
                        out.reads_owner |= matches!(kind, CatalogOp::Owner | CatalogOp::OwnPackage);
                    }
                    Op::PackageRead {
                        member: Member::SourceDir,
                        ..
                    }
                    | Op::Invoke {
                        target: Call::File(FileOp::CodePath),
                        ..
                    } => {
                        out.reads_source = true;
                    }
                    _ => {}
                }
            }
        }
        if out.fragment.is_some_and(|plan| plan.view.is_none()) {
            out.persistent = true;
        }
        out.persistent |= out.reads_source
            || targets
                .iter()
                .any(|t| matches!(t.call, Call::Preferences(_) | Call::File(_)));
        out.arrays.extend(arrays);
        out.screens.extend(screens);
        out.fields.extend(fields);
        out.methods.extend(compiled);
        Ok(())
    }
}

#[cfg(test)]
mod string_tests {
    use super::*;

    fn decode(item: &[u8]) -> Result<String> {
        let mut dex = [0; 112].to_vec();
        dex[108..112].copy_from_slice(&112u32.to_le_bytes());
        dex.extend_from_slice(item);
        File(&dex).string(112)
    }

    #[test]
    fn ascii_symbols_keep_mutf8_length_and_terminator_rules() {
        assert_eq!(decode(&[0, 0]).unwrap(), "");
        assert_eq!(
            decode(&[3, 1, 65, 127, 0, 66]).unwrap().as_bytes(),
            &[1, 65, 127]
        );
        let mut full = [0x80, 8].to_vec();
        full.resize(1026, b'x');
        full.push(0);
        assert_eq!(decode(&full).unwrap(), "x".repeat(1024));
        full[0] = 0x81;
        assert!(matches!(decode(&full), Err(Error::Limit)));
        // Encoded U+0000, a Cyrillic character and a surrogate pair.
        assert_eq!(decode(&[1, 0xc0, 0x80, 0]).unwrap().as_bytes(), &[0]);
        assert_eq!(decode(&[1, 0xd0, 0x96, 0]).unwrap(), "Ж");
        assert_eq!(
            decode(&[2, 0xed, 0xa0, 0xbd, 0xed, 0xb8, 0x80, 0]).unwrap(),
            "😀"
        );
        for bad in [
            &[0, 1, 0][..],
            &[1],
            &[1, b'a'],
            &[1, b'a', b'b', 0],
            &[2, b'a', 0, 0],
            &[2, 0xd0, 0x96, 0],
            &[1, 0, 0],
            &[1, 0xc0, 0x81, 0],
            &[1, 0xed, 0xa0, 0xbd, 0],
            &[2, 0xf0, 0x9f, 0x98, 0x80, 0],
        ] {
            assert!(matches!(decode(bad), Err(Bad)), "{bad:?}");
        }
    }
}
