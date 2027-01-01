//! A bounded projection of the first paths provider in the same signed
//! class path. Only a fresh provider experiment can map the initializer
//! and constructor. onCreate waits for the actual attachInfo override.
use super::*;
use core::fmt::Write;
#[cfg(any(test, feature = "startup-probe"))]
#[path = "provider_start/attach.rs"]
mod attach;
#[path = "provider_start/lower.rs"]
mod lower;
#[cfg(any(test, feature = "startup-probe"))]
pub(crate) use attach::{
    Cache, Discovery, DiscoveryDraft, FollowDraft, FollowKind, Following, Override, Parser, Plain,
    PlainDraft, XmlApi,
};
#[cfg(test)]
#[path = "provider_start/tests.rs"]
mod tests;

const STRING: &str = "Ljava/lang/String;";
const STRINGS: &str = "[Ljava/lang/String;";
const PATH: &str = "Ljava/io/File;";
const MAP: &str = "Ljava/util/HashMap;";
const INFO: &str = "Landroid/content/pm/ProviderInfo;";
const ATTACH: &str = "(Landroid/content/Context;Landroid/content/pm/ProviderInfo;)V";
const MAX_STRINGS: usize = 64;
const MAX_FIELDS: usize = 32;
const MAX_IMPORTS: usize = 8;
const METHOD_SLOTS: usize = 22;

fn provider_slots() -> Vec<Option<Method>> {
    let mut methods = Vec::with_capacity(METHOD_SLOTS);
    methods.resize_with(METHOD_SLOTS, || None);
    methods
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Initial {
    Null,
    Int(i32),
    Text(u16),
}

struct Field {
    name: String,
    kind: String,
    shared: bool,
    value: Initial,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Service {
    Base,
    File,
    Map,
}

impl Service {
    pub(crate) fn owner(self) -> &'static str {
        match self {
            Self::Base => PROVIDER,
            Self::File => PATH,
            Self::Map => MAP,
        }
    }
    fn signature(self) -> &'static str {
        match self {
            Self::Base | Self::Map => "()V",
            Self::File => "(Ljava/lang/String;)V",
        }
    }
}

#[derive(Default)]
struct Scope {
    fields: BTreeMap<u16, Field>,
    strings: Vec<(u32, String)>,
    external: BTreeMap<u16, Service>,
    constructors: BTreeMap<u16, Service>,
}

impl Scope {
    // Static values and const-string/jumbo use full 32-bit string IDs.
    // Only the local service handle is narrow. Never truncate a DEX ID.
    fn literal(&mut self, symbols: &mut Symbols<'_, '_>, id: u32) -> Result<u16> {
        if let Some(index) = self.strings.iter().position(|&(at, _)| at == id) {
            return u16::try_from(index).map_err(|_| Bad);
        }
        if self.strings.len() >= MAX_STRINGS {
            return Err(Error::Limit);
        }
        let value = symbols.symbol(id as usize)?;
        if !crate::xml::visible(&value, 256) {
            return Err(Bad);
        }
        let handle = self.strings.len() as u16;
        self.strings.push((id, value));
        Ok(handle)
    }

    fn encoded_string(d: &File<'_>, at: &mut usize) -> Result<u32> {
        let tag = d.at(*at, 1)?[0];
        let width = 1 + usize::from(tag >> 5);
        if tag & 31 != 0x17 || width > 4 {
            return Err(Bad);
        }
        let mut raw = [0u8; 4];
        raw[..width].copy_from_slice(d.at(*at + 1, width)?);
        *at += 1 + width;
        Ok(u32::from_le_bytes(raw))
    }

