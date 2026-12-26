//! Per-callback request storage. No ticket, file, credential or origin
//! context crosses the boundary from Orbita into Android code.
use super::*;
use crate::dex::DownloadOp;

/// Text supplied by the APK. Only the guest browser chooses the saved name.
/// Neither label may replace the URL or the identity of the requesting app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Download {
    /// Exact HTTPS destination supplied by Android code.
    pub url: Arc<str>,
    /// Optional short app-provided title.
    pub title: Option<Arc<str>>,
    /// Optional app-provided explanation.
    pub description: Option<Arc<str>>,
}

impl Download {
    fn new(url: Arc<str>) -> Self {
        Self {
            url,
            title: None,
            description: None,
        }
    }
}

#[derive(Default)]
pub(super) enum Draft {
    #[default]
    Empty,
    Allocated,
    Ready(Download),
    Submitted,
}

fn valid_apk(url: &str) -> bool {
    let Some(link) = url.strip_prefix("https://") else {
        return false;
    };
    let Some((host, path)) = link.split_once('/') else {
        return false;
    };
    let name = path
        .split('?')
        .next()
        .and_then(|p| p.rsplit('/').next())
        .unwrap_or("");
    !host.contains('?')
        && !url.contains('#')
        && web::valid_url(url)
        && (5..=255).contains(&name.len())
        && name
            .get(name.len() - 4..)
            .is_some_and(|ext| ext.eq_ignore_ascii_case(".apk"))
}

impl Draft {
    pub(super) fn allocate(&mut self) -> Result<Value> {
        if !matches!(self, Self::Empty) {
            return Err(Error::Budget);
        }
        *self = Self::Allocated;
        Ok(Value::DownloadRequest)
    }
}

