//! A page-local module map for parser-discovered link rel=modulepreload.
//! A hint downloads UTF-8 source, never evaluates it. An importing QuickJS
//! realm may be waiting for ONE URL; unrelated completions cannot wake it.
use super::{Destination, IMPORT_RESERVE, Integrity, REQUESTS, Request, Resources, Role};
use crate::apps::browser::dom::Node;
use alloc::{collections::BTreeMap, string::String};

// Leave space for imports not declared by the page, user-initiated fetches
// and media. An ordinary import never has to spend a second ticket on a hint.
pub(super) const HINTS: usize = 40;
const SPARE: usize = 8;
type Reply = Option<(String, String)>;

#[derive(Default)]
pub(super) struct Preloads(BTreeMap<String, Hint>);

struct Hint {
    anonymous: bool,
    state: State,
}

enum State {
    Pending,
    Waiting,
    Complete(Reply),
}

impl Preloads {
    pub(super) fn pending(&self, request: &Request) -> bool {
        request.role == Role::Import
            && request.key != 0
            && self
                .0
                .get(&request.url)
                .is_some_and(|hint| matches!(hint.state, State::Pending))
    }

    /// A setting change can abort a speculative fetch without rejecting an
    /// unrelated in-progress import. A revoked foreign body is dropped here.
    pub(super) fn restrict(&mut self, external: bool, scripts: bool) -> bool {
        let mut aborted = false;
        self.0.retain(|_, hint| {
            let allowed = scripts && (!hint.anonymous || external);
            aborted |= !allowed && matches!(hint.state, State::Waiting);
            allowed
        });
        aborted
    }
}

pub(super) fn candidate(node: &Node) -> bool {
    node.tag == "link"
        && node.key != 0
        && node.scope == 0
        && node
            .get("rel")
            .split_ascii_whitespace()
            .any(|r| r.eq_ignore_ascii_case("modulepreload"))
        && !node.get("href").trim().is_empty()
        && !node.has("disabled")
        && !node
            .get("crossorigin")
            .trim()
            .eq_ignore_ascii_case("use-credentials")
        && (node.get("as").trim().is_empty()
            || node.get("as").trim().eq_ignore_ascii_case("script"))
        && (node.get("media").trim().is_empty()
            || node.get("media").trim().eq_ignore_ascii_case("all"))
        && [
            "",
            "text/javascript",
            "application/javascript",
            "text/ecmascript",
            "application/ecmascript",
        ]
        .iter()
        .any(|s| s.eq_ignore_ascii_case(node.get("type").trim()))
}

impl Resources {
    /// Only the parser can create an eager hint. Dynamic imports use the
    /// same map but cannot reset the per-document network budget.
    pub(super) fn preload(&mut self, page: &str, node: &Node) {
        if self.cancelled || self.preloads.0.len() >= HINTS {
            return;
        }
        let Some(Destination { url, anonymous }) =
            Destination::resolve(page, node.get("href"), Role::Import, self.external)
        else {
            return;
        };
        if self.preloads.0.contains_key(&url)
            || self
                .seen
                .iter()
                .any(|(&(role, _), src)| role == Role::Script && src == &url)
        {
            return;
        }
        let Ok(integrity) = Integrity::parse(node.get("integrity")) else {
            return;
        };
        if !self.reserve_module(true) {
            return;
        }
        self.preloads.0.insert(
            url.clone(),
            Hint {
                anonymous,
                state: State::Pending,
            },
        );
        self.queue.push_back(Request {
            key: node.key,
            role: Role::Import,
            url,
            anonymous,
            integrity,
            body: None,
            headers: None,
            range: None,
        });
    }

    fn reserve_module(&mut self, speculative: bool) -> bool {
        if self.used >= super::TOTAL {
            return false;
        }
        if self.reserved_imports < IMPORT_RESERVE.min(self.import_limit()) {
            self.reserved_imports += 1;
        } else if !speculative {
            return self.admit_late(Role::Import);
        } else if self.attempts < REQUESTS - SPARE {
            self.attempts += 1;
        } else {
            return false;
        }
        true
    }

    pub fn module(&mut self, page: &str, value: &str) {
        self.imported = None;
        let Some(Destination { url, anonymous }) =
            Destination::resolve(page, value, Role::Import, self.external)
                .filter(|_| !self.cancelled)
        else {
            self.imported = Some(None);
            return;
        };
        if let Some(hint) = self.preloads.0.get_mut(&url) {
            if hint.anonymous != anonymous {
                self.imported = Some(None);
                return;
            }
            if let State::Complete(result) = core::mem::replace(&mut hint.state, State::Waiting) {
                self.preloads.0.remove(&url);
                self.foreign_scripts |= anonymous && result.is_some();
                self.imported = Some(result);
            } else if let Some(i) = self
                .queue
                .iter()
                .position(|r| r.role == Role::Import && r.key != 0 && r.url == url)
                && let Some(req) = self.queue.remove(i)
            {
                // Prioritise the actual dependency while preserving its SRI,
                // original ticket budget and credential policy.
                self.queue.push_front(req);
            }
            return;
        }
        if !self.reserve_module(false) {
            self.imported = Some(None);
            return;
        }
        self.queue.push_front(Request {
            anonymous,
            integrity: None,
            key: 0,
            role: Role::Import,
            url,
            body: None,
            headers: None,
            range: None,
        });
    }

    pub(super) fn finish_module(&mut self, request: &Request, result: Reply) {
        if request.key != 0 {
            let Some(hint) = self.preloads.0.get_mut(&request.url) else {
                return;
            };
            if !matches!(hint.state, State::Waiting) {
                hint.state = State::Complete(result);
                return;
            }
            self.preloads.0.remove(&request.url);
        }
        self.foreign_scripts |= request.anonymous && result.is_some();
        self.imported = Some(result);
    }
}

#[cfg(test)]
mod tests;
