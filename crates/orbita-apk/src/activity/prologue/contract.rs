//! The compatibility contract of one attach event. Its API level
//! describes only the checked Context contracts. Neither the signed code
//! nor the platform's Build values, property map or loader type change.
use super::*;
use crate::dex::LoaderClass;

#[derive(Clone, Copy)]
pub(crate) struct Contract {
    api: u8,
    minimum: u32,
    tested: u8,
    matched: u8,
    #[cfg(feature = "stream-launch")]
    pub(crate) construct_provider: bool,
}

impl Contract {
    pub(super) fn level(self) -> i32 {
        i32::from(self.api)
    }

    // Record the actual result of instance-of. No branch is selected here.
    pub(super) fn checked(&mut self, class: LoaderClass, value: Value) -> Result<()> {
        let bit = match class {
            LoaderClass::Java => 1,
            LoaderClass::BaseDex => 2,
            LoaderClass::Dex => 4,
            LoaderClass::Path => 8,
        };
        self.tested |= bit;
        match value {
            Value::Int(1) => self.matched |= bit,
            Value::Int(0) => (),
            _ => return Err(Bad),
        }
        Ok(())
    }

    pub(super) fn report(self, r: &Runtime, early: &Early, out: &mut String) -> Result<()> {
        let (_, platform) = early.sdk.ok_or(Bad)?;
        writeln!(
            out,
            "APK prologue diagnostic attach API={} minSdk={} platform_sdk={} sdk_reads={}",
            self.api, self.minimum, platform, r.sdk_reads
        )
        .map_err(|_| Bad)?;
        writeln!(
            out,
            "APK prologue diagnostic monitor_held={}",
            r.monitor.is_some()
        )
        .map_err(|_| Bad)?;
        for (field, path) in ["sourceDir", "dataDir"].into_iter().zip(r.paths) {
            if let Some(value) = path {
                writeln!(
                    out,
                    "APK prologue ApplicationInfo.{field}={}",
                    r.string(early, value)?.escape_default()
                )
                .map_err(|_| Bad)?;
            }
        }
        for (index, name) in [
            "ClassLoader",
            "BaseDexClassLoader",
            "DexClassLoader",
            "PathClassLoader",
        ]
        .iter()
        .enumerate()
        {
            let bit = 1 << index;
            if self.tested & bit != 0 {
                writeln!(
                    out,
                    "APK prologue loader instanceof {name}={}",
                    self.matched & bit != 0
                )
                .map_err(|_| Bad)?;
            }
        }
        Ok(())
    }
}

#[cfg(feature = "stream-launch")]
impl Bootstrap {
    // Called only after record::current for a confirmed Open. Retain no
    // profile on the cached plan. Both the owner and the signed source
    // are checked anew on every open, including after an earlier failure.
    pub(crate) fn installed_attach_contract(&self) -> Result<Option<Contract>> {
        let Some(a) = &self.attach else {
            return Ok(None);
        };
        if a.contract.is_some() {
            return Err(Error::Framework);
        }
        if !a.file.as_ref().is_some_and(|file| file.installed_reference())
            || a.pending.is_none()
            || self.early.is_none()
        {
            return Ok(None);
        }
        // Only the verified pre-Lollipop KitKat MultiDex path has this
        // context. Never round a manifest level or infer one from a name.
        let Some(api @ 19..=20) = self.loader()?.min_sdk else {
            return Ok(None);
        };
        match self.checked_attach_contract(api as u8) {
            Ok(mut profile) => {
                // Source, owner, minimum API, early calls and all declared
                // providers were checked for this Open. A missing projection
                // leaves the first dependency pending. A changed file fails.
                profile.construct_provider = match self.first_provider() {
                    Ok(_) => true,
                    Err(Error::Framework) => false,
                    Err(error) => return Err(error),
                };
                Ok(Some(profile))
            }
            Err(Error::Framework) => Ok(None),
            Err(error) => Err(error),
        }
    }

