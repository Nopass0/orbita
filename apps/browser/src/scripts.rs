//! Classic JavaScript for small documents. Every navigation gets an empty
//! runtime. Only a UTF-8 serialization comes back to the normal HTML reader.
use crate::{devtools::Network, net};
use html5gum::{Span, Tokenizer, emitters::callback::{CallbackEmitter, CallbackEvent}};
use std::{fmt::Write, time::Instant};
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
}

impl Tag {
    fn eligible(&self) -> bool {
        !self.skip && matches!(self.kind.trim(), "" | "text/javascript" | "application/javascript")
    }
}

// Parse using the same raw-text rules as the page. No downloads take place
// until the entire document has been checked for a restrictive meta tag.
fn sources(page: &Url, input: &str) -> Option<Vec<Source>> {
    if input.len() > MAX_DOCUMENT || !input.as_bytes().windows(7).any(|w| w.eq_ignore_ascii_case(b"<script")) {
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
    let mut emitter = CallbackEmitter::new(|event: CallbackEvent<'_>, _: Span<()>| -> Option<()> {
        match event {
            CallbackEvent::OpenStartTag { name: raw } => {
                name = String::from_utf8_lossy(raw).to_ascii_lowercase();
                tag = Tag::default();
            }
            CallbackEvent::AttributeName { name } => {
                tag.attr = String::from_utf8_lossy(name).to_ascii_lowercase();
                match tag.attr.as_str() {
                    "integrity" => tag.skip = true, // no unverified SRI resources
                    "defer" => tag.defer = true,
                    "src" => tag.source = Some(String::new()),
                    _ => {}
                }
            }
            CallbackEvent::AttributeValue { value } => {
                let value = String::from_utf8_lossy(value);
                match tag.attr.as_str() {
                    "http-equiv" if name == "meta" && value.trim().eq_ignore_ascii_case("content-security-policy") => canceled = true,
                    "type" => tag.kind = value.to_ascii_lowercase(),
                    "src" => tag.source = Some(value.into_owned()),
                    _ => {}
                }
            }
            CallbackEvent::CloseStartTag { .. } => match name.as_str() {
                "template" | "noscript" | "svg" => inert += 1,
                "script" if inert == 0 && tag.eligible() => {
                    if let Some(src) = &tag.source {
                        if !src.is_empty() && let Some(url) = net::link(page, src)
                            && url.origin() == page.origin() {
                            external += 1;
                            let list = if tag.defer { &mut deferred } else { &mut scripts };
                            list.push(Source::Url(url));
                        }
                    } else {
                        inline = Some(String::new());
                    }
                }
                _ => {}
            },
            CallbackEvent::String { value } => {
                if let Some(s) = &mut inline { s.push_str(&String::from_utf8_lossy(value)); }
            }
            CallbackEvent::EndTag { name } => match name {
                b"template" | b"noscript" | b"svg" => inert = inert.saturating_sub(1),
                b"script" => if let Some(s) = inline.take() && !s.trim().is_empty() {
                    scripts.push(Source::Inline(s));
                },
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
    (!canceled && !scripts.is_empty()).then_some(scripts)
}

// Feed data as string literals, including any embedded JS line separators.
fn quoted(input: &str, output: &mut String) {
    output.push('"');
    for c in input.chars() {
        match c {
            '"' | '\\' => { output.push('\\'); output.push(c); }
            '\u{2028}' | '\u{2029}' | '\0'..='\u{1f}' => {
                let _ = write!(output, "\\u{:04x}", c as u32);
            }
            _ => output.push(c),
        }
    }
    output.push('"');
}

pub(crate) fn execute(page: &Url, html: &str, network: &mut Network) -> Option<String> {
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
            Source::Inline(s) => s,
            Source::Url(src) => {
                let start = Instant::now();
                let response = net::resource(page, src.clone()).map_err(|e|
                    network.failure(src.as_str(), start, &e)).ok()?;
                network.response(&response, "script");
                let mime = response.content_type.split(';').next()?.trim();
                if response.status != 200 || !matches!(mime, "text/javascript" | "application/javascript")
                    || response.body.len() > remaining { return None; }
                String::from_utf8(response.body).ok()?
            }
        };
        remaining = remaining.checked_sub(text.len())?;
        scripts.push(text);
    }
    let mut batch = vec![bootstrap.as_str(), include_str!("dom.js")];
    batch.extend(scripts.iter().map(String::as_str));
    let html = crate::engine::execute(&batch, "globalThis.__render()")?;
    (!html.is_empty() && html.len() <= MAX_DOCUMENT).then_some(html)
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
        let src = sources(&page, "<script defer src='/b.js'></script><script>let x=2<3;</script>").unwrap();
        assert!(matches!(&src[0],Source::Inline(s) if s == "let x=2<3;"));
        assert!(matches!(&src[1],Source::Url(u) if u.path() == "/b.js"));
    }
    #[test]
    fn inline_code_updates_the_dom_in_a_fresh_context() {
        let page = Url::parse("https://example.org/").unwrap();
        let html = r#"<div id="root">Loading</div><script>document.getElementById('root').textContent = 'sum ' + (40 + 2)</script>"#;
        let out = execute(&page, html, &mut Network::default()).unwrap();
        assert!(out.contains(">sum 42<"), "{out}");
        assert!(execute(&page,"<script>while(true){}</script>",&mut Network::default()).is_none());
    }
}
