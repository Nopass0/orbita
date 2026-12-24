//! Classic scripts, source modules and user interaction for one document. The interpreter
//! returns serialized HTML, a navigation or a same-origin GET request.
use crate::{
    devtools::{Cache, Network},
    engine::{Mode, Realm, Script},
    net,
};
use html5gum::{
    Span, Tokenizer,
    emitters::callback::{CallbackEmitter, CallbackEvent},
};
use std::{fmt::Write, rc::Rc, time::Instant};
use url::Url;

const MAX_DOCUMENT: usize = 1536 * 1024;
const MAX_SCRIPT: usize = 4 * 1024 * 1024;
// Large documents drain parser batches independently, so a later bundle
// need not share one evaluation's allowance with already released sources.
const MAX_STAGED_SCRIPTS: usize = 2 * MAX_SCRIPT;
const MAX_SOURCES: usize = 64;
const MAX_EXTERNAL: usize = 12;

/// Pure transformations for DOM, CSS and canvas APIs. Parsing an address
/// grants no permission to fetch it. All I/O still crosses the origin checks.
pub(crate) fn parse_web(head: &str, input: &str) -> Option<String> {
    use crate::css::{MediaQuery, Viewport};
    use url::quirks as q;
    let (kind, base) = head.split_once('\n')?;
    if kind == "canvas" {
        return crate::pictures::canvas(base, input);
    }
    if kind == "color" {
        return Some(format!("{:08x}", crate::css::canvas_color(input)?));
    }
    if kind == "entity" {
        // Use the same HTML5 character table as the static document. Only
        // accept one bounded reference, never a fragment of arbitrary markup.
        let name = input.strip_prefix('&')?.strip_suffix(';')?;
        if !(1..=32).contains(&name.len()) || !name.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return None;
        }
        return Some(
            scraper::Html::parse_fragment(input)
                .root_element()
                .text()
                .collect(),
        );
    }
    if kind == "media" {
        let matched = Viewport::decode(base)?.media(input);
        return Some(if matched { "1" } else { "0" }.into());
    }
    let url = match kind {
        "new" => Url::parse(input).ok()?,
        "resolve" => Url::parse(base).ok()?.join(input).ok()?,
        _ => {
            let mut url = Url::parse(base).ok()?;
            match kind {
                "href" => q::set_href(&mut url, input).ok()?,
                "protocol" => q::set_protocol(&mut url, input).ok()?,
                "username" => q::set_username(&mut url, input).ok()?,
                "password" => q::set_password(&mut url, input).ok()?,
                "host" => q::set_host(&mut url, input).ok()?,
                "hostname" => q::set_hostname(&mut url, input).ok()?,
                "port" => q::set_port(&mut url, input).ok()?,
                "pathname" => q::set_pathname(&mut url, input),
                "search" => q::set_search(&mut url, input),
                "hash" => q::set_hash(&mut url, input),
                _ => return None,
            }
            url
        }
    };
    if url.as_str().len() > 4096 || url.as_str().contains(['\r', '\n', '\0']) {
        return None;
    }
    Some(
        [
            q::href(&url),
            &q::origin(&url),
            q::protocol(&url),
            q::username(&url),
            q::password(&url),
            q::host(&url),
            q::hostname(&url),
            q::port(&url),
            q::pathname(&url),
            q::search(&url),
            q::hash(&url),
        ]
        .join("\n"),
    )
}

enum Source {
    Inline(String),
    Url(Url, Option<String>, bool),
    InlineModule(String),
    Module(Url, Option<String>),
}

#[derive(Default)]
struct Tag {
    attr: String,
    kind: String,
    nonce: Option<String>,
    attributes: Vec<String>,
    source: Option<String>,
    integrity: Option<String>,
    skip: bool,
    defer: bool,
    asynchronous: bool,
    has_value: bool,
}

impl Tag {
    fn eligible(&self) -> bool {
        !self.skip
            && matches!(
                self.kind.trim(),
                "" | "text/javascript"
                    | "application/javascript"
                    | "module"
                    | "application/ecmascript"
                    | "text/ecmascript"
            )
    }
}

// Parse using the same raw-text rules as the page. No downloads take place
// until the entire document has been checked for a restrictive meta tag.
#[cfg(test)]
fn sources(page: &Url, input: &str) -> Option<Vec<Source>> {
    checked_sources(page, input, &Default::default())
        .map(|sources| sources.into_iter().map(|(_, source)| source).collect())
}

