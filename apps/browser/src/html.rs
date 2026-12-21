//! Streaming HTML-to-text layout. Only semantic runs and opaque form indices
//! cross into the desktop. Web markup never becomes an Orbita layout resource.
use crate::{
    css::{Sheet, Visibility},
    devtools::{Cache, Snapshot},
    net,
    scripts::{Outcome, Session},
};
use encoding_rs::{Encoding, UTF_8};
use html5gum::{
    Span, Tokenizer,
    emitters::callback::{CallbackEmitter, CallbackEvent},
};
use orbita_sdk::{
    sys::appearance::Language,
    view::workspace::document::{MAX_RUNS, Page, Role, Run},
};
use std::{collections::BTreeMap, rc::Rc};
use url::Url;

const MAX_CONTENT: usize = 224 * 1024;
const MAX_FORM_FIELDS: usize = 32;

#[derive(Default)]
pub struct Document {
    pub page: Page,
    pub forms: Vec<Form>,
    pub image: Option<String>,
    pub video: Option<Vec<u8>>,
    pub(crate) inspector: Snapshot,
    pub(crate) expires: Option<std::time::Instant>,
    pub(crate) live: Option<Session>,
    controls: BTreeMap<usize, u32>,
    styles: BTreeMap<String, Option<Rc<str>>>,
    used: usize,
    clipped: bool,
}

pub struct Form {
    action: Url,
    names: Vec<String>,
    hidden: Vec<(String, String)>,
}

impl Form {
    pub fn search() -> Self {
        Self {
            action: Url::parse(net::SEARCH).unwrap(),
            names: vec!["q".into()],
            hidden: Vec::new(),
        }
    }

    /// Field names, hidden values and URL all belong to this document. The
    /// surface sends only numeric indices and single-line values.
    pub fn submit(&self, data: &str) -> Option<Url> {
        if data.len() > 8192 || self.names.is_empty() {
            return None;
        }
        let mut values = vec![""; self.names.len()];
        for line in data.lines() {
            let (id, text) = line.split_once('\t')?;
            let n = id.parse::<usize>().ok()?;
            *values.get_mut(n)? = text;
        }
        let mut url = self.action.clone();
        url.set_query(None);
        {
            let mut query = url.query_pairs_mut();
            for (k, v) in &self.hidden {
                query.append_pair(k, v);
            }
            for (k, v) in self.names.iter().zip(values) {
                query.append_pair(k, v);
            }
        }
        net::valid(&url).then_some(url)
    }
}

impl Document {
    pub(crate) fn interactive(&self, run: usize) -> bool {
        self.live.is_some() && self.controls.contains_key(&run)
    }

    /// Resolve only run indices belonging to the current live page. A page
    /// never chooses a native action. A failed turn drops the entire realm.
    pub(crate) fn event(
        &mut self,
        index: usize,
        data: &str,
        lang: Language,
        network: &mut crate::devtools::Network,
        cache: &mut Cache,
    ) -> Option<Url> {
        let node = *self.controls.get(&index)?;
        if data.len() > 32768 {
            return None;
        }
        let mut fields = Vec::new();
        for line in data.lines().take(MAX_FORM_FIELDS) {
            let (i, value) = line.split_once('\t')?;
            let i = i.parse::<usize>().ok()?;
            if self.page.runs.get(i)?.role != Role::Field || value.len() > 8192 {
                return None;
            }
            fields.push((*self.controls.get(&i)?, value));
        }
        let mut live = self.live.take()?;
        match live.event(node, &fields, network) {
            Some(Outcome::Navigate(url)) => {
                self.live = Some(live);
                let page = Url::parse(&self.page.url).ok()?;
                let clicked = &self.page.runs[index];
                (url.origin() == page.origin()
                    || (clicked.role == Role::Link && clicked.target == url.as_str()))
                .then_some(url)
            }
            Some(Outcome::Page(html)) => {
                self.live = Some(live);
                let url = Url::parse(&self.page.url).ok()?;
                self.page.title.clear();
                self.page.runs.clear();
                self.forms.clear();
                self.controls.clear();
                self.inspector.reset_elements();
                self.clipped = false;
                self.used = 0;
                self.read_html(&url, &html, lang, true, network, cache);
                self.finish(lang);
                None
            }
            None => {
                self.page.status = lang
                    .text(
                        "Сценарий остановлен. F5 для перезагрузки.",
                        "Script stopped. Press F5 to reload.",
                    )
                    .into();
                None
            }
        }
    }

