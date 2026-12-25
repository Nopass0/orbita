//! Same-document navigation. A live document owns only a contiguous
//! subset of the native history. Crossing that boundary is a browser UI
//! operation. Scripts can neither inspect nor activate entries outside it.
use super::{MAX_ITEMS, SystemPort, Tab, TextEdit, location, script};
use alloc::{string::String, vec::Vec};
use orbita_web::Address;

mod restore;
pub(super) use restore::Closed;

pub(super) enum Route {
    State {
        target: String,
        json: String,
        replace: bool,
        anchor: bool,
    },
    Traverse(i32),
}

#[derive(Default)]
struct Entry {
    state: Option<String>,
    scroll: f32,
}

#[derive(Default)]
pub(super) struct Routes {
    first: usize,
    entries: Vec<Entry>,
    pub anchor: bool,
    positions: restore::Positions,
}

impl Routes {
    pub fn reset(&mut self, current: usize, anchor: bool) {
        self.positions.restore = None;
        self.first = current;
        self.entries.clear();
        self.entries.push(Entry::default());
        self.anchor = anchor;
    }

    fn owns(&self, index: usize) -> bool {
        (self.first..self.first + self.entries.len()).contains(&index)
    }
}

// Fragment identifiers never enter request targets. Decode their UTF-8
// only when matching an HTML id or name, never as an address or command.
fn id(raw: &str) -> Option<String> {
    let mut out = Vec::with_capacity(raw.len());
    let mut bytes = raw.bytes();
    while let Some(c) = bytes.next() {
        if c == b'%' {
            let hi = char::from(bytes.next()?).to_digit(16)?;
            let lo = char::from(bytes.next()?).to_digit(16)?;
            out.push((hi * 16 + lo) as u8);
        } else {
            out.push(c);
        }
    }
    String::from_utf8(out).ok()
}

impl Tab {
    pub(super) fn anchor_scroll(&mut self) {
        if self.restore_offset() || !self.routes.anchor {
            return;
        }
        let name = self.url().split_once('#').map_or("", |(_, id)| id);
        let next = if name.is_empty() {
            Some(0.)
        } else {
            let decoded = id(name);
            let name = decoded.as_deref().unwrap_or(name);
            self.document
                .tree
                .nodes
                .iter()
                .position(|n| n.get("id") == name || n.tag == "a" && n.get("name") == name)
                .and_then(|idx| self.layout.position(&self.document, idx))
                .or_else(|| name.eq_ignore_ascii_case("top").then_some(0.))
        };
        if let Some(y) = next {
            self.scroll = y.max(0.);
        }
        self.routes.anchor = next.is_none() && self.session.starting();
    }

    fn notify_route(&mut self, pop: bool) {
        if !self.session.enabled || !self.routes.owns(self.current) {
            return;
        }
        let pos = self.current - self.routes.first;
        let state = &self.routes.entries[pos].state;
        if let Ok(encoded) =
            serde_json::to_string(&(self.url(), state, self.routes.entries.len(), pos, pop))
        {
            self.session.push(script::Event {
                kind: "navigation",
                value: Some(encoded),
                ..Default::default()
            });
        }
    }

    // Scripts supply their own state, but only the host controls indices.
    // Never overwrite an address that the user is still editing.
    fn store_route(&mut self, url: String, json: Option<String>, replace: bool, anchor: bool) {
        if !self.routes.owns(self.current) {
            self.routes.reset(self.current, false);
        }
        let update = self.address.text == self.url();
        let pos = self.current - self.routes.first;
        let next = Entry {
            state: json,
            scroll: self.scroll,
        };
        if replace {
            self.save_position();
            self.history[self.current] = url;
            self.routes.entries[pos] = next;
        } else {
            self.routes.entries[pos].scroll = self.scroll;
            self.routes.entries.truncate(pos + 1);
            self.branch();
            self.history.truncate(self.current + 1);
            if self.history.len() == MAX_ITEMS {
                self.history.remove(0);
                if self.routes.first > 0 {
                    self.routes.first -= 1;
                } else {
                    self.routes.entries.remove(0);
                }
            }
            self.current = self.history.len();
            self.history.push(url);
            self.routes.entries.push(next);
        }
        self.routes.anchor = anchor;
        if update {
            self.address = TextEdit::new(self.url());
        }
    }

    pub(super) fn script_routes(&mut self, routes: Vec<Route>) {
        if routes.is_empty() {
            return;
        }
        let Some(base) = Address::parse(self.url()) else {
            return;
        };
        for op in routes {
            match op {
                Route::State {
                    target,
                    json,
                    anchor,
                    replace,
                } => {
                    let Some(url) = Address::parse(&target) else {
                        continue;
                    };
                    if !base.same_origin(&url) {
                        continue;
                    }
                    let Ok(next) = location::display(&target) else {
                        continue;
                    };
                    self.store_route(next, Some(json), replace, anchor);
                }
                Route::Traverse(delta) => {
                    if let Some(index) = self.current.checked_add_signed(delta as isize) {
                        self.move_route(index);
                    }
                }
            }
        }
    }

