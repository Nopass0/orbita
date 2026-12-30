//! Native tabs, personal library and bounded HTTP(S) document reader.
//! Downloads retain their own ticket when another tab is raised.

mod capture;
mod charset;
mod chrome;
mod client;
mod css;
pub(crate) mod design;
mod document;
mod dom;
mod download;
mod extensions;
mod forms;
mod fullscreen;
mod grid;
mod history;
mod home;
mod inspect;
mod layout;
mod library;
mod location;
mod media;
mod motion;
mod pages;
mod phone;
mod pip;
mod profile;
mod resources;
mod script;
mod sockets;
mod suggest;
mod tabs;
mod transport;
mod webview;
mod worker;
pub use tabs::BrowserApp;
pub(crate) use tabs::returning::Answer as AndroidAnswer;
#[cfg(feature = "web-timing")]
pub use transport::category as transport_category;
pub use webview::WebView;
#[cfg(test)]
mod integration;
#[cfg(test)]
mod tests;
mod view;

use crate::{
    system::{HttpProgress, SystemPort},
    ui::TextEdit,
};
use alloc::{format, string::String, vec::Vec};
use document::Document;
use layout::Layout;
use orbita_abi::appearance::Language;

const BOOKMARKS: &str = "/home/user/.orbita-bookmarks";
const PREFS: &str = "/home/user/.orbita-browser";
pub(super) const DOWNLOADS: &str = "/home/user/Загрузки";
const MAX_DOCUMENT: usize = 4 * 1024 * 1024;
const MAX_ITEMS: usize = 64;

#[derive(Debug, PartialEq, Eq)]
enum Problem {
    Invalid,
    Limit,
    Cancelled,
    Binary,
    Status(u16),
    Transport(String),
}

#[derive(Debug, Default, Copy, Clone, PartialEq, Eq)]
enum Panel {
    #[default]
    Page,
    Bookmarks,
    History,
    Downloads,
    Settings,
    Extensions,
}

#[derive(Clone, Copy)]
enum TabAction {
    New,
    Mode(bool),
    Library(Panel),
    Return,
    Restore,
    Show(usize),
    Close(usize),
    Overview,
    Forget,
}

struct Transfer {
    started: u64,
    method: &'static str,
    ticket: u64,
    confined: bool,
    received: usize,
    total: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Media {
    Html,
    Text,
    Binary,
    Android(download::Android),
    Preview(resources::Preview),
}

struct Source {
    // The attested destination of the last explicit save belongs to this
    // response only. Never reconstruct a path from the displayed remote name.
    saved: Option<String>,
    // A display hint, never an input to saving or installing a file.
    display_name: Option<alloc::boxed::Box<str>>,
    archive: bool,
    kind: Media,
    charset: charset::Charset,
    bytes: Vec<u8>,
}

#[derive(Default)]
struct Find {
    edit: TextEdit,
    query: String,
    matches: Vec<usize>,
    selected: usize,
    restoring: bool,
}

struct Tab {
    #[cfg(feature = "web-timing")]
    trace: Option<(u64, &'static str, [u32; 8], Option<[u32; 10]>, u8)>,
    slot: u64,
    private: bool,
    transport_partition: u64,
    owns_library: bool,
    library_parent: Option<u64>,
    epoch: u64,
    address: TextEdit,
    query: TextEdit,
    suggestions: suggest::Suggestions,
    confirm_clear: bool,
    history: Vec<String>,
    routes: history::Routes,
    current: usize,
    bookmarks: Vec<String>,
    downloads: Vec<String>,
    files: download::Queue,
    panel: Panel,
    scroll: f32,
    visible_scroll: f32,
    colors: Option<(crate::Color, crate::Color)>,
    list_scroll: f32,
    source: Option<Source>,
    document: Document,
    layout: Layout,
    pending: Option<Transfer>,
    resources: resources::Resources,
    session: script::Session,
    stores: script::Stores,
    forms: forms::Forms,
    motion: motion::Motion,
    redirects: u8,
    retune: Option<profile::Preferences>,
    problem: Option<Problem>,
    failure_details: bool,
    find: Option<Find>,
    language: Language,
    device: client::Device,
    prefs: profile::Preferences,
    extensions: extensions::Profile,
    manager: Option<alloc::boxed::Box<extensions::Manager>>,
    inspector: Option<alloc::boxed::Box<inspect::Inspector>>,
    visited: Vec<String>,
    outgoing: Option<TabAction>,
    child: Option<tabs::links::Child>,
    visit: Option<alloc::boxed::Box<tabs::returning::Visit>>,
}

fn bookmarks(sys: &mut dyn SystemPort) -> Vec<String> {
    let mut result = Vec::new();
    if let Ok(data) = sys.read_file(BOOKMARKS)
        && data.len() <= MAX_ITEMS * (location::LIMIT + 1)
        && let Ok(text) = core::str::from_utf8(&data)
    {
        for line in text.lines().take(MAX_ITEMS) {
            if let Ok(path) = location::display(line)
                && !result.contains(&path)
            {
                result.push(path);
            }
        }
    }
    result
}

impl Tab {
    fn blank(slot: u64) -> Self {
        Self {
            slot,
            private: false,
            transport_partition: 0,
            owns_library: false,
            library_parent: None,
            epoch: 0,
            #[cfg(feature = "web-timing")]
            trace: None,
            address: TextEdit::default(),
            query: TextEdit::default(),
            suggestions: Default::default(),
            confirm_clear: false,
            history: alloc::vec![location::HOME.into()],
            routes: Default::default(),
            current: 0,
            bookmarks: Vec::new(),
            downloads: Vec::new(),
            files: Default::default(),
            panel: Panel::Page,
            scroll: 0.,
            visible_scroll: 0.,
            colors: None,
            list_scroll: 0.,
            source: None,
            document: Document::default(),
            layout: Layout::default(),
            pending: None,
            resources: Default::default(),
            session: Default::default(),
            stores: Default::default(),
            forms: Default::default(),
            motion: Default::default(),
            redirects: 0,
            retune: None,
            problem: None,
            failure_details: false,
            find: None,
            language: Language::Russian,
            device: client::Device::default(),
            prefs: profile::Preferences::default(),
            extensions: Default::default(),
            manager: None,
            inspector: None,
            visited: Vec::new(),
            outgoing: None,
            child: None,
            visit: None,
        }
    }

