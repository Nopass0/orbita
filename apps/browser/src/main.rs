//! Orbita's browser process. Network I/O, navigation, decoded documents and
//! form actions stay private to one window. No network call runs in the UI.
#[cfg(target_os = "orbita")]
orbita_sdk::register_getrandom!();

mod css;
mod devtools;
mod engine;
#[path = "../../images/src/formats.rs"]
mod formats;
mod html;
mod html_scan;
mod integrity;
mod net;
mod pictures;
mod policy;
mod ports;
mod preference;
mod scripts;
#[cfg(feature = "servo-abi")]
mod servo;

use html::{Document, Form};
use orbita_sdk::{
    sys::appearance::{self, Language},
    view::workspace::{self, document::Role},
};
use preference::Engine;
use std::{fs, io::Read, path::PathBuf, time::Instant};
use url::Url;

const HOME: &str = "orbita:home";
const HISTORY: &str = "orbita:history";
const SAVED: &str = "orbita:bookmarks";
const MAX_ITEMS: usize = 64;

fn write_movie(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    // One exclusive create. Never truncate an existing download, including
    // when another window chose the same name before our first write.
    // File::create_new requests read access too. The Orbita descriptor is
    // write-only and the player opens its own reader after this one closes.
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    for chunk in bytes.chunks(64 * 1024) {
        if let Err(error) = file.write_all(chunk) {
            drop(file);
            let _ = fs::remove_file(path);
            return Err(error);
        }
    }
    Ok(())
}

fn picture(bytes: &[u8], mime: &str) -> Option<String> {
    raster(bytes, mime).map(|p| p.encoded)
}

#[derive(Clone)]
struct Raster {
    encoded: String,
    width: u32,
    height: u32,
}

fn raster(bytes: &[u8], mime: &str) -> Option<Raster> {
    use image::GenericImageView;
    let filename = match mime.split(';').next()?.trim() {
        "image/svg+xml" => "preview.svg",
        "image/x-icon" | "image/vnd.microsoft.icon" => "preview.ico",
        _ => "preview.img",
    };
    let image = formats::decode(
        std::io::Cursor::new(bytes),
        filename,
        (384, 256),
        formats::PREVIEW_BYTES,
    )?;
    let (w, h) = image.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let ratio = (384. / w as f32).min(256. / h as f32).min(1.);
    let mut width = ((w as f32 * ratio) as u32).max(1);
    let mut height = ((h as f32 * ratio) as u32).max(1);
    while (width * height) as usize > workspace::document::MAX_IMAGE_PIXELS {
        width = (width * 9 / 10).max(1);
        height = (height * 9 / 10).max(1);
    }
    // A bounded two-by-two sample grid smooths small previews without a
    // full-size converted RGBA buffer. Preserve native-size images exactly.
    let nx = if w > width { 2 } else { 1 };
    let ny = if h > height { 2 } else { 1 };
    let weight = nx * ny * 255;
    let mut rgb = Vec::with_capacity((width * height * 3) as usize);
    for y in 0..height {
        for x in 0..width {
            let mut channels = [weight / 2; 3];
            for dy in 0..ny {
                let sy = ((y * ny + dy) * 2 + 1) * h / (2 * ny * height);
                for dx in 0..nx {
                    let sx = ((x * nx + dx) * 2 + 1) * w / (2 * nx * width);
                    let pixel = image.get_pixel(sx, sy).0;
                    let alpha = u32::from(pixel[3]);
                    for (sum, c) in channels.iter_mut().zip(pixel) {
                        *sum += u32::from(c) * alpha + 255 * (255 - alpha);
                    }
                }
            }
            rgb.extend(channels.map(|sum| (sum / weight) as u8));
        }
    }
    // The vector decoder fits its preview to a bounding box. The DOM
    // exposes the source dimensions when the SVG declares pixel sizes.
    let natural = if filename == "preview.svg" {
        pictures::svg_dimensions(bytes)
    } else {
        None
    };
    let (w, h) = natural.unwrap_or((w, h));
    Some(Raster {
        encoded: workspace::document::picture(width as usize, height as usize, &rgb)?,
        width: w,
        height: h,
    })
}