    fn fields(symbols: &mut Symbols<'_, '_>, def: usize, class: &DexClass) -> Result<Self> {
        let d = symbols.d;
        let mut out = Self::default();
        let mut at = d.word(def + 24)?;
        let mut values = d.word(def + 28)?;
        if class.static_fields + class.instance_fields > MAX_FIELDS || at == 0 {
            return Err(Error::Limit);
        }
        let encoded = if values == 0 {
            0
        } else {
            d.data(values, 1)?;
            d.leb(&mut values)?
        };
        if encoded > class.static_fields
            || d.leb(&mut at)? != class.static_fields
            || d.leb(&mut at)? != class.instance_fields
        {
            return Err(Bad);
        }
        d.leb(&mut at)?;
        d.leb(&mut at)?;
        let table = Table::read(d, 80, 8)?;
        for (shared, count) in [(true, class.static_fields), (false, class.instance_fields)] {
            let mut id = 0;
            for ordinal in 0..count {
                id = next_id(d, &mut at, id, ordinal)?;
                let row = table.at(id)?;
                let access = d.leb(&mut at)?;
                if d.u16(row)? != d.word(def)?
                    || (access & 8 != 0) != shared
                    || access & !0x1f != 0
                    || !matches!(access & 7, 0 | 1 | 2 | 4)
                {
                    return Err(Bad);
                }
                let kind = symbols.ty(d.u16(row + 2)?)?;
                let name = symbols.symbol(d.word(row + 4)?)?;
                if name.len() > 128
                    || kind.len() > 256
                    || out.fields.values().any(|f| f.name == name)
                {
                    return Err(Bad);
                }
                let default = match type_letter(&kind, false)? {
                    b'I' => Initial::Int(0),
                    b'L' => Initial::Null,
                    _ => return Err(Error::Framework),
                };
                let value = if shared && ordinal < encoded {
                    if default == Initial::Null && d.at(values, 1)?[0] == 0x1e {
                        values += 1;
                        Initial::Null
                    } else if kind == STRING {
                        let id = Self::encoded_string(d, &mut values)?;
                        Initial::Text(out.literal(symbols, id)?)
                    } else {
                        match early::encoded_value(d, &mut values, &kind)? {
                            Cell::Int(v) => Initial::Int(v),
                            _ => return Err(Bad),
                        }
                    }
                } else {
                    default
                };
                let id = u16::try_from(id).map_err(|_| Bad)?;
                if out
                    .fields
                    .insert(
                        id,
                        Field {
                            name,
                            kind,
                            shared,
                            value,
                        },
                    )
                    .is_some()
                {
                    return Err(Bad);
                }
            }
        }
        Ok(out)
    }

    fn external_type(&mut self, symbols: &mut Symbols<'_, '_>, id: u16) -> Result<Service> {
        let name = symbols.ty(id as usize)?;
        let service = match name.as_str() {
            PROVIDER => Service::Base,
            PATH => Service::File,
            MAP => Service::Map,
            _ => return Err(Error::Framework),
        };
        if self
            .external
            .iter()
            .any(|(&ty, &kind)| (ty == id) != (kind == service))
        {
            return Err(Bad);
        }
        self.external.insert(id, service);
        Ok(service)
    }

    fn constructor(&mut self, symbols: &mut Symbols<'_, '_>, id: u16) -> Result<Service> {
        let row = symbols.methods.at(id as usize)?;
        let ty = symbols.d.u16(row)?;
        let service = self.external_type(symbols, u16::try_from(ty).map_err(|_| Bad)?)?;
        let (name, proto) = symbols.signature(row)?;
        if name != "<init>"
            || proto.descriptor != service.signature()
            || self
                .constructors
                .iter()
                .any(|(&method, &kind)| (method == id) != (kind == service))
        {
            return Err(Error::Framework);
        }
        self.constructors.insert(id, service);
        Ok(service)
    }
}