fn checked_sources(
    page: &Url,
    input: &str,
    policy: &crate::policy::Policy,
) -> Option<Vec<(usize, Source)>> {
    let mut script_count = 0;
    if input.len() > MAX_DOCUMENT
        || !input.as_bytes().windows(3).any(|w| {
            w.eq_ignore_ascii_case(b"<sc")
                || w.eq_ignore_ascii_case(b"<in")
                || w.eq_ignore_ascii_case(b"<se")
                || w.eq_ignore_ascii_case(b"<te")
                || (w[0].is_ascii_whitespace() && w[1..].eq_ignore_ascii_case(b"on"))
        })
    {
        return None;
    }
    let mut scripts = Vec::new();
    let mut deferred = Vec::new();
    let mut external = 0;
    let mut canceled = false;
    let mut name = String::new();
    let mut tag = Tag::default();
    let mut inline = None;
    let mut is_module = false;
    let mut base = page.clone();
    let mut base_set = false;
    let mut inert = 0usize;
    let mut handlers = false;
    let mut emitter = CallbackEmitter::new(|event: CallbackEvent<'_>, _: Span<()>| -> Option<()> {
        match event {
            CallbackEvent::OpenStartTag { name: raw } => {
                name = String::from_utf8_lossy(raw).to_ascii_lowercase();
                if name == "script" {
                    script_count += 1;
                }
                tag = Tag::default();
            }
            CallbackEvent::AttributeName { name } => {
                tag.attr = String::from_utf8_lossy(name).to_ascii_lowercase();
                if policy.constrained() && name.len() <= 256 {
                    if tag.attributes.len() >= 64
                        || tag.attributes.contains(&tag.attr)
                        || tag.attr.contains("<script")
                        || tag.attr.contains("<style")
                    {
                        tag.skip = true;
                    } else {
                        tag.attributes.push(tag.attr.clone());
                    }
                } else if policy.constrained() {
                    tag.skip = true;
                }
                match tag.attr.as_str() {
                    "onclick" | "onsubmit" | "oninput" | "onchange" | "onkeydown" if inert == 0 => {
                        handlers = true
                    }
                    "nomodule" => tag.skip = true,
                    "integrity" => tag.integrity = Some(String::new()),
                    "defer" => tag.defer = true,
                    "async" => tag.asynchronous = true,
                    "src" => tag.source = Some(String::new()),
                    "value" => tag.has_value = true,
                    _ => {}
                }
            }
            CallbackEvent::AttributeValue { value } => {
                let value = String::from_utf8_lossy(value);
                if policy.constrained()
                    && value.as_bytes().windows(6).any(|s| {
                        s.eq_ignore_ascii_case(b"<style") || s.eq_ignore_ascii_case(b"<scrip")
                    })
                {
                    tag.skip = true;
                }
                match tag.attr.as_str() {
                    "http-equiv"
                        if name == "meta"
                            && value.trim().eq_ignore_ascii_case("content-security-policy") =>
                    {
                        canceled = true
                    }
                    "href"
                        if name == "base" && !base_set && inert == 0 && !policy.constrained() =>
                    {
                        if let Some(url) = net::link(page, &value) {
                            base = url;
                            base_set = true;
                        }
                    }
                    "type" => tag.kind = value.to_ascii_lowercase(),
                    "nonce" if value.len() <= 256 => tag.nonce = Some(value.into_owned()),
                    "integrity" => tag.integrity = Some(value.into_owned()),
                    "src" => tag.source = Some(value.into_owned()),
                    _ => {}
                }
            }
            CallbackEvent::CloseStartTag { .. } => match name.as_str() {
                "template" | "noscript" | "svg" => inert += 1,
                // These controls keep mutable state across clicks even on
                // pages with no site scripts. Plain search forms stay static.
                "select" | "textarea" if inert == 0 => handlers = true,
                "input" if inert == 0 => {
                    handlers |= match tag.kind.as_str() {
                        "checkbox" | "radio" | "email" | "url" | "tel" | "number" => true,
                        "" | "text" | "search" => tag.has_value,
                        _ => false,
                    };
                }
                "script"
                    if inert == 0
                        && tag.eligible()
                        && crate::integrity::Integrity::parse(tag.integrity.as_deref())
                            .is_some()
                        && scripts.len() + deferred.len() < MAX_SOURCES =>
                {
                    is_module = tag.kind.trim() == "module";
                    if let Some(src) = &tag.source {
                        if !src.is_empty()
                            && external < MAX_EXTERNAL
                            && let Some(url) = net::link(&base, src)
                            && policy.external(
                                page,
                                &url,
                                tag.nonce.as_deref(),
                                tag.integrity.as_deref(),
                                true,
                            )
                            && (url.origin() == page.origin()
                                || (tag.integrity.is_some() && net::public_asset(page, &url)))
                        {
                            external += 1;
                            let list = if tag.defer || is_module {
                                &mut deferred
                            } else {
                                &mut scripts
                            };
                            list.push((
                                script_count - 1,
                                if is_module {
                                    Source::Module(url, tag.integrity.take())
                                } else {
                                    Source::Url(
                                        url,
                                        tag.integrity.take(),
                                        tag.defer || tag.asynchronous,
                                    )
                                },
                            ));
                        }
                    } else {
                        inline = Some(String::new());
                    }
                }
                _ => {}
            },
            CallbackEvent::String { value } => {
                if let Some(s) = &mut inline {
                    s.push_str(&String::from_utf8_lossy(value));
                }
            }
            CallbackEvent::EndTag { name } => match name {
                b"template" | b"noscript" | b"svg" => inert = inert.saturating_sub(1),
                b"script" => {
                    if let Some(s) = inline.take()
                        && !s.trim().is_empty()
                        && policy.inline(tag.nonce.as_deref(), &s)
                    {
                        if is_module {
                            deferred.push((script_count - 1, Source::InlineModule(s)));
                        } else {
                            scripts.push((script_count - 1, Source::Inline(s)));
                        }
                    }
                }
                _ => {}
            },
            _ => {}
        }
        canceled.then_some(())
    });
    emitter.naively_switch_states(true);
    let _ = Tokenizer::new_with_emitter(input, emitter).next();
    scripts.extend(deferred);
    (!canceled && (handlers || !scripts.is_empty())).then_some(scripts)
}