    fn new(arg: Option<&str>, sys: &mut dyn SystemPort) -> Self {
        Self::launch(arg, sys, Language::Russian, client::Device::default())
    }

    fn launch(
        arg: Option<&str>,
        sys: &mut dyn SystemPort,
        language: Language,
        device: client::Device,
    ) -> Self {
        let mut app = Self::blank(0);
        app.language = language;
        app.device = device;
        app.owns_library = true;
        app.bookmarks = bookmarks(sys);
        app.prefs = profile::Preferences::read(sys);
        app.extensions = extensions::Profile::read(sys);
        app.visited = profile::entries(sys, profile::VISITS);
        app.downloads = profile::entries(sys, profile::SAVED);
        app.navigate(location::launch_address(arg.unwrap_or(location::HOME)), sys);
        app
    }

    fn url(&self) -> &str {
        &self.history[self.current]
    }

    fn navigate(&mut self, input: &str, sys: &mut dyn SystemPort) {
        let address = location::display(input);
        let url = address.unwrap_or_else(|_| {
            if input.len() <= location::LIMIT && !input.contains(char::is_control) {
                input.into()
            } else {
                String::new()
            }
        });
        if self.follow_anchor(&url) {
            return;
        }
        self.target(url);
        self.load(sys);
    }

    fn target(&mut self, url: String) {
        if self.url() != url {
            self.branch();
            self.history.truncate(self.current + 1);
            if self.history.len() == MAX_ITEMS {
                self.history.remove(0);
            }
            self.current = self.history.len();
            self.history.push(url);
        }
    }

    fn prepare_target(&mut self, sys: &mut dyn SystemPort) {
        self.manager = None;
        self.child = None;
        if let Some(tools) = self.inspector.as_mut() {
            tools.navigation();
        }
        let now = self.session.now;
        self.cancel(sys);
        self.session.now = now;
        self.epoch = self.epoch.wrapping_add(1);
        self.routes.reset(
            self.current,
            self.url().contains('#') && orbita_web::Address::parse(self.url()).is_some(),
        );
        self.resources = Default::default();
        self.forms = Default::default();
        self.motion = Default::default();
        self.redirects = 0;
        self.retune = None;
        self.scroll = 0.;
        self.visible_scroll = 0.;
        self.colors = None;
        self.panel = Panel::Page;
        self.find = None;
        self.problem = None;
        self.failure_details = false;
        self.source = None;
        self.document = Document::default();
        self.layout = Layout::default();
        self.address = TextEdit::new(if self.url() == location::HOME {
            ""
        } else {
            self.url()
        });
    }

