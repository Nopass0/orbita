//! Classic scripts and user interaction for one document. The interpreter
//! returns serialized HTML, a navigation or a same-origin GET request.
use crate::{
    devtools::{Cache, Network},
    engine::Realm,
    net,
};
use html5gum::{
    Span, Tokenizer,
    emitters::callback::{CallbackEmitter, CallbackEvent},
};
use std::{fmt::Write, rc::Rc, time::Instant};
use url::Url;

const MAX_DOCUMENT: usize = 256 * 1024;
const MAX_SCRIPT: usize = 384 * 1024;
const MAX_SOURCES: usize = 8;
const MAX_EXTERNAL: usize = 4;

enum Source {
    Inline(String),
    Url(Url),
}

#[derive(Default)]
struct Tag {
    attr: String,
    kind: String,
    source: Option<String>,
    skip: bool,
    defer: bool,
    has_value: bool,
}

impl Tag {
    fn eligible(&self) -> bool {
        !self.skip
            && matches!(
                self.kind.trim(),
                "" | "text/javascript" | "application/javascript"
            )
    }
}

// Parse using the same raw-text rules as the page. No downloads take place
// until the entire document has been checked for a restrictive meta tag.
fn sources(page: &Url, input: &str) -> Option<Vec<Source>> {
    if input.len() > MAX_DOCUMENT
        || !input.as_bytes().windows(3).any(|w| {
            w.eq_ignore_ascii_case(b"<sc")
                || w.eq_ignore_ascii_case(b"<in")
                || w.eq_ignore_ascii_case(b"<se")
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
    let mut inert = 0usize;
    let mut handlers = false;
    let mut emitter = CallbackEmitter::new(|event: CallbackEvent<'_>, _: Span<()>| -> Option<()> {
        match event {
            CallbackEvent::OpenStartTag { name: raw } => {
                name = String::from_utf8_lossy(raw).to_ascii_lowercase();
                tag = Tag::default();
            }
            CallbackEvent::AttributeName { name } => {
                tag.attr = String::from_utf8_lossy(name).to_ascii_lowercase();
                match tag.attr.as_str() {
                    "onclick" | "onsubmit" | "oninput" | "onchange" | "onkeydown" if inert == 0 => {
                        handlers = true
                    }
                    "integrity" => tag.skip = true, // no unverified SRI resources
                    "defer" => tag.defer = true,
                    "src" => tag.source = Some(String::new()),
                    "value" => tag.has_value = true,
                    _ => {}
                }
            }
            CallbackEvent::AttributeValue { value } => {
                let value = String::from_utf8_lossy(value);
                match tag.attr.as_str() {
                    "http-equiv"
                        if name == "meta"
                            && value.trim().eq_ignore_ascii_case("content-security-policy") =>
                    {
                        canceled = true
                    }
                    "type" => tag.kind = value.to_ascii_lowercase(),
                    "src" => tag.source = Some(value.into_owned()),
                    _ => {}
                }
            }
            CallbackEvent::CloseStartTag { .. } => match name.as_str() {
                "template" | "noscript" | "svg" => inert += 1,
                // These controls keep mutable state across clicks even on
                // pages with no site scripts. Plain search forms stay static.
                "select" if inert == 0 => handlers = true,
                "input" if inert == 0 => {
                    handlers |= match tag.kind.as_str() {
                        "checkbox" | "radio" | "email" | "url" | "tel" | "number" => true,
                        "" | "text" | "search" => tag.has_value,
                        _ => false,
                    };
                }
                "script" if inert == 0 && tag.eligible() => {
                    if let Some(src) = &tag.source {
                        if !src.is_empty()
                            && let Some(url) = net::link(page, src)
                            && url.origin() == page.origin()
                        {
                            external += 1;
                            let list = if tag.defer {
                                &mut deferred
                            } else {
                                &mut scripts
                            };
                            list.push(Source::Url(url));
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
                    {
                        scripts.push(Source::Inline(s));
                    }
                }
                _ => {}
            },
            _ => {}
        }
        canceled |= scripts.len() + deferred.len() > MAX_SOURCES || external > MAX_EXTERNAL;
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

pub(crate) struct Session {
    realm: Realm,
    page: Url,
    remaining: usize,
}

pub(crate) enum Outcome {
    Page(String),
    Navigate(Url),
}

impl Session {
    pub(crate) fn open(
        page: &Url,
        html: &str,
        network: &mut Network,
        cache: &mut Cache,
    ) -> Option<(Self, String)> {
        let list = sources(page, html)?;
        let mut bootstrap = String::from("globalThis.__url=");
        quoted(page.as_str(), &mut bootstrap);
        bootstrap.push_str(";globalThis.__html=");
        quoted(html, &mut bootstrap);
        bootstrap.push(';');
        let mut remaining = MAX_SCRIPT;
        let mut scripts = Vec::new();
        for source in list {
            let text = match source {
                Source::Inline(s) => Rc::<str>::from(s),
                Source::Url(src) => cache.asset(page, src, "script", remaining, network)?,
            };
            remaining = remaining.checked_sub(text.len())?;
            scripts.push(text);
        }
        let mut batch = vec![
            bootstrap.as_str(),
            include_str!("dom.js"),
            include_str!("web.js"),
        ];
        batch.extend(scripts.iter().map(|s| s.as_ref()));
        let mut session = Self {
            realm: Realm::new()?,
            page: page.clone(),
            remaining: 16,
        };
        let Outcome::Page(html) = session.turn(batch, network)? else {
            return None;
        };
        Some((session, html))
    }

    pub(crate) fn event(
        &mut self,
        id: u32,
        fields: &[(u32, &str)],
        network: &mut Network,
    ) -> Option<Outcome> {
        let mut code = format!("globalThis.__event({id},[");
        for &(field, value) in fields {
            let _ = write!(code, "[{field},");
            quoted(value, &mut code);
            code.push_str("],");
        }
        code.push_str("]);");
        self.turn(vec![&code], network)
    }

    fn turn(&mut self, mut batch: Vec<&str>, network: &mut Network) -> Option<Outcome> {
        batch.push("globalThis.__flush()");
        let mut result = self.realm.evaluate(&batch, "globalThis.__tick()")?;
        for request in 0..=4 {
            let (kind, payload) = result.split_once('\n')?;
            match kind {
                "page" if !payload.is_empty() => return Some(Outcome::Page(payload.into())),
                "go" => return Some(Outcome::Navigate(net::link(&self.page, payload)?)),
                "fetch" if request < 4 => {
                    let code = self
                        .reply(payload, network)
                        .unwrap_or_else(|| "globalThis.__reply(null,null)".into());
                    result = self
                        .realm
                        .evaluate(&[&code, "globalThis.__flush()"], "globalThis.__tick()")?;
                }
                _ => return None,
            }
        }
        None
    }

    fn reply(&mut self, payload: &str, network: &mut Network) -> Option<String> {
        self.remaining = self.remaining.checked_sub(1)?;
        let url = net::link(&self.page, payload)?;
        if url.origin() != self.page.origin() {
            return None;
        }
        let start = Instant::now();
        let response = net::resource(&self.page, url.clone())
            .map_err(|e| network.failure(url.as_str(), start, &e))
            .ok()?;
        network.response(&response, "fetch");
        if response.body.len() > 64 * 1024 {
            return None;
        }
        let mut out = String::from("globalThis.__reply(");
        quoted(std::str::from_utf8(&response.body).ok()?, &mut out);
        let _ = write!(out, ",{{status:{},url:", response.status);
        quoted(response.url.as_str(), &mut out);
        out.push_str(",type:");
        quoted(&response.content_type, &mut out);
        out.push_str("});");
        Some(out)
    }
}

#[cfg(test)]
fn execute(page: &Url, html: &str, network: &mut Network) -> Option<String> {
    Session::open(page, html, network, &mut Cache::default()).map(|(_, html)| html)
}

#[cfg(test)]
mod tests {
    use super::*;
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
        assert!(matches!(&src[1],Source::Url(u) if u.path() == "/b.js"));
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
