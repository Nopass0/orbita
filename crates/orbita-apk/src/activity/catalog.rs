//! Package visibility is an explicit one-launch disclosure. DEX has no
//! access to native paths, signatures or another profile. Only the current
//! app can recover its own Android-private directory name.
use super::*;
use crate::dex::{CatalogOp, Member};
use crate::{Info, MAX_INSTALLED, Package, valid_id};

/// Minimal public metadata. The owning profile constructs each record from
/// a verified location, with the exact package ID bound to the file name.
pub struct VisiblePackage {
    id: String,
    label: String,
    version: String,
    code: u32,
}

impl VisiblePackage {
    pub(super) fn identifier(&self) -> &str {
        &self.id
    }

    /// Extract only these fields, dropping all other manifest and DEX information.
    pub fn from_info(info: &Info) -> Result<Self> {
        Self::validated(
            info.id.clone(),
            info.label.clone(),
            info.version.clone(),
            info.version_code,
        )
    }

    /// Keep the localized public fields, immediately dropping any PNG data.
    pub fn from_shortcut(row: crate::Shortcut) -> Result<Self> {
        Self::validated(row.id, row.label, row.version, row.version_code)
    }

    fn validated(id: String, mut label: String, version: String, code: u32) -> Result<Self> {
        if !valid_id(&id) {
            return Err(Error::Changed);
        }
        if label.is_empty() {
            label.clone_from(&id);
        }
        if [&label, &version]
            .into_iter()
            .any(|s| s.len() > 1024 || s.chars().any(char::is_control))
        {
            return Err(Error::Limit);
        }
        Ok(Self {
            id,
            label,
            version,
            code,
        })
    }
}

impl Package {
    /// Ask only for an app that both declares QUERY_ALL_PACKAGES and
    /// actually enumerates or looks up packages in its validated program.
    pub fn requests_installed_packages(&self) -> bool {
        !self.share_only()
            && self
                .info
                .permissions
                .iter()
                .any(|s| s == "android.permission.QUERY_ALL_PACKAGES")
            && self.program.as_ref().is_ok_and(|p| p.reads_catalog)
    }

    /// The trusted shell may add one bounded snapshot after consent.
    /// Empty input never asks the system for the installed list.
    pub fn launch_with_catalog(
        mut self,
        prefs: Preferences,
        mut others: Vec<VisiblePackage>,
    ) -> Result<Activity> {
        if !others.is_empty() && !self.requests_installed_packages() {
            return Err(Error::Framework);
        }
        if others.len() >= MAX_INSTALLED {
            return Err(Error::Limit);
        }
        others.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        if others.windows(2).any(|w| w[0].id == w[1].id)
            || others.iter().any(|v| v.id == self.info.id)
        {
            return Err(Error::Changed);
        }
        if !others.is_empty() {
            self.program
                .as_mut()
                .map_err(|e| *e)?
                .catalog
                .extend(others);
        }
        self.launch_with(prefs)
    }
}

const SELECTED: u8 = u8::MAX;
const _: () = assert!(MAX_INSTALLED < SELECTED as usize);

fn row<'a>(
    p: &'a Program,
    selected: Option<&'a VisiblePackage>,
    index: u8,
) -> Result<&'a VisiblePackage> {
    if index == SELECTED {
        selected.ok_or(Bad)
    } else {
        p.catalog.get(usize::from(index)).ok_or(Bad)
    }
}

impl State {
    fn public_text(&mut self, b: &mut Budget, value: &str) -> Result<Value> {
        b.charge(value.len())?;
        self.keep_text(value, &mut b.live)
    }