pub(crate) struct ProviderStart {
    file: usize,
    ty: usize,
    owner: String,
    // DEX identities are never used as primary method slots.
    ids: [u16; 3],
    methods: Vec<Option<Method>>,
    #[cfg(any(test, feature = "startup-probe"))]
    pub(crate) following: Option<Following>,
    #[cfg(any(test, feature = "startup-probe"))]
    pub(crate) plain: Vec<Plain>,
    #[cfg(any(test, feature = "startup-probe"))]
    pub(crate) discovery: Option<Discovery>,
    #[cfg(any(test, feature = "startup-probe"))]
    pub(crate) binding: Option<Override>,
    #[cfg(any(test, feature = "startup-probe"))]
    pub(crate) cache: Option<Cache>,
    #[cfg(any(test, feature = "startup-probe"))]
    pub(crate) parser: Option<Parser>,
    scope: Scope,
    attach: u16,
}

impl ProviderStart {
    pub(crate) fn external_types() -> impl Iterator<Item = &'static str> {
        [
            PROVIDER,
            CONTEXT,
            INFO,
            STRING,
            PATH,
            MAP,
            "Ljava/lang/SecurityException;",
        ]
        .into_iter()
    }

    // Called after index_member validated the file header, checksum, all
    // relevant section extents and this class_def in this exact member.
    pub(crate) fn capture(
        bytes: &[u8],
        file: usize,
        ordinal: usize,
        owner: &str,
        _class_ordinal: impl Fn(u16) -> Option<usize>,
    ) -> Result<Self> {
        let d = File(bytes);
        if !(1..=32).contains(&file) || ordinal >= d.word(96)? {
            return Err(Bad);
        }
        let def = d.word(100)? + 32 * ordinal;
        let mut work = 128 * 1024;
        let mut symbols = Symbols::checked(&d, &mut work)?;
        let ty = d.word(def)?;
        let access = d.word(def + 4)?;
        if !matches!(access, 1 | 0x11)
            || d.word(def + 12)? != 0
            || symbols.ty(ty)? != owner
            || symbols.parent(def, owner)?.as_deref() != Some(PROVIDER)
        {
            return Err(Error::Framework);
        }
        let mut class = DexClass {
            file,
            descriptor: owner.into(),
            parent: Some(PROVIDER.into()),
            access,
            interfaces: Vec::new(),
            static_fields: 0,
            instance_fields: 0,
            methods: Vec::new(),
        };
        symbols.members(def, &mut class)?;
        let mut scope = Scope::fields(&mut symbols, def, &class)?;
        let initializer = class.method("<clinit>", "()V").ok_or(Bad)?;
        let constructor = class.method("<init>", "()V").ok_or(Bad)?;
        let create = class.method("onCreate", "()Z").ok_or(Bad)?;
        let attach = class.method("attachInfo", ATTACH).ok_or(Bad)?;
        if initializer.access != 0x10008
            || constructor.access != 0x10001
            || !matches!(create.access, 1 | 0x11)
            || !matches!(attach.access, 1 | 0x11)
            || attach.code_offset.is_none()
        {
            return Err(Bad);
        }
        let entries = [initializer, constructor, create];
        let mut total = 0;
        let mut methods = provider_slots();
        for (index, body) in entries.into_iter().enumerate() {
            let at = body.code_offset.ok_or(Bad)?;
            total += body.code_units;
            if total > 128
                || body.code_units == 0
                || class.methods.iter().any(|other| {
                    other.id != body.id
                        && other.code_offset.is_some_and(|start| {
                            at < start + 16 + other.code_units * 2
                                && start < at + 16 + body.code_units * 2
                        })
                })
            {
                return Err(Bad);
            }
            methods[index] = Some(lower::compile(&mut symbols, &mut scope, body)?);
        }
        if scope.constructors.len() > MAX_IMPORTS
            || scope
                .external
                .get(&u16::try_from(d.word(def + 8)?).map_err(|_| Bad)?)
                != Some(&Service::Base)
        {
            return Err(Bad);
        }
        // A missing or unsupported override never authorizes a call to
        // onCreate. Only an exact body can add the final two entry points.
        #[cfg(any(test, feature = "startup-probe"))]
        let mut cache = None;
        #[cfg(any(test, feature = "startup-probe"))]
        let binding = attach::compile(&mut symbols, &mut scope, &class, attach, def)
            .ok()
            .map(|(body, checked, lookup)| {
                methods[3] = Some(body);
                if let Some((body, link)) = lookup {
                    methods[4] = Some(body);
                    cache = Some(link);
                }
                checked
            });
        #[cfg(any(test, feature = "startup-probe"))]
        let parser = cache.as_ref().and_then(|lookup| {
            let (init, body, mut link, root) =
                attach::parse(&mut symbols, &mut scope, &class, lookup, _class_ordinal).ok()?;
            methods[7] = link.link_xml(&mut symbols, &mut scope, &class, &body).ok();
            if link.xml.is_some() {
                methods[8] = link.link_builder(&mut symbols, &class).ok();
                if link.builder.is_some()
                    && let Some((method, meta)) = root
                {
                    methods[9] = Some(method);
                    link.root = Some(meta);
                }
            }
            methods[5] = Some(init);
            methods[6] = Some(body);
            Some(link)
        });
        Ok(Self {
            #[cfg(any(test, feature = "startup-probe"))]
            parser,
            #[cfg(any(test, feature = "startup-probe"))]
            following: None,
            #[cfg(any(test, feature = "startup-probe"))]
            plain: Vec::new(),
            #[cfg(any(test, feature = "startup-probe"))]
            discovery: None,
            #[cfg(any(test, feature = "startup-probe"))]
            binding,
            #[cfg(any(test, feature = "startup-probe"))]
            cache,
            file,
            ty,
            owner: owner.into(),
            ids: entries.map(|e| e.id),
            methods,
            scope,
            attach: attach.id,
        })
    }

    fn check_class(&self, class: ClassLocation<'_>) -> Result<()> {
        if class.file != self.file
            || class.type_id != self.ty
            || class.descriptor != self.owner
            || class.parent != PROVIDER
            || class.parent_definition.is_some()
        {
            return Err(Bad);
        }
        Ok(())
    }

    pub(crate) fn describe(&self, class: ClassLocation<'_>, out: &mut String) -> Result<()> {
        self.check_class(class)?;
        let image = crate::native::Image::compile(&self.methods[..3])?;
        let ops = self.methods[..3]
            .iter()
            .flatten()
            .map(|m| m.ops.len())
            .sum::<usize>();
        let strings = self
            .scope
            .fields
            .values()
            .filter(|f| matches!(f.value, Initial::Text(_)))
            .count();
        writeln!(out,"APK prologue provider bodies={}/{} clinit={} init={} onCreate={} fields={} text_defaults={} ops={} code={} pending attachInfo={} no entry",
            self.file,self.ty,self.ids[0],self.ids[1],self.ids[2],self.scope.fields.len(),strings,ops,image.code().len(),self.attach).map_err(|_|Bad)?;
        #[cfg(all(test, any(unix, windows)))]
        {
            extern crate std;
            assert_eq!(image.starts.load(core::sync::atomic::Ordering::Relaxed), 0);
            let sizes = self
                .methods
                .iter()
                .flatten()
                .map(|m| {
                    let flags = m
                        .ops
                        .iter()
                        .map(|op| {
                            !matches!(
                                op,
                                Op::Const(..)
                                    | Op::Long(crate::dex::Long::Const(..))
                                    | Op::If { .. }
                                    | Op::Move(..)
                                    | Op::Literal {
                                        operation: 0,
                                        right: 1,
                                        ..
                                    }
                                    | Op::Goto(_)
                                    | Op::Nop
                            )
                        })
                        .collect();
                    crate::native::method_sizes(
                        Method {
                            guard: None,
                            registers: m.registers,
                            params: m.params,
                            pairs: 0,
                            ops: m.ops.clone(),
                        },
                        flags,
                    )
                })
                .collect::<Vec<_>>();
            std::println!("provider body sizes without entry x86_64/aarch64 {sizes:?}");
        }
        Ok(())
    }
}