// Feed data as string literals, including any embedded JS line separators.
fn quoted(input: &str, output: &mut String) {
    output.push('"');
    for c in input.chars() {
        match c {
            '"' | '\\' => {
                output.push('\\');
                output.push(c);
            }
            '\u{2028}' | '\u{2029}' | '\0'..='\u{1f}' => {
                let _ = write!(output, "\\u{:04x}", c as u32);
            }
            _ => output.push(c),
        }
    }
    output.push('"');
}

/// A parser script retains its source label for stack traces. The selected
/// currentScript is restored before the next classic script or promise turn.
struct Prepared {
    text: Rc<str>,
    label: String,
    mode: Mode,
    select: String,
}

impl Prepared {
    fn batch<'a>(&'a self, output: &mut Vec<Script<'a>>) {
        output.push(Script::strict(&self.select));
        output.push(Script {
            code: &self.text,
            name: &self.label,
            mode: self.mode,
        });
        output.push(Script::strict("globalThis.__scriptAt(-1)"));
    }
}

/// Document-level quotas. Partial turns cannot reset any of the limits.
struct Quota {
    maximum: usize,
    bytes: usize,
    external: usize,
    ran: usize,
}

impl Quota {
    fn new(staged: bool) -> Self {
        let maximum = if staged {
            MAX_STAGED_SCRIPTS
        } else {
            MAX_SCRIPT
        };
        Self {
            maximum,
            bytes: maximum,
            external: MAX_EXTERNAL,
            ran: 0,
        }
    }

    fn processed(&self) -> usize {
        self.maximum - self.bytes
    }

    fn prepare(
        &mut self,
        page: &Url,
        input: impl IntoIterator<Item = (usize, Source)>,
        network: &mut Network,
        cache: &mut Cache,
        log: &mut String,
    ) -> Vec<Prepared> {
        let mut scripts = vec![];
        let mut batch = self.bytes.min(MAX_SCRIPT);
        let mut input = input.into_iter().peekable();
        let mut following = None;
        while let Some((position, source)) = input.next() {
            let module = matches!(source, Source::InlineModule(_) | Source::Module(..));
            let independent = matches!(source, Source::Url(_, None, true));
            let (text, label) = match source {
                Source::Inline(s) | Source::InlineModule(s) => {
                    let mut url = page.clone();
                    if module {
                        url.set_fragment(Some(&format!("inline-{}", position + 1)));
                    }
                    (Rc::<str>::from(s), url.to_string())
                }
                Source::Url(src, integrity, _) | Source::Module(src, integrity) => {
                    if self.external == 0 || batch == 0 {
                        continue;
                    }
                    self.external -= 1;
                    let fetched = if let Some(ready) = following.take() {
                        ready
                    } else if independent
                        && self.external > 0
                        && let Some((_, Source::Url(other, None, true))) = input.peek()
                        && let Some((first, second)) =
                            cache.asset_pair("script", page, &src, other, batch, network)
                    {
                        following = Some(second);
                        first
                    } else {
                        cache.asset(
                            page,
                            src.clone(),
                            "script",
                            integrity.as_deref(),
                            batch,
                            network,
                        )
                    };
                    let Some(text) = fetched else {
                        let _ = writeln!(
                            log,
                            "error  Script unavailable  {}",
                            crate::html::short(src.path(), 256)
                        );
                        continue;
                    };
                    (text, src.to_string())
                }
            };
            if text.len() > batch || text.contains('\0') {
                log.push_str("warn  Skipped oversized or malformed script\n");
                continue;
            }
            self.bytes -= text.len();
            batch -= text.len();
            self.ran += 1;
            scripts.push(Prepared {
                text,
                label,
                mode: if module { Mode::Module } else { Mode::Classic },
                select: if module {
                    "globalThis.__scriptAt(-1)".into()
                } else {
                    format!("globalThis.__scriptAt({position})")
                },
            });
        }
        scripts
    }
    fn summarize(&self, log: &mut String) {
        if self.ran > 0 {
            let _ = writeln!(
                log,
                "info  Processed {} page scripts ({} bytes)",
                self.ran,
                self.processed()
            );
        }
    }
}