    pub(super) fn follow_anchor(&mut self, url: &str) -> bool {
        if self.pending.is_some()
            || self.problem.is_some()
            || self.source.is_none()
            || !url.contains('#')
            || Address::parse(url).is_none()
            || url.split('#').next() != self.url().split('#').next()
        {
            return false;
        }
        if url != self.url() {
            self.store_route(url.into(), None, false, true);
            self.notify_route(true);
        } else {
            self.routes.anchor = true;
        }
        self.address = TextEdit::new(self.url());
        self.panel = super::Panel::Page;
        true
    }

    fn move_route(&mut self, index: usize) -> bool {
        if !self.routes.owns(index)
            || !self.routes.owns(self.current)
            || index >= self.history.len()
        {
            return false;
        }
        if index == self.current {
            return true;
        }
        self.routes.entries[self.current - self.routes.first].scroll = self.scroll;
        self.current = index;
        self.scroll = self.routes.entries[index - self.routes.first].scroll;
        self.routes.anchor = false;
        self.address = TextEdit::new(self.url());
        self.notify_route(true);
        true
    }

    pub(super) fn move_history(&mut self, index: usize, sys: &mut dyn SystemPort) {
        if !self.move_route(index) && index < self.history.len() {
            self.across_documents(index, sys);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::{format, vec};
    fn state(target: &str, replace: bool) -> Route {
        Route::State {
            target: target.into(),
            json: r#"{"key":"value"}"#.into(),
            replace,
            anchor: false,
        }
    }

    #[test]
    fn script_traversal_is_confined_to_the_current_document_and_never_reloads() {
        let mut tab = Tab::blank(10);
        tab.target("https://example.test/".into());
        tab.routes.reset(tab.current, false);
        for denied in [
            "file:///etc/private",
            "orbita:help",
            "/etc/private",
            "http://example.test/",
            "https://example.test:4433/",
            "https://other.test/",
        ] {
            tab.script_routes(vec![state(denied, false)]);
            assert_eq!(tab.current, 1);
        }
        tab.script_routes(vec![state("https://example.test/books", true)]);
        assert_eq!(tab.history.len(), 2);
        tab.scroll = 282.;
        tab.script_routes(vec![state(
            "https://example.test/item?shelf=4#cover",
            false,
        )]);
        assert_eq!(tab.current, 2);
        assert_eq!(tab.url(), "https://example.test/item?shelf=4#cover");
        tab.scroll = 14.;
        tab.script_routes(vec![Route::Traverse(-1), Route::Traverse(-1)]);
        assert_eq!(tab.current, 1);
        assert_eq!(tab.scroll, 282.);
        tab.script_routes(vec![Route::Traverse(1)]);
        assert_eq!(tab.scroll, 14.);
        tab.script_routes(vec![
            Route::Traverse(-1),
            state("https://example.test/e", false),
        ]);
        assert_eq!(tab.history.len(), 3);
        assert_eq!(tab.url(), "https://example.test/e");
        for i in 0..MAX_ITEMS + 10 {
            tab.script_routes(vec![state(&format!("https://example.test/n/{i}"), false)]);
        }
        assert_eq!(tab.history.len(), MAX_ITEMS);
        assert_eq!(tab.routes.entries.len(), MAX_ITEMS);
        assert_eq!(tab.routes.first, 0);
        assert_eq!(tab.current, MAX_ITEMS - 1);
        tab.script_routes(vec![Route::Traverse(-63)]);
        assert_eq!(tab.current, 0);
    }

    #[test]
    fn fragment_scroll_decodes_utf8_without_changing_request_paths() {
        let mut tab = Tab::blank(10);
        tab.history[0] = "https://example.test/".into();
        tab.accept(
            b"<div style='height:340px'></div><h2 id='caf&#233;'>Heading</h2>".to_vec(),
            "text/html",
        )
        .unwrap();
        tab.layout
            .reflow(
                &tab.document,
                &mut crate::gfx::text::Fonts::new(),
                400.,
                100,
            )
            .unwrap();
        assert!(tab.follow_anchor("https://example.test/#caf%C3%A9"));
        tab.anchor_scroll();
        assert!(tab.scroll >= 340.);
        assert_eq!(location::typed(tab.url()).unwrap(), "https://example.test/");
        assert_eq!(
            location::display(tab.url()).unwrap(),
            "https://example.test/#caf%C3%A9"
        );
        assert!(!tab.follow_anchor("https://other.test/#a"));
        assert!(tab.move_route(0));
        assert_eq!(tab.scroll, 0.);
        assert!(tab.move_route(1));
        assert!(tab.scroll >= 340.);
    }
}