fn load_raster(
    page: &Url,
    url: Url,
    network: &mut devtools::Network,
    cache: &mut devtools::Cache,
) -> Option<Raster> {
    if !net::valid(&url) || page.origin() != url.origin() {
        return None;
    }
    if let Some(image) = cache.preview(url.as_str()) {
        network.hit("image", url.as_str());
        return Some(image);
    }
    let start = Instant::now();
    let response = network
        .client
        .resource(page, url.clone())
        .map_err(|err| network.failure(url.as_str(), start, &err))
        .ok()?;
    network.response(&response, "image");
    if response.status != 200 {
        return None;
    }
    let image = raster(&response.body, &response.content_type)?;
    cache.remember_image(url.as_str(), response.meta.cache_seconds, &image);
    Some(image)
}

type Entries = Vec<(String, String)>;

struct Browser {
    document: Document,
    #[cfg(feature = "servo-abi")]
    servo: servo::Session,
    preferred: Engine,
    cache: devtools::Cache,
    network: devtools::Network,
    lang: Language,
    root: Option<PathBuf>,
    past: Vec<String>,
    future: Vec<String>,
    history: Entries,
    bookmarks: Entries,
}

// Unlike a normal link supplied by a site, a saved address was explicitly
// selected by the user and may include the local engine selector.
fn saved_address(value: &str) -> Option<String> {
    if let Some(url) = preference::profile_address(value) {
        Some(if cfg!(feature = "servo-abi") { format!("servo:{url}") } else { url.into() })
    } else {
        Url::parse(value).ok().filter(net::valid).map(Into::into)
    }
}

fn read_list(root: Option<&PathBuf>, name: &str) -> Entries {
    let Some(root) = root else { return Vec::new() };
    let mut data = String::new();
    if let Ok(file) = fs::File::open(root.join(name)) {
        let _ = file.take(320 * 1024).read_to_string(&mut data);
    }
    data.lines()
        .filter_map(|line| {
            let (address, title) = line.split_once('\t')?;
            Some((saved_address(address)?, html::short(title, 512)))
        })
        .take(MAX_ITEMS)
        .collect()
}

fn store(root: Option<&PathBuf>, name: &str, entries: &Entries) -> bool {
    let Some(root) = root else { return true };
    let mut data = String::new();
    for (url, title) in entries {
        data.push_str(url);
        data.push('\t');
        data.push_str(&title.replace(['\n', '\t', '\r'], " "));
        data.push('\n');
    }
    fs::write(root.join(name), data).is_ok()
}

const BOOK_FILE: &str = ".browser-bookmarks";
const HIST_FILE: &str = ".browser-history";

fn insert(entries: &mut Entries, url: &str, title: &str) {
    entries.retain(|(other, _)| url != other);
    entries.insert(0, (url.into(), title.into()));
    entries.truncate(MAX_ITEMS);
}

fn remember(stack: &mut Vec<String>, url: &str) {
    if !url.is_empty() {
        if stack.len() == MAX_ITEMS {
            stack.remove(0);
        }
        stack.push(url.into());
    }
}

fn entries(doc: &mut Document, entries: &Entries, limit: usize) {
    for (url, title) in entries.iter().take(limit) {
        doc.push(Role::Gap, "", "");
        doc.push(Role::Link, if title.is_empty() { url } else { title }, url);
        if url != title {
            doc.push(Role::Break, "", "");
            doc.push(Role::Note, &html::short(url, 96), "");
        }
    }
}

impl Browser {
    fn set_language(&mut self, lang: Language) {
        if self.lang == lang {
            return;
        }
        self.lang = lang;
        self.network.set_language(lang);
        // Responses and decoded assets may vary by Accept-Language. Keep
        // the visible document intact, but don't put it back into the cache.
        self.cache = devtools::Cache::default();
        self.document.expires = None;
    }

    fn new(root: Option<PathBuf>, lang: Language) -> Self {
        let preferred = Engine::load(root.as_deref());
        #[cfg(feature = "servo-abi")]
        let mut servo = servo::Session::default();
        #[cfg(feature = "servo-abi")]
        servo.select(preferred);
        Self {
            history: read_list(root.as_ref(), HIST_FILE),
            bookmarks: read_list(root.as_ref(), BOOK_FILE),
            root,
            lang,
            document: Document::default(),
            preferred,
            #[cfg(feature = "servo-abi")]
            servo,
            cache: devtools::Cache::default(),
            network: devtools::Network::for_language(lang),
            past: vec![],
            future: vec![],
        }
    }

