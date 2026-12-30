//! One consented HTTP(S) origin, independent of the browser's library.
//! A host must keep its trusted origin label outside the supplied page area.
use super::{SystemPort, Tab, client, profile, script};
use crate::{
    apps::AppCx,
    geom::Rect,
    shell::Settings,
    system::{
        DirEntry, ExecOutput, HttpClient, HttpProgress, HttpRequest, SysInfo, ThumbnailRequest,
        WallClock,
    },
};
use alloc::{boxed::Box, string::String, vec::Vec};
use orbita_web::Address;

/// A private reader embedded in a native activity. Call cancel on teardown.
pub struct WebView {
    origin: Address,
    page: Option<Box<Tab>>,
}

impl WebView {
    /// Start only after the user has approved this URL. No user-profile
    /// preferences, history or extensions are imported into the activity.
    pub fn open(
        url: &str,
        sys: &mut dyn SystemPort,
        settings: &Settings,
        phone: bool,
        javascript: bool,
        dom_storage: bool,
    ) -> Option<Self> {
        let origin = Address::parse(url)?;
        let mut page = Box::new(Tab::blank(0));
        page.language = settings.language;
        page.device = client::Device::read(settings, phone);
        page.private = true;
        page.prefs = profile::Preferences {
            scripts: javascript,
            external: false,
            shortcuts: false,
            ..profile::Preferences::default().private()
        };
        page.stores = script::Stores::isolated(dom_storage);
        page.navigate(
            origin.as_str(),
            &mut Port {
                sys,
                origin: &origin,
            },
        );
        Some(Self {
            origin,
            page: Some(page),
        })
    }

    /// Advance requests and script jobs without drawing the surface.
    pub fn poll(&mut self, sys: &mut dyn SystemPort) -> bool {
        let Some(page) = self.page.as_mut() else {
            return false;
        };
        let did_work = page.poll(&mut Port {
            sys,
            origin: &self.origin,
        });
        // No new window, APK install card or file picker in an activity.
        page.child = None;
        // Embedded applications cannot inherit browser permission prompts.
        page.session.camera.revoke();
        if matches!(page.problem, Some(super::Problem::Binary)) {
            page.source = None;
            page.problem = Some(super::Problem::Invalid);
        }
        did_work
    }

    /// Paint only the document. Application chrome remains host-owned.
    pub fn ui(&mut self, cx: &mut AppCx<'_>, area: Rect) {
        let Some(page) = self.page.as_mut() else {
            return;
        };
        if area.w < 40. || area.h < 40. {
            return;
        }
        page.session.now = (cx.ui.now * 1000.) as u64;
        page.language = cx.settings.language;
        page.device = client::Device::read(cx.settings, cx.ui.touch);
        if page.session.timed() {
            cx.ui.anims.mark_active();
        }
        cx.ui.push_clip(area, 0.);
        let wid = cx.id("embedded-page");
        let mut port = Port {
            sys: cx.sys,
            origin: &self.origin,
        };
        page.page(
            &mut AppCx {
                ui: cx.ui,
                sys: &mut port,
                settings: cx.settings,
                stats: cx.stats,
                requests: &mut Vec::new(),
                focused: cx.focused,
                wid,
            },
            area,
            None,
        );
        cx.ui.pop_clip();
        page.child = None;
    }

    /// Return one bounded, untrusted message for the host's onJsAlert UI.
    pub fn take_alert(&mut self) -> Option<String> {
        self.page.as_mut()?.session.alert.take()
    }

    /// Revoke outstanding tickets and forget the DOM and both storage areas.
    pub fn cancel(&mut self, sys: &mut dyn SystemPort) {
        if let Some(mut page) = self.page.take() {
            page.release_profile(sys);
            page.cancel(&mut Port {
                sys,
                origin: &self.origin,
            });
        }
    }
}