    /// Native, user-confirmed form submission. The URL was resolved as
    /// HTTP(S) against the document. A body is never interpreted as an
    /// address or command, and history never replays a POST on reload.
    fn submit_form(
        &mut self,
        url: String,
        body: Option<orbita_web::Post>,
        sys: &mut dyn SystemPort,
    ) {
        let page = String::from(self.url());
        let Some(url) = resources::same_origin(&page, &url) else {
            return;
        };
        self.target(url);
        self.prepare_target(sys);
        let method = if body.is_some() { "POST" } else { "GET" };
        let request = match body {
            Some(post) => orbita_web::BrowserRequest::Post(&page, post),
            None => orbita_web::BrowserRequest::Resource(&page),
        };
        let client = self.identity();
        let result = sys.http_browser(self.url(), client, request);
        match result {
            Ok(ticket) => {
                self.pending = Some(Transfer {
                    ticket,
                    method,
                    started: self.session.now,
                    confined: true,
                    received: 0,
                    total: None,
                })
            }
            Err(e) => {
                self.request_failed(method, &e);
                self.problem = Some(Problem::Transport(e));
            }
        }
        self.visit(sys);
    }

    fn request_failed(&mut self, method: &'static str, reason: &str) {
        self.resources.network.record(
            &self.history[self.current],
            "Doc",
            method,
            inspect::Reply::Failed(reason),
            (self.session.now, self.session.now),
        );
    }

    fn load(&mut self, sys: &mut dyn SystemPort) {
        self.prepare_target(sys);
        let result = match location::typed(self.url()) {
            Ok(url) if url == location::HOME => {
                self.query = TextEdit::default();
                Ok(())
            }
            Ok(url) if url == location::HELP => self.help(),
            Ok(url) if Panel::route(&url).is_some() => {
                self.read_panel(Panel::route(&url).unwrap_or_default(), sys);
                Ok(())
            }
            Ok(url) if url.starts_with('/') => {
                let name = url.rsplit('/').next().unwrap_or("");
                let file = sys
                    .list_dir(&crate::system::parent_path(&url))
                    .map_err(Problem::Transport)
                    .and_then(|files| {
                        files
                            .into_iter()
                            .find(|f| !f.is_dir && f.name == name)
                            .ok_or(Problem::Invalid)
                    });
                file.and_then(|f| {
                    if f.size > MAX_DOCUMENT as u64 {
                        return Err(Problem::Limit);
                    }
                    self.accept(sys.read_file(&url).map_err(Problem::Transport)?, "")
                })
            }
            Ok(url) => sys
                .http_browser(&url, self.identity(), orbita_web::BrowserRequest::Navigate)
                .map_err(|e| {
                    self.request_failed("GET", &e);
                    Problem::Transport(e)
                })
                .map(|ticket| {
                    self.pending = Some(Transfer {
                        ticket,
                        method: "GET",
                        started: self.session.now,
                        confined: false,
                        received: 0,
                        total: None,
                    });
                }),
            Err(problem) => Err(problem),
        };
        self.problem = result.err();
        self.visit(sys);
    }

    fn help(&mut self) -> Result<(), Problem> {
        let home = self
            .language
            .text(include_str!("home.html"), include_str!("home-en.html"));
        self.document = Document::html(home, true)?;
        self.layout = Layout::default();
        Ok(())
    }

    fn accept(&mut self, bytes: Vec<u8>, content_type: &str) -> Result<(), Problem> {
        self.accept_from(bytes, content_type, None)
    }