    fn local(&self, url: &str) -> Document {
        let mut doc = Document::default();
        let l = self.lang;
        doc.page.url = url.into();
        doc.page.title = match url {
            SAVED => l.text("Закладки", "Bookmarks"),
            HISTORY => l.text("История", "History"),
            _ => l.text("Начальная страница", "Start page"),
        }
        .into();
        doc.page.status = l
            .text(
                "Орбита   ·   Ctrl+L   Адрес   ·   Ctrl+F   Поиск на странице",
                "Orbita   ·   Ctrl+L   Address   ·   Ctrl+F   Find on page",
            )
            .into();
        if url == HOME {
            doc.push(Role::Note, "ORBITA", "");
            doc.push(Role::Break, "", "");
            doc.push(
                Role::Heading,
                l.text("Поиск в интернете", "Search the web"),
                "",
            );
            doc.push(Role::Gap, "", "");
            doc.forms.push(Form::search());
            doc.push(
                Role::Field,
                l.text("Искать в DuckDuckGo", "Search DuckDuckGo"),
                "0:0",
            );
            doc.push(Role::Submit, l.text("Найти", "Search"), "0");
            for (label, saved, target) in [
                (l.text("Закладки", "Bookmarks"), &self.bookmarks, SAVED),
                (
                    l.text("Недавно открытые", "Recent pages"),
                    &self.history,
                    HISTORY,
                ),
            ] {
                if saved.is_empty() {
                    continue;
                }
                doc.push(Role::Gap, "", "");
                doc.push(Role::Section, label, "");
                entries(&mut doc, saved, 3);
                if saved.len() > 3 {
                    doc.push(Role::Break, "", "");
                    doc.push(Role::Link, l.text("Все →", "View all →"), target);
                }
            }
            if self.bookmarks.is_empty() && self.history.is_empty() {
                doc.push(Role::Gap, "", "");
                doc.push(Role::Section, l.text("Полезные ссылки", "Explore"), "");
                for (title, target) in [
                    (
                        l.text("Википедия", "Wikipedia"),
                        l.text("https://ru.wikipedia.org/", "https://en.wikipedia.org/"),
                    ),
                    (
                        l.text("Викиучебник", "Wikibooks"),
                        l.text("https://ru.wikibooks.org/", "https://en.wikibooks.org/"),
                    ),
                    (
                        l.text("Документация MDN", "MDN Web Docs"),
                        l.text(
                            "https://developer.mozilla.org/ru/",
                            "https://developer.mozilla.org/en-US/",
                        ),
                    ),
                    ("Rust · The Book", "https://doc.rust-lang.org/book/"),
                    ("Hacker News", "https://news.ycombinator.com/"),
                ] {
                    doc.push(Role::Gap, "", "");
                    doc.push(Role::Link, title, target);
                }
            }
        } else {
            let items = if url == SAVED {
                &self.bookmarks
            } else {
                &self.history
            };
            doc.push(Role::Heading, &doc.page.title.clone(), "");
            entries(&mut doc, items, MAX_ITEMS);
            if items.is_empty() {
                doc.push(Role::Gap, "", "");
                doc.push(
                    Role::Note,
                    if url == HISTORY {
                        l.text("История пуста.", "No recent pages.")
                    } else {
                        l.text(
                            "Нажмите Ctrl+D на странице, чтобы добавить закладку.",
                            "Press Ctrl+D on a page to add a bookmark.",
                        )
                    },
                    "",
                );
            } else if url == HISTORY {
                doc.push(Role::Gap, "", "");
                doc.push(
                    Role::Link,
                    l.text("Очистить историю…", "Clear history…"),
                    "orbita:confirm-clear",
                );
            }
        }
        doc.finish(self.lang);
        doc
    }

    fn error(&self, url: &str, message: &str) -> Document {
        let l = self.lang;
        let mut doc = Document::default();
        doc.page.title = l
            .text("Не удалось открыть страницу", "Unable to open page")
            .into();
        doc.page.url = html::short(url, 4096);
        doc.page.status = l.text("F5   Повторить", "F5   Try again").into();
        doc.push(Role::Heading, &doc.page.title.clone(), "");
        doc.push(Role::Gap, "", "");
        doc.push(Role::Paragraph, &html::short(message, 1024), "");
        doc.push(Role::Gap, "", "");
        doc.push(Role::Note, &doc.page.url.clone(), "");
        doc.push(Role::Gap, "", "");
        doc.push(Role::Link, l.text("Домой", "Home"), HOME);
        doc
    }

