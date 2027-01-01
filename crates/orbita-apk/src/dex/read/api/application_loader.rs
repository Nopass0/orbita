//! Keep a single APK class path while linking the closed Application
//! prologue. Secondary projections remain inert until the complete
//! directory, primary declarations and source identity are verified.
use super::*;
use alloc::vec;

struct Application {
    info: Info,
    files: usize,
    directory: Directory,
    primary: Vec<u8>,
    rows: Vec<Row>,
    #[cfg(feature = "stream-launch")]
    providers: Option<crate::providers::Catalog>,
    #[cfg(all(feature = "stream-launch", any(test, feature = "startup-probe")))]
    following: Option<bootstrap::FollowDraft>,
    #[cfg(all(feature = "stream-launch", any(test, feature = "startup-probe")))]
    plain: Vec<bootstrap::PlainDraft>,
    #[cfg(all(feature = "stream-launch", any(test, feature = "startup-probe")))]
    discovery: Option<bootstrap::DiscoveryDraft>,
}

impl ModuleReview for Application {
    const PROVIDERS: bool = cfg!(feature = "stream-launch");

    #[cfg(feature = "stream-launch")]
    fn providers(&mut self, manifest: &[u8], index: Option<orbita_zip::AndroidProviderFiles>) {
        if self
            .info
            .components
            .iter()
            .any(|(kind, _)| *kind == "Provider")
        {
            // The independent lifecycle list survives any unsupported XML.
            // A missing catalog cannot make a provider disappear.
            self.providers = crate::providers::Catalog::parse(manifest, &self.info, index).ok();
        }
    }

    fn manifest(info: Info) -> Result<Self> {
        Ok(Self {
            info,
            files: 0,
            directory: Directory::default(),
            primary: Vec::new(),
            rows: Vec::new(),
            #[cfg(feature = "stream-launch")]
            providers: None,
            #[cfg(all(feature = "stream-launch", any(test, feature = "startup-probe")))]
            following: None,
            #[cfg(all(feature = "stream-launch", any(test, feature = "startup-probe")))]
            plain: Vec::new(),
            #[cfg(all(feature = "stream-launch", any(test, feature = "startup-probe")))]
            discovery: None,
        })
    }

    fn index_members<F: FnMut(usize, &mut [u8]) -> Option<usize>>(
        &mut self,
        members: orbita_zip::AndroidModules<F>,
    ) -> Result<Option<orbita_zip::AndroidDex<F, 32>>> {
        // The primary rows below refer to this exact allocation. Linking
        // still waits for uniqueness, the final page and source checks.
        self.primary =
            members.scan_application_with_primary(|file, body, capacity, _primary| {
                #[cfg(all(feature = "stream-launch", any(test, feature = "startup-probe")))]
                let first = self.directory.rows.len();
                self.index(file, body, capacity)?;
                #[cfg(all(feature = "stream-launch", any(test, feature = "startup-probe")))]
                if let Some(draft) = &mut self.following {
                    // Capture only signed-member candidates while both buffers
                    // are borrowed. Resolving them still waits for select().
                    let locate = |name: &str, primary: bool| {
                        let rows = if primary {
                            &self.directory.rows[..self.rows.len()]
                        } else {
                            &self.directory.rows[first..]
                        };
                        rows.iter()
                            .position(|r| r.owner.get(&self.directory.text) == name)
                    };
                    draft.capture_counter(file, _primary, body, locate);
                }
                Ok::<_, Error>(())
            })?;
        Ok(None)
    }

