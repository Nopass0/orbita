//! Process-local inspector. The UI receives only inert, paginated text in OD1.
//! Capturing the parser's events avoids a second HTML parse on each tab switch.
mod cache;
mod timings;
pub(crate) use timings::Phase;
#[cfg(test)]
mod tests;

use crate::{html::short, net};
pub(crate) use cache::Cache;
use orbita_sdk::{
    sys::appearance::Language,
    view::workspace::document::{Page, Role, Run},
};
use std::{collections::VecDeque, fmt::Write, time::Instant};

const TREE_LIMIT: usize = 96 * 1024;
const SOURCE_LIMIT: usize = 768 * 1024;
const HISTORY_LIMIT: usize = 96 * 1024;
const ROW_BYTES: usize = 768;
const ROWS: usize = 40;

/// Diagnostics belonging to the same snapshot as the displayed document.
#[derive(Default)]
pub(crate) struct Snapshot {
    pub(crate) timings: timings::Timings,
    source: String,
    elements: String,
    console: String,
    partial_console: bool,
    partial_tree: bool,
    partial_source: bool,
}

impl Snapshot {
    /// A page may update attributes or listeners without changing any pixels.
    #[cfg(any(test, feature = "servo-abi"))]
    pub(crate) fn invalidate_dom(&mut self) {
        self.timings = timings::Timings::default();
        self.source.clear();
        self.partial_source = false;
        self.reset_elements();
    }

    /// Cache a renderer's inert DOM for this frame only. Scanning tags
    /// does not fetch styles, evaluate script or create native actions.
    #[cfg(any(test, feature = "servo-abi"))]
    pub(crate) fn capture_dom(&mut self, read: impl FnOnce() -> Result<String, String>) {
        if !self.source.is_empty() || self.partial_source {
            return;
        }
        match read() {
            Ok(value) if !value.is_empty() => {
                self.source(&value);
                self.reset_elements();
                crate::html::inspect_html(&value[..self.source.len()], self, true);
            }
            result => {
                self.partial_source = true;
                self.partial_tree = true;
                self.log(&format!(
                    "error  {}",
                    result.err().unwrap_or_else(|| "Empty DOM".into())
                ));
            }
        }
    }

    pub(crate) fn log(&mut self, logs: &str) {
        const LIMIT: usize = 48 * 1024;
        for line in logs.lines().take(128) {
            let _ = writeln!(self.console, "{}", inline(line, 512));
        }
        if self.console.len() > LIMIT {
            let mut n = self.console.ceil_char_boundary(self.console.len() - LIMIT);
            n += self.console[n..].find('\n').map_or(0, |v| v + 1);
            self.console.drain(..n);
            self.partial_console = true;
        }
    }
    pub(crate) fn reset_elements(&mut self) {
        self.elements.clear();
        self.partial_tree = false;
    }
    pub(crate) fn size(&self) -> usize {
        self.source.capacity() + self.elements.capacity() + self.console.capacity()
    }

    pub(crate) fn source(&mut self, input: &str) {
        let end = input.floor_char_boundary(SOURCE_LIMIT);
        self.source = input[..end].into();
        self.partial_source = input.len() != end;
    }

    pub(crate) fn tag(
        &mut self,
        depth: usize,
        name: &str,
        attrs: &[(String, String)],
        closed: bool,
    ) {
        if self.partial_tree {
            return;
        }
        if self.elements.len() >= TREE_LIMIT || depth >= 64 {
            self.partial_tree = true;
            return;
        }
        // Keep just one line per opening tag. Newlines inside attributes do
        // not add artificial nodes to the tree. Full values remain in Source.
        let _ = write!(self.elements, "{:indent$}<{name}", "", indent = depth * 2);
        for (key, value) in attrs {
            if matches!(key.as_str(), "data-oid" | "data-option") {
                continue;
            }
            if self.elements.len() >= TREE_LIMIT {
                self.partial_tree = true;
                break;
            }
            let clean = short(value, 256)
                .replace(['\r', '\n', '\t'], " ")
                .replace('"', "&quot;");
            let suffix = if value.len() > 256 { "…" } else { "" };
            let _ = write!(self.elements, " {key}=\"{clean}{suffix}\"");
        }
        self.elements.push_str(if closed { "/>\n" } else { ">\n" });
    }

