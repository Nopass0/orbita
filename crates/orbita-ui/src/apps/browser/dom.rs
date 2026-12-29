//! A bounded, flat tree. Child intervals are contiguous in source order,
//! so skipping hidden subtrees, ancestry checks and destruction use no
//! recursion. Remote DOM updates are validated against the same limits.

use super::{MAX_DOCUMENT, Problem};
use alloc::{
    collections::{BTreeMap, BTreeSet},
    format,
    string::String,
    vec,
    vec::Vec,
};

mod delta;
mod disclosure;
mod splice;
pub(super) use delta::Edits;

// Newlines between indented tags often account for half the original
// DOM. Preserve them for CSS preformatted content, childNodes and JS,
// without increasing the element, selector or attribute budgets.
const CONTENT_NODES: usize = 8_192;
const INDENT_NODES: usize = 4_096;
pub(super) const NODES: usize = CONTENT_NODES + INDENT_NODES;
const DEPTH: usize = 48;
const ATTRS: usize = 64;
const TOTAL_ATTRS: usize = 16_384;
const EVENT_LIMIT: usize = 16_384;

#[derive(Default)]
pub(super) struct Node {
    pub key: u32,
    /// The index of the shadow host owning the node's logical tree.
    /// Index zero is reserved for the document. The native renderer
    /// infers it from ancestry, never from a page-supplied index.
    pub scope: u16,
    pub host: bool,
    pub assigned: bool,
    pub tag: String,
    pub text: String,
    pub attrs: Vec<(String, String)>,
    pub parent: usize,
    pub end: usize,
    pub position: usize,
    pub elements: usize,
    pub previous: Option<usize>,
    last: Option<usize>,
}

impl Node {
    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    pub fn get(&self, key: &str) -> &str {
        self.attr(key).unwrap_or("")
    }

    pub fn has(&self, key: &str) -> bool {
        self.attr(key).is_some()
    }

    pub fn classes(&self) -> impl Iterator<Item = &str> {
        self.get("class").split_ascii_whitespace()
    }

    /// HTML style elements and stylesheet links only opt into CSS when
    /// type is missing, empty, or an ASCII case-insensitive text/css.
    pub fn css_enabled(&self) -> bool {
        !self.has("disabled")
            && self
                .attr("type")
                .is_none_or(|ty| ty.is_empty() || ty.eq_ignore_ascii_case("text/css"))
    }

    pub fn script(&self) -> bool {
        if self.tag != "script" || self.scope != 0 {
            return false;
        }
        // HTML compares the complete type attribute with a JavaScript
        // MIME essence or the module keyword. Stripping parameters here
        // would let an invalid module enter the classic evaluator.
        let kind = self.get("type").trim();
        kind.is_empty()
            || [
                "text/javascript",
                "text/ecmascript",
                "application/javascript",
                "application/ecmascript",
                "module",
            ]
            .iter()
            .any(|value| kind.eq_ignore_ascii_case(value))
    }
}

#[derive(Default)]
pub(super) struct Tree {
    pub nodes: Vec<Node>,
    pub body: usize,
    // Only for video.srcObject. Keep the binding out of CSS, attributes
    // and markup and avoid charging every ordinary node for an extra URL.
    media_providers: BTreeMap<u32, String>,
}

fn shadow_host(tag: &str) -> bool {
    tag.contains('-')
        || matches!(
            tag,
            "article"
                | "aside"
                | "blockquote"
                | "body"
                | "div"
                | "footer"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "header"
                | "main"
                | "nav"
                | "p"
                | "section"
                | "span"
        )
}

fn void(tag: &str) -> bool {
    matches!(
        tag,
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
}

fn head(tag: &str) -> bool {
    matches!(
        tag,
        "base" | "link" | "meta" | "script" | "style" | "template" | "title" | "noscript"
    )
}

fn raw(tag: &str) -> bool {
    matches!(
        tag,
        "script" | "style" | "title" | "textarea" | "iframe" | "template" | "xmp" | "noembed"
    )
}

fn closes_p(tag: &str) -> bool {
    matches!(
        tag,
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "div"
            | "dl"
            | "details"
            | "fieldset"
            | "figure"
            | "footer"
            | "form"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "hr"
            | "li"
            | "main"
            | "menu"
            | "nav"
            | "ol"
            | "p"
            | "pre"
            | "search"
            | "section"
            | "table"
            | "ul"
    )
}

fn attribute_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.chars().any(|c| {
            c.is_control()
                || c.is_ascii_whitespace()
                || matches!(c, '<' | '>' | '/' | '"' | '\'' | '=')
        })
}