    fn index(&mut self, file: usize, bytes: &[u8], _: usize) -> Result<()> {
        if file != self.files + 1 || file > 32 {
            return Err(Error::Multidex);
        }
        #[cfg(feature = "stream-launch")]
        let first = self.directory.rows.len();
        self.directory
            .index_member(file, bytes, (file == 1).then_some(&mut self.rows))?;
        // Consume only the checked rows just added for this DEX. The ZIP
        // scanner owns the original bytes, so no secondary image is kept.
        #[cfg(all(feature = "stream-launch", any(test, feature = "startup-probe")))]
        if self.following.is_none()
            && let Some((binary, _)) = self.providers.as_ref().and_then(|p| p.next_details())
        {
            let owner = alloc::format!("L{};", binary.replace('.', "/"));
            let locate = |name: &str| {
                self.directory.rows[first..]
                    .iter()
                    .position(|row| row.owner.get(&self.directory.text) == name)
            };
            if let Some(ordinal) = locate(&owner) {
                self.following =
                    bootstrap::FollowDraft::capture(bytes, file, ordinal, &owner, locate).ok();
            }
        }
        #[cfg(all(feature = "stream-launch", any(test, feature = "startup-probe")))]
        if let Some(catalog) = &self.providers {
            // Project only contiguous, active simple declarations. A
            // secondary DEX may appear before its predecessor's module.
            let mut index = 2;
            while let Some((binary, _, _, _)) = catalog.plain_details(index) {
                let owner = alloc::format!("L{};", binary.replace('.', "/"));
                if let Some(ordinal) = self.directory.rows[first..]
                    .iter()
                    .position(|row| row.owner.get(&self.directory.text) == owner)
                    && let Ok(draft) =
                        bootstrap::PlainDraft::capture(bytes, file, ordinal, &owner, index)
                {
                    self.plain.push(draft);
                }
                index += 1;
            }
            if self.discovery.is_none()
                && let Some((name, _, _)) = catalog.discovery_details(index)
            {
                let owner = alloc::format!("L{};", name.replace('.', "/"));
                let locate = |name: &str| {
                    self.directory.rows[first..]
                        .iter()
                        .position(|r| r.owner.get(&self.directory.text) == name)
                };
                if let Some(row) = locate(&owner) {
                    self.discovery = bootstrap::DiscoveryDraft::capture(
                        bytes,
                        file,
                        row,
                        &owner,
                        index,
                        &catalog.discovery_keys(index)?,
                        locate,
                    )
                    .ok();
                }
            }
        }
        #[cfg(feature = "stream-launch")]
        if let Some(catalog) = &mut self.providers
            && catalog.initial.is_none()
            && let Some(binary) = catalog.first_paths_class()
        {
            let owner = alloc::format!("L{};", binary.replace('.', "/"));
            if let Some(ordinal) = self.directory.rows[first..]
                .iter()
                .position(|entry| entry.owner.get(&self.directory.text) == owner)
            {
                catalog.initial =
                    bootstrap::ProviderStart::capture(bytes, file, ordinal, &owner, |ty| {
                        self.directory.rows[first..]
                            .iter()
                            .position(|row| row.ty == ty)
                    })
                    .ok();
            }
        }
        self.files += 1;
        Ok(())
    }

    fn select(&mut self) -> Result<u32> {
        self.directory.finish()?;
        // A secondary definition cannot impersonate the framework classes
        // used to construct and attach the Application or its class loader.
        for owner in bootstrap::platform_classes() {
            if self.directory.get(owner).is_some() {
                return Err(Error::Framework);
            }
        }
        #[cfg(feature = "stream-launch")]
        if let Some(catalog) = &mut self.providers
            && catalog.initial.is_some()
            && bootstrap::ProviderStart::external_types().any(|s| self.directory.get(s).is_some())
        {
            // An untrusted class cannot service an imported constructor.
            // Retain the original pending provider on this path.
            catalog.initial = None;
        }
        #[cfg(all(feature = "stream-launch", any(test, feature = "startup-probe")))]
        if let Some(start) = self.providers.as_mut().and_then(|p| p.initial.as_mut()) {
            start.finish_cache(|name| self.directory.get(name).map(|c| (c.file, c.ty, c.flags)));
        }
        Ok(0)
    }

    fn inspect(&mut self, _: usize, _: &[u8], _: usize) -> Result<()> {
        Err(Bad)
    }
}

