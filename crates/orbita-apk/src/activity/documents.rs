//! Narrow DocumentsContract bridge. A folder token is neither a file path
//! nor a ContentResolver grant. The launcher can only ask Orbita to show
//! Files, with a separate confirmation after the Android Activity finishes.
use super::*;
use crate::dex::Navigation;
use intents::Draft;

const AUTHORITY: &str = "com.android.externalstorage.documents";
const HANDLER: &str = "com.android.documentsui";
pub(super) const BROWSE: &str = "android.provider.action.BROWSE";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Folder {
    Root,
    Directory,
}

impl Folder {
    fn address(self) -> &'static str {
        match self {
            Self::Root => "content://com.android.externalstorage.documents/root/primary",
            Self::Directory => {
                "content://com.android.externalstorage.documents/document/primary%3A"
            }
        }
    }
    fn mime(self) -> &'static str {
        match self {
            Self::Root => "vnd.android.document/root",
            Self::Directory => "vnd.android.document/directory",
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Files {
    browse: bool,
    folder: Option<Folder>,
    available: bool,
}

impl Files {
    pub(super) fn browse() -> Self {
        Self {
            browse: true,
            folder: None,
            available: true,
        }
    }
    pub(super) fn resolved(self) -> bool {
        self.available && self.folder.is_some()
    }
}

impl Activity {
    /// Finished shortcut wants Orbita's file browser. The trusted shell
    /// must obtain confirmation and must never return a file or a URI.
    pub fn requests_file_browser(&self) -> bool {
        self.closed
            && matches!(
                self.state.pending,
                Some(intents::Action::Files { finished: true })
            )
    }
}

impl Budget {
    fn files(&mut self, i: u8) -> Result<&mut Files> {
        match self.intents.get_mut(usize::from(i)) {
            Some(Some(Draft::Files(request))) => Ok(request),
            _ => Err(Bad),
        }
    }

    pub(super) fn unresolved_folder(&self, args: &[Value]) -> bool {
        let [Value::This, Value::Intent(i)] = args else {
            return false;
        };
        matches!(self.intents.get(usize::from(*i)),
            Some(Some(Draft::Files(request))) if !request.resolved())
    }
}

impl State {
    pub(super) fn document_call(
        &self,
        p: &Program,
        op: Navigation,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        use Navigation::*;
        use Value::{Document, Int, Intent, PackageManager};
        let string = |v: Value| v.string_ref(p, self);
        Ok(Some(match (op, args) {
            (BuildRoot | BuildDocument, [authority, id]) if string(*authority)? == AUTHORITY => {
                match (op, string(*id)?.as_ref()) {
                    (BuildRoot, "primary") => Document(Folder::Root),
                    (BuildDocument, "primary:") => Document(Folder::Directory),
                    _ => return Err(Bad),
                }
            }
            (UriText, [Document(folder)]) => Value::Platform(folder.address()),
            (SetDataType, [Intent(i), Document(folder), mime])
                if string(*mime)? == folder.mime() =>
            {
                let draft = b.intents.get_mut(usize::from(*i)).ok_or(Bad)?;
                let mut files = match draft {
                    Some(Draft::Files(f)) if !f.browse || *folder == Folder::Root => *f,
                    Some(Draft::Web {
                        view: true,
                        data: None,
                    }) => Files {
                        browse: false,
                        ..Files::browse()
                    },
                    _ => return Err(Bad),
                };
                files.folder = Some(*folder);
                *draft = Some(Draft::Files(files));
                Intent(*i)
            }
            (Copy, [Intent(i), Intent(other)]) => {
                let files = *b.files(*other)?;
                let dest = b.intents.get_mut(usize::from(*i)).ok_or(Bad)?;
                if dest.is_some() {
                    return Err(Bad);
                }
                *dest = Some(Draft::Files(files));
                return Ok(None);
            }
            (SetPackage, [Intent(i), package]) => {
                // No package lookup. The first-party Android handler maps
                // to the system picker, never to a user-installed package.
                b.files(*i)?.available = *package == Int(0) || string(*package)? == HANDLER;
                Intent(*i)
            }
            (Resolve, [Intent(i), PackageManager]) => {
                if b.files(*i)?.resolved() {
                    Value::FileHandler
                } else {
                    Int(0)
                }
            }
            (LaunchIntent, [PackageManager, id]) => {
                if string(*id)? != HANDLER {
                    return Ok(Some(Int(0)));
                }
                let Intent(i) = b.allocate_intent()? else {
                    return Err(Bad);
                };
                b.intents[usize::from(i)] = Some(Draft::Files(Files {
                    folder: Some(Folder::Root),
                    ..Files::browse()
                }));
                Intent(i)
            }
            // Hints never transfer permission, file data or paths. The
            // system browser runs with its normal profile and defaults.
            (AddFlags, [Intent(i), Int(0 | 1)]) => {
                b.files(*i)?;
                Intent(*i)
            }
            (PutFlag, [Intent(i), key, Int(0 | 1)])
                if string(*key)? == "android.provider.extra.SHOW_ADVANCED" =>
            {
                b.files(*i)?;
                Intent(*i)
            }
            _ => return Err(Bad),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Package;
    use Navigation::*;
    use Value::{Int, PackageManager, Platform as S};

    fn package() -> Package {
        Package::inspect(include_bytes!("../../tests/folders/Folders.apk").to_vec()).unwrap()
    }

    #[test]
    fn directory_shortcut_finishes_without_an_activity_or_a_grant() {
        let package = package();
        assert!(package.info().permissions.is_empty());
        assert!(!package.requests_installed_packages());
        let mut app = package.launch().unwrap();
        assert!(app.requests_file_browser());
        assert!(app.views().is_empty());
        assert_eq!(app.depth(), 0);
        assert!(app.media_request().is_none());
        assert!(app.camera_request().is_none());
        assert!(app.program.catalog.is_empty());
        assert_eq!(app.click(0), Err(Bad));
    }

    #[test]
    fn root_view_resolves_only_the_native_handler_and_never_an_apk_name() {
        let app = package().launch().unwrap();
        let mut b = Budget::new(&app.state).unwrap();
        let call =
            |op, args: &[Value], b: &mut Budget| app.state.document_call(&app.program, op, args, b);
        assert_eq!(
            call(LaunchIntent, &[PackageManager, S("org.unrelated")], &mut b),
            Ok(Some(Int(0)))
        );
        let i = call(LaunchIntent, &[PackageManager, S(HANDLER)], &mut b)
            .unwrap()
            .unwrap();
        let second = b.allocate_intent().unwrap();
        assert_eq!(call(Copy, &[second, i], &mut b), Ok(None));
        assert_eq!(call(Copy, &[i, second], &mut b), Err(Bad));
        assert_eq!(
            call(SetPackage, &[second, S("org.unrelated")], &mut b),
            Ok(Some(second))
        );
        assert!(b.unresolved_folder(&[Value::This, second]));
        assert_eq!(
            call(Resolve, &[second, PackageManager], &mut b),
            Ok(Some(Int(0)))
        );
        assert_eq!(
            call(Resolve, &[i, PackageManager], &mut b),
            Ok(Some(Value::FileHandler))
        );
        let root = call(BuildRoot, &[S(AUTHORITY), S("primary")], &mut b)
            .unwrap()
            .unwrap();
        assert_eq!(
            call(UriText, &[root], &mut b),
            Ok(Some(S(Folder::Root.address())))
        );
        assert_eq!(
            call(SetDataType, &[i, root, S(Folder::Root.mime())], &mut b),
            Ok(Some(i))
        );
        assert_eq!(
            call(SetDataType, &[i, root, S(Folder::Directory.mime())], &mut b),
            Err(Bad)
        );
        assert_eq!(call(AddFlags, &[i, Int(1)], &mut b), Ok(Some(i)));
        assert_eq!(call(AddFlags, &[i, Int(2)], &mut b), Err(Bad));
        assert_eq!(
            call(
                PutFlag,
                &[i, S("android.provider.extra.SHOW_ADVANCED"), Int(1)],
                &mut b
            ),
            Ok(Some(i))
        );
        assert_eq!(
            call(
                PutFlag,
                &[i, S("android.intent.extra.ALLOW_MULTIPLE"), Int(1)],
                &mut b
            ),
            Err(Bad)
        );
    }

    #[test]
    fn documents_reject_raw_paths_and_wrong_authorities() {
        let app = package().launch().unwrap();
        let mut b = Budget::new(&app.state).unwrap();
        for (authority, id) in [
            (AUTHORITY, "primary:../"),
            ("other", "primary:"),
            (AUTHORITY, "/home/user"),
            (AUTHORITY, "primary:Android"),
        ] {
            let args = [S(authority), S(id)];
            for op in [BuildDocument, BuildRoot] {
                assert_eq!(
                    app.state.document_call(&app.program, op, &args, &mut b),
                    Err(Bad)
                );
            }
        }
        assert!(b.uris.is_empty());
        assert!(b.intents.is_empty());
    }
}