    fn write_error(&mut self) {
        self.document.page.status = self
            .lang
            .text(
                "Не удалось сохранить изменения на диск",
                "Could not save changes to disk",
            )
            .into();
    }

    fn navigate(&mut self, value: &str, push: bool) {
        let value = value.trim();
        let value = if value.is_empty() { HOME } else { value };
        let current = &self.document.page.url;
        let mut web = false;
        #[cfg(feature = "servo-abi")]
        if !value.starts_with("servo:") {
            self.servo.leave();
        }
        let next = match value {
            HOME | SAVED | HISTORY => self.local(value),
            #[cfg(feature = "servo-abi")]
            _ if value.starts_with("servo:") => {
                self.document.live.take();
                let result = self.servo.open(value, self.lang);
                if self.servo.fixture && !self.servo.loading() {
                    // Report delivery to the window, never the address or
                    // input. A rendered frame can still be an error page.
                    println!("browser: navigation delivered={}", result.is_ok());
                }
                match result {
                    Ok(page) => {
                        web = !self.servo.loading();
                        page
                    }
                    Err(message) => {
                        self.servo.leave();
                        self.error(value, &message)
                    }
                }
            }
            _ => match net::address(value) {
                Some(url) => {
                    if value != current
                        && current.split('#').next() == Some(&url[..url::Position::AfterQuery])
                        && !self.document.page.runs.is_empty()
                    {
                        if push && self.document.live.is_some() {
                            self.future.clear();
                            self.document.fragment(
                                url.fragment().unwrap_or_default(),
                                self.lang,
                                &mut self.network,
                                &mut self.cache,
                            );
                            return;
                        }
                        if push {
                            remember(&mut self.past, current);
                            self.future.clear();
                        }
                        self.document.page.url = url.into();
                        return;
                    }
                    // Restore only when traversing the existing history. F5
                    // and typed URLs always use the network.
                    self.document.live.take();
                    if !push
                        && value != current
                        && let Some(mut doc) = self.cache.restore(url.as_str())
                    {
                        self.network.hit("document", url.as_str());
                        doc.resize(self.lang, &mut self.network, &mut self.cache);
                        doc
                    } else {
                        self.cache.discard(url.as_str());
                        let start = Instant::now();
                        match self.network.client.fetch(url.clone()) {
                            Ok(response) => {
                                web = true;
                                self.cache.discard(response.url.as_str());
                                self.network.response(&response, "document");
                                html::render_page(
                                    response,
                                    self.lang,
                                    &mut self.network,
                                    &mut self.cache,
                                )
                            }
                            Err(e) => {
                                self.network.failure(url.as_str(), start, &e);
                                self.error(url.as_str(), &e.to_string())
                            }
                        }
                    }
                }
                None => self.error(
                    value,
                    self.lang.text(
                        "Проверьте адрес HTTP или HTTPS.",
                        "Check the HTTP or HTTPS address.",
                    ),
                ),
            },
        };
        self.show_document(next, push, web);
    }

    fn show_document(&mut self, mut next: Document, push: bool, web: bool) {
        let current = &self.document.page.url;
        if push && next.page.url != *current {
            remember(&mut self.past, current);
            self.future.clear();
        }
        if web {
            if self.root.is_some() {
                self.history = read_list(self.root.as_ref(), HIST_FILE);
            }
            insert(&mut self.history, &next.page.url, &next.page.title);
            if !store(self.root.as_ref(), HIST_FILE, &self.history) {
                next.page.status = self
                    .lang
                    .text("История не записана на диск", "History could not be saved")
                    .into();
            }
        }
        let previous = std::mem::replace(&mut self.document, next);
        if previous.page.url.split('#').next() != self.document.page.url.split('#').next() {
            self.cache.save(previous);
        }
    }

    fn bookmark(&mut self) {
        let page = &self.document.page;
        if saved_address(&page.url).is_none() {
            return;
        }
        if let Some(index) = self.bookmarks.iter().position(|(url, _)| url == &page.url) {
            self.bookmarks.remove(index);
        } else {
            insert(&mut self.bookmarks, &page.url, &page.title);
        }
        if !store(self.root.as_ref(), BOOK_FILE, &self.bookmarks) {
            self.write_error();
        }
    }