impl SignedClassPath {
    #[cfg(any(
        test,
        all(
            feature = "startup-probe",
            any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64"))
        )
    ))]
    pub(in crate::dex::read::api::directory) fn prepare_application<T>(
        size: usize,
        read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
        link: impl FnOnce(&SignedStartup, &DexIndex<'_>, Vec<String>) -> Result<T>,
    ) -> core::result::Result<(T, Self, crate::signature::PageSeal), SignatureError> {
        let (verified, reads, app, pages) =
            crate::signature::sealed_modules(size, read, Application::manifest)?;
        Self::link_application(size, verified, reads, app, pages, link)
    }

    #[cfg(feature = "stream-launch")]
    pub(in crate::dex::read::api::directory) fn reviewed_application<T>(
        pages: crate::signature::CheckedPages,
        read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
        link: impl FnOnce(&SignedStartup, &DexIndex<'_>, Vec<String>) -> Result<T>,
    ) -> core::result::Result<(T, Self, crate::signature::PageSeal), SignatureError> {
        let (verified, reads, app, seal) =
            crate::signature::checked_modules(pages, read, Application::manifest)?;
        Self::link_application(seal.size(), verified, reads, app, seal, link)
    }

    fn link_application<T>(
        size: usize,
        verified: crate::VerifiedSignature,
        reads: crate::SignedReads,
        app: Application,
        pages: crate::signature::PageSeal,
        link: impl FnOnce(&SignedStartup, &DexIndex<'_>, Vec<String>) -> Result<T>,
    ) -> core::result::Result<(T, Self, crate::signature::PageSeal), SignatureError> {
        // The full v2 check, all DEX CRCs, uniqueness and the final
        // source revalidation precede *any* linking or native lowering.
        let primary = DexIndex::from_checked_rows(vec![Cow::Owned(app.primary)], app.rows)?;
        #[cfg(feature = "stream-launch")]
        let catalog = app.providers;
        #[cfg(all(feature = "stream-launch", any(test, feature = "startup-probe")))]
        let catalog = {
            let mut catalog = catalog;
            if let Some(draft) = app.following
                && let Some(start) = catalog.as_mut().and_then(|p| p.initial.as_mut())
            {
                let lookup = |name: &str| app.directory.get(name).map(|c| (c.file, c.ty, c.flags));
                draft.finish(start, &primary, lookup);
                start.finish_plain(app.plain, lookup);
                if let Some(draft) = app.discovery {
                    draft.finish(start, &primary, lookup);
                }
            }
            catalog
        };
        // Keep every active provider declaration for the lifecycle. A
        // missing private_provider is not evidence of an empty provider set.
        let providers = app
            .info
            .components
            .iter()
            .filter(|entry| entry.0 == "Provider")
            .map(|entry| entry.1.clone())
            .collect();
        let min_sdk = app.info.min_sdk;
        let (report, index) =
            SignedStartup::from_primary(size, verified, reads, app.info, app.files, primary)?;
        let plan = link(&report, &index, providers)?;
        Ok((
            plan,
            Self {
                verified: report.verified,
                reads: report.reads,
                package: report.package,
                min_sdk,
                files: report.files,
                directory: app.directory,
                #[cfg(feature = "stream-launch")]
                providers: catalog,
            },
            pages,
        ))
    }

    pub(crate) fn primary_class(&self, descriptor: &str, ty: usize) -> Result<ClassLocation<'_>> {
        let binary = descriptor
            .strip_prefix('L')
            .and_then(|d| d.strip_suffix(';'))
            .ok_or(Bad)?;
        let class = self.lookup(&binary.replace('/', "."))?.ok_or(Bad)?;
        if class.file != 1 || class.type_id != ty || class.descriptor != descriptor {
            return Err(Bad);
        }
        Ok(class)
    }
}

#[cfg(all(test, any(unix, windows)))]
mod tests {
    use super::*;
    const APK: &[u8] = include_bytes!("../../../../tests/classlinks/ClassLinks.apk");

    fn read(at: usize, out: &mut [u8]) -> Option<usize> {
        out.copy_from_slice(APK.get(at..at + out.len())?);
        Some(out.len())
    }

    #[test]
    fn application_catalog_visits_each_dex_once_and_does_not_expand_code_authority() {
        let standalone = SignedClassPath::read_at(APK.len(), read).unwrap();
        let (primary, path, _) =
            SignedClassPath::prepare_application(APK.len(), read, |report, index, providers| {
                assert!(providers.is_empty());
                assert_eq!(report.files, 2);
                assert_eq!(index.parts.len(), 1);
                // The primary rows captured during the same scan must
                // give exactly the same offsets as a standalone index.
                let separate =
                    DexIndex::build(1, DEX_BYTES, |_, _| Ok(Cow::Borrowed(&index.parts[0])))?;
                assert_eq!(index.classes(), separate.classes());
                for (a, b) in index.rows.iter().zip(&separate.rows) {
                    assert_eq!(
                        (a.start, a.len, a.file, a.ordinal),
                        (b.start, b.len, b.file, b.ordinal)
                    );
                }
                assert!(index.find("Ldev/orbita/classlinks/Helper;").is_none());
                Ok(report.classes)
            })
            .unwrap();
        assert_eq!(path.files, 2);
        assert!(primary < path.classes());
        assert_eq!(path.verified, standalone.verified);
        assert_eq!(path.reads, standalone.reads);
        let helper = path
            .lookup("dev.orbita.classlinks.Helper")
            .unwrap()
            .unwrap();
        assert_eq!(helper.file, 2);
        assert!(
            path.primary_class(helper.descriptor, helper.type_id)
                .is_err()
        );
        let activity = path
            .lookup("dev.orbita.classlinks.LinkActivity")
            .unwrap()
            .unwrap();
        assert_eq!(
            path.primary_class(activity.descriptor, activity.type_id),
            Ok(activity)
        );
        assert!(
            path.primary_class(activity.descriptor, activity.type_id + 1)
                .is_err()
        );
    }

    #[test]
    fn application_catalog_rejects_a_secondary_alias_or_platform_owner() {
        let (_, _, mut app) = crate::signature::modules::<Application>(APK.len(), read).unwrap();
        let owner = app
            .directory
            .rows
            .iter()
            .find(|row| row.file == 1)
            .unwrap()
            .owner;
        app.directory
            .rows
            .iter_mut()
            .find(|row| row.file == 2)
            .unwrap()
            .owner = owner;
        assert_eq!(app.select(), Err(Error::Multidex));

        // Only the private, in-memory catalog is altered. No forged APK
        // or test exception to the normal v2 checks is involved.
        for name in [
            "Landroid/content/ContextWrapper;",
            "Landroid/os/Build$VERSION;",
            "Ljava/lang/ClassLoader;",
            "Ljava/util/HashSet;",
            "Ljava/io/IOException;",
        ] {
            let shadow = app.directory.add(name.as_bytes()).unwrap();
            app.directory
                .rows
                .iter_mut()
                .find(|row| row.file == 2)
                .unwrap()
                .owner = shadow;
            assert_eq!(app.select(), Err(Error::Framework));
        }
    }

    #[test]
    fn application_catalog_cannot_reach_linker_after_a_revocation_or_changed_source() {
        let signed = SignedClassPath::read_at(APK.len(), read).unwrap();
        let last = signed.reads.verification_calls + signed.reads.page_calls;
        for changed in [true, false] {
            let mut count = 0;
            let result = SignedClassPath::prepare_application(
                APK.len(),
                |at, out| {
                    count += 1;
                    let n = read(at, out)?;
                    if count == last {
                        if !changed {
                            return None;
                        }
                        out[0] ^= 1;
                    }
                    Some(n)
                },
                |_, _, _| -> Result<()> { panic!("source revoked before linking") },
            );
            let expected = if changed {
                Error::Changed
            } else {
                Error::Storage
            };
            assert_eq!(result.err(), Some(SignatureError::Input(expected)));
            assert_eq!(count, last);
        }
    }
}
