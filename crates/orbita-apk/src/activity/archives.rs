//! A selected archive is represented by an opaque URI, never by a path
//! supplied by DEX. Only the trusted shell retains the immutable APK.
use super::*;
use crate::{Package, dex::CatalogOp};

/// Android MIME type for a single APK file.
pub const APK_MIME: &str = "application/vnd.android.package-archive";

/// A requested handoff. No request authorizes a network request or a write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExternalIntent {
    /// Untrusted address for the browser confirmation surface.
    Browser(Arc<str>),
    /// Untrusted HTTPS address for a confirmed file transfer only.
    Download(Download),
    /// Offer one line in the system picker. The user must choose a recipient
    /// and review the text before it can reach any other application.
    ShareText(ShareText),
    /// Show the native review of the same user-selected archive, once.
    ReviewArchive,
}

impl Budget {
    pub(super) fn selected_archive_call(&self, target: Call) -> bool {
        self.selected
            && self.archive.is_some()
            && matches!(
                target,
                Call::Catalog(
                    CatalogOp::Manager
                        | CatalogOp::Archive
                        | CatalogOp::LoadLabel
                        | CatalogOp::Label
                )
            )
    }
}

impl State {
    pub(super) fn revoke_archive(&mut self) {
        self.tickets.staged = None;
        for value in &mut self.fields {
            if *value == Value::ArchiveUri {
                *value = Value::Int(0);
            }
        }
    }

    pub(super) fn check_review(&self, p: &Program, b: &Budget) -> Result<()> {
        if !p.install_declared || !b.gesture || !self.fields.contains(&Value::ArchiveUri) {
            return Err(Bad);
        }
        Ok(())
    }
}

impl Activity {
    /// The host must revoke this single-use request when ownership or focus
    /// changes. A URI string alone cannot grant permission to review a file.
    pub fn retains_archive(&self) -> bool {
        !self.closed
            && (self.state.tickets.staged.is_some()
                || self.state.fields.contains(&Value::ArchiveUri))
    }

    /// Return only the APK approved by the user in this exact picker. Its
    /// stream and public PackageInfo are available during onActivityResult.
    /// Only the opaque URI or an exact staged session may request later manual review.
    pub fn archive_result(&mut self, package: &Package) -> Result<()> {
        let request = self.state.media.take().ok_or(Bad)?;
        if request.mime() != APK_MIME || package.info().id == self.program.package_name {
            return Err(Bad);
        }
        package.installable()?;
        let mut b = Budget::new(&self.state)?;
        b.selected = true;
        b.archive = Some(Arc::new(VisiblePackage::from_info(package.info())?));
        b.transfer = Some(drops::Grant::archive(Arc::clone(&package.bytes))?);
        self.selection_event(request, b, -1, Value::Selection)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dex::Navigation::*;
    const OWNER: &[u8] = include_bytes!("../../tests/archive/Archive.apk");
    const APK: &[u8] = include_bytes!("../../tests/counter/Counter.apk");

    fn selected() -> Activity {
        let mut app = Package::inspect(OWNER.to_vec()).unwrap().launch().unwrap();
        app.click(2).unwrap();
        app.archive_result(&Package::inspect(APK.to_vec()).unwrap())
            .unwrap();
        app
    }

    #[test]
    fn install_intent_needs_the_declaration_a_real_gesture_and_a_live_field() {
        let mut app = selected();
        let state = &mut app.state;
        let mut b = Budget::new(state).unwrap();
        let intent = b.allocate_intent().unwrap();
        let install = Value::Platform("android.intent.action.INSTALL_PACKAGE");
        let args = [intent, install, Value::ArchiveUri];
        assert_eq!(
            state.navigate(&app.program, InitView, &args, &mut b),
            Err(Bad)
        );
        b.gesture = true;
        app.program.install_declared = false;
        assert_eq!(
            state.navigate(&app.program, InitView, &args, &mut b),
            Err(Bad)
        );
        app.program.install_declared = true;
        assert_eq!(
            state.navigate(&app.program, InitView, &args, &mut b),
            Ok(None)
        );
        let mut other = state.clone();
        let start = [Value::This, intent];
        assert_eq!(
            other.navigate(&app.program, Start, &start, &mut b),
            Ok(None)
        );
        assert!(matches!(
            other.pending,
            Some(intents::Action::ReviewArchive)
        ));
        state.revoke_archive();
        assert_eq!(
            state.navigate(&app.program, Start, &start, &mut b),
            Err(Bad)
        );
    }

    #[test]
    fn metadata_rejects_untrusted_paths_and_review_cannot_request_write_or_spoof_mime() {
        let mut app = selected();
        let state = &mut app.state;
        let mut b = Budget::new(state).unwrap();
        b.gesture = true;
        let intent = b.allocate_intent().unwrap();
        let view = Value::Platform("android.intent.action.VIEW");
        let p = &app.program;
        assert_eq!(
            state.navigate(p, InitAction, &[intent, view], &mut b),
            Ok(None)
        );
        for mime in [
            "image/png",
            "application/zip",
            "application/octet-stream",
            "*/*",
        ] {
            let args = [intent, Value::ArchiveUri, Value::Platform(mime)];
            assert_eq!(state.navigate(p, SetDataType, &args, &mut b), Err(Bad));
        }
        let args = [intent, Value::ArchiveUri, Value::Platform(APK_MIME)];
        assert_eq!(
            state.navigate(p, SetDataType, &args, &mut b),
            Ok(Some(intent))
        );
        for bits in [2, 3, 64, 128, -1] {
            assert_eq!(
                state.navigate(p, AddFlags, &[intent, Value::Int(bits)], &mut b),
                Err(Bad)
            );
        }
        assert_eq!(
            state.navigate(p, AddFlags, &[intent, Value::Int(1)], &mut b),
            Ok(Some(intent))
        );
        let file = Package::inspect(APK.to_vec()).unwrap();
        b.archive = Some(Arc::new(VisiblePackage::from_info(file.info()).unwrap()));
        for raw in [
            "/home/user/Android/dev.orbita.counter.apk",
            "content://orbita.local/selection.apk",
            "/selection.apk",
        ] {
            let args = [Value::PackageManager, Value::Platform(raw), Value::Int(0)];
            assert_eq!(
                state.catalog_call(p, CatalogOp::Archive, &args, &mut b),
                Ok(Value::Int(0))
            );
        }
    }
}