    // The only namespace is this launch’s immutable, user-approved snapshot.
    // A hidden package and a package absent from the phone give the same fault.
    pub(super) fn catalog_lookup(
        &self,
        p: &Program,
        op: CatalogOp,
        params: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        let [Value::PackageManager, name, Value::Int(0)] = params else {
            return Err(Error::Framework);
        };
        let key = name.string_ref(p, self)?;
        b.charge(key.len())?;
        let Some(index) = p.catalog.iter().position(|v| v.id == *key) else {
            return Ok(None);
        };
        let index = u8::try_from(index)
            .ok()
            .filter(|&i| i != SELECTED)
            .ok_or(Bad)?;
        Ok(Some(match op {
            CatalogOp::FindPackage => Value::PackageInfo(index),
            CatalogOp::FindApplication => Value::ApplicationInfo(index),
            _ => return Err(Bad),
        }))
    }

    pub(super) fn catalog_call(
        &mut self,
        p: &Program,
        op: CatalogOp,
        params: &[Value],
        b: &mut Budget,
    ) -> Result<Value> {
        use CatalogOp::*;
        use Value::{
            ApplicationInfo as App, InstalledPackages as List, Int, PackageManager as Pm, This,
        };
        Ok(match (op, params) {
            (Manager, [This | Value::Application]) => Pm,
            // The package-name handle originates in the real Context.
            // Never search a user-approved list or accept a text literal
            // on this path, even when its spelling matches the owner.
            (OwnPackage, [Pm, Value::PackageName, Int(0)])
                if self.application_creating
                    && self.application_bound
                    && !self.initialized
                    && !self.attached
                    && !self.created
                    && p.catalog.first().is_some_and(|v| v.id == p.package_name) =>
            {
                Value::PackageInfo(0)
            }
            (Owner, [actor])
                if self.local_context(p, *actor)
                    && p.catalog.first().is_some_and(|v| v.id == p.package_name) =>
            {
                App(0)
            }
            (Archive, [Pm, Value::ArchivePath, Int(0)]) if b.archive.is_some() => {
                Value::PackageInfo(SELECTED)
            }
            (Archive, [Pm, _, Int(0)]) => Int(0),
            (Installed, [Pm, Int(0)]) if !p.catalog.is_empty() => List,
            (Size, [List]) => Int(p.catalog.len() as i32),
            (At, [List, Int(index)]) if *index >= 0 && (*index as usize) < p.catalog.len() => {
                Value::PackageInfo(*index as u8)
            }
            (Label, [Pm, App(i)]) | (LoadLabel, [App(i), Pm]) => {
                let archive = b.archive.clone();
                self.public_text(b, &row(p, archive.as_deref(), *i)?.label)?
            }
            // APKs cannot initiate a PackageInstaller session in this profile.
            (CanInstall, [Pm]) => Int(0),
            _ => return Err(Error::Framework),
        })
    }

    pub(super) fn package_field(
        &mut self,
        p: &Program,
        actor: Value,
        member: Member,
        b: &mut Budget,
    ) -> Result<Value> {
        let index = match (actor, member) {
            (Value::ApplicationInfo(i), Member::AppId | Member::DataDir | Member::SourceDir) => i,
            (
                Value::PackageInfo(i),
                Member::Id | Member::Version | Member::Code | Member::Application,
            ) => i,
            _ => return Err(Bad),
        };
        let archive = b.archive.clone();
        let row = row(p, archive.as_deref(), index)?;
        match member {
            Member::Id | Member::AppId => self.public_text(b, &row.id),
            // A selected archive may have the same id as this installation.
            // Visibility never grants a path, even to that archive.
            Member::DataDir | Member::SourceDir if index != 0 => Ok(Value::Int(0)),
            Member::SourceDir if row.id == p.package_name => match p.code_path()? {
                Some(path) => self.public_text(b, &path),
                None => Ok(Value::Int(0)),
            },
            Member::DataDir if row.id == p.package_name => {
                self.public_text(b, &files::data_dir(&row.id)?)
            }
            Member::DataDir | Member::SourceDir => Err(Bad),
            Member::Application => Ok(Value::ApplicationInfo(index)),
            Member::Version if row.version.is_empty() => Ok(Value::Int(0)),
            Member::Version => self.public_text(b, &row.version),
            Member::Code => Ok(Value::Int(row.code as i32)),
        }
    }
}