    fn open_movie(&mut self) {
        let Some(bytes) = &self.document.video else {
            return;
        };
        let Some(root) = &self.root else { return };
        let save = || -> Option<String> {
            let mut nonce = [0u8; 8];
            getrandom::fill(&mut nonce).ok()?;
            let path = root
                .join("Загрузки")
                .join(format!("Movie-{:016x}.mp4", u64::from_le_bytes(nonce)));
            write_movie(&path, bytes).ok()?;
            path.to_str().map(String::from)
        };
        let l = self.lang;
        self.document.page.status = match save() {
            Some(path) => {
                #[cfg(target_os = "orbita")]
                orbita_sdk::view::open("video", &path);
                format!("{} · {path}", l.text("Сохранено", "Saved"))
            }
            None => l
                .text("Не удалось сохранить видео", "Video could not be saved")
                .into(),
        };
    }

    fn preview(&mut self, value: &str) -> Option<String> {
        let run = self.document.page.runs.get(value.parse::<usize>().ok()?)?;
        if run.role != Role::Image {
            return None;
        }
        if let Some(image) = &self.document.image {
            return Some(image.clone());
        }
        if run.target.starts_with("embedded:") {
            return self.document.embedded.preview(&run.target);
        }
        let base = Url::parse(&self.document.page.url).ok()?;
        let url = Url::parse(&run.target).ok()?;
        load_raster(&base, url, &mut self.network, &mut self.cache).map(|r| r.encoded)
    }