struct Pending {
    after_paint: bool,
    input: String,
    scripts: std::collections::VecDeque<(usize, Source)>,
}

impl Pending {
    fn split(input: &str, list: &mut Vec<(usize, Source)>, interactive: bool) -> Option<Self> {
        // Large parser queues have their own bounded turns. For a small
        // deferred batch, publish a styled document first and run the entire
        // batch together on the next turn. Do not delay parser-blocking JS.
        let external = list
            .iter()
            .filter(|(_, s)| matches!(s, Source::Module(..) | Source::Url(..)))
            .count();
        let large = external > 3 || (external > 0 && input.len() > 384 * 1024);
        let after_paint = interactive
            && !large
            && external > 0
            && list.iter().all(|(_, source)| matches!(
                source, Source::Module(..) | Source::InlineModule(_) | Source::Url(_, _, true)
            ));
        (large || after_paint).then(|| Self {
            after_paint,
            input: input.to_owned(),
            scripts: std::mem::take(list).into(),
        })
    }

    fn next(&mut self) -> Vec<(usize, Source)> {
        if self.after_paint {
            return self.scripts.drain(..).collect();
        }
        if self
            .scripts
            .iter()
            .take(2)
            .filter(|(_, source)| matches!(source, Source::Url(_, None, true)))
            .count()
            == 2
        {
            return self.scripts.drain(..2).collect();
        }
        let mut group = vec![];
        let mut total = 0usize;
        while let Some((_, source)) = self.scripts.front() {
            let len = match source {
                Source::Inline(s) | Source::InlineModule(s) => s.len(),
                // One external request per turn, with its own bounded source.
                Source::Url(..) | Source::Module(..) => usize::MAX,
            };
            total = total.saturating_add(len);
            if !group.is_empty() && (total > 160 * 1024 || group.len() >= 8) {
                break;
            }
            group.push(self.scripts.pop_front().unwrap());
        }
        group
    }
}

pub(crate) struct Session {
    pending: Option<Pending>,
    quota: Quota,
    realm: Realm,
    page: Url,
    back: bool,
    forward: bool,
    policy: crate::policy::Policy,
    remaining: usize,
    imports: usize,
    images: usize,
    last: Instant,
    pub next_tick: Option<u32>,
    pub log: String,
}

pub(crate) struct Destination {
    pub url: Url,
    pub replace: bool,
}

pub(crate) enum Outcome {
    Page(String),
    Idle,
    Navigate(Destination),
}