    fn accept_from(
        &mut self,
        bytes: Vec<u8>,
        content_type: &str,
        requested: Option<&str>,
    ) -> Result<(), Problem> {
        if bytes.len() > orbita_apk::MAX_APK {
            return Err(Problem::Limit);
        }
        let ty = content_type;
        let content_type = content_type
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let path = self
            .url()
            .split('?')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let html = content_type == "text/html"
            || (content_type.is_empty() && (path.ends_with(".html") || path.ends_with(".htm")));
        let kind = if let Some(apk) = download::Android::detect(&content_type, &path, &bytes) {
            Media::Android(apk)
        } else if bytes.len() > MAX_DOCUMENT {
            // A server-supplied MIME or file name alone cannot raise the
            // document budget. The APK directory must have checked out.
            return Err(Problem::Limit);
        } else if let Some(media) = resources::Preview::detect(&content_type, &path, &bytes) {
            Media::Preview(media)
        } else if html {
            Media::Html
        } else if content_type.is_empty()
            || content_type.starts_with("text/")
            || content_type == "application/json"
        {
            Media::Text
        } else {
            Media::Binary
        };
        let charset = if matches!(kind, Media::Html | Media::Text) {
            charset::Charset::document(&bytes, ty, html)
        } else {
            Default::default()
        };
        self.source = Some(Source {
            saved: None,
            display_name: None,
            archive: bytes.starts_with(b"PK\x03\x04")
                && (matches!(
                    content_type.as_str(),
                    "application/zip" | "application/x-zip-compressed"
                ) || path.split('#').next().is_some_and(|s| s.ends_with(".zip"))),
            bytes,
            kind,
            charset,
        });
        let result = self.parse();
        // Preserve the exact original payload for saving, including a
        // binary response erroneously labelled as text by its server.
        if matches!(result, Err(Problem::Binary))
            && let Some(source) = &mut self.source
            && matches!(source.kind, Media::Html | Media::Text)
        {
            source.kind = Media::Binary;
        }
        if let Some(source) = &mut self.source {
            source.set_download_name(&self.history[self.current], requested);
        }
        result
    }

    fn parse(&mut self) -> Result<(), Problem> {
        self.layout = Layout::default();
        self.document = Document::default();
        let Some(source) = &self.source else {
            return Ok(());
        };
        if let Media::Preview(media) = source.kind {
            if !self.prefs.images {
                return Err(Problem::Binary);
            }
            self.document =
                self.resources
                    .preview(
                        media,
                        &self.history[self.current],
                        &source.bytes,
                        !self.session.hidden,
                    )?;
            return Ok(());
        }
        if matches!(source.kind, Media::Binary | Media::Android(_)) {
            return Err(Problem::Binary);
        }
        let text = source.charset.read(&source.bytes, MAX_DOCUMENT)?;
        self.document = match source.kind {
            Media::Html => Document::parse_html(
                &text,
                self.prefs.css,
                self.prefs.scripts,
                if self.private {
                    None
                } else {
                    self.extensions.style(self.url())
                },
            )?,
            Media::Text => Document::plain(&text),
            Media::Binary | Media::Android(_) | Media::Preview(_) => return Err(Problem::Binary),
        };
        drop(text);
        self.document.charset = source.charset;
        if source.kind == Media::Html {
            self.session.configure(&self.document, self.prefs.scripts);
            self.resources
                .scan(&mut self.document, &self.history[self.current], self.prefs);
            self.resources.begin_first_paint(self.session.now);
            // The address bar already shows progress while
            // styles are pending. Avoid building and discarding a full
            // unstyled box tree, including on a headless WebView.
            if !self.resources.waiting_for_styles() {
                self.document.prepare(css::Viewport::default())?;
            }
        }
        Ok(())
    }

    fn awaiting_page(&self) -> bool {
        self.pending.is_some() || (self.problem.is_none() && self.resources.waiting_for_styles())
    }

    fn is_loading(&self) -> bool {
        self.pending.is_some()
            || self.resources.busy()
            || self.session.starting()
            || self.session.awaiting_async_scripts()
    }

