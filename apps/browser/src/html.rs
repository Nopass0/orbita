//! Bounded HTML5 layout. Only semantic runs, numeric style hints and opaque
//! form indices cross into the desktop. Web markup stays in the browser.
use crate::{
    css::{Computed, Display, Loaded, MAX_SHEETS, Sheet, Visibility},
    devtools::{Cache, Phase, Snapshot},
    net,
    scripts::{Destination, Outcome, Session},
};
use ego_tree::iter::Edge;
use encoding_rs::{Encoding, UTF_8};
use html5ever::{driver, tendril::TendrilSink};
use html5gum::{
    Span, State, Tokenizer,
    emitters::callback::{CallbackEmitter, CallbackEvent},
};
use orbita_sdk::{
    sys::appearance::Language,
    view::workspace::document::{
        Block, MAX_RUNS, Page, Role, Run, Span as StyledRange, TextAppearance,
    },
};
use scraper::{ElementRef, Html, HtmlTreeSink};
use selectors::matching::SelectorCaches;
use std::{collections::BTreeMap, rc::Rc};
use url::Url;

const MAX_CONTENT: usize = 224 * 1024;
const MAX_FORM_FIELDS: usize = 32;

#[derive(Default)]
pub struct Document {
    pub page: Page,
    pub forms: Vec<Form>,
    pub image: Option<String>,
    pub(crate) embedded: crate::pictures::Embedded,
    pub video: Option<Vec<u8>>,
    pub(crate) inspector: Snapshot,
    pub(crate) expires: Option<std::time::Instant>,
    pub(crate) live: Option<Session>,
    controls: BTreeMap<usize, u32>,
    charset: &'static str,
    styles: BTreeMap<String, Option<Rc<str>>>,
    fixed_base: bool,
    responsive: Option<(Rc<str>, bool)>,
    used: usize,
    clipped: bool,
}

pub struct Form {
    action: Url,
    names: Vec<String>,
    hidden: Vec<(String, String)>,
    input_encoding: Option<usize>,
}