    pub(crate) fn clipped(&mut self) {
        self.partial_tree = true;
    }
}

/// A log of completed transfers for a single browser window. No response
/// bodies, form input, authorization or cookie headers are stored in this log.
#[derive(Default)]
pub(crate) struct Network {
    // Desktop windows can present the article while deferred code is pending.
    // A one-shot reader has no compositor to consume an intermediate frame.
    pub(crate) interactive: bool,
    pub(crate) client: net::Client,
    parallel: net::Client,
    pub(crate) viewport: crate::css::Viewport,
    entries: VecDeque<String>,
    bytes: usize,
}

fn inline(s: &str, budget: usize) -> String {
    short(s, budget).replace(['\r', '\n', '\t'], " ")
}

impl Network {
    pub(crate) fn for_language(lang: Language) -> Self {
        Self {
            client: net::Client::new(lang),
            parallel: net::Client::new(lang),
            ..Self::default()
        }
    }

    pub(crate) fn set_language(&mut self, lang: Language) {
        self.client.language = lang;
        self.parallel.language = lang;
    }

    fn add(&mut self, mut row: String) {
        row.truncate(row.floor_char_boundary(8192));
        row.shrink_to_fit();
        while self.entries.len() >= 64 || self.bytes + row.capacity() > HISTORY_LIMIT {
            self.bytes -= self.entries.pop_front().unwrap().capacity();
        }
        self.bytes += row.capacity();
        self.entries.push_back(row);
    }

    pub(crate) fn response(&mut self, data: &net::Response, kind: &str) {
        let meta = &data.meta;
        let mut row = String::new();
        for (status, from) in &meta.redirects {
            let _ = writeln!(row, "GET {status} → {}", inline(from, 768));
        }
        let _ = write!(
            row,
            "GET {}  {} ms  {} B  {}  {}  {}\n  {}",
            data.status,
            meta.elapsed_ms,
            data.body.len(),
            kind,
            inline(&meta.protocol, 40),
            inline(&data.content_type, 192),
            data.url
        );
        // All three timestamps share the original navigation's clock.
        // Only the final response carries the request and first-byte marks.
        if meta.request_ms <= meta.response_ms
            && meta.response_ms <= meta.elapsed_ms
            && (!meta.protocol.is_empty() || meta.elapsed_ms != 0)
        {
            let _ = write!(
                row,
                "\n  request +{} ms   TTFB {} ms   body {} ms",
                meta.request_ms,
                meta.response_ms,
                meta.elapsed_ms - meta.response_ms
            );
        }
        if meta.reused {
            row.push_str("\n  connection: reused");
        }
        if meta.retried {
            row.push_str("\n  connection: retried before response");
        }
        for (name, value) in &meta.headers {
            if row.len() >= 8192 {
                break;
            }
            if matches!(
                name.to_ascii_lowercase().as_str(),
                "cookie" | "set-cookie" | "authorization" | "proxy-authorization"
            ) {
                continue;
            }
            let _ = write!(row, "\n  {}: {}", inline(name, 64), inline(value, 512));
        }
        self.add(row);
    }

    pub(crate) fn failure(&mut self, url: &str, start: Instant, error: &std::io::Error) {
        self.add(format!(
            "GET  ERROR  {} ms  {}\n  {}",
            start.elapsed().as_millis(),
            inline(&error.to_string(), 512),
            inline(url, 4096)
        ));
    }

    pub(crate) fn hit(&mut self, kind: &str, url: &str) {
        self.add(format!("CACHE  {kind}  {}", inline(url, 4096)));
    }