    fn read_html(
        &mut self,
        url: &Url,
        input: &str,
        lang: Language,
        external: bool,
        network: &mut crate::devtools::Network,
        cache: &mut Cache,
    ) {
        let sheet = Sheet::with_links(input, |href, limit| {
            if !external {
                return None;
            }
            let src = net::link(url, href)?;
            if let Some(text) = self.styles.get(src.as_str()) {
                return text.clone();
            }
            if self.styles.len() >= 4 {
                return None;
            }
            // Parsed pages depending on a stylesheet may outlive its cache
            // lifetime. Rebuild those on navigation, reusing fresh resources.
            self.expires = None;
            let text = cache.asset(url, src.clone(), "style", limit, network);
            self.styles.insert(src.into(), text.clone());
            text
        });
        Reader {
            result: self,
            base: url.clone(),
            url,
            lang,
            base_set: false,
            stack: vec![],
            title: false,
            link: None,
            link_node: None,
            form: None,
            submit: None,
            submit_node: None,
        }
        .parse(input, &sheet);
    }
    /// Allocated buffer capacities plus a small allowance for each URL.
    pub(crate) fn cache_size(&self) -> usize {
        let page = &self.page;
        let mut bytes = page.url.capacity()
            + page.title.capacity()
            + page.status.capacity()
            + self.inspector.size()
            + self.image.as_ref().map_or(0, String::capacity)
            + self.video.as_ref().map_or(0, Vec::capacity)
            + page.runs.capacity() * size_of::<Run>()
            + self.forms.capacity() * size_of::<Form>();
        for run in &page.runs {
            bytes += run.text.capacity() + run.target.capacity();
        }
        for form in &self.forms {
            bytes += form.action.as_str().len() * 2
                + 128
                + form.names.capacity() * size_of::<String>()
                + form.hidden.capacity() * size_of::<(String, String)>()
                + form.names.iter().map(String::capacity).sum::<usize>();
            for (name, value) in &form.hidden {
                bytes += name.capacity() + value.capacity();
            }
        }
        bytes
    }

    pub fn push(&mut self, role: Role, text: &str, target: &str) {
        if self.clipped {
            return;
        }
        let length = text.len() + target.len() + 4;
        if self.used + length > MAX_CONTENT
            || text.len() > 65536
            || self.page.runs.len() >= MAX_RUNS - 2
        {
            self.clipped = true;
            return;
        }
        if target.len() > 4096 {
            return;
        }
        self.used += length;
        self.page.runs.push(Run {
            role,
            text: clean(text),
            target: clean(target),
        });
    }

    fn gap(&mut self, role: Role) {
        let Some(last) = self.page.runs.last_mut() else {
            return;
        };
        if matches!(last.role, Role::Gap | Role::Break) {
            if role == Role::Gap {
                last.role = role;
            }
        } else {
            self.push(role, "", "");
        }
    }

    fn plain(&mut self, role: Role, mut text: &str, target: &str) {
        while !text.is_empty() && !self.clipped {
            let n = text.floor_char_boundary(32768);
            self.push(role, &text[..n], target);
            text = &text[n..];
        }
    }

    pub fn finish(&mut self, lang: Language) {
        if self.clipped {
            self.page.runs.push(Run {
                role: Role::Gap,
                text: "".into(),
                target: "".into(),
            });
            self.page.runs.push(Run {
                role: Role::Note,
                text: lang
                    .text(
                        "Показана часть длинной страницы.",
                        "Only part of this long page fits.",
                    )
                    .into(),
                target: "".into(),
            });
        }
        if self.page.title.is_empty() {
            self.page.title = self
                .page
                .runs
                .iter()
                .find(|x| x.role == Role::Heading)
                .map(|x| short(&x.text, 512))
                .unwrap_or_else(|| short(&self.page.url, 512));
        }
    }
}