    fn poll_page(&mut self, sys: &mut dyn SystemPort) -> bool {
        if let Some(previous) = self.retune.take() {
            let preview = self
                .source
                .as_ref()
                .is_some_and(|s| matches!(s.kind, Media::Preview(_)));
            if (preview && self.prefs.images != previous.images)
                || (!preview && self.prefs.scripts && !previous.scripts)
            {
                // Enabling a script context needs its original source.
                // Parse the retained document, never resubmit its form.
                self.cancel(sys);
                self.resources = Default::default();
                self.forms = Default::default();
                self.problem = self.parse().err();
            } else if !preview && self.problem.is_none() {
                // Restyling and media changes must not replay script-side
                // requests or throw away a partially filled form.
                let mut allowed = self.prefs;
                if previous.external && !self.prefs.external && self.resources.foreign_scripts {
                    // A realm containing foreign code cannot be partially
                    // revoked. Keep its rendered document without replaying
                    // scripts or sending another form when the setting changes.
                    allowed.scripts = false;
                }
                if !allowed.scripts {
                    self.forms.discard_pointer();
                    self.session = Default::default();
                }
                let url = &self.history[self.current];
                if !allowed.images {
                    self.session.cancel_captions();
                }
                self.resources.restrict(sys, allowed);
                self.resources.scan(&mut self.document, url, self.prefs);
                self.document.restyle(self.prefs.css);
                self.layout = Default::default();
            }
            return true;
        }
        if self.problem.is_some()
            || self
                .source
                .as_ref()
                .is_none_or(|s| !matches!(s.kind, Media::Html | Media::Preview(_)))
        {
            return false;
        }
        self.resources.now = self.session.now;
        self.resources.client = self.network_profile();
        let url = &self.history[self.current];
        if self.session.hidden {
            self.forms.discard_pointer();
            self.resources.hide_live();
        }
        let held = self.resources.waiting_for_styles();
        let work = self.resources.poll(sys, &mut self.document, url);
        // Live sockets are independent of the page load spinner. Never wake
        // a parked realm to deliver script events in the background.
        if self.session.enabled && !self.session.hidden {
            self.resources.sockets.poll(sys);
        }
        // One present before the initial geometry snapshot. Unlike waiting
        // on nonempty layout boxes, yielding once cannot stall a headless
        // WebView, a background tab or a document with no visible boxes.
        if held
            && !self.resources.waiting_for_styles()
            && self.session.enabled
            && !self.session.hidden
        {
            return true;
        }
        if self
            .source
            .as_ref()
            .is_some_and(|s| matches!(s.kind, Media::Preview(_)))
        {
            if !self.resources.busy()
                && self.resources.surfaces.is_empty()
                && self.resources.live_key().is_none()
            {
                self.problem = Some(Problem::Binary);
                return true;
            }
            return work;
        }
        if self.session.enabled {
            let pip = self.pip_node();
            self.session.pip_state(pip);
            self.session.fullscreen.state(
                self.resources.fullscreen.as_ref().map(|video| (video.key, video.shown))
            );
        }
        let page = script::Page {
            stores: &mut self.stores,
            doc: &self.document,
            layout: &self.layout,
            url,
            lang: self.language,
            region: self.resources.client.region(),
            scroll: self.visible_scroll,
            zoom: self.prefs.zoom,
        };
        #[cfg(feature = "web-timing")]
        let starting = self.session.enabled && self.session.starting();
        let polled = self.session.poll(sys, &mut self.resources, page);
        #[cfg(feature = "web-timing")]
        if starting && !self.session.starting() && self.session.paused_at().is_none() {
            if let Some(counts) = self.session.initial_v8_errors() {
                sys.web_v8_group(self.epoch, self.resources.identity().document);
                sys.web_script_errors(self.epoch, counts);
                if let Some(missing) = self.session.initial_missing_scripts() {
                    sys.web_missing_scripts(self.epoch, missing);
                }
                if let Some(kinds) = self.session.initial_exception_kinds() {
                    sys.web_exception_kinds(self.epoch, kinds);
                    if let Some(mask) = self.session.initial_reference_globals() {
                        sys.web_reference_globals(self.epoch, mask);
                        if let Some((codes, sources)) = self.session.initial_api_clues() {
                            sys.web_api_clues(self.epoch, codes);
                            sys.web_api_sources(self.epoch, sources);
                            if let Some(receiver) = self.session.initial_api_receiver() {
                                sys.web_api_receiver(self.epoch, receiver);
                                if let Some(ids) = self.session.initial_api_misses() {
                                    sys.web_api_misses(self.epoch, ids);
                                    if let Some(site) = self.session.initial_prototype_site() {
                                        sys.web_prototype_site(self.epoch, site);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            sys.web_scripts(
                self.epoch,
                self.session.fault.is_none(),
                self.session.errors,
            );
            let cost = self.session.initial_cost;
            if cost.clock.is_some() {
                sys.web_script_cost(self.epoch, cost.calls, cost.us);
                #[cfg(feature = "web-v8-wait")]
                if let Some(counts) = self.session.initial_callback_waits() {
                    sys.web_callback_waits(self.epoch, counts);
                }
            }
        }
        match polled {
            core::task::Poll::Pending => true,
            core::task::Poll::Ready(None) => work,
            core::task::Poll::Ready(Some((change, action))) => {
                if change.tree.is_some() || !change.edits.is_empty() {
                    if let Some(tree) = change.tree {
                        self.document.tree = tree;
                    } else {
                        change.edits.apply(&mut self.document.tree);
                    }
                    self.forms.replace(&self.document.tree);
                    self.document.title = self.document.tree.title();
                    let attaching = change
                        .source
                        .as_ref()
                        .and_then(resources::source::Command::binding);
                    self.resources
                        .scan_with_source(&mut self.document, url, self.prefs, attaching);
                    self.resources.reconcile_async_scripts(sys, false);
                    self.document.restyle(self.prefs.css);
                    self.layout = Layout::default();
                }
                self.resources
                    .commit_canvases(&self.document.tree, change.canvases);
                self.session.prepare_scripts(
                    &mut self.resources,
                    &self.document.tree,
                    url,
                    change.scripts,
                );
                if let Some(command) = change.source {
                    self.resources
                        .source_command(command, &self.document, url, self.prefs);
                }
                for control in change.media {
                    control.apply(&mut self.resources, action);
                }
                for (key, value, checked) in change.values {
                    self.forms.write(&self.document.tree, key, &value, checked);
                }
                if change.focus.is_some() {
                    self.forms.next_focus = change.focus;
                }
                for request in change.fetch {
                    self.resources.fetch(sys, url, request);
                }
                for command in change.sockets {
                    let identity = self.resources.identity();
                    self.resources.sockets.apply(sys, url, identity, self.prefs.external, command);
                }
                self.script_routes(change.routes);
                if let Some(y) = change.scroll {
                    // Only the document's own vertical viewport is affected.
                    // The native scroll widget applies the current content bound.
                    self.scroll = y as f32 * f32::from(self.prefs.zoom) / 100.;
                }
                if let Some(cmd) = change.capture {
                    let eligible = !self.session.hidden
                        && self.panel == Panel::Page
                        && self.epoch != 0
                        && self.resources.fullscreen.is_none()
                        && self.resources.pip.is_none()
                        && orbita_web::Address::parse(self.url()).is_some_and(|a| a.secure());
                    let click = matches!(action, script::DefaultAction::Click(_));
                    self.session.camera.apply(cmd, eligible, click);
                }
                if let Some((token, target)) = change.pip {
                    let allowed = !self.session.hidden
                        && self.panel == Panel::Page
                        && (target.is_none() || matches!(action, script::DefaultAction::Click(_)));
                    let accepted = allowed && self.request_pip(target);
                    self.session.pip_result(token, accepted);
                }
                if let Some((token, target)) = change.fullscreen {
                    let allowed = target.is_none() || matches!(action, script::DefaultAction::Click(_));
                    let accepted = allowed && self.request_fullscreen(target);
                    self.session.fullscreen.result(token, accepted);
                }
                if let Some(popup) = change.popup
                    && self.popup(action, &popup)
                {
                    return true;
                }
                if let Some(go) = change.redirect
                    && self.redirects < 4
                    && let Some(target) = resources::same_origin(self.url(), &go)
                        .and_then(|v| location::with_anchor(v, &go).ok())
                        .filter(|target| target != self.url())
                {
                    let n = self.redirects + 1;
                    self.navigate(&target, sys);
                    self.redirects = n;
                } else if !change.prevented && !self.default_action(action, sys) {
                    self.dispatch(sys);
                }
                true
            }
        }
    }

    /// Current ticket, received body bytes and optional declared total for
    /// progress notifications. No address or response data is exposed here.
    pub fn transfer(&self) -> Option<(u64, usize, Option<usize>)> {
        self.pending
            .as_ref()
            .map(|job| (job.ticket, job.received, job.total))
    }

    #[cfg(feature = "web-timing")]
    fn trace_page(&mut self, sys: &dyn SystemPort, work: bool) {
        if self.session.fault.is_none() {
            if !self.session.enabled {
                return;
            }
            // Publish the styled document once, even when parsing a large
            // script takes longer than the observation window. This is not
            // a successful JS completion or proof of a rendered frame.
            if self.session.starting()
                && (self.resources.waiting_for_styles()
                    || self.trace.is_some_and(|(doc, ..)| doc == self.epoch))
            {
                return;
            }
        }
        // An append or src change need not alter the page state or node count.
        let target = match self.play_target() {
            None => 0,
            Some(media::PlayTarget::Movie(_)) => 1,
            Some(media::PlayTarget::Live(_)) => 2,
            Some(media::PlayTarget::MediaSource(_)) => 3,
        };
        self.resources.trace_decoder(sys, self.epoch, target);
        self.resources.trace_media(sys, self.epoch);
        let state = match self.session.fault {
            Some(script::Fault::Entropy) => "entropy",
            Some(script::Fault::Capacity) => "capacity",
            Some(script::Fault::Timeout) => "timeout",
            Some(script::Fault::Message) => "message",
            Some(script::Fault::Engine) => "engine",
            None if self.session.starting() => "document",
            None if self.resources.busy() => "network",
            None if work => "busy",
            None => "idle",
        };
        let (ordinary, reserved) = self.resources.admission_counts();
        let counts = [
            self.document.tree.nodes.len() as u32,
            self.layout.boxes.len() as u32,
            self.document.styles.len() as u32,
            ordinary as u32,
            reserved as u32,
            self.resources.failures as u32,
            self.session.import_attempts() as u32,
            self.session.errors,
        ];
        let late = self.session.late_v8_counts();
        let mut events = 0;
        if let Some((doc, last, before, previous_late, sent)) = self.trace
            && doc == self.epoch
        {
            // Avoid serial I/O on a spinning timer. Still report a later
            // terminal fault at the first transition into a failed state.
            if (last == state && before == counts && previous_late == late)
                || (sent >= 48 && (self.session.fault.is_none() || last == state))
            {
                return;
            }
            events = sent;
        }
        self.trace = Some((self.epoch, state, counts, late, events + 1));
        sys.web_assets(self.epoch, self.resources.asset_counts());
        if let Some(late) = late {
            #[cfg(feature = "web-request-profile")]
            if let Some(counts) = self.session.late_exception_counts() {
                sys.web_late_kinds(self.epoch, counts);
            }
            if let Some(counts) = self.session.late_dom_counts() {
                sys.web_late_dom(self.epoch, counts);
            }
            sys.web_late_scripts(self.epoch, late);
        }
        sys.web_page(self.epoch, state, counts);
    }

    /// Consume one bounded network slice. Returns true during a transfer and
    /// once on completion or error so the desktop can present the final state.
    pub fn poll(&mut self, sys: &mut dyn SystemPort) -> bool {
        let Some(transfer) = self.pending.as_mut() else {
            let work = self.poll_page(sys);
            #[cfg(feature = "web-timing")]
            self.trace_page(sys, work);
            return work;
        };
        let outcome = sys.http_poll(transfer.ticket);
        let response = match &outcome {
            Ok(HttpProgress::Receiving { received, total }) => {
                transfer.received = *received;
                transfer.total = *total;
                return true;
            }
            Ok(reply @ HttpProgress::Complete { url, .. })
                if orbita_web::Address::parse(url).is_some()
                    && (!transfer.confined
                        || resources::same_origin(&self.history[self.current], url).is_some()) =>
            {
                inspect::Reply::Response(reply)
            }
            Ok(_) => inspect::Reply::Blocked,
            Err(error) => inspect::Reply::Failed(error),
        };
        let accepted = matches!(response, inspect::Reply::Response(_));
        self.resources.network.record(
            &self.history[self.current],
            "Doc",
            transfer.method,
            response,
            (transfer.started, self.session.now),
        );
        let result = match outcome {
            Ok(HttpProgress::Complete {
                url,
                status,
                content_type,
                body,
                ..
            }) if accepted => {
                let url = if self.url().split('#').next() == Some(url.as_str()) {
                    location::with_anchor(url.clone(), self.url()).unwrap_or(url)
                } else {
                    self.routes.anchor = false;
                    url
                };
                if self.address.text == self.url() {
                    self.address = TextEdit::new(&url);
                }
                let requested = core::mem::replace(&mut self.history[self.current], url);
                if (200..300).contains(&status) {
                    self.accept_from(body, &content_type, Some(&requested))
                } else {
                    Err(Problem::Status(status))
                }
            }
            Ok(_) => Err(Problem::Invalid),
            Err(error) => Err(Problem::Transport(error)),
        };
        self.pending = None;
        self.problem = result.err();
        if self.problem.is_none()
            && self.source.as_ref().is_some_and(|s| s.kind == Media::Html)
            && self.resources.busy()
        {
            // Start the first batch as soon as the document is parsed. A
            // paint, a script quantum or another tab must not add a frame
            // of latency before opening the CSS and JS connections.
            self.resources.now = self.session.now;
            self.resources.client = self.network_profile();
            self.resources.poll(sys, &mut self.document, &self.history[self.current]);
        }
        self.visit(sys);
        true
    }

    /// Stop an outstanding transfer without publishing partial content.
    pub fn cancel(&mut self, sys: &mut dyn SystemPort) {
        self.resources.cancel(sys);
        self.resources.publish_styles(&mut self.document);
        self.forms.discard_pointer();
        self.session = Default::default();
        if let Some(transfer) = self.pending.take() {
            sys.http_cancel(transfer.ticket);
            self.problem = Some(Problem::Cancelled);
        }
    }

    fn toggle_bookmark(&mut self, sys: &mut dyn SystemPort) -> Result<(), String> {
        let url = location::display(self.url())
            .map_err(|_| self.language.text("Некорректный адрес", "Invalid address"))?;
        let mut updated = if self.private {
            self.bookmarks.clone()
        } else {
            bookmarks(sys)
        };
        if url == location::HOME {
            return Err(self
                .language
                .text(
                    "Откройте страницу для добавления в закладки",
                    "Open a page to bookmark it",
                )
                .into());
        }
        if let Some(index) = updated.iter().position(|u| *u == url) {
            updated.remove(index);
        } else {
            if updated.len() == MAX_ITEMS {
                return Err(self
                    .language
                    .text("Список закладок заполнен", "Bookmark limit reached")
                    .into());
            }
            updated.push(url);
        }
        if !self.private {
            sys.write_file(BOOKMARKS, updated.join("\n").as_bytes())?;
        }
        self.bookmarks = updated;
        Ok(())
    }

    fn save(&mut self, sys: &mut dyn SystemPort) -> Result<String, String> {
        let Some(source) = &mut self.source else {
            return Err(self.language.text("Нет документа", "No document").into());
        };
        let ext = match source.kind {
            Media::Html => "html",
            Media::Text => "txt",
            Media::Binary if source.archive => "zip",
            Media::Binary => "bin",
            Media::Android(_) => "apk",
            Media::Preview(media) => media.extension,
        };
        // Preserve package identifiers for passive archive formats. APKs and
        // unrecognised payloads always get a generated name.
        let archive = source.display_name.as_deref()
            .filter(|_| matches!(source.kind, Media::Binary))
            .and_then(|label| download::ArchiveName::parse(label, &source.bytes));
        let path = save_response(sys, "Orbita", ext, &source.bytes, archive)?;
        source.saved = Some(path.clone());
        if let Media::Android(state) = &mut source.kind
            && let Some(saved) = download::Android::saved(&path)
        {
            *state = saved;
        }
        self.track_download(sys, &path);
        Ok(path)
    }

    fn track_download(&mut self, sys: &mut dyn SystemPort, path: &str) {
        if self.private {
            // The file is an explicit user save. Its index is transient.
            if self.downloads.len() == MAX_ITEMS {
                self.downloads.remove(0);
            }
            self.downloads.push(path.into());
            return;
        }
        // A full index or write error must not retract an already saved file.
        match profile::remember(sys, profile::SAVED, path) {
            Ok(list) => self.downloads = list,
            Err(_) => {
                if self.downloads.len() == MAX_ITEMS {
                    self.downloads.remove(0);
                }
                self.downloads.push(path.into());
            }
        }
    }
}

// Exported reports use static stems and extensions.
fn save_download(
    sys: &mut dyn SystemPort,
    stem: &'static str,
    ext: &'static str,
    bytes: &[u8],
) -> Result<String, String> {
    save_response(sys, stem, ext, bytes, None)
}

// The downloads directory and suffix always come from the browser. Check
// every collision, including mixed case, before writing a single byte.
fn save_response(
    sys: &mut dyn SystemPort,
    stem: &'static str,
    ext: &'static str,
    bytes: &[u8],
    archive: Option<download::ArchiveName<'_>>,
) -> Result<String, String> {
    sys.mkdir(DOWNLOADS)?;
    let entries = sys.list_dir(DOWNLOADS)?;
    let candidate = |i| match archive {
        Some(archive) => archive.leaf(i),
        None => format!("{stem}-{}.{ext}", i + 1),
    };
    let name = (0..=entries.len())
        .map(candidate)
        .find(|name| !entries.iter().any(|e| e.name.eq_ignore_ascii_case(name)))
        .ok_or_else(|| String::from("No available file name"))?;
    let path = format!("{DOWNLOADS}/{name}");
    sys.write_file(&path, bytes)?;
    Ok(path)
}