fn tag_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 80
        && s.as_bytes()[0].is_ascii_alphabetic()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b':' | b'_' | b'-' | b'.'))
}

fn attrs(mut input: &str) -> Result<Vec<(String, String)>, Problem> {
    let mut result = Vec::new();
    loop {
        input = input.trim_start();
        if input.is_empty() || input == "/" {
            return Ok(result);
        }
        let len = input
            .find(|c: char| c.is_ascii_whitespace() || c == '=' || c == '/')
            .unwrap_or(input.len());
        if len == 0 {
            input = &input[1..];
            continue;
        }
        let name = input[..len].to_ascii_lowercase();
        input = input[len..].trim_start();
        let mut value = "";
        if let Some(after) = input.strip_prefix('=') {
            input = after.trim_start();
            if let Some(q @ ('\'' | '"')) = input.chars().next() {
                let Some((v, rest)) = input[1..].split_once(q) else {
                    return Ok(result);
                };
                value = v;
                input = rest;
            } else {
                let len = input.find(char::is_whitespace).unwrap_or(input.len());
                value = &input[..len];
                input = &input[len..];
            }
        }
        if attribute_name(&name) && !result.iter().any(|(k, _)| k == &name) {
            if result.len() >= ATTRS {
                return Err(Problem::Limit);
            }
            result.push((name, html_escape::decode_html_entities(value).into_owned()));
        }
    }
}

fn tag_end(input: &str) -> Option<usize> {
    let mut quote = None;
    for (i, b) in input.bytes().enumerate() {
        match (quote, b) {
            (None, b'>') => return Some(i),
            (None, b'\'' | b'"') => quote = Some(b),
            (Some(q), _) if b == q => quote = None,
            _ => {}
        }
    }
    None
}

// Keep template markup inert until JS first asks for .content. A nested
// closing tag, a quoted attribute or raw text must not make its remaining
// scripts or resources part of the live document.
fn template_text<'a>(input: &mut &'a str, events: &mut usize) -> Result<&'a str, Problem> {
    let original = *input;
    let mut depth = 1;
    while let Some((_, rest)) = input.split_once('<') {
        *events += 1;
        if *events > EVENT_LIMIT {
            return Err(Problem::Limit);
        }
        if let Some(comment) = rest.strip_prefix("!--") {
            *input = comment.split_once("-->").map_or("", |(_, tail)| tail);
            continue;
        }
        if !rest.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?')) {
            *input = rest;
            continue;
        }
        let Some(end) = tag_end(rest) else { break };
        *input = &rest[end + 1..];
        let token = rest[..end].trim_end();
        let closing = token.starts_with('/');
        let token = token.strip_prefix('/').unwrap_or(token);
        let name = token
            .split([' ', '\t', '\r', '\n', '\x0C', '/'])
            .next()
            .unwrap_or("");
        if name.eq_ignore_ascii_case("template") {
            if closing {
                depth -= 1;
                if depth == 0 {
                    return Ok(&original[..original.len() - rest.len() - 1]);
                }
            } else {
                depth += 1;
                if depth > DEPTH {
                    return Err(Problem::Limit);
                }
            }
        } else if !closing && name.len() <= 8 && name.is_ascii() {
            let name = name.to_ascii_lowercase();
            if raw(&name) {
                raw_text(input, &name);
            }
        }
    }
    *input = "";
    Ok(original)
}

fn raw_text<'a>(input: &mut &'a str, tag: &str) -> &'a str {
    let marker = format!("</{tag}");
    for (i, _) in input.match_indices('<') {
        let rest = &input[i..];
        let Some(prefix) = rest.get(..marker.len()) else {
            continue;
        };
        if !prefix.eq_ignore_ascii_case(&marker) {
            continue;
        }
        let tail = &rest[marker.len()..];
        if !tail.starts_with(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/') {
            continue;
        }
        let text = &input[..i];
        *input = tail.split_once('>').map_or("", |(_, s)| s);
        return text;
    }
    core::mem::take(input)
}