impl State {
    pub(super) fn download_call(
        &mut self,
        p: &Program,
        op: DownloadOp,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        use DownloadOp::*;
        use Value::{DownloadManager, DownloadRequest};
        if !b.gesture
            || self.intent.incoming_text
            || !self.web.request.url.is_empty()
            || b.transfer.is_some()
            || b.configuration.is_some()
            || b.selected
            || !self.created
            || self.pending.is_some()
            || self.camera.pending.is_some()
            || self.media.is_some()
        {
            return Err(Error::Framework);
        }
        match (op, args) {
            (Init, [DownloadRequest, value]) if matches!(b.download, Draft::Allocated) => {
                let url = b.uri(*value)?;
                b.charge(url.len())?;
                if !valid_apk(&url) {
                    return Err(Error::Framework);
                }
                b.download = Draft::Ready(Download::new(url));
                Ok(None)
            }
            (Mime, [DownloadRequest, ty]) if matches!(b.download, Draft::Ready(_)) => {
                let ty = ty.string_ref(p, self)?;
                b.charge(ty.len())?;
                if !ty.eq_ignore_ascii_case(APK_MIME) {
                    return Err(Error::Framework);
                }
                Ok(Some(DownloadRequest))
            }
            (Title | Description, [DownloadRequest, value]) => {
                let label = if *value == Value::Int(0) {
                    None
                } else {
                    let text = value.string_ref(p, self)?;
                    b.charge(text.len())?;
                    let max = if op == Title { 96 } else { 192 };
                    if text.is_empty() {
                        None
                    } else if crate::xml::visible(text.as_ref(), max)
                        && !text.contains(['\u{2028}', '\u{2029}', '\u{200e}', '\u{200f}'])
                    {
                        Some(Arc::from(text.as_ref()))
                    } else {
                        return Err(Error::Framework);
                    }
                };
                let Draft::Ready(download) = &mut b.download else {
                    return Err(Bad);
                };
                if op == Title {
                    download.title = label;
                } else {
                    download.description = label;
                }
                Ok(Some(DownloadRequest))
            }
            (Enqueue, [DownloadManager, DownloadRequest]) => {
                let Draft::Ready(request) = core::mem::replace(&mut b.download, Draft::Submitted)
                else {
                    return Err(Bad);
                };
                self.pending = Some(intents::Action::Download(request));
                Ok(None)
            }
            _ => Err(Bad),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Archive, Info, Package};

    const APK: &[u8] = include_bytes!("../../tests/fetch/Fetch.apk");

    #[test]
    fn internet_must_be_in_the_same_manifest_as_the_program() {
        let zip = Archive::open(APK).unwrap();
        let mut info = Info::inspect(APK).unwrap();
        assert_eq!(info.permissions, ["android.permission.INTERNET"]);
        assert!(info.load(&zip).is_ok());
        info.permissions.clear();
        assert!(matches!(info.load(&zip), Err(Error::Framework)));
        info.permissions
            .push("android.permission.REQUEST_INSTALL_PACKAGES".into());
        assert!(matches!(info.load(&zip), Err(Error::Framework)));
    }

    #[test]
    fn real_click_publishes_only_an_untrusted_immutable_download_request() {
        let package = Package::inspect(APK.to_vec()).unwrap();
        package.installable().unwrap();
        let mut app = package.launch().unwrap();
        let destination = "https://example.org/Example.APK?version=3";
        app.replace_text(2, destination).unwrap();
        assert_eq!(app.click(3), Err(Bad));
        assert_eq!(app.click_for_link(3), Err(Bad));
        assert!(app.state.pending.is_none());
        let saved = app.click_for_handoff(3).unwrap();
        assert_eq!(
            saved,
            Some(ExternalIntent::Download(Download::new(Arc::from(
                destination
            ))))
        );
        assert!(app.state.pending.is_none());
        app.replace_text(2, "https://example.net/other.apk")
            .unwrap();
        assert_eq!(
            saved,
            Some(ExternalIntent::Download(Download::new(Arc::from(
                destination
            ))))
        );
        assert_eq!(
            app.click_for_handoff(3).unwrap(),
            Some(ExternalIntent::Download(Download::new(Arc::from(
                "https://example.net/other.apk"
            ))))
        );
    }

    #[test]
    fn dex_uri_details_cannot_replace_the_url_or_request_a_path() {
        let package =
            Package::inspect(include_bytes!("../../tests/details/Details.apk").to_vec()).unwrap();
        package.installable().unwrap();
        let mut app = package.launch().unwrap();
        let address = "https://sample.example:8443/a/%D0%A4%20b.apk?token=opaque";
        app.replace_text(2, address).unwrap();
        assert_eq!(
            app.click_for_handoff(3).unwrap(),
            Some(ExternalIntent::Download(Download {
                url: Arc::from(address),
                title: Some(Arc::from("sample.example")),
                description: Some(Arc::from("Ф b.apk")),
            }))
        );
        for path in [
            "%E2%80%AEa.apk",
            "%00sample.apk",
            "%0A.apk",
            "%E2%80%A8x.apk",
        ] {
            app.replace_text(2, &alloc::format!("https://sample.example/{path}"))
                .unwrap();
            assert!(app.click_for_handoff(3).is_err());
            assert!(app.state.pending.is_none());
        }
    }

    #[test]
    fn invalid_link_never_creates_an_install_or_navigation_request() {
        let mut app = Package::inspect(APK.to_vec()).unwrap().launch().unwrap();
        for url in [
            "http://example.org/a.apk",
            "https://example.org/?name=a.apk",
            "file:///home/user/a.apk",
            "https://example.org/a.apk#x",
            "https://name@example.org/a.apk",
            "https://example.org/no.apk.html",
            "https://example.org/ab c.apk",
            "https://example.org/.apk",
            "https://example.org?/a.apk",
            "https://example.org/a.zip",
        ] {
            app.replace_text(2, url).unwrap();
            assert_eq!(app.click_for_handoff(3), Err(Error::Framework), "{url}");
            assert!(app.state.pending.is_none());
        }
    }

    #[test]
    fn one_request_per_gesture_and_no_ambient_ticket() {
        let mut app = Package::inspect(APK.to_vec()).unwrap().launch().unwrap();
        let mut budget = Budget::new(&app.state).unwrap();
        let draft = budget.download.allocate().unwrap();
        assert_eq!(budget.download.allocate(), Err(Error::Budget));
        budget.uris.push(Arc::from("https://example.org/a.apk"));
        let args = [draft, Value::Uri(0)];
        let call = |state: &mut State, budget: &mut Budget, op, args: &[Value]| {
            state.download_call(&app.program, op, args, budget)
        };
        assert_eq!(
            call(&mut app.state, &mut budget, DownloadOp::Init, &args),
            Err(Error::Framework)
        );
        budget.gesture = true;
        assert_eq!(
            call(&mut app.state, &mut budget, DownloadOp::Init, &args),
            Ok(None)
        );
        assert_eq!(
            call(&mut app.state, &mut budget, DownloadOp::Init, &args),
            Err(Bad)
        );
        assert_eq!(
            call(
                &mut app.state,
                &mut budget,
                DownloadOp::Mime,
                &[draft, Value::Platform("text/html")]
            ),
            Err(Error::Framework)
        );
        let args = [Value::DownloadManager, draft];
        assert_eq!(
            call(&mut app.state, &mut budget, DownloadOp::Enqueue, &args),
            Ok(None)
        );
        assert_eq!(
            call(&mut app.state, &mut budget, DownloadOp::Enqueue, &args),
            Err(Error::Framework)
        );
        app.state.pending = None;
        assert_eq!(
            call(&mut app.state, &mut budget, DownloadOp::Enqueue, &args),
            Err(Bad)
        );
    }
}