    fn handle(&mut self, event: &str, value: &str) -> String {
        if event == "devtools" {
            #[cfg(feature = "servo-abi")]
            self.servo.inspect(&mut self.document, value);
            return self
                .network
                .inspect(&self.document.inspector, value, self.lang)
                .and_then(|page| page.encode())
                .unwrap_or_else(|| String::from("error\ninvalid inspector request"));
        }
        if event == "image" {
            return self
                .preview(value)
                .unwrap_or_else(|| String::from("unavailable"));
        }
        let requested;
        let (event, value) = match event {
            "engine" => {
                let Some(preferred) = Engine::parse(value) else {
                    return "error\ninvalid browser engine".into();
                };
                if preferred.save(self.root.as_deref()) {
                    self.preferred = preferred;
                    #[cfg(feature = "servo-abi")]
                    self.servo.select(preferred);
                    let current = self.document.page.url.as_str();
                    requested = preferred.reopen(current).unwrap_or_else(|| {
                        if matches!(current, HOME | HISTORY | SAVED) {
                            current.to_owned()
                        } else {
                            HOME.to_owned()
                        }
                    });
                    ("open", requested.as_str())
                } else {
                    self.write_error();
                    ("status", "")
                }
            }
            "open" => match self.preferred.address(value) {
                Some(address) => {
                    requested = address;
                    ("open", requested.as_str())
                }
                None => (event, value),
            },
            _ => (event, value),
        };
        #[cfg(feature = "servo-abi")]
        if event == "open" && self.servo.measure(value) {
            return "servo-measure".into();
        }
        #[cfg(feature = "servo-abi")]
        let measured;
        #[cfg(feature = "servo-abi")]
        let (event, value) = if event == "servo-view" {
            let Some(url) = self.servo.measured(value) else {
                return "error\ninvalid Servo viewport".into();
            };
            measured = url;
            ("open", measured.as_str())
        } else {
            (event, value)
        };
        #[cfg(feature = "servo-abi")]
        let servo = matches!(self.document.page.runs.as_slice(), [run]
            if run.role == Role::Image && run.target == "servo:live");
        #[cfg(not(feature = "servo-abi"))]
        let (servo, profile_loading) = (false, false);
        #[cfg(feature = "servo-abi")]
        let profile_loading = self.servo.loading();
        if event == "viewport" {
            let Some(size) = css::Viewport::decode(value) else {
                return "error\ninvalid viewport".into();
            };
            #[cfg(feature = "servo-abi")]
            if servo {
                match self.servo.resize(size, self.lang) {
                    Ok(Some(doc)) => {
                        let navigated = doc.page.url != self.document.page.url;
                        self.show_document(doc, navigated, navigated);
                    }
                    Ok(None) => return "idle\n0".into(),
                    Err(message) => {
                        // Keep the last valid pixels on a refused resize.
                        // A resize must never replay a navigation or form.
                        self.document.inspector.log(&format!("error  {message}"));
                        return "idle\n0".into();
                    }
                }
            }
            if !servo {
                self.network.viewport = size;
                if !self
                    .document
                    .resize(self.lang, &mut self.network, &mut self.cache)
                {
                    return format!("idle\n{}", self.document.page.next_tick.unwrap_or(0));
                }
            }
        }
        if event == "tick"
            && !servo
            && !profile_loading
            && !self
                .document
                .tick(self.lang, &mut self.network, &mut self.cache)
        {
            return format!("idle\n{}", self.document.page.next_tick.unwrap_or(0));
        }
        if self.root.is_some()
            && !matches!(
                event,
                "event" | "link" | "submit" | "tick" | "viewport" | "input" | "servo"
            )
        {
            self.bookmarks = read_list(self.root.as_ref(), BOOK_FILE);
            if [HOME, HISTORY].contains(&value) {
                self.history = read_list(self.root.as_ref(), HIST_FILE);
            }
        }
        let current = self.document.page.url.clone();
        match event {
            #[cfg(feature = "servo-abi")]
            "tick" if self.servo.loading() => {
                let result = self.servo.resume(self.lang);
                if self.servo.fixture && !self.servo.loading() {
                    println!("browser: navigation delivered={}", result.is_ok());
                }
                match result {
                    Ok(None) => return format!("idle\n{}", servo::RESUME_MS),
                    Ok(Some(doc)) => self.show_document(doc, false, true),
                    Err(message) => {
                        self.servo.leave();
                        self.document = self.error(&current, &message);
                    }
                }
            }
            #[cfg(feature = "servo-abi")]
            "servo" | "tick" if servo => {
                let input = (event == "servo").then_some(value);
                if input.is_none() && self.document.page.next_tick.is_none() {
                    return "idle\n0".into();
                }
                match self.servo.update(input, self.lang) {
                    None => {
                        self.document.inspector.invalidate_dom();
                        let next = self.servo.next_tick(input.is_some());
                        self.document.page.next_tick = next;
                        return format!("idle\n{}", next.unwrap_or(0));
                    }
                    Some(Ok(doc)) => {
                        let navigated = doc.page.url != current;
                        self.show_document(doc, navigated, navigated);
                    }
                    Some(Err(message)) => {
                        self.servo.leave();
                        self.document = self.error(&current, &message);
                    }
                }
            }
            "servo" => return "idle\n0".into(),
            "input" => {
                if let Some((index, text)) = value.split_once('\n')
                    && let Ok(index) = index.parse::<usize>()
                {
                    self.document
                        .input(index, text, self.lang, &mut self.network, &mut self.cache);
                }
            }
            "open" => self.navigate(value, true),
            "reload" => {
                self.cache.refresh_images();
                self.navigate(&current, false)
            }
            "language" if matches!(current.as_str(), HOME | SAVED | HISTORY) => {
                self.navigate(&current, false)
            }
            "back" | "forward" if self.document.can_traverse(event == "forward") => {
                self.document.traverse(
                    event == "forward",
                    self.lang,
                    &mut self.network,
                    &mut self.cache,
                );
            }
            "back" => {
                if let Some(url) = self.past.pop() {
                    remember(&mut self.future, &current);
                    self.navigate(&url, false);
                }
            }
            "forward" => {
                if let Some(url) = self.future.pop() {
                    remember(&mut self.past, &current);
                    self.navigate(&url, false);
                }
            }
            "bookmark" => self.bookmark(),
            "event" | "link" => {
                let (index, data) = workspace::split(value);
                if let Ok(index) = index.parse::<usize>()
                    && self.document.interactive(index)
                {
                    if let Some(destination) = self.document.event(
                        index,
                        data,
                        self.lang,
                        &mut self.network,
                        &mut self.cache,
                    ) {
                        self.navigate(destination.url.as_str(), !destination.replace);
                    }
                } else if event == "link" {
                    if let Some(run) = value
                        .parse::<usize>()
                        .ok()
                        .and_then(|i| self.document.page.runs.get(i))
                        .filter(|r| r.role == Role::Link)
                    {
                        match run.target.as_str() {
                            "orbita:play" if self.document.video.is_some() => self.open_movie(),
                            "orbita:confirm-clear" if current == HISTORY => {
                                let mut doc = self.local(HISTORY);
                                doc.page.runs.clear();
                                doc.push(
                                    Role::Heading,
                                    self.lang.text("Удалить всю историю?", "Clear all history?"),
                                    "",
                                );
                                doc.push(Role::Gap, "", "");
                                doc.push(
                                    Role::Link,
                                    self.lang.text("Удалить", "Clear"),
                                    "orbita:clear",
                                );
                                doc.push(Role::Gap, "", "");
                                doc.push(Role::Link, self.lang.text("Отмена", "Cancel"), HISTORY);
                                self.document = doc;
                            }
                            "orbita:clear" if current == HISTORY => {
                                self.history.clear();
                                self.past.clear();
                                self.future.clear();
                                self.cache = devtools::Cache::default();
                                self.network = devtools::Network::for_language(self.lang);
                                self.document = self.local(HISTORY);
                                if !store(self.root.as_ref(), HIST_FILE, &self.history) {
                                    self.write_error();
                                }
                            }
                            _ => {
                                let target = run.target.clone();
                                #[cfg(feature = "servo-abi")]
                                if matches!(current.as_str(), HOME | HISTORY | SAVED)
                                    && let Some(url) = self.preferred.address(&target)
                                    && self.servo.measure(&url)
                                {
                                    return "servo-measure".into();
                                }
                                self.navigate(&target, true);
                            }
                        }
                    }
                }
            }
            "submit" => {
                let (index, data) = workspace::split(value);
                if let Some(url) = index
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| self.document.forms.get(i))
                    .and_then(|f| f.submit(data))
                {
                    #[cfg(feature = "servo-abi")]
                    if current == HOME
                        && let Some(target) = self.preferred.address(url.as_str())
                        && self.servo.measure(&target)
                    {
                        return "servo-measure".into();
                    }
                    self.navigate(url.as_str(), true);
                } else {
                    self.document.page.status = self
                        .lang
                        .text("Не удалось отправить форму.", "Cannot submit this form.")
                        .into();
                }
            }
            _ => {}
        }
        let back = !self.past.is_empty() || self.document.can_traverse(false);
        let forward = !self.future.is_empty() || self.document.can_traverse(true);
        let page = &mut self.document.page;
        page.back = back;
        page.forward = forward;
        page.saved = self.bookmarks.iter().any(|(url, _)| url == &page.url);
        page.scroll_to = page.url.split_once('#').and_then(|(_, fragment)| {
            let name = percent_encoding::percent_decode_str(fragment)
                .decode_utf8()
                .ok()?;
            page.runs
                .iter()
                .position(|run| run.role == Role::Anchor && run.target == name)
        });
        page.encode()
            .unwrap_or_else(|| String::from("error\ninvalid document"))
    }
}

