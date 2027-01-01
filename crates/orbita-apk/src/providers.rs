//! Provider declarations from the same signed manifest as the class path.
//! No registry, publication, FileProvider invocation or URI access here.
use crate::{
    Error,
    Error::Manifest as Bad,
    Info, Result,
    dex::bootstrap::{Bootstrap, ProviderStart},
    manifest::qualified,
    resources::provider_values,
    xml::{self, Attrs, Value, Visitor},
};
use alloc::{collections::BTreeMap, string::String, vec::Vec};
use core::fmt::Write;
use orbita_zip::AndroidProviderFiles;

mod paths;
#[cfg(test)]
mod tests;

pub(crate) const FILE_PATHS: &str = "android.support.FILE_PROVIDER_PATHS";

struct ProviderInfo {
    name: String,
    authority: String,
    exported: bool,
    grants: bool,
    metadata: BTreeMap<String, String>,
    paths: Option<u32>,
}

impl ProviderInfo {
    fn metadata_count(&self) -> usize {
        self.metadata.len() + usize::from(self.paths.is_some())
    }
}

pub(crate) struct Catalog {
    rows: Vec<ProviderInfo>,
    files: Option<AndroidProviderFiles>,
    pub(crate) initial: Option<ProviderStart>,
}

// Own one checked XML document inside the current event. It cannot be
// transferred to another class path or retained by the installed plan.
pub(crate) struct Document<'a> {
    owner: &'a Catalog,
    id: u32,
    name: String,
    paths: paths::Paths,
    #[cfg(any(test, feature = "startup-probe"))]
    cursor: usize,
    #[cfg(any(test, feature = "startup-probe"))]
    marker: Option<(u32, String)>,
}

impl Catalog {
    pub(crate) fn parse(
        manifest: &[u8],
        info: &Info,
        files: Option<AndroidProviderFiles>,
    ) -> Result<Self> {
        let mut reader = Manifest {
            package: &info.id,
            rows: Vec::new(),
            current: None,
        };
        xml::walk(manifest, &mut reader)?;
        if reader.rows.is_empty()
            || !reader.rows.iter().map(|row| &row.name).eq(info
                .components
                .iter()
                .filter(|(kind, _)| *kind == "Provider")
                .map(|(_, name)| name))
        {
            return Err(Bad);
        }
        Ok(Self {
            rows: reader.rows,
            files,
            initial: None,
        })
    }

    // The first active provider is a lifecycle boundary. A later, simpler
    // class cannot replace the declaration at the head of the list.
    pub(crate) fn first_paths_class(&self) -> Option<&str> {
        let row = self.rows.first()?;
        (!row.exported && row.grants && row.paths.is_some()).then_some(row.name.as_str())
    }

    #[cfg(any(test, feature = "startup-probe"))]
    pub(crate) fn first_details(&self) -> Result<(&str, bool, bool)> {
        let row = self.rows.first().ok_or(Bad)?;
        Ok((&row.authority, row.exported, row.grants))
    }

    // Preserve declaration order even if the next class has no paths
    // metadata. Other protection contracts must be linked independently.
    #[cfg(any(test, feature = "startup-probe"))]
    pub(crate) fn next_details(&self) -> Option<(&str, &str)> {
        self.first_paths_class()?;
        let row = self.rows.get(1)?;
        (!row.exported && row.grants && row.metadata_count() == 0)
            .then_some((&row.name, &row.authority))
    }

    // Keep manifest order. A provider with metadata needs its own
    // verified loader, so it also blocks all later simple callbacks.
    #[cfg(any(test, feature = "startup-probe"))]
    pub(crate) fn plain_details(&self, index: usize) -> Option<(&str, &str, bool, bool)> {
        self.next_details()?;
        let row = self.rows.get(index)?;
        if index < 2 || self.rows[2..=index].iter().any(|r| r.metadata_count() != 0) {
            return None;
        }
        Some((&row.name, &row.authority, row.exported, row.grants))
    }

    // A private declaration with string metadata can follow the simple
    // run. Do not use a later row when this one cannot be linked.
    #[cfg(any(test, feature = "startup-probe"))]
    pub(crate) fn discovery_details(&self, index: usize) -> Option<(&str, &str, usize)> {
        self.next_details()?;
        let row = self.rows.get(index)?;
        if index < 2
            || index > 2 && self.plain_details(index - 1).is_none()
            || row.exported
            || row.grants
            || row.paths.is_some()
            || row.metadata.is_empty()
        {
            return None;
        }
        Some((&row.name, &row.authority, row.metadata.len()))
    }

    // Projection sees names only during the authenticated member scan.
    // No map reaches an application until installed_metadata succeeds.
    #[cfg(any(test, feature = "startup-probe"))]
    pub(crate) fn discovery_keys(&self, index: usize) -> Result<Vec<&str>> {
        self.discovery_details(index).ok_or(Bad)?;
        Ok(self
            .rows
            .get(index)
            .ok_or(Bad)?
            .metadata
            .keys()
            .map(String::as_str)
            .collect())
    }