// Forward only the transport and worker operations required by a page.
// Top-level requests use the same-origin redirect policy in the HTTP stack,
// not just a comparison after a cross-origin request has already happened.
struct Port<'a> {
    sys: &'a mut dyn SystemPort,
    origin: &'a Address,
}

const DENIED: &str = "WebView access denied";

impl Port<'_> {
    fn check(&self, url: &str) -> Result<(), String> {
        if Address::parse(url).is_some_and(|url| self.origin.same_origin(&url)) {
            Ok(())
        } else {
            Err(DENIED.into())
        }
    }
}

impl SystemPort for Port<'_> {
    fn open_v8(
        &mut self,
        epoch: u64,
        url: &str,
        max_source: usize,
    ) -> Option<Box<dyn crate::system::V8Port>> {
        // The script process gets only the existing document channel. Each
        // subsequent fetch still goes through this activity's restricted port.
        self.check(url).ok()?;
        self.sys.open_v8(epoch, url, max_source)
    }

    fn http_browser(
        &mut self,
        url: &str,
        client: HttpClient,
        request: HttpRequest<'_>,
    ) -> Result<u64, String> {
        self.check(url)?;
        let request = match request {
            HttpRequest::Navigate => HttpRequest::Resource(self.origin.as_str()),
            HttpRequest::Resource(page)
            | HttpRequest::Asset(page, _)
            | HttpRequest::ClassicScript { document: page, anonymous: false, .. }
            | HttpRequest::Range(page, _, false)
            | HttpRequest::Fetch { document: page, anonymous: false, .. }
            | HttpRequest::Post(page, _) => {
                self.check(page)?;
                request
            }
            _ => return Err(DENIED.into()),
        };
        self.sys.http_browser(url, client, request)
    }

    fn http_poll(&mut self, ticket: u64) -> Result<HttpProgress, String> {
        let progress = self.sys.http_poll(ticket)?;
        if let HttpProgress::Complete { url, .. } = &progress {
            self.check(url)?;
        }
        Ok(progress)
    }

    fn http_close_assets(&mut self, group: u64) {
        self.sys.http_close_assets(group);
    }
    fn http_cancel(&mut self, ticket: u64) {
        self.sys.http_cancel(ticket);
    }
    fn random_bytes(&self, bytes: &mut [u8]) -> bool {
        self.sys.random_bytes(bytes)
    }
    fn script_worker(
        &mut self,
        run: Box<dyn FnOnce() + Send>,
    ) -> Option<Box<dyn crate::system::ThumbnailTicket<()>>> {
        self.sys.script_worker(run)
    }
    fn web_job(&mut self, run: Box<dyn FnOnce(bool) + Send>) -> ThumbnailRequest<()> {
        self.sys.web_job(run)
    }

    fn info(&self) -> SysInfo {
        SysInfo::default()
    }
    fn cwd(&self) -> String {
        String::new()
    }
    fn network(&self) -> String {
        String::new()
    }
    fn clock(&self) -> Option<WallClock> {
        None
    }
    fn disk_usage(&mut self) -> (u64, u64) {
        (0, 0)
    }
    fn exec(&mut self, _: &str) -> ExecOutput {
        ExecOutput {
            status: 1,
            ..ExecOutput::default()
        }
    }
    fn exec_at(&mut self, _: &mut String, line: &str) -> ExecOutput {
        self.exec(line)
    }
    fn list_dir(&mut self, _: &str) -> Result<Vec<DirEntry>, String> {
        Err(DENIED.into())
    }
    fn read_file(&mut self, _: &str) -> Result<Vec<u8>, String> {
        Err(DENIED.into())
    }
    fn write_file(&mut self, _: &str, _: &[u8]) -> Result<(), String> {
        Err(DENIED.into())
    }
    fn remove(&mut self, _: &str) -> Result<(), String> {
        Err(DENIED.into())
    }
    fn mkdir(&mut self, _: &str) -> Result<(), String> {
        Err(DENIED.into())
    }
}