    // Only the explicit developer command can persist a selection on its
    // freshly authenticated, non-reusable diagnostic plan.
    #[cfg(any(
        test,
        all(
            feature = "startup-probe",
            any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64"))
        )
    ))]
    pub(crate) fn request_attach_contract(&mut self, api: u8) -> Result<()> {
        let profile = self.checked_attach_contract(api)?;
        self.attach.as_mut().ok_or(Bad)?.contract = Some(profile);
        Ok(())
    }

    pub(crate) fn checked_attach_contract(&self, api: u8) -> Result<Contract> {
        let unavailable = Error::Framework;
        let a = self.attach.as_ref().ok_or(unavailable)?;
        let l = self.loader()?;
        let minimum = l.min_sdk.ok_or(unavailable)?;
        if a.contract.is_some()
            || !(4..=20).contains(&api)
            || minimum == 0
            || minimum > u32::from(api)
            || l.files < 2
            || !installed_file(self)?.installed_reference()
        {
            return Err(unavailable);
        }
        installed(self)?;
        application_info(self)?;
        files::source_path(&self.package)?;
        files::data_dir(&self.package)?;
        self.application_class()?;
        let lifecycle = a.lifecycle.as_ref().ok_or(unavailable)?;
        for name in &lifecycle.providers {
            l.lookup(name)?.ok_or(unavailable)?;
        }
        let e = self.early.as_ref().ok_or(unavailable)?;
        let hook = a.pending.as_ref().ok_or(unavailable)?;
        let info = e.lookup.ok_or(unavailable)?;
        let installer = e.installer.ok_or(unavailable)?;
        let loader = e.loader.ok_or(unavailable)?;
        let (sdk, platform) = e.sdk.ok_or(unavailable)?;
        if a.method.is_none()
            || hook.id != e.hook
            || e.handler.is_none()
            || e.lookup_catch.is_none()
            || e.catch.is_none()
            || e.members.len() != 2
            || ![Member::DataDir, Member::SourceDir]
                .iter()
                .all(|m| e.members.values().any(|n| n == m))
            || platform != 0
            || crate::device::field("Landroid/os/Build$VERSION;", "SDK_INT", "I")
                != Some(Field::Static(platform))
            || property("java.vm.version")?.is_some()
            || java::loader_test(LoaderClass::Java, Value::PackageLoader)? != Value::Int(1)
        {
            return Err(unavailable);
        }
        // Require linked calls in complete bodies, not unused method_ids
        // with the right spelling. The normal compiler already checked the
        // exact owners, signatures, control flow, exceptions and monitors.
        let body = |id| -> Result<&[Op]> {
            let i = self
                .bindings
                .iter()
                .position(|b| b.id == id)
                .ok_or(unavailable)?;
            let binding = &self.bindings[i];
            if !e.has(id) || binding.owner != hook.owner {
                return Err(unavailable);
            }
            l.primary_class(&binding.owner, binding.owner_type)?;
            Ok(&self
                .methods
                .get(i)
                .and_then(Option::as_ref)
                .ok_or(unavailable)?
                .ops)
        };
        let init = body(e.initializer)?;
        let predicate = body(e.predicate)?;
        let entry = body(e.hook)?;
        let lookup = body(info)?;
        let locked = body(installer.id)?;
        let query = body(loader)?;
        let calls = |ops: &[Op], service| {
            ops.iter().any(|op| matches!(op,
            Op::Invoke { target: Call::Local(id), .. } if e.services.get(id) == Some(&service)
        ))
        };
        let reads =
            |ops: &[Op]| {
                ops.iter().any(|op| matches!(op,
            Op::Startup(StartupOp::ReadStatic { field, opcode: 0x60, .. }) if *field == sdk
        ))
            };
        if !init.windows(2).any(|pair| {
            matches!(&pair[0],
                Op::Label(_, key) if e.literals.get(key).is_some_and(|v| v == "java.vm.version")
            ) && calls(&pair[1..], Service::Property)
        }) || !calls(init, Service::Init(ObjectKind::Set))
            || !calls(predicate, Service::Decimal)
            || !calls(entry, Service::Lookup)
            || !calls(entry, Service::Init(ObjectKind::Path))
            || !calls(lookup, Service::Owner)
            || !calls(query, Service::PackageLoader)
            || ![entry, locked, query].into_iter().all(reads)
            || !matches!(entry.get(installer.caller.ok_or(unavailable)?),
                Some(Op::Startup(StartupOp::Range { method, .. })) if usize::from(*method)==installer.id)
            || !matches!(locked.get(installer.loader_site.ok_or(unavailable)?),
                Some(Op::Invoke {target:Call::Local(id), ..}) if *id==loader)
            || e.services.get(&loader) != Some(&Service::Loader)
            || e.services.get(&installer.id) != Some(&Service::Install)
        {
            return Err(unavailable);
        }
        let probes: &[_] = if api >= 14 {
            &[LoaderClass::BaseDex]
        } else {
            &[LoaderClass::Dex, LoaderClass::Path]
        };
        for expected in probes {
            if !query
                .iter()
                .any(|op| matches!(op, Op::LoaderTest {class, ..} if class == expected))
            {
                return Err(unavailable);
            }
        }
        installed_file(self)?.check()?;
        Ok(Contract {
            api,
            minimum,
            tested: 0,
            matched: 0,
            #[cfg(feature = "stream-launch")]
            construct_provider: false,
        })
    }
}