struct Builder {
    tree: Tree,
    stack: Vec<usize>,
    attributes: usize,
    indentation: usize,
    bytes: usize,
}

impl Builder {
    fn empty() -> Self {
        Self {
            tree: Tree::default(),
            stack: Vec::new(),
            attributes: 0,
            indentation: 0,
            bytes: 0,
        }
    }

    fn add_attrs(&mut self, id: usize, attrs: Vec<(String, String)>) -> Result<(), Problem> {
        self.attributes += attrs.len();
        self.bytes += attrs.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>();
        if self.attributes > TOTAL_ATTRS || self.bytes > MAX_DOCUMENT {
            return Err(Problem::Limit);
        }
        let node = &mut self.tree.nodes[id];
        if node.attrs.is_empty() {
            node.attrs = attrs;
        }
        Ok(())
    }

    fn provider(&mut self, key: u32, url: &str) -> Result<(), Problem> {
        // A provider is only a hint. The player checks the full object
        // URL against this document's exact origin before accepting it.
        if url.len() > super::location::LIMIT || !url.starts_with("blob:") {
            return Err(Problem::Invalid);
        }
        self.bytes += url.len();
        if self.bytes > MAX_DOCUMENT {
            return Err(Problem::Limit);
        }
        self.tree.media_providers.insert(key, url.into());
        Ok(())
    }

    fn add(&mut self, mut node: Node, open: bool) -> Result<usize, Problem> {
        let nodes = &mut self.tree.nodes;
        let id = nodes.len();
        self.bytes += node.text.len();
        if self.indentation < INDENT_NODES
            && node.tag == "#text"
            && node.attrs.is_empty()
            && node.text.contains(['\n', '\r'])
            && node.text.bytes().all(|ch| ch.is_ascii_whitespace())
        {
            self.indentation += 1;
        }
        if id >= CONTENT_NODES + self.indentation
            || self.bytes > MAX_DOCUMENT
            || (open && self.stack.len() >= DEPTH + 2)
        {
            return Err(Problem::Limit);
        }
        if let Some(&parent) = self.stack.last() {
            node.parent = parent;
            if node.tag != "#text" {
                node.previous = nodes[parent].last.replace(id);
                nodes[parent].elements += 1;
                node.position = nodes[parent].elements;
            }
        }
        if node.key == 0 {
            node.key = id as u32 + 1;
        }
        if node.tag == "body" {
            self.tree.body = id;
        }
        node.end = id + 1;
        let attrs = core::mem::take(&mut node.attrs);
        // Avoid a geometric jump to 16K slots for one extra text node.
        if id == CONTENT_NODES && nodes.capacity() == id {
            nodes
                .try_reserve_exact(INDENT_NODES)
                .map_err(|_| Problem::Limit)?;
        }
        nodes.push(node);
        if open {
            self.stack.push(id);
        }
        self.add_attrs(id, attrs)?;
        Ok(id)
    }

    fn close_to(&mut self, depth: usize) {
        let end = self.tree.nodes.len();
        for i in self.stack.drain(depth..) {
            self.tree.nodes[i].end = end;
        }
    }

    fn body(&mut self) -> Result<usize, Problem> {
        if self.tree.body == 0 {
            self.close_to(1);
            self.add(
                Node {
                    tag: "body".into(),
                    ..Node::default()
                },
                true,
            )?;
        }
        Ok(self.tree.body)
    }

    fn text(&mut self, s: &str) -> Result<(), Problem> {
        if s.is_empty() || (self.tree.body == 0 && s.trim().is_empty()) {
            return Ok(());
        }
        self.body()?;
        self.add(
            Node {
                tag: "#text".into(),
                text: html_escape::decode_html_entities(s).into_owned(),
                ..Node::default()
            },
            false,
        )?;
        Ok(())
    }