    pub(crate) fn inspect(
        &self,
        snapshot: &Snapshot,
        request: &str,
        lang: Language,
    ) -> Option<Page> {
        let mut parts = request.splitn(3, '\n');
        let tab = parts.next()?;
        let requested = parts.next()?.parse::<usize>().ok()?;
        let query = parts.next().unwrap_or("");
        if query.len() > 512 || query.chars().any(char::is_control) {
            return None;
        }
        let filter = query.trim().to_lowercase();
        let (title, partial) = match tab {
            "elements" => (lang.text("Элементы", "Elements"), snapshot.partial_tree),
            "source" => (lang.text("Исходник", "Source"), snapshot.partial_source),
            "console" => (lang.text("Консоль", "Console"), snapshot.partial_console),
            "network" => (lang.text("Сеть", "Network"), false),
            "summary" => (lang.text("Сводка", "Summary"), snapshot.partial_console),
            _ => return None,
        };
        let mut page = Page {
            url: format!("orbita:devtools/{tab}"),
            title: title.into(),
            ..Page::default()
        };
        let mut count = 0;
        let mut line = 0;
        let mut rows = |text: &str| {
            for mut s in text.lines() {
                line += 1;
                let mut first = true;
                loop {
                    let (part, rem) = s.split_at(s.floor_char_boundary(ROW_BYTES));
                    if filter.is_empty() || part.to_lowercase().contains(&filter) {
                        if count / ROWS == requested {
                            let prefix = if tab == "network" {
                                String::new()
                            } else if first {
                                format!("{line:>5}  ")
                            } else {
                                "    ·  ".into()
                            };
                            page.runs.push(Run {
                                role: Role::Code,
                                text: prefix + &short(part, ROW_BYTES),
                                target: String::new(),
                            });
                            page.runs.push(Run {
                                role: Role::Break,
                                text: String::new(),
                                target: String::new(),
                            });
                        }
                        count += 1;
                    }
                    if rem.is_empty() {
                        break;
                    }
                    s = rem;
                    first = false;
                }
            }
        };
        match tab {
            "summary" => {
                // One row per response in loading order. Avoid copying
                // URL query strings and repetitive HTTP header lines.
                for entry in &self.entries {
                    if let Some(request) = entry
                        .lines()
                        .find(|line| line.starts_with("GET ") && !line.contains(" → "))
                    {
                        rows(request);
                    } else if let Some(cached) = entry.strip_prefix("CACHE  ") {
                        rows(&format!(
                            "CACHE  {}",
                            cached.split_ascii_whitespace().next().unwrap_or("")
                        ));
                    }
                }
                rows(&snapshot.console);
            }
            "network" => {
                snapshot.timings.report(lang, &mut rows);
                self.entries.iter().rev().map(String::as_str).for_each(rows);
            }
            "elements" => rows(&snapshot.elements),
            "console" => rows(&snapshot.console),
            _ => rows(&snapshot.source),
        }
        let pages = count.div_ceil(ROWS).max(1);
        // A shorter filter result or a new navigation may invalidate a page
        // index. Only the out-of-range case needs a second pass.
        if requested >= pages {
            return self.inspect(snapshot, &format!("{tab}\n{}\n{query}", pages - 1), lang);
        }
        page.back = requested > 0;
        page.forward = requested + 1 < pages;
        page.status = format!("{} / {} · {}", requested + 1, pages, count);
        if partial {
            page.status.push_str(lang.text(" · часть", " · partial"));
        }
        if count == 0 {
            let text = if filter.is_empty() {
                lang.text("Данные отсутствуют", "No data available")
            } else {
                lang.text("Совпадений нет", "No matches")
            };
            page.runs.push(Run {
                role: Role::Note,
                text: text.into(),
                target: String::new(),
            });
        }
        Some(page)
    }
}