#[cfg(any(test, feature = "startup-probe"))]
impl Bootstrap {
    // A cached image is immutable. A request for more code may be made
    // only on a fresh plan before any process has received it.
    #[cfg(any(
        test,
        target_os = "uefi",
        all(target_os = "none", target_arch = "aarch64")
    ))]
    pub(crate) fn request_provider_contract(&mut self, api: u8) -> Result<()> {
        if self.image.get().is_some() {
            return Err(Error::Framework);
        }
        let mut contract = self.checked_attach_contract(api)?;
        self.first_provider()?;
        contract.construct_provider = true;
        self.attach.as_mut().ok_or(Bad)?.contract = Some(contract);
        Ok(())
    }

    fn first_provider(&self) -> Result<&ProviderStart> {
        let loader = self.loader()?;
        let attach = self.attach.as_ref().ok_or(Bad)?;
        let catalog = loader.providers.as_ref().ok_or(Error::Framework)?;
        let name = catalog.first_paths_class().ok_or(Error::Framework)?;
        let start = catalog.initial.as_ref().ok_or(Error::Framework)?;
        let file = attach.file.as_ref().ok_or(Error::Storage)?;
        if !file.installed_reference()
            || file.installed_size()? != attach.source.size
            || attach
                .lifecycle
                .as_ref()
                .and_then(|l| l.providers.first())
                .map(String::as_str)
                != Some(name)
        {
            return Err(Error::Changed);
        }
        start.check_class(loader.lookup(name)?.ok_or(Bad)?)?;
        if let Some(next) = &start.following {
            let (binary, _) = catalog.next_details().ok_or(Bad)?;
            let row = attach.lifecycle.as_ref().and_then(|l| l.providers.get(1));
            if row.map(String::as_str) != Some(binary) {
                return Err(Error::Changed);
            }
            next.check_class(loader.lookup(binary)?.ok_or(Bad)?)?;
        }
        for (n, plain) in start.plain.iter().enumerate() {
            let index = n + 2;
            let (name, _, _, _) = catalog.plain_details(index).ok_or(Bad)?;
            if attach
                .lifecycle
                .as_ref()
                .and_then(|l| l.providers.get(index))
                .map(String::as_str)
                != Some(name)
            {
                return Err(Error::Changed);
            }
            plain.check_class(loader.lookup(name)?.ok_or(Bad)?)?;
        }
        if let Some(link) = &start.discovery {
            let (name, _, _) = catalog.discovery_details(link.index).ok_or(Bad)?;
            if link.index != 2 + start.plain.len()
                || attach
                    .lifecycle
                    .as_ref()
                    .and_then(|l| l.providers.get(link.index))
                    .map(String::as_str)
                    != Some(name)
            {
                return Err(Error::Changed);
            }
            link.check_class(loader.lookup(name)?.ok_or(Bad)?)?;
        }
        Ok(start)
    }

    pub(crate) fn provider_target(&self) -> Result<Option<&ProviderStart>> {
        if self
            .attach
            .as_ref()
            .and_then(|a| a.contract)
            .is_some_and(|c| c.construct_provider)
        {
            self.first_provider().map(Some)
        } else {
            Ok(None)
        }
    }
}

