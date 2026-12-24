//! Orbita Browser: a native text/HTML reader for local files and HTTP.
//! Each tab owns its history. All tabs in a window share one network ticket.

mod document;
mod layout;
mod location;
mod tabs;
pub use tabs::BrowserApp;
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
const DOWNLOADS: &str = "/home/user/Загрузки";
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

#[derive(Default, Copy, Clone, PartialEq, Eq)]
enum Panel {
    #[default]
    Page,
    Bookmarks,
    History,
    Downloads,
    Settings,
}

struct Transfer {
    ticket: u64,
    received: usize,
    total: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Media {
    Html,
    Text,
    Binary,
}

struct Source {
    kind: Media,
    bytes: Vec<u8>,
}

struct Find {
    edit: TextEdit,
    query: String,
    matches: Vec<usize>,
    selected: usize,
}

struct Tab {
    slot: u64,
    transport_busy: bool,
    address: TextEdit,
    history: Vec<String>,
    current: usize,
    bookmarks: Vec<String>,
    downloads: Vec<String>,
    panel: Panel,
    scroll: f32,
    list_scroll: f32,
    source: Option<Source>,
    document: Document,
    layout: Layout,
    pending: Option<Transfer>,
    problem: Option<Problem>,
    find: Option<Find>,
    language: Language,
    zoom: u16,
    use_css: bool,
}

fn bookmarks(sys: &mut dyn SystemPort) -> Vec<String> {
    let mut result = Vec::new();
    if let Ok(data) = sys.read_file(BOOKMARKS)
        && data.len() <= MAX_ITEMS * (location::LIMIT + 1)
        && let Ok(text) = core::str::from_utf8(&data)
    {
        for line in text.lines().take(MAX_ITEMS) {
            if let Ok(path) = location::typed(line)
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
            transport_busy: false,
            address: TextEdit::new(location::HOME),
            history: alloc::vec![location::HOME.into()],
            current: 0,
            bookmarks: Vec::new(),
            downloads: Vec::new(),
            panel: Panel::Page,
            scroll: 0.,
            list_scroll: 0.,
            source: None,
            document: Document::default(),
            layout: Layout::default(),
            pending: None,
            problem: None,
            find: None,
            language: Language::Russian,
            zoom: 100,
            use_css: true,
        }
    }

    fn new(arg: Option<&str>, sys: &mut dyn SystemPort) -> Self {
        let mut app = Self::blank(0);
        app.bookmarks = bookmarks(sys);
        if let Ok(data) = sys.read_file(PREFS)
            && let [1, zoom @ (80 | 100 | 125 | 150), css @ 0..=1] = data.as_slice()
        {
            app.zoom = (*zoom).into();
            app.use_css = *css == 1;
        }
        app.navigate(arg.unwrap_or(location::HOME), sys);
        app
    }

    fn url(&self) -> &str {
        &self.history[self.current]
    }

    fn navigate(&mut self, input: &str, sys: &mut dyn SystemPort) {
        let address = location::typed(input);
        let url = address.unwrap_or_else(|_| {
            if input.len() <= location::LIMIT && !input.contains(char::is_control) {
                input.into()
            } else {
                String::new()
            }
        });
        if self.url() != url {
            self.history.truncate(self.current + 1);
            if self.history.len() == MAX_ITEMS {
                self.history.remove(0);
            }
            self.current = self.history.len();
            self.history.push(url);
        }
        self.load(sys);
    }

    fn load(&mut self, sys: &mut dyn SystemPort) {
        self.cancel(sys);
        self.scroll = 0.;
        self.panel = Panel::Page;
        self.find = None;
        self.problem = None;
        self.source = None;
        self.document = Document::default();
        self.layout = Layout::default();
        self.address = TextEdit::new(self.url());
        let result = match location::typed(self.url()) {
            Ok(url) if url == location::HOME => self.start_page(),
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
            Ok(_) if self.transport_busy => Err(Problem::Transport(
                self.language
                    .text(
                        "Дождитесь загрузки в другой вкладке",
                        "Wait for the other tab to finish loading",
                    )
                    .into(),
            )),
            Ok(url) => sys
                .http_start(&url)
                .map_err(Problem::Transport)
                .map(|ticket| {
                    self.pending = Some(Transfer {
                        ticket,
                        received: 0,
                        total: None,
                    });
                }),
            Err(problem) => Err(problem),
        };
        self.problem = result.err();
    }

    fn start_page(&mut self) -> Result<(), Problem> {
        let home = self
            .language
            .text(include_str!("home.html"), include_str!("home-en.html"));
        self.document = Document::html(home, true)?;
        self.layout = Layout::default();
        Ok(())
    }

    fn accept(&mut self, bytes: Vec<u8>, content_type: &str) -> Result<(), Problem> {
        if bytes.len() > MAX_DOCUMENT {
            return Err(Problem::Limit);
        }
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
        let kind = if bytes.contains(&0) || core::str::from_utf8(&bytes).is_err() {
            Media::Binary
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
        self.source = Some(Source { bytes, kind });
        self.parse()
    }

    fn parse(&mut self) -> Result<(), Problem> {
        self.layout = Layout::default();
        self.document = Document::default();
        let Some(source) = &self.source else {
            return Ok(());
        };
        let text = core::str::from_utf8(&source.bytes).map_err(|_| Problem::Binary)?;
        let text = text.trim_start_matches('\u{feff}');
        self.document = match source.kind {
            Media::Html => Document::html(text, self.use_css)?,
            Media::Text => Document::plain(text),
            Media::Binary => return Err(Problem::Binary),
        };
        Ok(())
    }

    /// Current ticket, received body bytes and optional declared total for
    /// progress notifications. No address or response data is exposed here.
    pub fn transfer(&self) -> Option<(u64, usize, Option<usize>)> {
        self.pending
            .as_ref()
            .map(|job| (job.ticket, job.received, job.total))
    }

    /// Consume one bounded network slice. Returns true during a transfer and
    /// once on completion or error so the desktop can present the final state.
    pub fn poll(&mut self, sys: &mut dyn SystemPort) -> bool {
        let Some(transfer) = self.pending.as_mut() else {
            return false;
        };
        let result = match sys.http_poll(transfer.ticket) {
            Ok(HttpProgress::Receiving { received, total }) => {
                transfer.received = received;
                transfer.total = total;
                return true;
            }
            Ok(HttpProgress::Complete {
                url,
                status,
                content_type,
                body,
            }) => {
                if orbita_web::Address::parse(&url).is_none() {
                    Err(Problem::Invalid)
                } else {
                    if self.address.text == self.url() {
                        self.address = TextEdit::new(&url);
                    }
                    self.history[self.current] = url;
                    if (200..300).contains(&status) {
                        self.accept(body, &content_type)
                    } else {
                        Err(Problem::Status(status))
                    }
                }
            }
            Err(error) => Err(Problem::Transport(error)),
        };
        self.pending = None;
        self.problem = result.err();
        true
    }

    /// Stop an outstanding transfer without publishing partial content.
    pub fn cancel(&mut self, sys: &mut dyn SystemPort) {
        if let Some(transfer) = self.pending.take() {
            sys.http_cancel(transfer.ticket);
            self.problem = Some(Problem::Cancelled);
        }
    }

    fn toggle_bookmark(&mut self, sys: &mut dyn SystemPort) -> Result<(), String> {
        let url = location::typed(self.url())
            .map_err(|_| self.language.text("Некорректный адрес", "Invalid address"))?;
        let mut updated = bookmarks(sys);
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
        sys.write_file(BOOKMARKS, updated.join("\n").as_bytes())?;
        self.bookmarks = updated;
        Ok(())
    }

    fn save(&mut self, sys: &mut dyn SystemPort) -> Result<String, String> {
        let Some(source) = &self.source else {
            return Err(self.language.text("Нет документа", "No document").into());
        };
        let ext = match source.kind {
            Media::Html => "html",
            Media::Text => "txt",
            Media::Binary => "bin",
        };
        // Never use an untrusted URL or response header as a path. A unique
        // non-executable name also prevents overwriting a previous download.
        sys.mkdir(DOWNLOADS)?;
        let entries = sys.list_dir(DOWNLOADS)?;
        let name = (1..=entries.len() + 1)
            .map(|n| format!("Orbita-{n}.{ext}"))
            .find(|name| !entries.iter().any(|e| e.name.eq_ignore_ascii_case(name)))
            .ok_or_else(|| String::from("No available file name"))?;
        let path = format!("{DOWNLOADS}/{name}");
        sys.write_file(&path, &source.bytes)?;
        if self.downloads.len() == MAX_ITEMS {
            self.downloads.remove(0);
        }
        self.downloads.push(path.clone());
        Ok(path)
    }
}