pub fn short(value: &str, limit: usize) -> String {
    clean(&value[..value.floor_char_boundary(limit)])
}

fn clean(input: &str) -> String {
    input
        .chars()
        .filter(|c| {
            !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
                && (!c.is_control() || matches!(c, '\n' | '\t'))
        })
        .collect()
}

fn normalized(input: &str) -> String {
    let mut result = String::new();
    let mut space = false;
    for c in input.chars() {
        if c.is_ascii_whitespace() {
            if !space {
                result.push(' ');
            }
            space = true;
        } else {
            space = false;
            result.push(c);
        }
        if result.len() > MAX_CONTENT {
            break;
        }
    }
    result
}

fn charset(header: &str) -> Option<&'static Encoding> {
    let (_, enc) = header.split_once("charset")?;
    let enc = enc
        .trim_start()
        .strip_prefix('=')?
        .trim_start()
        .trim_start_matches(['"', '\'']);
    Encoding::for_label(
        enc.split(['"', '\'', ';', ' ', '/', '>'])
            .next()?
            .as_bytes(),
    )
}

#[derive(Default)]
struct Tag {
    name: String,
    attrs: Vec<(String, String)>,
}

impl Tag {
    fn get(&self, key: &str) -> &str {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .unwrap_or("")
    }
    fn has(&self, key: &str) -> bool {
        self.attrs.iter().any(|(k, _)| k == key)
    }
}

struct Reader<'a> {
    result: &'a mut Document,
    base: Url,
    url: &'a Url,
    lang: Language,
    base_set: bool,
    stack: Vec<(String, Role)>,
    title: bool,
    link: Option<Url>,
    link_node: Option<u32>,
    form: Option<usize>,
    submit: Option<String>,
    submit_node: Option<(String, u32)>,
}

fn block(name: &str) -> Option<Role> {
    match name {
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "p" | "article" | "section" | "form" | "ul"
        | "ol" | "hr" | "pre" | "blockquote" | "aside" | "header" | "footer" => Some(Role::Gap),
        "li" | "div" | "br" | "tr" | "dt" | "dd" | "address" | "nav" | "main" => Some(Role::Break),
        _ => None,
    }
}