impl Form {
    pub fn search() -> Self {
        Self {
            action: Url::parse(net::SEARCH).unwrap(),
            names: vec!["q".into()],
            hidden: Vec::new(),
            input_encoding: None,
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
            let search = self.names.iter().any(|name| name == "q");
            for (index, (k, v)) in self.hidden.iter().enumerate() {
                // A legacy search page can echo its response charset as
                // the input encoding. query_pairs_mut always writes UTF-8.
                let value = if search && self.input_encoding == Some(index) {
                    UTF_8.name()
                } else {
                    v.as_str()
                };
                query.append_pair(k, value);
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
    ) -> Option<Destination> {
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
        let result = live.event(node, &fields, network, cache);
        let destination = self.accept(live, result, lang, network, cache)?;
        let url = &destination.url;
        let page = Url::parse(&self.page.url).ok()?;
        let clicked = self.page.runs.get(index)?;
        (url.origin() == page.origin()
            || (clicked.role == Role::Link && clicked.target == url.as_str()))
        .then_some(destination)
    }

    pub(crate) fn can_traverse(&self, forward: bool) -> bool {
        self.live
            .as_ref()
            .is_some_and(|live| live.can_traverse(forward))
    }

    /// A route change inside the active document cannot silently escape
    /// its origin or acquire activation for a second, external navigation.
    pub(crate) fn traverse(
        &mut self,
        forward: bool,
        lang: Language,
        network: &mut crate::devtools::Network,
        cache: &mut Cache,
    ) {
        if let Some(mut live) = self.live.take() {
            let outcome = live.traverse(forward, network, cache);
            self.accept(live, outcome, lang, network, cache);
        }
    }

    pub(crate) fn fragment(
        &mut self,
        fragment: &str,
        lang: Language,
        network: &mut crate::devtools::Network,
        cache: &mut Cache,
    ) {
        if let Some(mut live) = self.live.take() {
            let outcome = live.fragment(fragment, network, cache);
            self.accept(live, outcome, lang, network, cache);
        }
    }

    /// A text edit may update the DOM but cannot submit a form or navigate.
    pub(crate) fn input(
        &mut self,
        index: usize,
        text: &str,
        lang: Language,
        network: &mut crate::devtools::Network,
        cache: &mut Cache,
    ) {
        if text.len() > 2048
            || text.contains(['\0', '\n', '\r'])
            || !self
                .page
                .runs
                .get(index)
                .is_some_and(|r| r.role == Role::Field)
        {
            return;
        }
        let Some(&node) = self.controls.get(&index) else {
            return;
        };
        let Some(mut live) = self.live.take() else {
            return;
        };
        let result = live.input(node, text, network, cache);
        self.accept(live, result, lang, network, cache);
    }

    /// Timers have no user activation and cannot launch navigation. Return
    /// false when no visible changes require transmitting the page again.
    pub(crate) fn tick(
        &mut self,
        lang: Language,
        network: &mut crate::devtools::Network,
        cache: &mut Cache,
    ) -> bool {
        if self.page.next_tick.is_none() {
            return false;
        }
        let Some(mut live) = self.live.take() else {
            self.page.next_tick = None;
            return false;
        };
        let result = live.tick(network, cache);
        let changed = !matches!(result, Some(Outcome::Idle)) || !live.log.is_empty();
        self.accept(live, result, lang, network, cache);
        changed
    }

    /// Recompute a responsive page from its last DOM snapshot. The old
    /// realm stays alive. Page scripts run only through an actual resize
    /// event, never by re-evaluating the original sources.
    pub(crate) fn resize(
        &mut self,
        lang: Language,
        network: &mut crate::devtools::Network,
        cache: &mut Cache,
    ) -> bool {
        let Some(previous) = self.page.appearance.viewport else {
            return false;
        };
        if previous == network.viewport {
            return false;
        }
        self.page.appearance.viewport = Some(network.viewport);
        let mut changed = false;
        if let Some(mut live) = self.live.take() {
            let result = live.resize(network, cache);
            let replaced = matches!(result, Some(Outcome::Page(_)));
            changed = !matches!(result, Some(Outcome::Idle)) || !live.log.is_empty();
            self.accept(live, result, lang, network, cache);
            if replaced {
                return true;
            }
        }
        if let Some((snapshot, external)) = self.responsive.take() {
            self.rebuild(&snapshot, external, lang, network, cache);
            return true;
        }
        changed
    }

    fn rebuild(
        &mut self,
        input: &str,
        external: bool,
        lang: Language,
        network: &mut crate::devtools::Network,
        cache: &mut Cache,
    ) {
        let Ok(url) = Url::parse(&self.page.url) else {
            return;
        };
        self.page.title.clear();
        self.page.runs.clear();
        self.page.appearance = Default::default();
        self.forms.clear();
        self.controls.clear();
        self.embedded = Default::default();
        self.inspector.reset_elements();
        self.clipped = false;
        self.used = 0;
        self.read_html(&url, input, lang, external, network, cache);
        self.finish(lang);
    }

    fn install(&mut self, mut live: Session) {
        if self.page.url != live.current_url() {
            self.page.url = live.current_url().to_owned();
        }
        self.page.next_tick = live.next_tick;
        self.inspector.log(&live.log);
        live.log.clear();
        self.live = Some(live);
    }

    fn accept(
        &mut self,
        live: Session,
        result: Option<Outcome>,
        lang: Language,
        network: &mut crate::devtools::Network,
        cache: &mut Cache,
    ) -> Option<Destination> {
        let Some(result) = result else {
            self.inspector.log(&live.log);
            self.inspector.log(live.failure());
            self.page.next_tick = None;
            if let Some(html) = live.fallback() {
                self.rebuild(&html, true, lang, network, cache);
            }
            self.page.status = lang
                .text(
                    "Сценарий остановлен. F5 для перезагрузки.",
                    "Script stopped. Press F5 to reload.",
                )
                .into();
            self.inspector.log(&self.page.status);
            return None;
        };
        self.install(live);
        match result {
            Outcome::Navigate(destination) => Some(destination),
            Outcome::Idle => None,
            Outcome::Page(html) => {
                self.rebuild(&html, true, lang, network, cache);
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
        // The inspector, HTML5 tree builder and renderer must agree about
        // noscript. In a static document its fallback is ordinary markup.
        // In a live document its contents are one inert raw-text node.
        let scripting = self.live.is_some();
        let end = inspect_html(input, &mut self.inspector, scripting);
        self.inspector.timings.finish(Phase::Inspect);
        let mut options = driver::ParseOpts::default();
        options.tree_builder.scripting_enabled = scripting;
        let tree = driver::parse_document(HtmlTreeSink::new(Html::new_document()), options)
            .one(&input[..end]);
        self.inspector.timings.finish(Phase::Tree);
        let sheet = Sheet::with_links(
            &tree,
            url,
            network.viewport,
            !self.fixed_base,
            |src, limit, integrity, following| {
                if !external || self.live.as_ref().is_some_and(Session::blocks_styles) {
                    return Loaded::One(None);
                }
                let key = format!("{}:{src}", integrity.unwrap_or(""));
                if let Some(text) = self.styles.get(&key) {
                    return Loaded::One(text.clone());
                }
                if self.styles.len() >= MAX_SHEETS {
                    return Loaded::One(None);
                }
                // Parsed pages depending on a stylesheet may outlive its cache
                // lifetime. Rebuild those on navigation, reusing fresh resources.
                self.expires = None;
                if let Some(next) = following
                    && integrity.is_none()
                    && self.styles.len() + 1 < MAX_SHEETS
                    && !self.styles.contains_key(&format!(":{next}"))
                    && let Some((left, right)) =
                        cache.asset_pair("style", url, src, next, limit, network)
                {
                    self.styles.insert(key, left.clone());
                    self.styles.insert(format!(":{next}"), right.clone());
                    return Loaded::Pair(left, right);
                }
                let text = cache.asset(url, src.clone(), "style", integrity, limit, network);
                self.styles.insert(key, text.clone());
                Loaded::One(text)
            },
        );
        self.inspector.timings.finish(Phase::Styles);
        self.responsive = sheet.responsive.then(|| (Rc::from(input), external));
        if self.responsive.is_some() || self.live.is_some() {
            self.page.appearance.viewport = Some(network.viewport);
        }
        let base_set = self.fixed_base;
        Reader {
            result: self,
            base: url.clone(),
            url,
            lang,
            base_set,
            stack: vec![],
            title: false,
            link: None,
            link_node: None,
            form: None,
            submit: None,
            submit_node: None,
        }
        .parse(&tree, &sheet);
        self.clipped |= end < input.len();
        // A periodic timer can outlive every parser script. Keep the live
        // realm, but never let a rebuild replace the last explanation with
        // an empty layout just because another turn has been scheduled.
        if !self.clipped {
            if self.no_visible_content() {
                self.empty_document(&tree, lang, false);
            } else if self.live.is_some()
                && self.page.runs.iter().all(|run| {
                    run.text.trim().is_empty()
                        && match run.role {
                            Role::Image => run.target.starts_with("embedded:v:"),
                            Role::Field | Role::Submit | Role::Link => false,
                            _ => true,
                        }
                })
            {
                self.empty_document(&tree, lang, true);
            }
        }
        self.inspector.timings.finish(Phase::Layout);
    }

    fn no_visible_content(&self) -> bool {
        self.page.runs.iter().all(|r| {
            !matches!(r.role, Role::Image | Role::Field | Role::Submit) && r.text.trim().is_empty()
        })
    }

    /// Some sites send an empty client-side root and publish their public
    /// title and description in the head. Mark these as metadata explicitly.
    /// Never execute a script or initiate an extra request to fill the gap.
    fn empty_document(&mut self, tree: &Html, lang: Language, artwork: bool) {
        let Some(head) = tree
            .root_element()
            .child_elements()
            .find(|e| e.value().name() == "head")
        else {
            return;
        };
        let mut title = self.page.title.clone();
        let mut description = String::new();
        for element in head.child_elements().take(512) {
            if element.value().name() != "meta" {
                continue;
            }
            let Some(content) = element.attr("content") else {
                continue;
            };
            let key = element
                .attr("property")
                .or_else(|| element.attr("name"))
                .unwrap_or("");
            let slot = if key.eq_ignore_ascii_case("og:title") {
                &mut title
            } else if key.eq_ignore_ascii_case("description")
                || key.eq_ignore_ascii_case("og:description")
            {
                &mut description
            } else {
                continue;
            };
            if slot.is_empty() {
                *slot = normalized(&short(content, 1024)).trim().into();
            }
        }
        // A client shell can contain only unlabelled SVG icons and no text.
        // Preserve the artwork and its actions. Only add an explanation
        // if the author provided an actual text description.
        if artwork {
            if description.is_empty() {
                return;
            }
            self.gap(Role::Gap);
            self.push(Role::Paragraph, &description, "");
            self.gap(Role::Gap);
            self.push(Role::Note, if cfg!(feature = "servo-abi") { lang.text(
                "Описание взято из HTML. Для интерактивного просмотра выберите Servo в меню движка.",
                "Showing the HTML description. Try Servo in the engine menu for an interactive view.",
            ) } else { lang.text("Описание взято из HTML. Откройте диагностику по F12.", "Showing the HTML description. Press F12 to open diagnostics.") }, "");
            return;
        }
        // A hidden placeholder can reserve a full screen or paint invisible
        // text. Drop the empty blocks and their hit targets together. Do not
        // insert the browser's own explanation into the site's actual DOM.
        self.page.runs.clear();
        self.controls.clear();
        self.forms.clear();
        self.used = 0;
        self.page.appearance.blocks.clear();
        self.page.appearance.spans.clear();
        self.page.appearance.canvas = 0;
        if title.is_empty() && description.is_empty() {
            self.push(Role::Note, if self.live.as_ref().is_some_and(Session::loading) {
                lang.text("Загружаются скрипты страницы…", "Loading page scripts…")
            } else {
                if cfg!(feature = "servo-abi") { lang.text(
                    "На странице нет видимого содержимого. Можно выбрать Servo в меню движка или открыть диагностику по F12.",
                    "No visible content. Try Servo in the engine menu or press F12 for diagnostics.",
                ) } else { lang.text("На странице нет видимого содержимого. Откройте диагностику по F12.", "No visible content. Press F12 to open diagnostics.") }
            }, "");
            return;
        }
        if !title.is_empty() {
            self.page.title = short(&title, 512);
            self.push(Role::Heading, &title, "");
            self.gap(Role::Gap);
        }
        if !description.is_empty() {
            self.push(Role::Paragraph, &description, "");
            self.gap(Role::Gap);
        }
        if self.live.as_ref().is_some_and(Session::loading) {
            self.push(
                Role::Note,
                lang.text(
                    "Загружаются скрипты страницы. Пока показано описание из HTML.",
                    "Loading page scripts. Showing HTML metadata while the page loads.",
                ),
                "",
            );
            return;
        }
        self.push(Role::Note, if cfg!(feature = "servo-abi") { lang.text(
            "Показано описание из HTML. Содержимое страницы не отобразилось. Можно выбрать Servo в меню движка или открыть диагностику по F12.",
            "Showing HTML metadata. The page did not render any content. Try Servo in the engine menu or press F12 for diagnostics.",
        ) } else { lang.text("Показано описание из HTML. Содержимое страницы не отобразилось. Откройте диагностику по F12.", "Showing the HTML description. Press F12 to open diagnostics.") }, "");
    }
    /// Allocated buffer capacities plus a small allowance for each URL.
    pub(crate) fn cache_size(&self) -> usize {
        let page = &self.page;
        let mut bytes = page.url.capacity()
            + page.title.capacity()
            + page.status.capacity()
            + self.inspector.size()
            + page.appearance.allocated()
            + self.responsive.as_ref().map_or(0, |(s, _)| s.len())
            + self.embedded.allocated()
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
        // Preserve the entire readable document if hints exhaust the
        // workspace budget. A large author sheet must not break navigation.
        if !self.page.appearance.is_empty()
            && self.used + 4 * self.page.appearance.allocated() > MAX_CONTENT
            && self.page.encode().is_none()
        {
            self.page.appearance.blocks.clear();
            if self.page.encode().is_none() {
                self.page.appearance = Default::default();
            }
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

    fn caption(&self, keys: &[&str]) -> &str {
        keys.iter()
            .map(|key| self.get(key).trim())
            .find(|value| !value.is_empty())
            .unwrap_or_default()
    }

    fn placeholder(&self) -> &str {
        self.caption(&["placeholder", "aria-label", "title", "name"])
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
    submit_node: Option<(String, u32, String)>,
}

fn block(name: &str) -> Option<Role> {
    match name {
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "p" | "article" | "section" | "form" | "ul"
        | "ol" | "hr" | "pre" | "blockquote" | "aside" | "header" | "footer" => Some(Role::Gap),
        "li" | "div" | "br" | "tr" | "dt" | "dd" | "address" | "nav" | "main" | "center" => {
            Some(Role::Break)
        }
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

    fn start(&mut self, tag: &Tag, element: ElementRef<'_>) {
        let name = tag.name.as_str();
        let node = if self.result.live.is_some() && !tag.has("disabled") {
            tag.get("data-oid")
                .parse::<u32>()
                .ok()
                .filter(|id| *id != 0)
        } else {
            None
        };
        let anchor = if name == "a" && !tag.has("id") {
            tag.get("name")
        } else {
            tag.get("id")
        };
        if !anchor.is_empty() && anchor.len() <= 512 {
            self.result.push(Role::Anchor, "", anchor);
        }
        if name == "textarea" {
            // Single-line search boxes use textarea to receive keyboard
            // events. Retain multiline content as text until the SDK has a
            // multiline editor, without placing it in a single-line request.
            let value = element.text().next().unwrap_or("");
            let search = tag.get("rows") == "1"
                || matches!(tag.get("role"), "searchbox" | "combobox")
                || tag.get("enterkeyhint") == "search";
            if search
                && !tag.has("readonly")
                && !tag.has("disabled")
                && !value.contains(['\n', '\r', '\t'])
            {
                if let Some(id) = node {
                    self.control(id, Role::Field, tag.placeholder(), value);
                    return;
                }
                if value.is_empty()
                    && let Some(index) = self.form
                {
                    let form = &mut self.result.forms[index];
                    let name = tag.get("name");
                    if !name.is_empty()
                        && name.len() <= 128
                        && form.names.len() + form.hidden.len() < MAX_FORM_FIELDS
                    {
                        let id = format!("{index}:{}", form.names.len());
                        form.names.push(name.into());
                        self.result.push(Role::Field, tag.placeholder(), &id);
                        return;
                    }
                }
            }
            self.result.plain(Role::Paragraph, value, "");
            return;
        }
        if let Some(id) = node {
            if name == "input" {
                match tag.get("type").to_ascii_lowercase().as_str() {
                    "" | "text" | "search" | "email" | "url" | "tel" | "number" => {
                        if tag.has("readonly") {
                            self.result.plain(Role::Paragraph, tag.get("value"), "");
                        } else {
                            self.control(id, Role::Field, tag.placeholder(), tag.get("value"));
                        }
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
                let fallback = short(tag.caption(&["aria-label", "title", "value"]), 256);
                self.submit_node = Some((name.into(), id, fallback));
                return;
            }
        }
        if name == "select" {
            self.static_select(tag, element);
            return;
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
            "img" | "svg" => {
                let alt = if name == "svg" {
                    tag.get("aria-label").trim()
                } else {
                    tag.get("alt").trim()
                };
                let visible = self.link.is_none()
                    && self.submit.is_none()
                    && ["width", "height"].iter().all(|k| {
                        tag.get(k)
                            .trim_end_matches("px")
                            .parse::<u32>()
                            .map_or(true, |v| v >= 12)
                    });
                let target = if !visible {
                    None
                } else if name == "svg" {
                    self.result.embedded.svg(element)
                } else {
                    crate::pictures::candidate(
                        self.url,
                        &self.base,
                        tag.get("src"),
                        tag.get("srcset"),
                    )
                    .map(String::from)
                    .or_else(|| self.result.embedded.data(element.attr("src")?))
                };
                if let Some(target) = target {
                    self.result.push(Role::Image, alt, &target);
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
                    input_encoding: None,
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
                    "hidden" if !name.is_empty() => {
                        let value = tag.get("value");
                        if name == "ie" && value.eq_ignore_ascii_case(self.result.charset) {
                            form.input_encoding = Some(form.hidden.len());
                        }
                        let value = if name.eq_ignore_ascii_case("_charset_") {
                            UTF_8.name()
                        } else {
                            value
                        };
                        form.hidden.push((name.into(), short(value, 512)));
                    }
                    "text" | "search" | "" if !name.is_empty() => {
                        let label = tag.placeholder();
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

    // Without a realm (e.g. a static page under a restrictive CSP), a
    // collapsed select still has a current value. Do not print the entire
    // option catalogue ahead of the actual search results.
    fn static_select(&mut self, tag: &Tag, element: ElementRef<'_>) {
        let multiple = tag.has("multiple");
        let options = || {
            element
                .descendent_elements()
                .filter(|e| e.value().name() == "option")
        };
        let disabled = |opt: &ElementRef<'_>| {
            opt.attr("disabled").is_some()
                || opt
                    .parent()
                    .and_then(ElementRef::wrap)
                    .is_some_and(|group| {
                        group.value().name() == "optgroup" && group.attr("disabled").is_some()
                    })
        };
        let selected = if multiple {
            None
        } else {
            options()
                .filter(|e| e.attr("selected").is_some())
                .last()
                .or_else(|| options().find(|e| !disabled(e)))
        };
        let name = tag.get("name");
        let mut first = true;
        for opt in options().filter(|e| {
            if multiple {
                e.attr("selected").is_some()
            } else {
                selected == Some(*e)
            }
        }) {
            let text = normalized(&opt.text().collect::<String>());
            let caption = opt.attr("label").unwrap_or(text.trim());
            if !first {
                self.text(", ");
            }
            first = false;
            self.text(caption);
            if let Some(index) = self.form
                && !tag.has("disabled")
                && !disabled(&opt)
                && !name.is_empty()
                && name.len() <= 128
            {
                let form = &mut self.result.forms[index];
                if form.names.len() + form.hidden.len() < MAX_FORM_FIELDS {
                    let value = opt.attr("value").unwrap_or(text.trim());
                    form.hidden.push((name.into(), short(value, 512)));
                }
            }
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
        if self.submit_node.as_ref().is_some_and(|(n, _, _)| n == name) {
            let (_, id, fallback) = self.submit_node.take().unwrap();
            let label = self.submit.take().unwrap_or_default();
            let label = [label.trim(), fallback.as_str()]
                .into_iter()
                .find(|v| !v.is_empty())
                .unwrap_or_else(|| self.lang.text("Кнопка", "Button"));
            self.control(id, Role::Submit, label, "");
            return;
        }
        if let Some(pos) = self.stack.iter().rposition(|(n, _)| n == name) {
            self.stack.truncate(pos);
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

    fn style(&mut self, before: usize, text: TextAppearance) {
        let page = &mut self.result.page;
        let end = page.runs.len();
        if end == before || text == TextAppearance::default() {
            return;
        }
        if let Some(span) = page.appearance.spans.last_mut()
            && span.end as usize == before
            && span.text == text
        {
            span.end = end as u16;
        } else {
            page.appearance.spans.push(StyledRange {
                start: before as u16,
                end: end as u16,
                text,
            });
        }
    }

    fn parse(mut self, tree: &Html, sheet: &Sheet) {
        struct Frame {
            style: Computed,
            started: bool,
            gap: Option<Role>,
            container: Option<usize>,
        }
        let root = Computed::default();
        let mut frames = Vec::<Frame>::new();
        let mut caches = SelectorCaches::default();
        let mut containers = 0;
        for edge in tree.tree.root().traverse() {
            if self.result.clipped {
                break;
            }
            match edge {
                Edge::Open(node) => {
                    let parent = frames.last().map_or(&root, |f| &f.style);
                    if let Some(text) = node.value().as_text() {
                        if parent.visibility == Visibility::Visible {
                            let before = self.result.page.runs.len();
                            let text = parent.transform(text);
                            if parent.preserve
                                && self.link.is_none()
                                && self.submit.is_none()
                                && !self.title
                            {
                                let role = self.stack.last().map_or(Role::Paragraph, |v| v.1);
                                self.result.plain(role, &text, "");
                            } else {
                                self.text(&text);
                            }
                            self.style(before, parent.text);
                        }
                        continue;
                    }
                    let Some(element) = ElementRef::wrap(node) else {
                        continue;
                    };
                    if frames.len() >= 256 {
                        self.result.clipped = true;
                        break;
                    }
                    let name = element.value().name();
                    let hidden_field = name == "input"
                        && element
                            .attr("type")
                            .is_some_and(|t| t.eq_ignore_ascii_case("hidden"));
                    let hidden = matches!(
                        name,
                        "script" | "style" | "template" | "iframe" | "canvas" | "object"
                    ) || (name == "noscript" && self.result.live.is_some())
                        || element.attr("hidden").is_some()
                        || element
                            .attr("aria-hidden")
                            .is_some_and(|v| v.eq_ignore_ascii_case("true"));
                    let mut style = if hidden_field {
                        Computed::hidden_field(parent)
                    } else if hidden {
                        Computed::suppressed()
                    } else {
                        sheet.resolve(parent, element, &mut caches)
                    };
                    let started = style.visibility == Visibility::Visible;
                    let mut gap = None;
                    let mut container = None;
                    if started {
                        let tag = Tag::element(element);
                        if style.text.align == 0 {
                            style.text.align = match tag.get("align").to_ascii_lowercase().as_str()
                            {
                                "left" => 1,
                                "center" => 2,
                                "right" => 3,
                                _ if name == "center" => 2,
                                _ => 0,
                            };
                        }
                        let column = parent.block.columns != 0;
                        gap = match style.display {
                            Display::Inline if name != "br" => None,
                            Display::Block | Display::Flex | Display::Grid => Some(Role::Break),
                            _ => block(name),
                        };
                        let boxed =
                            column || gap.is_some() || matches!(name, "html" | "body" | "img");
                        if matches!(name, "html" | "body") && style.block.background != 0 {
                            self.result.page.appearance.canvas = style.block.background;
                            style.block.background = 0;
                        }
                        if !boxed && style.block.background != 0 {
                            style.text.background = style.block.background;
                        }
                        if let Some(role) = gap
                            && !column
                        {
                            self.result.gap(role);
                        }
                        let start = self.result.page.runs.len();
                        let blocks = &mut self.result.page.appearance.blocks;
                        if boxed
                            && (column || style.block != Block::default())
                            && containers < 32
                            && blocks.len() < MAX_RUNS
                        {
                            container = Some(blocks.len());
                            containers += 1;
                            style.block.start = start as u16;
                            blocks.push(style.block);
                        }
                        self.start(&tag, element);
                        if matches!(name, "svg" | "textarea" | "select") {
                            style.visibility = Visibility::Suppressed;
                        }
                        self.style(start, style.text);
                        if column {
                            gap = None;
                        }
                    }
                    frames.push(Frame {
                        style,
                        started,
                        gap,
                        container,
                    });
                }
                Edge::Close(node) => {
                    let Some(element) = ElementRef::wrap(node) else {
                        continue;
                    };
                    let Some(frame) = frames.pop() else {
                        continue;
                    };
                    if !frame.started {
                        continue;
                    }
                    let before = self.result.page.runs.len();
                    self.end(element.value().name());
                    self.style(before, frame.style.text);
                    if let Some(i) = frame.container {
                        containers -= 1;
                        close_container(&mut self.result.page, i);
                    }
                    if let Some(role) = frame.gap {
                        self.result.gap(role);
                    }
                }
            }
        }
        if self.result.clipped {
            for frame in frames.into_iter().rev() {
                if let Some(i) = frame.container {
                    close_container(&mut self.result.page, i);
                }
            }
            self.result.inspector.clipped();
        }
    }
}

fn close_container(page: &mut Page, i: usize) {
    let containers = &mut page.appearance.blocks;
    let end = page.runs.len() as u16;
    if containers[i].start == end {
        containers.truncate(i);
    } else {
        containers[i].end = end;
    }
}

fn attribute(value: &str) -> String {
    // An oversized URL must not turn into a relative empty target.
    if value.len() <= 4096 {
        clean(value)
    } else {
        String::from("invalid:oversize")
    }
}

impl Tag {
    fn element(node: ElementRef<'_>) -> Self {
        Self {
            name: node.value().name().into(),
            attrs: node
                .value()
                .attrs()
                .filter(|(k, _)| k.len() <= 32)
                .take(64)
                .map(|(k, v)| (k.into(), attribute(v)))
                .collect(),
        }
    }
}

/// Preserve the source inspector's token order (no synthetic html/head/body)
/// and bound DOM work before tree construction. Stop at a token boundary,
/// never by cutting in the middle of a tag, UTF-8 sequence or URL.
pub(crate) fn inspect_html(input: &str, snapshot: &mut Snapshot, scripting: bool) -> usize {
    enum Boundary {
        Fallback,
        Limit(usize),
    }
    let mut tag = Tag::default();
    let mut attr = false;
    let mut ancestors = Vec::<String>::new();
    let mut tags = 0;
    let mut attrs = 0;
    let mut current = 0;
    let mut emitter = CallbackEmitter::new(
        |event: CallbackEvent<'_>, span: Span<usize>| -> Option<Boundary> {
            match event {
                CallbackEvent::OpenStartTag { name } => {
                    current = span.start;
                    tags += 1;
                    if tags > 12288 || ancestors.len() >= 256 {
                        return Some(Boundary::Limit(current));
                    }
                    tag.name = short(std::str::from_utf8(name).unwrap_or_default(), 64);
                    tag.attrs.clear();
                }
                CallbackEvent::AttributeName { name } => {
                    attrs += 1;
                    if attrs > 32768 {
                        return Some(Boundary::Limit(current));
                    }
                    attr = name.len() <= 32 && tag.attrs.len() < 64;
                    if attr {
                        tag.attrs
                            .push((String::from_utf8_lossy(name).into_owned(), String::new()));
                    }
                }
                CallbackEvent::AttributeValue { value } if attr => {
                    if let Some((_, slot)) = tag.attrs.last_mut() {
                        *slot = attribute(std::str::from_utf8(value).unwrap_or_default());
                    }
                }
                CallbackEvent::CloseStartTag { self_closing } => {
                    let name = tag.name.as_str();
                    let fallback = !scripting && name == "noscript";
                    if matches!(name, "p" | "li" | "tr" | "td" | "th" | "option")
                        && ancestors.last().is_some_and(|s| s == name)
                    {
                        ancestors.pop();
                    }
                    snapshot.tag(ancestors.len(), name, &tag.attrs, self_closing);
                    if !self_closing
                        && !matches!(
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
                        )
                    {
                        ancestors.push(std::mem::take(&mut tag.name));
                    }
                    if fallback {
                        return Some(Boundary::Fallback);
                    }
                }
                CallbackEvent::EndTag { name } => {
                    if let Some(i) = ancestors.iter().rposition(|s| s.as_bytes() == name) {
                        ancestors.truncate(i);
                    }
                }
                _ => {}
            }
            None
        },
    );
    emitter.naively_switch_states(true);
    let mut tokens = Tokenizer::new_with_emitter(crate::html_scan::reader(input), emitter);
    while let Some(Ok(boundary)) = tokens.next() {
        match boundary {
            // html5gum assumes scripting is enabled. Restore Data after a
            // static noscript start tag so the same tag/attribute caps apply.
            Boundary::Fallback => tokens.set_state(State::Data),
            Boundary::Limit(stop) => {
                drop(tokens);
                snapshot.clipped();
                return input.floor_char_boundary(stop);
            }
        }
    }
    input.len()
}

#[cfg(test)]
pub fn render(response: net::Response, lang: Language) -> Document {
    render_page(
        response,
        lang,
        &mut crate::devtools::Network::for_language(lang),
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
        if html {
            doc.inspector.timings.start();
        }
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
        doc.charset = encoding.name();
        doc.inspector.source(&input);
        if html {
            doc.inspector.timings.finish(Phase::Decode);
            // The inspector keeps the original response. Only the DOM
            // snapshot feeds the tokenizer, and never the desktop SDK parser.
            let from_meta = crate::policy::has_meta_policy(&input);
            doc.fixed_base = meta.policy.constrained() || from_meta;
            if meta.policy.constrained() {
                let status = if meta.policy.enabled() {
                    "info"
                } else {
                    "warn"
                };
                doc.inspector.log(&format!(
                    "{status}  Content-Security-Policy header: {}",
                    meta.policy.names()
                ));
            }
            let external = status == 200 && !from_meta && meta.policy.enabled();
            doc.inspector.timings.finish(Phase::Policy);
            let rendered = if external {
                match Session::open(&url, &input, network, cache, &meta, doc.charset) {
                    Ok(Some((session, markup))) => {
                        doc.install(session);
                        doc.expires = None;
                        Some(markup)
                    }
                    Ok(None) => None,
                    Err(error) => {
                        doc.inspector.log(error);
                        None
                    }
                }
            } else {
                if doc.fixed_base {
                    doc.inspector
                        .log("warn  Unsupported policy: static document only");
                }
                None
            };
            doc.inspector.timings.finish(Phase::Scripts);
            let address = doc
                .live
                .as_ref()
                .and_then(|live| Url::parse(live.current_url()).ok());
            doc.read_html(
                address.as_ref().unwrap_or(&url),
                rendered.as_deref().unwrap_or(&input),
                lang,
                external,
                network,
                cache,
            );
        } else {
            doc.plain(Role::Code, &input, "");
        }
    } else if status == 200 && net::is_mp4(mime) && body.get(4..8) == Some(b"ftyp") {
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
        && let Some(image) = crate::picture(&body, mime)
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
    if doc.no_visible_content() {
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