    // The package manager can open only this installed declaration and
    // only for a request using the matching binary class and GET_META_DATA.
    #[cfg(any(test, feature = "startup-probe"))]
    pub(crate) fn installed_metadata<'a>(
        &'a self,
        plan: &Bootstrap,
        index: usize,
        package: &str,
        class: &str,
        flags: i32,
    ) -> Result<&'a BTreeMap<String, String>> {
        self.live(plan)?;
        let (name, _, _) = self.discovery_details(index).ok_or(Bad)?;
        if package != plan.package || class != name || flags != 0x80 {
            return Err(Error::Framework);
        }
        let row = self.rows.get(index).ok_or(Bad)?;
        Ok(&row.metadata)
    }

    // GET_META_DATA on the calling package's own active paths provider.
    // No resolver for foreign authorities or published grants is implied.
    #[cfg(any(test, feature = "startup-probe"))]
    pub(crate) fn resolve_paths(&self, authority: &str, flags: i32) -> Result<u32> {
        let row = self.rows.first().ok_or(Bad)?;
        if flags != 0x80 || row.authority != authority || self.first_paths_class().is_none() {
            return Err(Error::Framework);
        }
        row.paths.ok_or(Bad)
    }

    fn live(&self, plan: &Bootstrap) -> Result<()> {
        let loader = plan.loader()?;
        let attach = plan.attach.as_ref().ok_or(Bad)?;
        let file = attach.file.as_ref().ok_or(Error::Storage)?;
        if !core::ptr::eq(self, loader.providers.as_ref().ok_or(Bad)?)
            || !file.installed_reference()
            || file.installed_size()? != attach.source.size
            || !self.rows.iter().map(|row| &row.name).eq(&attach
                .lifecycle
                .as_ref()
                .ok_or(Bad)?
                .providers)
        {
            return Err(Error::Changed);
        }
        file.check()
    }

    fn read(&self, plan: &Bootstrap, id: u32) -> Result<Document<'_>> {
        let file = plan
            .attach
            .as_ref()
            .and_then(|a| a.file.as_ref())
            .ok_or(Error::Storage)?;
        let files = self.files.as_ref().ok_or(Error::Resources)?;
        let table = file.provider_resource(files, None)?;
        #[cfg(any(test, feature = "startup-probe"))]
        let marker = plan
            .provider_target()?
            .and_then(|s| s.discovery.as_ref())
            .and_then(|d| d.trace.as_ref())
            .and_then(|t| t.bundle.as_ref())
            .map(|b| (b.resource, b.key.as_str()));
        #[cfg(not(any(test, feature = "startup-probe")))]
        let marker = None;
        let (name, _literal) = provider_values(&table, &plan.package, id, marker)?;
        drop(table);
        let bytes = file.provider_resource(files, Some(&name))?;
        let paths = paths::Paths::parse(&bytes)?;
        file.check()?;
        Ok(Document {
            owner: self,
            id,
            name,
            paths,
            #[cfg(any(test, feature = "startup-probe"))]
            cursor: 0,
            #[cfg(any(test, feature = "startup-probe"))]
            marker: _literal,
        })
    }

    #[cfg(any(test, feature = "startup-probe"))]
    pub(crate) fn load_xml(
        &self,
        plan: &Bootstrap,
        authority: &str,
        key: &str,
        id: u32,
    ) -> Result<Document<'_>> {
        self.live(plan)?;
        if key != FILE_PATHS
            || self.resolve_paths(authority, 0x80)? != id
            || self.rows.first().ok_or(Bad)?.metadata_count() != 1
        {
            return Err(Error::Framework);
        }
        self.read(plan, id)
    }

    pub(crate) fn report(&self, plan: &Bootstrap, out: &mut String) -> Result<()> {
        self.report_with(plan, out, None)
    }

    pub(crate) fn report_with(
        &self,
        plan: &Bootstrap,
        out: &mut String,
        loaded: Option<&Document<'_>>,
    ) -> Result<()> {
        self.live(plan)?;
        let mut output = String::new();
        let loader = plan.loader()?;
        let mut selected = None;
        for row in &self.rows {
            let class = loader.lookup(&row.name)?.ok_or(Bad)?;
            writeln!(output,
                "APK prologue provider info={}/{} authority={} exported={} grantUriPermissions={} metadata={}",
                class.file, class.type_id, row.authority, row.exported, row.grants, row.metadata_count())
                .map_err(|_| Bad)?;
            if let Some(id) = row.paths {
                if row.exported || !row.grants || selected.is_some() {
                    return Err(Error::Framework);
                }
                selected = Some(id);
            }
        }
        if let Some(id) = selected {
            let fresh;
            let doc = match loaded {
                Some(xml) if core::ptr::eq(xml.owner, self) && xml.id == id => xml,
                Some(_) => return Err(Error::Changed),
                None => {
                    fresh = self.read(plan, id)?;
                    &fresh
                }
            };
            writeln!(
                output,
                "APK prologue provider xml={id:#010x} {} roots={} no URI grants",
                doc.name,
                doc.paths.len()
            )
            .map_err(|_| Bad)?;
        } else if loaded.is_some() {
            return Err(Error::Changed);
        }
        #[cfg(any(test, feature = "startup-probe"))]
        let constructing = plan.provider_target()?.is_some();
        #[cfg(not(any(test, feature = "startup-probe")))]
        let constructing = false;
        if !constructing && let Some(initial) = &self.initial {
            let class = loader
                .lookup(self.first_paths_class().ok_or(Bad)?)?
                .ok_or(Bad)?;
            initial.describe(class, &mut output)?;
        }
        self.live(plan)?;
        out.push_str(&output);
        Ok(())
    }
}