impl Reader<'_> {
    fn text(&mut self, text: &str) {
        if self.title {
            if self.result.page.title.is_empty() {
                self.result.page.title = short(normalized(text).trim(), 512);
            }
            return;
        }
        if let Some(caption) = &mut self.submit {
            if caption.len() < 256 {
                caption.push_str(&short(text, 256));
            }
            return;
        }
        let role = self.stack.last().map_or(Role::Paragraph, |x| x.1);
        if role == Role::Code
            && self.stack.iter().any(|(name, _)| name == "pre")
            && self.link.is_none()
        {
            self.result.plain(Role::Code, text, "");
            return;
        }
        let s = normalized(text);
        let s = if self.result.page.runs.last().is_none_or(|r| {
            matches!(
                r.role,
                Role::Break | Role::Gap | Role::Field | Role::Submit | Role::Anchor
            ) || r.text.ends_with(' ')
        }) {
            s.trim_start()
        } else {
            &s
        };
        if s.is_empty() {
            return;
        }
        if let Some(url) = &self.link {
            let before = self.result.page.runs.len();
            self.result.plain(Role::Link, s, url.as_str());
            if let Some(id) = self.link_node {
                for i in before..self.result.page.runs.len() {
                    self.result.controls.insert(i, id);
                }
            }
        } else {
            self.result.plain(role, s, "");
        }
    }

    fn start(&mut self, tag: &Tag) {
        let name = tag.name.as_str();
        let node = if self.result.live.is_some() && !tag.has("disabled") {
            tag.get("data-oid")
                .parse::<u32>()
                .ok()
                .filter(|id| *id != 0)
        } else {
            None
        };
        if let Some(gap) = block(name) {
            self.result.gap(gap);
        }
        let anchor = if name == "a" && !tag.has("id") {
            tag.get("name")
        } else {
            tag.get("id")
        };
        if !anchor.is_empty() && anchor.len() <= 512 {
            self.result.push(Role::Anchor, "", anchor);
        }
        if let Some(id) = node {
            if name == "input" {
                match tag.get("type").to_ascii_lowercase().as_str() {
                    "" | "text" | "search" | "email" | "url" | "tel" | "number" => {
                        let placeholder = if tag.get("placeholder").is_empty() {
                            tag.get("name")
                        } else {
                            tag.get("placeholder")
                        };
                        self.control(id, Role::Field, placeholder, tag.get("value"));
                        return;
                    }
                    "checkbox" | "radio" => {
                        let mark = match (
                            tag.get("type").eq_ignore_ascii_case("radio"),
                            tag.has("checked"),
                        ) {
                            (true, true) => "(•)",
                            (true, false) => "( )",
                            (false, true) => "[x]",
                            (false, false) => "[ ]",
                        };
                        let title = ["aria-label", "title", "value", "name"]
                            .iter()
                            .map(|k| tag.get(k))
                            .find(|v| !v.is_empty())
                            .unwrap_or_default();
                        self.result.gap(Role::Break);
                        self.control(
                            id,
                            Role::Submit,
                            &format!("{mark} {}", short(title, 256)),
                            "",
                        );
                        return;
                    }
                    "submit" | "button" => {
                        let label = if tag.get("value").is_empty() {
                            self.lang.text("Отправить", "Submit")
                        } else {
                            tag.get("value")
                        };
                        self.control(id, Role::Submit, label, "");
                        return;
                    }
                    _ => {}
                }
            } else if name == "select" {
                let label = if tag.get("aria-label").is_empty() {
                    tag.get("name")
                } else {
                    tag.get("aria-label")
                };
                let value = normalized(tag.get("data-option"));
                let caption = if label.is_empty() {
                    format!("{} ›", value.trim())
                } else {
                    format!("{} · {} ›", short(label, 128), value.trim())
                };
                self.result.gap(Role::Break);
                self.control(id, Role::Submit, &caption, "");
                return;
            } else if self.submit.is_none()
                && (name == "button"
                    || (name == "a" && !tag.has("href"))
                    || tag.get("role") == "button"
                    || matches!(name, "span" | "strong" | "p"))
            {
                self.submit = Some(String::new());
                self.submit_node = Some((name.into(), id));
                return;
            }
        }
        let role = match name {
            "h1" => Some(Role::Heading),
            "h2" | "h3" | "h4" | "h5" | "h6" => Some(Role::Section),
            "b" | "strong" | "dt" | "th" => Some(Role::Strong),
            "em" | "blockquote" | "i" => Some(Role::Quote),
            "pre" | "code" | "kbd" | "samp" => Some(Role::Code),
            "small" | "figcaption" | "time" => Some(Role::Note),
            _ => None,
        };
        if let Some(role) = role
            && self.stack.len() < 64
        {
            self.stack.push((name.into(), role));
        }
        match name {
            "title" => self.title = true,
            "base" if !self.base_set && tag.has("href") => {
                if let Some(base) = net::link(self.url, tag.get("href")) {
                    self.base = base;
                    self.base_set = true;
                }
            }
            "a" => {
                self.link_node = node;
                self.link = tag
                    .has("href")
                    .then(|| net::link(&self.base, tag.get("href")))
                    .flatten()
            }
            "li" => self.result.push(Role::Note, "•  ", ""),
            "td" | "th" => self.text("    "),
            "video" | "source" if tag.has("src") => {
                if let Some(url) = net::link(&self.base, tag.get("src"))
                    && (name == "video"
                        || tag.get("type").starts_with("video/")
                        || url.path().to_ascii_lowercase().ends_with(".mp4"))
                {
                    self.result.push(
                        Role::Link,
                        self.lang.text("Открыть видео", "Open video"),
                        url.as_str(),
                    );
                }
            }
            "img" => {
                let alt = tag.get("alt").trim();
                let src = tag.get("src");
                if self.link.is_none()
                    && !src.is_empty()
                    && let Some(url) = net::link(&self.base, src)
                    && self.url.origin() == url.origin()
                    && ["width", "height"]
                        .iter()
                        .all(|k| tag.get(k).parse::<u32>().map_or(true, |v| v >= 12))
                {
                    self.result.push(Role::Image, alt, url.as_str());
                } else if !alt.is_empty() {
                    self.text(alt);
                } else if self.link.is_some() {
                    self.text(self.lang.text("Изображение", "Image"));
                }
            }
            "form" => {
                self.form = None;
                if self.result.forms.len() >= 16
                    || !matches!(tag.get("method").to_ascii_lowercase().as_str(), "" | "get")
                {
                    return;
                }
                let Some(action) = (if tag.get("action").is_empty() {
                    Some(self.url.clone())
                } else {
                    net::link(&self.base, tag.get("action"))
                }) else {
                    return;
                };
                if self.url.scheme() == "https" && action.scheme() != "https" {
                    return;
                }
                self.form = Some(self.result.forms.len());
                self.result.forms.push(Form {
                    action,
                    names: Vec::new(),
                    hidden: Vec::new(),
                });
            }
            "input" if !tag.has("disabled") => {
                let Some(index) = self.form else {
                    return;
                };
                let form = &mut self.result.forms[index];
                let name = tag.get("name");
                if form.names.len() + form.hidden.len() >= MAX_FORM_FIELDS || name.len() > 128 {
                    return;
                }
                match tag.get("type").to_ascii_lowercase().as_str() {
                    "hidden" if !name.is_empty() => form
                        .hidden
                        .push((name.into(), short(tag.get("value"), 512))),
                    "text" | "search" | "" if !name.is_empty() => {
                        let label = if tag.get("placeholder").is_empty() {
                            name
                        } else {
                            tag.get("placeholder")
                        };
                        let id = format!("{index}:{}", form.names.len());
                        form.names.push(name.into());
                        self.result.push(Role::Field, label, &id);
                    }
                    "submit" => self.button(tag.get("value")),
                    _ => {}
                }
            }
            "button"
                if self.form.is_some()
                    && !tag.has("disabled")
                    && matches!(tag.get("type").to_ascii_lowercase().as_str(), "" | "submit") =>
            {
                self.submit = Some(String::new())
            }
            _ => {}
        }
    }

    fn button(&mut self, text: &str) {
        if let Some(index) = self.form {
            let text = if text.trim().is_empty() {
                self.lang.text("Отправить", "Submit")
            } else {
                text.trim()
            };
            self.result.push(Role::Submit, text, &index.to_string());
        }
    }

    fn control(&mut self, id: u32, role: Role, text: &str, value: &str) {
        let index = self.result.page.runs.len();
        self.result
            .push(role, text, &format!("dom:{id}\t{}", short(value, 2048)));
        if self.result.page.runs.len() > index {
            self.result.controls.insert(index, id);
        }
    }

    fn end(&mut self, name: &str) {
        if self.submit_node.as_ref().is_some_and(|(n, _)| n == name) {
            let (_, id) = self.submit_node.take().unwrap();
            let label = self.submit.take().unwrap_or_default();
            let label = if label.trim().is_empty() {
                self.lang.text("Кнопка", "Button")
            } else {
                label.trim()
            };
            self.control(id, Role::Submit, label, "");
            return;
        }
        if let Some(pos) = self.stack.iter().rposition(|(n, _)| n == name) {
            self.stack.truncate(pos);
        }
        if let Some(gap) = block(name) {
            self.result.gap(gap);
        }
        match name {
            "a" => {
                self.link = None;
                self.link_node = None;
            }
            "title" => self.title = false,
            "form" => self.form = None,
            "button" => {
                if let Some(text) = self.submit.take() {
                    self.button(&text);
                }
            }
            _ => {}
        }
    }

    fn parse(mut self, input: &str, sheet: &Sheet) {
        let mut tag = Tag::default();
        let mut attr = String::new();
        let mut ancestors = Vec::<(String, Visibility)>::new();
        let mut emitter =
            CallbackEmitter::new(|event: CallbackEvent<'_>, _: Span<()>| -> Option<()> {
                match event {
                    CallbackEvent::OpenStartTag { name } => {
                        tag.name = short(std::str::from_utf8(name).unwrap_or_default(), 32);
                        tag.attrs.clear();
                    }
                    CallbackEvent::AttributeName { name } => {
                        attr.clear();
                        if name.len() <= 16 && tag.attrs.len() < 32 {
                            attr.push_str(std::str::from_utf8(name).unwrap_or_default());
                            tag.attrs.push((attr.clone(), String::new()));
                        }
                    }
                    CallbackEvent::AttributeValue { value } => {
                        if !attr.is_empty()
                            && let Some((_, slot)) = tag.attrs.last_mut()
                        {
                            // An oversized URL must not turn into a relative empty target.
                            *slot = if value.len() <= 4096 {
                                clean(std::str::from_utf8(value).unwrap_or(""))
                            } else {
                                String::from("invalid:oversize")
                            };
                        }
                    }
                    CallbackEvent::CloseStartTag { self_closing } => {
                        let name = tag.name.as_str();
                        if matches!(name, "p" | "li" | "tr" | "td" | "th" | "option")
                            && ancestors.last().is_some_and(|(n, _)| n == name)
                            && let Some((_, Visibility::Visible)) = ancestors.pop()
                        {
                            self.end(name);
                        }
                        self.result.inspector.tag(
                            ancestors.len().min(64),
                            &tag.name,
                            &tag.attrs,
                            self_closing,
                        );
                        let parent = ancestors.last().map_or(Visibility::Visible, |a| a.1);
                        let hidden_field =
                            name == "input" && tag.get("type").eq_ignore_ascii_case("hidden");
                        let visibility = if hidden_field {
                            // Hidden form data is submitted even if CSS hides the input.
                            parent
                        } else if matches!(
                            name,
                            "script"
                                | "style"
                                | "template"
                                | "svg"
                                | "iframe"
                                | "canvas"
                                | "object"
                                | "textarea"
                        ) || tag.has("hidden")
                            || tag.get("aria-hidden").eq_ignore_ascii_case("true")
                        {
                            Visibility::Suppressed
                        } else {
                            sheet.resolve(
                                parent,
                                name,
                                tag.get("id"),
                                tag.get("class"),
                                tag.get("style"),
                            )
                        };
                        let void = matches!(
                            name,
                            "area"
                                | "base"
                                | "br"
                                | "col"
                                | "embed"
                                | "hr"
                                | "img"
                                | "input"
                                | "link"
                                | "meta"
                                | "param"
                                | "source"
                                | "track"
                                | "wbr"
                        );
                        if !self_closing && !void {
                            if ancestors.len() == 256 {
                                // Never forget a hidden parent and expose its subtree.
                                self.result.clipped = true;
                                return Some(());
                            }
                            // The snapshot carries the current single choice
                            // in data-option. Keep options in the inspector
                            // without duplicating them as paragraph text.
                            let children = if name == "select"
                                && self.result.live.is_some()
                                && tag.has("data-option")
                            {
                                Visibility::Suppressed
                            } else {
                                visibility
                            };
                            ancestors.push((tag.name.clone(), children));
                        }
                        if visibility == Visibility::Visible {
                            self.start(&tag);
                            if self_closing && !void {
                                self.end(name);
                            }
                        }
                    }
                    CallbackEvent::EndTag { name } => {
                        let name = std::str::from_utf8(name).unwrap_or("");
                        if let Some(i) = ancestors.iter().rposition(|(n, _)| n == name) {
                            for (tag, state) in ancestors.drain(i..).rev() {
                                if state == Visibility::Visible {
                                    self.end(&tag);
                                }
                            }
                        }
                    }
                    CallbackEvent::String { value }
                        if ancestors.last().is_none_or(|a| a.1 == Visibility::Visible) =>
                    {
                        self.text(&String::from_utf8_lossy(value))
                    }
                    _ => {}
                }
                self.result.clipped.then_some(())
            });
        emitter.naively_switch_states(true);
        // When the text budget is exhausted the callback yields once. Dropping
        // the iterator then stops the tokenizer without building the rest.
        let _ = Tokenizer::new_with_emitter(input, emitter).next();
        if self.result.clipped {
            self.result.inspector.clipped();
        }
    }
}