#[cfg(any(test, feature = "startup-probe"))]
impl ProviderStart {
    // The interface and all system exceptions are verified across the
    // complete class path before a local cast or catch can use them.
    pub(crate) fn finish_cache(&mut self, lookup: impl Fn(&str) -> Option<(u16, u16, u32)>) {
        if self
            .cache
            .as_ref()
            .is_some_and(|cache| !cache.admitted(self.file, &lookup))
        {
            self.cache = None;
            self.methods[4] = None;
        }
        if self.cache.is_none()
            || self
                .parser
                .as_ref()
                .is_some_and(|p| !p.admitted(self.file, &lookup))
        {
            self.parser = None;
            self.methods[5..].fill_with(|| None);
        } else if let Some(link) = self.parser.as_mut()
            && !link.xml_admitted(&lookup)
        {
            link.xml = None;
            link.builder = None;
            link.root = None;
            self.methods[7..].fill_with(|| None);
        } else if let Some(link) = self.parser.as_mut()
            && link
                .root
                .as_ref()
                .is_some_and(|entry| !entry.admitted(lookup))
        {
            link.root = None;
            self.methods[9] = None;
        }
    }

    pub(crate) fn process_methods(&self) -> &[Option<Method>] {
        match (&self.binding, &self.cache) {
            (Some(_), Some(_)) if self.parser.as_ref().is_some_and(|p| p.root.is_some()) => {
                match &self.following {
                    Some(next) if next.counter.as_ref().is_some_and(|c| c.profile.is_some()) => {
                        &self.methods
                    }
                    Some(next) if next.counter.as_ref().is_some_and(|c| c.factory.is_some()) => {
                        &self.methods[..18]
                    }
                    Some(next) if next.counter.is_some() => &self.methods[..15],
                    Some(_) => &self.methods[..12],
                    None => &self.methods[..10],
                }
            }
            (Some(_), Some(_)) if self.parser.as_ref().is_some_and(|p| p.builder.is_some()) => {
                &self.methods[..9]
            }
            (Some(_), Some(_)) if self.parser.as_ref().is_some_and(|p| p.xml.is_some()) => {
                &self.methods[..8]
            }
            (Some(_), Some(_)) if self.parser.is_some() => &self.methods[..7],
            (Some(_), Some(_)) => &self.methods[..5],
            (Some(_), None) => &self.methods[..4],
            _ => self.construction(),
        }
    }
    pub(crate) fn create_id(&self) -> u16 {
        self.ids[2]
    }
    pub(crate) fn construction(&self) -> &[Option<Method>] {
        &self.methods[..2]
    }