impl Session {
    pub(crate) fn open(
        page: &Url,
        html: &str,
        network: &mut Network,
        cache: &mut Cache,
        meta: &net::Meta,
        charset: &str,
    ) -> Result<Option<(Self, String)>, &'static str> {
        let policy = &meta.policy;
        if html.len() > MAX_DOCUMENT {
            return Err("warn  The HTML exceeds the document script budget");
        }
        let Some(mut list) = checked_sources(page, html, policy) else {
            return Ok(None);
        };
        let mut bootstrap = format!(
            "globalThis.__timing=[{},{},{},{}];globalThis.__view=[{}];globalThis.__policy={};globalThis.__fixedBase={};globalThis.__liveClock=true;globalThis.__url=",
            meta.request_ms,
            meta.response_ms,
            meta.elapsed_ms,
            html.len(),
            network.viewport,
            policy.flags(),
            policy.constrained()
        );
        quoted(page.as_str(), &mut bootstrap);
        bootstrap.push_str(";globalThis.__charset=");
        quoted(charset, &mut bootstrap);
        bootstrap.push(';');
        let cleaned;
        let markup = if html.contains('\0') {
            cleaned = html.replace('\0', "\u{fffd}");
            cleaned.as_str()
        } else {
            html
        };
        let mut log = String::new();
        let pending = Pending::split(html, &mut list, network.interactive);
        let mut quota = Quota::new(pending.as_ref().is_some_and(|p| !p.after_paint));
        let scripts = quota.prepare(page, list, network, cache, &mut log);
        let mut batch = vec![
            Script::strict(&bootstrap),
            Script {
                code: markup,
                name: "orbita:document",
                mode: Mode::Document,
            },
            Script::strict(include_str!("trusted.js")),
            Script::strict(include_str!("canvas.js")),
            Script::strict(include_str!("dom.js")),
            Script::strict(include_str!("web.js")),
            Script::strict(include_str!("traversal.js")),
            Script::strict(include_str!("platform.js")),
            Script::strict(include_str!("messaging.js")),
            Script::strict(include_str!("navigation.js")),
            Script::strict(concat!(
                "(()=>{'use strict';",
                include_str!("../../../crates/orbita-ui/src/apps/browser/script/crypto.js"),
                "installCrypto(globalThis,DOMException,new URL(document.URL));})();"
            )),
            Script::strict(include_str!("encoding.js")),
            Script::strict(include_str!("xhr.js")),
            Script {
                code: "",
                name: "orbita:page",
                mode: Mode::BeginPage,
            },
        ];
        for script in &scripts {
            script.batch(&mut batch);
        }
        let mib = if pending.is_some() {
            24
        } else {
            match html.len() + quota.processed() {
                0..=393_216 => 6,
                393_217..=1_048_576 => 12,
                _ => 24,
            }
        };
        let mut session = Self {
            pending,
            quota,
            realm: Realm::new(mib)?,
            page: page.clone(),
            back: false,
            forward: false,
            policy: policy.clone(),
            remaining: 32,
            imports: 24,
            images: 12,
            last: Instant::now(),
            next_tick: None,
            log,
        };
        let outcome = session.turn(batch, network, cache);
        let content = match outcome.ok_or_else(|| session.realm.failure())? {
            Outcome::Page(html) => html,
            Outcome::Idle => html.to_owned(),
            Outcome::Navigate(_) => {
                return Err("warn  Initial scripted navigation requires a user action");
            }
        };
        session.quota.summarize(&mut session.log);
        Ok(Some((session, content)))
    }

    pub(crate) fn input(
        &mut self,
        id: u32,
        text: &str,
        network: &mut Network,
        cache: &mut Cache,
    ) -> Option<Outcome> {
        let mut code = format!("globalThis.__input({id},");
        quoted(text, &mut code);
        code.push_str(");");
        self.turn(vec![Script::strict(&code)], network, cache)
    }

    pub(crate) fn current_url(&self) -> &str {
        self.page.as_str()
    }

    pub(crate) fn can_traverse(&self, forward: bool) -> bool {
        if forward { self.forward } else { self.back }
    }

    // This is supplied by a page-owned realm. Verify the entire record in
    // Rust before using it for browser chrome, bookmarks or relative links.
    fn route(&mut self, record: &str) -> Option<()> {
        let (directions, value) = record.split_once(' ')?;
        let [back @ (b'0' | b'1'), forward @ (b'0' | b'1')] = directions.as_bytes() else {
            return None;
        };
        if value.len() > 4096 || value.chars().any(char::is_control) {
            return None;
        }
        let url = Url::parse(value).ok()?;
        if !net::valid(&url) || url.origin() != self.page.origin() {
            return None;
        }
        self.page = url;
        self.back = *back == b'1';
        self.forward = *forward == b'1';
        Some(())
    }

    pub(crate) fn traverse(
        &mut self,
        forward: bool,
        network: &mut Network,
        cache: &mut Cache,
    ) -> Option<Outcome> {
        let code = if forward {
            "globalThis.__traverse(1)"
        } else {
            "globalThis.__traverse(-1)"
        };
        self.turn(vec![Script::strict(code)], network, cache)
    }

    pub(crate) fn fragment(
        &mut self,
        fragment: &str,
        network: &mut Network,
        cache: &mut Cache,
    ) -> Option<Outcome> {
        let mut code = String::from("globalThis.location.hash=");
        quoted(fragment, &mut code);
        self.turn(vec![Script::strict(&code)], network, cache)
    }

    pub(crate) fn event(
        &mut self,
        id: u32,
        fields: &[(u32, &str)],
        network: &mut Network,
        cache: &mut Cache,
    ) -> Option<Outcome> {
        let mut code = format!("globalThis.__event({id},[");
        for &(field, value) in fields {
            let _ = write!(code, "[{field},");
            quoted(value, &mut code);
            code.push_str("],");
        }
        code.push_str("]);");
        self.turn(vec![Script::strict(&code)], network, cache)
    }

    pub(crate) fn resize(&mut self, network: &mut Network, cache: &mut Cache) -> Option<Outcome> {
        let code = format!("globalThis.__resize({})", network.viewport);
        self.turn(vec![Script::strict(&code)], network, cache)
    }

    pub(crate) fn loading(&self) -> bool {
        self.pending.is_some()
    }

    pub(crate) fn blocks_styles(&self) -> bool {
        self.pending.as_ref().is_some_and(|p| !p.after_paint)
    }

    pub(crate) fn failure(&self) -> &'static str {
        self.realm.failure()
    }

    pub(crate) fn fallback(self) -> Option<String> {
        self.pending.map(|p| p.input)
    }

    pub(crate) fn tick(&mut self, network: &mut Network, cache: &mut Cache) -> Option<Outcome> {
        let Some(mut pending) = self.pending.take() else {
            return self.turn(Vec::new(), network, cache);
        };
        let prepared =
            self.quota
                .prepare(&self.page, pending.next(), network, cache, &mut self.log);
        let mut batch = Vec::with_capacity(prepared.len() * 3);
        for script in &prepared {
            script.batch(&mut batch);
        }
        if pending.scripts.is_empty() {
            // Keep DOMContentLoaded, load and the timer drain after the last
            // parser script. Only now should dependent CSS trigger network I/O.
            let Some(result) = self.turn(batch, network, cache) else {
                self.pending = Some(pending);
                return None;
            };
            self.quota.summarize(&mut self.log);
            return Some(match result {
                Outcome::Page(html) => Outcome::Page(html),
                Outcome::Idle => Outcome::Page(pending.input),
                Outcome::Navigate(_) => {
                    self.log
                        .push_str("warn  Initial scripted navigation requires a user action\n");
                    Outcome::Page(pending.input)
                }
            });
        }
        self.pending = Some(pending);
        self.partial(&batch, network, cache)
    }

    // Keep the latest complete parser batch. A failure in a later bundle
    // must not discard content or leave a permanent loading notification.
    fn partial(
        &mut self,
        batch: &[Script<'_>],
        network: &mut Network,
        cache: &mut Cache,
    ) -> Option<Outcome> {
        let output = self.evaluate(
            batch,
            network,
            cache,
            r#"globalThis.__readConsole()+"\n"+(globalThis.__dirty()?globalThis.__render():"")"#,
        )?;
        let (log, html) = output.split_once('\n')?;
        self.console(log);
        self.next_tick = Some(16);
        if !html.is_empty()
            && let Some(pending) = self.pending.as_mut()
        {
            pending.input.clear();
            pending.input.push_str(html);
            return Some(Outcome::Page(html.into()));
        }
        Some(Outcome::Idle)
    }

    fn console(&mut self, log: &str) {
        for line in log.split('\u{1e}').filter(|s| !s.is_empty()).take(96) {
            let _ = writeln!(self.log, "{}", crate::html::short(line, 512));
        }
    }

    fn evaluate(
        &mut self,
        batch: &[Script<'_>],
        network: &mut Network,
        cache: &mut Cache,
        output: &str,
    ) -> Option<String> {
        let mut loader = |base: Option<&str>, request: &str| {
            if let Some(base) = base {
                // Import specifiers must be explicit URL references. Bare
                // packages are never looked up in the filesystem or CLI.
                if !(request.starts_with("./")
                    || request.starts_with("../")
                    || request.starts_with('/')
                    || request.starts_with("https://")
                    || request.starts_with("http://"))
                {
                    return None;
                }
                let base = Url::parse(base).ok()?;
                if base.origin() != self.page.origin() {
                    return None;
                }
                let url = net::link(&base, request)?;
                return (url.origin() == self.page.origin()).then(|| url.to_string());
            }
            self.imports = self.imports.checked_sub(1)?;
            let url = Url::parse(request).ok()?;
            if url.origin() != self.page.origin()
                || !self.policy.external(&self.page, &url, None, None, false)
            {
                return None;
            }
            let src = cache.asset(
                &self.page,
                url,
                "script",
                None,
                self.quota.bytes.min(MAX_SCRIPT),
                network,
            )?;
            self.quota.bytes = self.quota.bytes.checked_sub(src.len())?;
            Some(src.to_string())
        };
        self.realm.evaluate(batch, output, Some(&mut loader))
    }

    fn turn(
        &mut self,
        batch: Vec<Script<'_>>,
        network: &mut Network,
        cache: &mut Cache,
    ) -> Option<Outcome> {
        if self.loading() {
            return self.partial(&batch, network, cache);
        }
        let now = Instant::now();
        let delta = now
            .saturating_duration_since(self.last)
            .as_millis()
            .min(3_600_000);
        self.last = now;
        let clock = format!("if(typeof __setTime==='function')__setTime({delta})");
        let mut scripts = Vec::with_capacity(batch.len() + 2);
        scripts.push(Script::strict(&clock));
        scripts.extend(batch);
        scripts.push(Script::tasks());
        // Publish the intermediate document after a burst instead of
        // discarding an otherwise healthy realm with more queued work.
        const BURST: usize = 8;
        let next = |poll| {
            if poll {
                "globalThis.__tick()"
            } else {
                "globalThis.__tick(false)"
            }
        };
        let mut result = self.evaluate(&scripts, network, cache, next(true))?;
        for request in 0..=BURST {
            let (kind, payload) = result.split_once('\n')?;
            match kind {
                "page" => {
                    let (delay, rest) = payload.split_once('\n')?;
                    let (route, rest) = rest.split_once('\n')?;
                    self.route(route)?;
                    let (log, html) = rest.split_once('\n')?;
                    let delay = delay.parse::<u32>().ok()?;
                    self.next_tick = (delay != 0).then_some(delay.clamp(16, 3_600_000));
                    self.console(log);
                    return Some(if html.is_empty() {
                        Outcome::Idle
                    } else {
                        Outcome::Page(html.into())
                    });
                }
                "go" | "replace" => {
                    return Some(Outcome::Navigate(Destination {
                        url: net::link(&self.page, payload)?,
                        replace: kind == "replace",
                    }));
                }
                "script" if request < BURST => {
                    let downloaded = self.load_script(payload, network, cache);
                    let mut batch = Vec::with_capacity(3);
                    if let Some((code, url, mode)) = downloaded.as_ref() {
                        batch.push(Script {
                            code,
                            name: url.as_str(),
                            mode: *mode,
                        });
                        batch.push(Script::strict("globalThis.__resourceLoaded(true)"));
                    } else {
                        batch.push(Script::strict("globalThis.__resourceLoaded(false)"));
                    }
                    batch.push(Script::tasks());
                    result = self.evaluate(&batch, network, cache, next(request + 1 < BURST))?;
                }
                "fetch" if request < BURST => {
                    let code = self
                        .reply(payload, network)
                        .unwrap_or_else(|| "globalThis.__reply(null,null)".into());
                    result = self.evaluate(
                        &[Script::strict(&code), Script::tasks()],
                        network,
                        cache,
                        next(request + 1 < BURST),
                    )?;
                }
                "image" if request < BURST => {
                    let size = self.image(payload, network, cache).unwrap_or_default();
                    let code = format!("globalThis.__imageLoaded({},{})", size.0, size.1);
                    result = self.evaluate(
                        &[Script::strict(&code), Script::tasks()],
                        network,
                        cache,
                        next(request + 1 < BURST),
                    )?;
                }
                _ => return None,
            }
        }
        None
    }

    /// A DOM-inserted external script shares the parser's origin checks,
    /// integrity checks, cache, byte limits and total request budget.
    fn load_script(
        &mut self,
        payload: &str,
        network: &mut Network,
        cache: &mut Cache,
    ) -> Option<(Rc<str>, Url, Mode)> {
        self.quota.external = self.quota.external.checked_sub(1)?;
        let (kind, payload) = payload.split_once('\n')?;
        let (signature, value) = payload.split_once('\n')?;
        if signature.len() > 1024 || value.len() > 4096 || value.contains(['\n', '\r', '\0']) {
            return None;
        }
        let mode = match kind {
            "classic" => Mode::Classic,
            "module" => Mode::Module,
            _ => return None,
        };
        let url = net::link(&self.page, value)?;
        let integrity = (!signature.is_empty()).then_some(signature);
        if !self
            .policy
            .external(&self.page, &url, None, integrity, false)
        {
            return None;
        }
        let Some(source) = cache.asset(
            &self.page,
            url.clone(),
            "script",
            integrity,
            self.quota.bytes,
            network,
        ) else {
            let _ = writeln!(
                self.log,
                "error  Dynamic script unavailable  {}",
                crate::html::short(url.path(), 256)
            );
            return None;
        };
        if source.contains('\0') {
            return None;
        }
        self.quota.bytes = self.quota.bytes.checked_sub(source.len())?;
        Some((source, url, mode))
    }

    fn image(
        &mut self,
        payload: &str,
        network: &mut Network,
        cache: &mut Cache,
    ) -> Option<(u32, u32)> {
        self.images = self.images.checked_sub(1)?;
        let image = if payload.starts_with("data:") {
            let mut embedded = crate::pictures::Embedded::default();
            let key = embedded.data(payload)?;
            embedded.raster(&key)?
        } else {
            let url = net::link(&self.page, payload)?;
            crate::load_raster(&self.page, url, network, cache)?
        };
        Some((image.width, image.height))
    }

    fn reply(&mut self, payload: &str, network: &mut Network) -> Option<String> {
        self.remaining = self.remaining.checked_sub(1)?;
        let url = net::link(&self.page, payload)?;
        if url.origin() != self.page.origin() {
            return None;
        }
        let start = Instant::now();
        let response = network
            .client
            .resource(&self.page, url.clone())
            .map_err(|e| network.failure(url.as_str(), start, &e))
            .ok()?;
        network.response(&response, "fetch");
        if response.body.len() > 64 * 1024 {
            return None;
        }
        let mut out = String::from("globalThis.__reply(");
        let text = std::str::from_utf8(&response.body);
        if let Ok(text) = text {
            quoted(text, &mut out);
        } else {
            out.push('"');
            for byte in &response.body {
                let _ = write!(out, "\\x{byte:02x}");
            }
            out.push('"');
        }
        let _ = write!(
            out,
            ",{{status:{},binary:{},url:",
            response.status,
            text.is_err()
        );
        quoted(response.url.as_str(), &mut out);
        out.push_str(",type:");
        quoted(&response.content_type, &mut out);
        let _ = write!(
            out,
            ",redirected:{},headers:[",
            !response.meta.redirects.is_empty()
        );
        for (name, value) in &response.meta.headers {
            out.push('[');
            quoted(name, &mut out);
            out.push(',');
            quoted(value, &mut out);
            out.push_str("],");
        }
        out.push_str("]});");
        Some(out)
    }
}

#[cfg(test)]
fn execute(page: &Url, html: &str, network: &mut Network) -> Option<String> {
    Session::open(
        page,
        html,
        network,
        &mut Cache::default(),
        &Default::default(),
        "UTF-8",
    )
    .ok()?
    .map(|(_, html)| html)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staged_scripts_reuse_batch_space_but_not_the_document_allowance() {
        let page = Url::parse("https://example.org/").unwrap();
        let mut cache = Cache::default();
        let mut net = Network::default();
        let mut log = String::new();
        let mut normal = Quota::new(false);
        let mut staged = Quota::new(true);
        for quota in [&mut normal, &mut staged] {
            assert_eq!(quota.processed(), 0);
            quota.bytes -= MAX_SCRIPT - 2;
            let prepared = quota.prepare(
                &page,
                [(0, Source::Inline("1+2".into()))],
                &mut net,
                &mut cache,
                &mut log,
            );
            assert_eq!(prepared.len(), (quota.maximum > MAX_SCRIPT) as usize);
        }
        assert_eq!(staged.processed(), MAX_SCRIPT + 1);
        staged.bytes = 3;
        let prepared = staged.prepare(
            &page,
            [
                (0, Source::Inline("3+4".into())),
                (1, Source::Inline("0".into())),
            ],
            &mut net,
            &mut cache,
            &mut log,
        );
        assert_eq!(prepared.len(), 1);
        assert_eq!(staged.bytes, 0);
        assert_eq!(staged.processed(), MAX_STAGED_SCRIPTS);
        assert_eq!(staged.external, MAX_EXTERNAL);
    }
    #[test]
    fn inert_unverified_and_cross_origin_scripts_do_not_execute() {
        let page = Url::parse("https://example.org/").unwrap();
        for html in [
            "<script src='https://cdn.example.org/x.js'></script>",
            "<script src='/app.js' integrity='x'></script>",
            "<template><script>doSomething()</script></template>",
            "<script type='application/json'>{}</script>",
            "<script>run()</script><meta http-equiv=Content-Security-Policy content='none'>",
        ] {
            assert!(sources(&page, html).is_none(), "{html}");
        }
        let src = sources(
            &page,
            "<script defer src='/b.js'></script><script>let x=2<3;</script>",
        )
        .unwrap();
        assert!(matches!(&src[0],Source::Inline(s) if s == "let x=2<3;"));
        assert!(matches!(&src[1],Source::Url(u,..) if u.path() == "/b.js"));
    }
    #[test]
    fn inline_code_updates_the_dom_in_a_fresh_context() {
        let page = Url::parse("https://example.org/").unwrap();
        let html = r#"<div id="root">Loading</div><script>document.getElementById('root').textContent = 'sum ' + (40 + 2)</script>"#;
        let out = execute(&page, html, &mut Network::default()).unwrap();
        assert!(out.contains(">sum 42<"), "{out}");
        assert!(
            execute(
                &page,
                "<script>while(true){}</script>",
                &mut Network::default()
            )
            .is_none()
        );
    }
}