#[cfg(test)]
pub fn render(response: net::Response, lang: Language) -> Document {
    render_page(
        response,
        lang,
        &mut crate::devtools::Network::default(),
        &mut Cache::default(),
    )
}

pub fn render_page(
    response: net::Response,
    lang: Language,
    network: &mut crate::devtools::Network,
    cache: &mut Cache,
) -> Document {
    let net::Response {
        url,
        status,
        content_type,
        body,
        meta,
    } = response;
    let mut doc = Document::default();
    doc.expires = Cache::expiry(status, meta.cache_seconds);
    doc.page.url = url.as_str().into();
    doc.page.secure = url.scheme() == "https";
    let transport = if doc.page.secure { "HTTPS" } else { "HTTP" };
    doc.page.status = format!(
        "{transport} {status}   ·   {}   ·   {} KiB",
        url.host_str().unwrap_or(""),
        body.len().div_ceil(1024)
    );
    let mime = content_type.split(';').next().unwrap_or("").trim();
    let html = matches!(mime, "" | "text/html" | "application/xhtml+xml");
    if html || mime.starts_with("text/") || matches!(mime, "application/json" | "application/xml") {
        let encoding = Encoding::for_bom(&body)
            .map(|(encoding, _)| encoding)
            .or_else(|| charset(&content_type))
            .or_else(|| {
                html.then(|| {
                    charset(
                        &String::from_utf8_lossy(&body[..body.len().min(2048)])
                            .to_ascii_lowercase(),
                    )
                })
                .flatten()
            })
            .unwrap_or(UTF_8);
        let (input, _, _) = encoding.decode(&body);
        doc.inspector.source(&input);
        if html {
            // The inspector keeps the original response. Only the DOM
            // snapshot feeds the tokenizer, and never the desktop SDK parser.
            let external = status == 200
                && !meta.scripts_blocked
                && !input
                    .as_bytes()
                    .windows(23)
                    .any(|w| w.eq_ignore_ascii_case(b"content-security-policy"));
            let rendered = if external {
                Session::open(&url, &input, network, cache).map(|(session, markup)| {
                    doc.live = Some(session);
                    doc.expires = None;
                    markup
                })
            } else {
                None
            };
            doc.read_html(
                &url,
                rendered.as_deref().unwrap_or(&input),
                lang,
                external,
                network,
                cache,
            );
        } else {
            doc.plain(Role::Code, &input, "");
        }
    } else if status == 200
        && matches!(mime, "video/mp4" | "video/x-m4v" | "application/mp4")
        && body.get(4..8) == Some(b"ftyp")
    {
        doc.page.title = short(
            url.path_segments()
                .and_then(|mut s| s.next_back())
                .unwrap_or("MP4"),
            120,
        );
        doc.push(Role::Heading, &doc.page.title.clone(), "");
        doc.push(Role::Note, &doc.page.status.clone(), "");
        doc.push(Role::Gap, "", "");
        doc.push(
            Role::Link,
            lang.text(
                "Сохранить в Загрузки и открыть в Видео",
                "Save to Downloads and open in Video",
            ),
            "orbita:play",
        );
        doc.expires = None;
        doc.video = Some(body);
    } else if mime.starts_with("image/")
        && let Some(image) = crate::picture(&body)
    {
        doc.image = Some(image);
        doc.push(Role::Image, mime, url.as_str());
    } else {
        doc.push(
            Role::Heading,
            lang.text("Формат не поддерживается", "Unsupported format"),
            "",
        );
        doc.push(Role::Note, mime, "");
    }
    if doc
        .page
        .runs
        .iter()
        .all(|r| r.role != Role::Image && r.text.trim().is_empty())
    {
        doc.push(
            Role::Note,
            lang.text(
                "Здесь нет текста. Возможно, сайту нужен JavaScript.",
                "No readable text. This site may require JavaScript.",
            ),
            "",
        );
    }
    doc.finish(lang);
    doc
}