struct Manifest<'a> {
    package: &'a str,
    rows: Vec<ProviderInfo>,
    current: Option<usize>,
}

#[cfg(any(test, feature = "startup-probe"))]
impl Document<'_> {
    pub(crate) fn string<'a>(&'a self, plan: &Bootstrap, id: u32) -> Result<&'a str> {
        self.owner.live(plan)?;
        let (actual, label) = self.marker.as_ref().ok_or(Error::Resources)?;
        if *actual != id {
            return Err(Error::Resources);
        }
        Ok(label)
    }
}

fn flag(attrs: &Attrs<'_>, name: &str, default: Option<bool>) -> Result<bool> {
    match attrs.0.get(name) {
        Some(Value::Integer(0)) => Ok(false),
        Some(Value::Integer(1 | u32::MAX)) => Ok(true),
        None => default.ok_or(Bad),
        _ => Err(Bad),
    }
}

impl Visitor for Manifest<'_> {
    const CHECK_MAP: bool = true;
    fn attributes(parent: &str, tag: &str) -> Option<&'static [(&'static str, u32)]> {
        match (parent, tag) {
            ("application", "provider") => Some(&[
                ("name", 0x0101_0003),
                ("enabled", 0x0101_000e),
                ("exported", 0x0101_0010),
                ("authorities", 0x0101_0018),
                ("grantUriPermissions", 0x0101_001b),
            ]),
            ("provider", "meta-data") => Some(&[
                ("name", 0x0101_0003),
                ("value", 0x0101_0024),
                ("resource", 0x0101_0025),
            ]),
            _ => None,
        }
    }

    fn accepts_type(name: &str, kind: u8) -> bool {
        match name {
            "name" | "authorities" | "value" => kind == 3,
            "resource" => kind == 1,
            "enabled" | "exported" | "grantUriPermissions" => kind == 0x12,
            _ => false,
        }
    }

    fn enter(&mut self, parent: &str, tag: &str, attrs: Attrs<'_>, depth: usize) -> Result<()> {
        match (depth, parent, tag) {
            (1, "manifest", "application") => {
                if !flag(&attrs, "enabled", Some(true))?
                    || [
                        "permission",
                        "process",
                        "directBootAware",
                        "isolatedProcess",
                    ]
                    .iter()
                    .any(|key| attrs.0.contains_key(*key))
                {
                    return Err(Bad);
                }
            }
            (2, "application", "provider") => {
                if !flag(&attrs, "enabled", Some(true))? {
                    return Ok(());
                }
                let name = qualified(self.package, attrs.text("name").ok_or(Bad)?)?;
                let authority = attrs.text("authorities").ok_or(Bad)?;
                let local = authority
                    .strip_prefix(self.package)
                    .and_then(|s| s.strip_prefix('.'))
                    .ok_or(Bad)?;
                if self.rows.len() >= 16
                    || authority.len() > 255
                    || !local.split('.').all(|s| {
                        !s.is_empty()
                            && s.bytes()
                                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                    })
                    || self
                        .rows
                        .iter()
                        .any(|p| p.name == name || p.authority == authority)
                {
                    return Err(Bad);
                }
                self.current = Some(self.rows.len());
                self.rows.push(ProviderInfo {
                    name,
                    authority: authority.into(),
                    exported: flag(&attrs, "exported", None)?,
                    grants: flag(&attrs, "grantUriPermissions", Some(false))?,
                    metadata: BTreeMap::new(),
                    paths: None,
                });
            }
            (3, "provider", "meta-data") => {
                let Some(index) = self.current else {
                    return Ok(());
                };
                let row = &mut self.rows[index];
                let name = attrs.text("name").ok_or(Bad)?;
                if !xml::visible(name, 192)
                    || row.metadata_count() >= 16
                    || row.metadata.contains_key(name)
                    || name == FILE_PATHS && row.paths.is_some()
                {
                    return Err(Bad);
                }
                match (attrs.0.get("resource"), attrs.0.get("value")) {
                    (Some(Value::Reference(id)), None)
                        if name == FILE_PATHS && *id >> 24 == 0x7f =>
                    {
                        row.paths = Some(*id);
                    }
                    (None, Some(Value::String(s)))
                        if name != FILE_PATHS && xml::visible(s, 192) =>
                    {
                        row.metadata.insert(name.into(), String::from(*s));
                    }
                    _ => return Err(Bad),
                }
            }
            (_, _, "provider") => return Err(Bad),
            _ if self.current.is_some() => return Err(Bad),
            _ => (),
        }
        Ok(())
    }

    fn leave(&mut self, tag: &str, depth: usize) {
        if depth == 2 && tag == "provider" {
            self.current = None;
        }
    }
}