fn dump(url: &str, lang: Language, tools: Option<&str>) -> bool {
    let mut browser = Browser::new(None, lang);
    browser.navigate(url, true);
    let fetched = browser.document.page.status.starts_with("HTTP");
    // CLI snapshots have no frame clock. Drain only the finite parser queue.
    // Do not advance page timers or otherwise simulate a desktop session.
    while browser.document.page.next_tick.is_some()
        && browser
            .document
            .live
            .as_ref()
            .is_some_and(scripts::Session::loading)
    {
        browser
            .document
            .tick(lang, &mut browser.network, &mut browser.cache);
    }
    let page = if let Some(request) = tools {
        let Some(page) = browser
            .network
            .inspect(&browser.document.inspector, request, lang)
        else {
            return false;
        };
        page
    } else {
        browser.document.page
    };
    println!("{}  {}\n{}", page.status, page.url, page.title);
    for run in page.runs {
        match run.role {
            Role::Gap => println!("\n"),
            Role::Break => println!(),
            Role::Link => print!("{} <{}>", run.text, run.target),
            Role::Anchor => {}
            _ => print!("{}", run.text),
        }
    }
    println!();
    fetched
}

fn script(args: &[String]) -> Option<String> {
    const CONSOLE: &str = r#"
        const __lines = [];
        const print = (...a) => { __lines.push(a.map(String).join(' ')); };
        const console = Object.freeze({log: print, warn: print, error: print});
    "#;
    let mut scripts = vec![CONSOLE];
    let bundle;
    let mut args = args;
    if let [flag, rest @ ..] = args
        && flag == "--node-libs"
    {
        bundle = ports::installed().ok()?;
        scripts.push(&bundle);
        args = rest;
    }
    match args {
        [option, expression] if option == "-e" => {
            engine::execute(&scripts, &format!("String(({}))", expression))
        }
        [path] => {
            let mut source = String::new();
            fs::File::open(path)
                .ok()?
                .take(512 * 1024 + 1)
                .read_to_string(&mut source)
                .ok()?;
            scripts.push(&source);
            engine::execute(&scripts, "__lines.join('\\n')")
        }
        _ => None,
    }
}