    fn implied(&mut self, tag: &str) {
        if closes_p(tag) {
            self.close_scope(&["p"], &["table", "button"]);
        }
        match tag {
            "li" => self.close_scope(&["li"], &["ol", "ul", "menu"]),
            "dt" | "dd" => self.close_scope(&["dt", "dd"], &["dl"]),
            "th" | "td" => self.close_scope(&["td", "th"], &["tr", "table"]),
            "tr" => self.close_scope(&["tr"], &["table"]),
            "tbody" | "thead" | "tfoot" => {
                self.close_scope(&["tbody", "thead", "tfoot"], &["table"])
            }
            "option" => self.close_scope(&["option"], &["select", "datalist"]),
            "a" => self.close_scope(&["a"], &[]),
            "button" => self.close_scope(&["button"], &[]),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.close_scope(&["h1", "h2", "h3", "h4", "h5", "h6"], &[])
            }
            _ => {}
        }
    }

    fn close_scope(&mut self, tags: &[&str], boundaries: &[&str]) {
        for i in (2..self.stack.len()).rev() {
            let name = self.tree.nodes[self.stack[i]].tag.as_str();
            if boundaries.contains(&name) {
                return;
            }
            if tags.contains(&name) {
                self.close_to(i);
                return;
            }
        }
    }

    fn finish(mut self) -> Tree {
        self.close_to(0);
        self.tree
    }
}