    // A synchronized predicate returns after monitor-exit. Its trailing
    // catch-all is reached only on exceptions and must still rethrow the
    // same cause after releasing the same monitor.
    #[cfg(any(test, feature = "startup-probe"))]
    pub(crate) fn valid_return(index: usize, ops: &[Op], next: usize) -> bool {
        use crate::dex::StartupOp;
        if index != 21 {
            return next == ops.len();
        }
        let Some(start) = next.checked_sub(2) else {
            return false;
        };
        matches!(
            ops.get(start..),
            Some([
                Op::Monitor { register: normal, enter: false },
                Op::Return(Some(_)),
                Op::Startup(StartupOp::Catch(error)),
                Op::Monitor { register: cleanup, enter: false },
                Op::Startup(StartupOp::Throw(cause, _)),
            ]) if normal == cleanup && error == cause && normal != error
        )
    }

    pub(crate) fn ids(&self) -> ([u16; 2], u16) {
        ([self.ids[0], self.ids[1]], self.attach)
    }
    pub(crate) fn defaults(&self, shared: bool) -> impl Iterator<Item = (u16, Initial)> + '_ {
        self.scope
            .fields
            .iter()
            .filter(move |(_, f)| f.shared == shared)
            .map(|(&id, f)| (id, f.value))
    }
    pub(crate) fn kind(&self, id: u16, shared: bool) -> Result<&str> {
        self.scope
            .fields
            .get(&id)
            .filter(|f| f.shared == shared)
            .map(|f| f.kind.as_str())
            .ok_or(Bad)
    }
    pub(crate) fn object(&self, ty: u16) -> Result<Service> {
        self.scope.external.get(&ty).copied().ok_or(Bad)
    }
    pub(crate) fn service(&self, method: usize) -> Result<Service> {
        self.scope
            .constructors
            .get(&u16::try_from(method).map_err(|_| Bad)?)
            .copied()
            .ok_or(Bad)
    }
    pub(crate) fn text(&self, id: u16) -> Result<&str> {
        self.scope
            .strings
            .get(id as usize)
            .map(|(_, s)| s.as_str())
            .ok_or(Bad)
    }
}