fn system_language() -> Language {
    if cfg!(target_os = "orbita") {
        appearance::snapshot()
            .map(|s| s.appearance.language)
            .unwrap_or(Language::Russian)
    } else {
        Language::English
    }
}

fn main() {
    let lang = system_language();
    let mut args = std::env::args().skip(1);
    let first = args.next().unwrap_or_default();
    if first == "--engine" {
        let root = cfg!(target_os = "orbita").then(|| std::path::Path::new("/home/user"));
        let selected = match args.next() {
            None => Engine::load(root),
            Some(value) => {
                let Some(engine) = Engine::parse(&value).filter(|_| args.next().is_none()) else {
                    #[cfg(feature = "servo-abi")]
                    println!("browser --engine [native|servo|servo-media]");
                    #[cfg(not(feature = "servo-abi"))]
                    println!("browser --engine native");
                    std::process::exit(2);
                };
                if root.is_none() || !engine.save(root) {
                    println!(
                        "{}",
                        lang.text(
                            "Не удалось записать настройки браузера в Orbita.",
                            "Could not save Orbita browser preferences.",
                        )
                    );
                    std::process::exit(1);
                }
                engine
            }
        };
        println!("{}", selected.token());
        return;
    }
    if first == "--ports" {
        if !ports::cli(args) {
            std::process::exit(1);
        }
        return;
    }
    if first == "--js" {
        if let Some(text) = script(&args.collect::<Vec<_>>()) {
            println!("{text}");
            return;
        }
        println!(
            "js: script unavailable, exception or limit reached. Use js [--node-libs] <file.js> or -e <expression>"
        );
        std::process::exit(1);
    }
    if first == "--devtools" {
        let tab = args.next().unwrap_or_default();
        let url = args.next().unwrap_or_default();
        let page = args
            .next()
            .unwrap_or_else(|| "1".into())
            .parse::<usize>()
            .unwrap_or(0);
        let filter = args.next().unwrap_or_default();
        if !matches!(
            tab.as_str(),
            "source" | "network" | "elements" | "console" | "summary"
        ) || url.is_empty()
            || page == 0
            || args.next().is_some()
            || filter.len() > 512
            || filter.chars().any(char::is_control)
        {
            println!(
                "browser --devtools elements|network|source|console|summary URL [page] [filter]"
            );
            std::process::exit(2);
        }
        if !dump(&url, lang, Some(&format!("{tab}\n{}\n{filter}", page - 1))) {
            std::process::exit(1);
        }
        return;
    }
    if first == "--dump" || !cfg!(target_os = "orbita") {
        let url = if first == "--dump" {
            args.next().unwrap_or_default()
        } else {
            first
        };
        if !dump(&url, lang, None) {
            std::process::exit(1);
        }
        return;
    }
    let mut browser = Browser::new(Some("/home/user".into()), lang);
    browser.network.interactive = true;
    let mut initial: Option<String> = None;
    #[cfg(feature = "servo-abi")]
    if matches!(
        first.as_str(),
        "--servo-fixture"
            | "--servo-live-fixture"
            | "--servo-live"
            | "--servo-live-media"
            | "--servo-live-media-fixture"
    ) {
        let value = format!("servo:{}", args.next().unwrap_or_default());
        if servo::address(&value).is_none() || args.next().is_some() {
            println!("browser {first} http://host/path");
            std::process::exit(2);
        }
        browser.servo.fixture = first.ends_with("-fixture");
        browser.preferred = if first.starts_with("--servo-live-media") {
            Engine::Media
        } else if first.starts_with("--servo-live") {
            Engine::Servo
        } else {
            Engine::Native
        };
        browser.servo.select(browser.preferred);
        initial = Some(value);
    }
    workspace::run(|event, value| {
        if let Some(s) = appearance::snapshot() {
            browser.set_language(s.appearance.language);
        }
        let reply = if event == "open"
            && let Some(url) = initial.take()
        {
            browser.handle("open", &url)
        } else {
            browser.handle(event, value)
        };
        browser.preferred.reply(reply)
    });
}

#[cfg(test)]
mod html_profile;
#[cfg(test)]
mod interactive_tests;
#[cfg(test)]
mod language_tests;
#[cfg(test)]
mod tests;
