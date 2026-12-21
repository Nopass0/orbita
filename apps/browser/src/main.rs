//! Orbita's browser process. Network I/O, navigation, decoded documents and
//! form actions stay private to one window. No network call runs in the UI.
mod css;
mod devtools;
mod engine;
mod html;
mod net;
mod ports;
mod scripts;

use html::{Document, Form};
use orbita_sdk::{
    sys::appearance::{self, Language},
    view::workspace::{self, document::Role},
};
use std::{fs, io::Read, path::PathBuf, time::Instant};
use url::Url;

const HOME: &str = "orbita:home";
const HISTORY: &str = "orbita:history";
const SAVED: &str = "orbita:bookmarks";
const MAX_ITEMS: usize = 64;

fn picture(bytes: &[u8]) -> Option<String> {
    use image::{GenericImageView, ImageReader};
    let mut reader = ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(3 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().ok()?;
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
    workspace::document::picture(width as usize, height as usize, &rgb)
}

type Entries = Vec<(String, String)>;

struct Browser {
    document: Document,
    cache: devtools::Cache,
    network: devtools::Network,
    lang: Language,
    root: Option<PathBuf>,
    past: Vec<String>,
    future: Vec<String>,
    history: Entries,
    bookmarks: Entries,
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
            let u = Url::parse(address).ok().filter(net::valid)?;
            Some((u.into(), html::short(title, 512)))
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
    fn new(root: Option<PathBuf>, lang: Language) -> Self {
        Self {
            history: read_list(root.as_ref(), HIST_FILE),
            bookmarks: read_list(root.as_ref(), BOOK_FILE),
            root,
            lang,
            document: Document::default(),
            cache: devtools::Cache::default(),
            network: devtools::Network::default(),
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
        let mut next = match value {
            HOME | SAVED | HISTORY => self.local(value),
            _ => match net::address(value) {
                Some(url) => {
                    if value != current
                        && current.split('#').next() == Some(&url[..url::Position::AfterQuery])
                        && !self.document.page.runs.is_empty()
                    {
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
                        && let Some(doc) = self.cache.restore(url.as_str())
                    {
                        self.network.hit("document", url.as_str());
                        doc
                    } else {
                        self.cache.discard(url.as_str());
                        let start = Instant::now();
                        match net::fetch(url.clone()) {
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
        if Url::parse(&page.url).ok().filter(net::valid).is_none() {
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
            let metadata = fs::symlink_metadata(&path);
            if !metadata.is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
                return None;
            }
            fs::write(&path, bytes).ok()?;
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
        let base = Url::parse(&self.document.page.url).ok()?;
        let url = Url::parse(&run.target).ok()?;
        if !net::valid(&url) || base.origin() != url.origin() {
            return None;
        }
        if let Some(image) = self.cache.preview(&run.target) {
            self.network.hit("image", &run.target);
            return Some(image);
        }
        let start = Instant::now();
        let response = match net::resource(&base, url) {
            Ok(response) => response,
            Err(e) => {
                self.network.failure(&run.target, start, &e);
                return None;
            }
        };
        self.network.response(&response, "image");
        if response.status != 200 {
            return None;
        }
        let image = picture(&response.body)?;
        self.cache
            .remember_image(&run.target, response.meta.cache_seconds, &image);
        Some(image)
    }

    fn handle(&mut self, event: &str, value: &str) -> String {
        if event == "devtools" {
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
        if self.root.is_some() && !matches!(event, "event" | "link" | "submit") {
            self.bookmarks = read_list(self.root.as_ref(), BOOK_FILE);
            if [HOME, HISTORY].contains(&value) {
                self.history = read_list(self.root.as_ref(), HIST_FILE);
            }
        }
        let current = self.document.page.url.clone();
        match event {
            "open" => self.navigate(value, true),
            "reload" => {
                self.cache.refresh_images();
                self.navigate(&current, false)
            }
            "language" if matches!(current.as_str(), HOME | SAVED | HISTORY) => {
                self.navigate(&current, false)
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
                    if let Some(url) = self.document.event(
                        index,
                        data,
                        self.lang,
                        &mut self.network,
                        &mut self.cache,
                    ) {
                        self.navigate(url.as_str(), true);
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
                                self.network = devtools::Network::default();
                                self.document = self.local(HISTORY);
                                if !store(self.root.as_ref(), HIST_FILE, &self.history) {
                                    self.write_error();
                                }
                            }
                            _ => self.navigate(&run.target.clone(), true),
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
        let page = &mut self.document.page;
        page.back = !self.past.is_empty();
        page.forward = !self.future.is_empty();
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

fn main() {
    let lang = if cfg!(target_os = "orbita") {
        appearance::snapshot()
            .map(|s| s.appearance.language)
            .unwrap_or(Language::Russian)
    } else {
        Language::English
    };
    let mut args = std::env::args().skip(1);
    let first = args.next().unwrap_or_default();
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
        if !matches!(tab.as_str(), "source" | "network" | "elements")
            || url.is_empty()
            || page == 0
            || args.next().is_some()
            || filter.len() > 512
            || filter.chars().any(char::is_control)
        {
            println!("browser --devtools elements|network|source URL [page] [filter]");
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
    workspace::run(|event, value| {
        if let Some(s) = appearance::snapshot() {
            browser.lang = s.appearance.language;
        }
        browser.handle(event, value)
    });
}

#[cfg(test)]
mod interactive_tests;
#[cfg(test)]
mod tests;