impl Tree {
    /// The first base[href] may move relative requests within the response
    /// origin only. A local document cannot opt itself into web access.
    pub fn base<'a>(&self, page: &'a str) -> alloc::borrow::Cow<'a, str> {
        let Some(raw) = self.nodes.iter().find_map(|n| {
            (n.scope == 0 && n.tag == "base")
                .then(|| n.attr("href"))
                .flatten()
        }) else {
            return alloc::borrow::Cow::Borrowed(page);
        };
        super::resources::same_origin(page, raw).map_or(
            alloc::borrow::Cow::Borrowed(page),
            alloc::borrow::Cow::Owned,
        )
    }

    pub fn parse(input: &str) -> Result<Self, Problem> {
        Self::with_scripts(input, false)
    }

    pub fn with_scripts(mut input: &str, scripts: bool) -> Result<Self, Problem> {
        if input.len() > MAX_DOCUMENT {
            return Err(Problem::Limit);
        }
        let mut b = Builder::empty();
        for tag in ["html", "head"] {
            b.add(
                Node {
                    tag: tag.into(),
                    ..Node::default()
                },
                true,
            )?;
        }
        let mut events = 0;
        while let Some((before, rest)) = input.split_once('<') {
            events += 1;
            if events > EVENT_LIMIT {
                return Err(Problem::Limit);
            }
            b.text(before)?;
            if let Some(comment) = rest.strip_prefix("!--") {
                input = comment.split_once("-->").map_or("", |(_, tail)| tail);
                continue;
            }
            if !rest.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?'))
            {
                b.text("<")?;
                input = rest;
                continue;
            }
            let Some(end) = tag_end(rest) else {
                input = "";
                break;
            };
            input = &rest[end + 1..];
            let token = rest[..end].trim_end();
            if token.starts_with(['!', '?']) {
                continue;
            }
            let tag_and_attrs = token.strip_prefix('/').unwrap_or(token);
            let n = tag_and_attrs
                .find(|c: char| c.is_ascii_whitespace() || c == '/')
                .unwrap_or(tag_and_attrs.len());
            if !tag_name(&tag_and_attrs[..n]) {
                continue;
            }
            let tag = tag_and_attrs[..n].to_ascii_lowercase();
            if token.starts_with('/') {
                b.close_scope(&[&tag], &[]);
                continue;
            }
            let attributes = attrs(&tag_and_attrs[n..])?;
            match tag.as_str() {
                "html" => {
                    b.add_attrs(0, attributes)?;
                    continue;
                }
                "head" => {
                    b.add_attrs(1, attributes)?;
                    continue;
                }
                "body" => {
                    let id = b.body()?;
                    b.add_attrs(id, attributes)?;
                    continue;
                }
                _ => {}
            }
            if !head(&tag) {
                b.body()?;
            }
            b.implied(&tag);
            // With scripting enabled, fallback markup is inert raw text.
            // Do not enqueue fallback stylesheets, images, or nested scripts.
            let fallback = scripts && tag == "noscript";
            let text = if fallback {
                raw_text(&mut input, &tag);
                String::new()
            } else if tag == "template" {
                template_text(&mut input, &mut events)?.into()
            } else if raw(&tag) {
                let raw = raw_text(&mut input, &tag);
                match tag.as_str() {
                    "title" | "textarea" => html_escape::decode_html_entities(raw).into_owned(),
                    "iframe" | "noembed" => String::new(),
                    _ => raw.into(),
                }
            } else {
                String::new()
            };
            let open = !fallback && !void(&tag) && !raw(&tag) && !token.ends_with('/');
            b.add(
                Node {
                    tag,
                    attrs: attributes,
                    text,
                    ..Node::default()
                },
                open,
            )?;
        }
        b.text(input)?;
        b.body()?;
        Ok(b.finish())
    }

    pub fn title(&self) -> String {
        self.nodes
            .iter()
            .find(|n| n.tag == "title" && self.nodes[n.parent].tag == "head")
            .map(|n| n.text.trim().chars().take(120).collect())
            .unwrap_or_default()
    }

    pub fn index(&self, key: u32) -> Option<usize> {
        if key == 0 {
            return None;
        }
        let guess = key as usize - 1;
        if self.nodes.get(guess).is_some_and(|n| n.key == key) {
            Some(guess)
        } else {
            self.nodes.iter().position(|n| n.key == key)
        }
    }

    /// Selectors in the light tree see the host, not its insertion slot.
    /// Layout, inheritance, media visibility and hit testing continue to
    /// use the composed parent stored on the node itself.
    pub fn selector_parent(&self, i: usize) -> usize {
        let n = &self.nodes[i];
        if n.assigned {
            usize::from(self.nodes[n.parent].scope)
        } else {
            n.parent
        }
    }

    pub fn children(&self, index: usize) -> impl Iterator<Item = usize> + '_ {
        let mut i = index + 1;
        let end = self.nodes[index].end;
        core::iter::from_fn(move || {
            if i >= end {
                return None;
            }
            let next = self.nodes[i].end;
            Some(core::mem::replace(&mut i, next))
        })
    }

    pub fn contents(&self, index: usize) -> String {
        let mut out = String::new();
        for n in &self.nodes[index..self.nodes[index].end] {
            if !matches!(n.tag.as_str(), "style" | "script" | "template") {
                out.push_str(&n.text);
            }
        }
        out
    }

    /// JSON is data, not part of the JavaScript source grammar. Script bodies
    /// travel separately as scripts to keep the DOM message small.
    pub fn snapshot(&self) -> Result<String, Problem> {
        // Page-owned providers cannot be rehydrated in a fresh realm.
        if !self.media_providers.is_empty() {
            return Err(Problem::Invalid);
        }
        let mut result = String::from("[");
        for (index, n) in self.nodes.iter().enumerate() {
            // Initialization accepts only the original light tree. A
            // composed rendering snapshot cannot reconstruct the private
            // JS graph and must never be rehydrated as document children.
            if n.host || n.scope != 0 || n.assigned {
                return Err(Problem::Invalid);
            }
            let parent = if index == 0 {
                0
            } else {
                self.nodes[n.parent].key
            };
            let mut text = n.text.as_str();
            if n.script() {
                text = "";
            }
            if text.len() > orbita_js::MESSAGE_BYTES {
                return Err(Problem::Limit);
            }
            if index != 0 {
                result.push(',');
            }
            let row = (n.key, parent, &n.tag, &n.attrs, text);
            result.push_str(&serde_json::to_string(&row).map_err(|_| Problem::Limit)?);
            if result.len() + 2048 > orbita_js::MESSAGE_BYTES {
                return Err(Problem::Limit);
            }
        }
        result.push(']');
        Ok(result)
    }

    fn provider_bytes(&self) -> usize {
        self.media_providers.values().map(String::len).sum()
    }

    pub fn media_provider(&self, key: u32) -> Option<&str> {
        self.media_providers.get(&key).map(String::as_str)
    }

    /// Validate the whole replacement before publishing even one node.
    /// Parents must be ancestors in preorder. Keys may be sparse, never
    /// duplicate. A page cannot smuggle a second root or a cycle.
    pub fn replace(rows: &[serde_json::Value]) -> Result<Self, Problem> {
        Self::rebuild(rows, None)
    }

    fn rebuild(rows: &[serde_json::Value], previous: Option<&Self>) -> Result<Self, Problem> {
        if !(3..=NODES).contains(&rows.len()) {
            return Err(Problem::Limit);
        }
        let mut b = Builder::empty();
        let mut seen = BTreeSet::new();
        let u32_key = |v: &serde_json::Value| {
            v.as_u64()
                .and_then(|k| u32::try_from(k).ok())
                .ok_or(Problem::Invalid)
        };
        let old = previous.map(splice::Previous::new);
        for row in rows {
            if let [key, parent] = row.as_array().ok_or(Problem::Invalid)?.as_slice() {
                old.as_ref().ok_or(Problem::Invalid)?.append(
                    &mut b,
                    &mut seen,
                    u32_key(key)?,
                    u32_key(parent)?,
                )?;
                continue;
            }
            let i = b.tree.nodes.len();
            let [key, parent, tag, attrs, text, flags @ ..] =
                row.as_array().ok_or(Problem::Invalid)?.as_slice()
            else {
                return Err(Problem::Invalid);
            };
            let key = u32_key(key)?;
            let parent = u32_key(parent)?;
            let tag = tag.as_str().ok_or(Problem::Invalid)?;
            // Optional composition flags precede the private video binding.
            // A projection is valid only as a child of a real shadow slot.
            let bits = match flags {
                [] => 0,
                [value] => u32_key(value)?,
                [value, url] if tag == "video" => {
                    b.provider(key, url.as_str().ok_or(Problem::Invalid)?)?;
                    u32_key(value)?
                }
                _ => return Err(Problem::Invalid),
            };
            let host = bits & 1 != 0;
            let assigned = bits & 2 != 0;
            let text = text.as_str().ok_or(Problem::Invalid)?;
            if key == 0
                || bits > 3
                || (host && !shadow_host(tag))
                || !seen.insert(key)
                || (tag != "#text" && !tag_name(tag))
                || tag.bytes().any(|b| b.is_ascii_uppercase())
                || (i == 0) != (parent == 0)
                || (i == 0) != (tag == "html")
                || (i == 1) != (tag == "head")
                || (tag == "body" && b.tree.body != 0)
                || !(tag == "#text" || raw(tag)) && !text.is_empty()
            {
                return Err(Problem::Invalid);
            }
            while let Some(&top) = b.stack.last() {
                if b.tree.nodes[top].key == parent {
                    break;
                }
                b.close_to(b.stack.len() - 1);
            }
            if (i != 0 && b.stack.is_empty())
                || ((b.stack.len() == 1) != matches!(tag, "head" | "body"))
            {
                return Err(Problem::Invalid);
            }
            let scope = if let Some(&parent) = b.stack.last() {
                let ancestor = &b.tree.nodes[parent];
                if assigned {
                    if ancestor.tag != "slot" || ancestor.scope == 0 {
                        return Err(Problem::Invalid);
                    }
                    b.tree.nodes[usize::from(ancestor.scope)].scope
                } else if ancestor.host {
                    // Tree length is bounded by NODES.
                    u16::try_from(parent).map_err(|_| Problem::Limit)?
                } else {
                    ancestor.scope
                }
            } else {
                if assigned {
                    return Err(Problem::Invalid);
                }
                0
            };
            let attrs = attrs.as_array().ok_or(Problem::Invalid)?;
            if attrs.len() > ATTRS {
                return Err(Problem::Limit);
            }
            let mut parsed = vec![];
            for item in attrs {
                let [k, v] = item.as_array().ok_or(Problem::Invalid)?.as_slice() else {
                    return Err(Problem::Invalid);
                };
                let k = k.as_str().ok_or(Problem::Invalid)?;
                let v = v.as_str().ok_or(Problem::Invalid)?;
                if !attribute_name(k) {
                    return Err(Problem::Invalid);
                }
                parsed.push((k.to_ascii_lowercase(), String::from(v)));
            }
            b.add(
                Node {
                    key,
                    scope,
                    host,
                    assigned,
                    tag: tag.to_ascii_lowercase(),
                    attrs: parsed,
                    text: text.into(),
                    ..Node::default()
                },
                tag != "#text" && !void(tag) && !raw(tag),
            )?;
        }
        if b.tree.body == 0 {
            return Err(Problem::Invalid);
        }
        Ok(b.finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indentation_uses_bounded_extra_slots_without_changing_visible_or_script_content() {
        let input = "<i></i>\n  ".repeat(5_500);
        let tree = Tree::parse(&input).unwrap();
        assert_eq!(tree.nodes.len(), 11_003);
        assert_eq!(tree.nodes[4].text, "\n  ");
        assert_eq!(tree.nodes[tree.body].elements, 5_500);
        for filler in [
            "<i></i>\n  ".repeat(6_200),
            "<i></i>x".repeat(4_200),
            "<i></i> ".repeat(4_200),
        ] {
            assert!(matches!(Tree::parse(&filler), Err(Problem::Limit)));
        }
    }

    #[test]
    fn implied_head_body_ends_entities_and_sibling_positions() {
        let t = Tree::parse("<!doctype html><TITLE>Hi &amp; bye</title><ul><li>A &euro;<li class='x' CLASS=y>Б&nbsp;в</ul><p>4 < 5<p>6 &gt; 1").unwrap();
        assert_eq!(t.title(), "Hi & bye");
        let items: Vec<_> = t.children(t.body).collect();
        assert_eq!(items.len(), 3);
        let list: Vec<_> = t.children(items[0]).collect();
        assert_eq!(list.len(), 2);
        assert_eq!(t.contents(list[0]), "A €");
        assert_eq!(t.nodes[list[1]].get("class"), "x");
        assert_eq!(t.nodes[list[1]].position, 2);
        assert_eq!(t.contents(list[1]), "Б\u{a0}в");
        assert_eq!(t.contents(items[1]), "4 < 5");
        assert_eq!(t.contents(items[2]), "6 > 1");
    }

    #[test]
    fn inline_vector_title_stays_out_of_browser_chrome() {
        let doc = Tree::parse("<main><svg><title>Badge</title></svg></main>").unwrap();
        assert_eq!(doc.title(), "");
    }

    #[test]
    fn script_type_requires_a_complete_keyword_or_mime_essence() {
        let doc = Tree::parse(
            "<script type=' MoDuLe '>a</script><script>b</script>\
             <script type=' TEXT/JAVASCRIPT '>c</script>\
             <script type='module;foo' src=bad.js></script>\
             <script type='MODULE;foo'>d</script><script type=';foo'>e</script>\
             <script type='text/javascript;charset=utf-8'>f</script>",
        )
        .unwrap();
        let executable: Vec<_> = doc
            .nodes
            .iter()
            .filter(|n| n.script())
            .map(|n| n.text.as_str())
            .collect();
        assert_eq!(executable, ["a", "b", "c"]);
    }

    #[test]
    fn raw_contents_do_not_start_nodes_and_tree_roundtrips() {
        let t = Tree::parse(r#"<html lang=en><script>if (a < b) { x = '</scripture>' }</script ><body><a href="/x?a=1&amp;t=2">X</a><textarea>1 < 2</textarea></body></html>"#).unwrap();
        assert_eq!(t.nodes.iter().filter(|n| n.script()).count(), 1);
        assert_eq!(t.nodes[2].text, "if (a < b) { x = '</scripture>' }");
        let msg = t.snapshot().unwrap();
        let mut rows: Vec<serde_json::Value> = serde_json::from_str(&msg).unwrap();
        let restored = Tree::replace(&rows).unwrap();
        assert_eq!(t.contents(t.body), restored.contents(restored.body));
        assert_eq!(restored.snapshot().unwrap(), msg);
        rows[3][0] = rows[1][0].clone();
        assert!(Tree::replace(&rows).is_err());
        rows[3][0] = 4.into();
        rows[3][1] = 4.into();
        assert!(Tree::replace(&rows).is_err());
    }

    #[test]
    fn nested_template_markup_is_kept_out_of_live_scripts_and_links() {
        let markup = r#"<section title="</template>"><template>inner</template><!-- </template> --><script>let s="</template>"</script><img src="/never"></section>"#;
        let tree = Tree::parse(&format!(
            "<body><template id=cards>{markup}</template><b>Ready</b></body>"
        ))
        .unwrap();
        let t = tree.nodes.iter().find(|n| n.tag == "template").unwrap();
        assert_eq!(t.text, markup);
        assert_eq!(tree.contents(tree.body), "Ready");
        assert!(!tree.nodes.iter().any(|n| n.script() || n.tag == "img"));
        let unclosed =
            Tree::parse("<body>Start<template><template>test</template><script src=x></script>")
                .unwrap();
        assert_eq!(unclosed.contents(unclosed.body), "Start");
        assert!(!unclosed.nodes.iter().any(Node::script));
        assert!(Tree::parse(&"<template>".repeat(DEPTH + 1)).is_err());
    }

    #[test]
    fn excessive_nesting_attributes_and_unterminated_raw_are_bounded() {
        assert!(Tree::parse(&"<div>".repeat(49)).is_err());
        let mut attrs = String::new();
        for n in 0..65 {
            attrs.push_str(&format!(" a{n}=yes"));
        }
        assert!(Tree::parse(&format!("<p{attrs}>x")).is_err());
        let t = Tree::parse("<script>secret").unwrap();
        assert_eq!(t.contents(t.body), "");
    }
}

#[cfg(test)]
mod composition {
    use super::*;
    use serde_json::{Value, json};
    fn rows() -> Vec<Value> {
        vec![
            json!([1, 0, "html", [], ""]),
            json!([2, 1, "head", [], ""]),
            json!([3, 1, "body", [], ""]),
            json!([4, 3, "x-one", [], "", 1]),
            json!([5, 4, "div", [], ""]),
            json!([6, 5, "slot", [], ""]),
            json!([7, 6, "x-two", [], "", 3]),
            json!([8, 7, "button", [], ""]),
            json!([9, 5, "base", [["href", "/other/"]], ""]),
            json!([10, 5, "script", [], "window.bad=true"]),
        ]
    }
    #[test]
    fn projected_hosts_get_their_own_tree_without_global_metadata() {
        let t = Tree::replace(&rows()).unwrap();
        let outer = t.index(4).unwrap();
        let inner = t.index(7).unwrap();
        let slot = t.index(6).unwrap();
        assert_eq!(usize::from(t.nodes[slot].scope), outer);
        assert_eq!(t.nodes[inner].scope, 0);
        assert!(t.nodes[inner].host && t.nodes[inner].assigned);
        assert_eq!(t.nodes[inner].parent, slot);
        assert_eq!(t.selector_parent(inner), outer);
        assert_eq!(usize::from(t.nodes[t.index(8).unwrap()].scope), inner);
        assert_eq!(
            t.base("https://example.test/path"),
            "https://example.test/path"
        );
        assert!(!t.nodes.iter().any(Node::script));
        assert!(t.snapshot().is_err());
    }
    #[test]
    fn untrusted_rows_cannot_select_arbitrary_style_scopes() {
        for (i, replacement) in [
            (0, json!([1, 0, "html", [], "", 1])),
            (2, json!([3, 1, "body", [], "", 2])),
            (3, json!([4, 3, "x-one", [], "", 0])),
            (3, json!([4, 3, "x-one", [], "", 4])),
            (4, json!([5, 4, "div", [], "", 2])),
            (5, json!([6, 5, "slot", [], "", 1])),
            (6, json!([7, 6, "x-two", [], "", 3, 4])),
            (7, json!([8, 7, "input", [], "", 1])),
            (8, json!([9, 5, "#text", [], "", 1])),
        ] {
            let mut data = rows();
            data[i] = replacement;
            assert!(Tree::replace(&data).is_err(), "invalid edge {:?}", data[i]);
        }
    }
}
