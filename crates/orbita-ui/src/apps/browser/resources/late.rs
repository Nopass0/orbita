//! A live script can need another chunk and an API reply after the parser
//! used the last ordinary ticket. Charge each admitted request once for the
//! lifetime of the document, even on cancellation or transport failure.
use super::super::dom::Node;
use super::{REQUESTS, Resources, Role, TOTAL, scripts::AsyncClassic};
use alloc::vec::Vec;

// One full batch of fetches and a separate allowance for late script tags.
// Neither can spend the other one's tickets or the ES module reserve.
const FETCHES: usize = 16;
// Match the existing 32 late elements per document. Only external
// classics may take a second set of 16 network tickets. Limit unsettled
// work to one window across downloads, verification and ready bodies.
const WINDOW: usize = 16;
const SCRIPTS: usize = 2 * WINDOW;

struct Slot {
    key: u32,
    anonymous: bool,
    extra: Option<AsyncClassic>,
}

#[derive(Default)]
pub(super) struct Allowance {
    fetches: usize,
    scripts: usize,
    // Only keys and the extra classics' validated integrity metadata.
    // Request, body, URL and cancellation still belong to the usual queues.
    outstanding: Vec<Slot>,
    pub(super) sheets: usize,
}

impl Allowance {
    pub(super) fn held(&self, key: u32) -> bool {
        self.outstanding
            .get(WINDOW..)
            .is_some_and(|waiting| waiting.iter().any(|slot| slot.key == key))
    }

    pub(super) fn idle(&self) -> bool {
        self.outstanding.is_empty()
    }

    pub(super) fn contains(&self, key: u32) -> bool {
        self.outstanding.iter().any(|slot| slot.key == key)
    }

    pub(super) fn extended(&self, key: u32) -> Option<&AsyncClassic> {
        if self.scripts <= WINDOW {
            return None;
        }
        self.outstanding
            .iter()
            .find(|slot| slot.key == key)?
            .extra
            .as_ref()
    }

    pub(super) fn discard_scripts(&mut self) {
        // Neither cancellation nor a realm failure refunds lifetime tickets.
        self.outstanding.clear();
    }
}

impl Resources {
    pub(super) fn revoke_foreign_scripts(&mut self) {
        self.late.outstanding.retain(|slot| {
            if slot.anonymous {
                self.seen.remove(&(Role::Script, slot.key));
                self.scripts.remove(&slot.key);
            }
            !slot.anonymous
        });
    }

    pub(super) fn admit_dynamic_request(&mut self, node: &Node, anonymous: bool) -> bool {
        let reserved = self.uses_late_reserve();
        let extra = reserved && self.late.scripts >= WINDOW;
        if extra
            && (node.get("type").trim().eq_ignore_ascii_case("module")
                || self.script_room(true) == 0)
        {
            return false;
        }
        if !self.admit_late(Role::Script) {
            return false;
        }
        if reserved {
            self.late.outstanding.push(Slot {
                key: node.key,
                anonymous,
                extra: extra.then(|| AsyncClassic::new(node)),
            });
        }
        true
    }

    /// A settled task frees one position, never one ticket. Keep ordered
    /// scripts in source order even if the asynchronous ones finish first.
    pub(in crate::apps::browser) fn settle_script(
        &mut self,
        key: u32,
        node: Option<&Node>,
    ) -> bool {
        let Some(i) = self
            .late
            .outstanding
            .iter()
            .position(|slot| slot.key == key)
        else {
            return true;
        };
        let slot = self.late.outstanding.remove(i);
        self.seen.contains_key(&(Role::Script, key))
            && slot
                .extra
                .is_none_or(|original| node.is_some_and(|n| original.matches(n)))
    }
}

impl Resources {
    /// From this point each late request must have a role-specific
    /// ticket. The ordinary pool is never replenished during a document.
    pub(in crate::apps::browser) fn uses_late_reserve(&self) -> bool {
        self.attempts >= REQUESTS
    }

    /// Only call after URL, policy, duplicate and integrity metadata checks.
    /// Parser hints never enter this path. An actual import can extend the
    /// reserved tickets up to the evaluator's remaining import ceiling.
    pub(super) fn admit_late(&mut self, role: Role) -> bool {
        if self.cancelled
            || self.used >= TOTAL && (role != Role::Script || self.classic_page_room() == 0)
        {
            return false;
        }
        let reserved = self.uses_late_reserve();
        let imports = self.import_limit();
        let (spent, limit) = match role {
            Role::Fetch => (&mut self.late.fetches, FETCHES),
            Role::Script => (&mut self.late.scripts, SCRIPTS),
            Role::Import => (&mut self.reserved_imports, imports),
            _ => return false,
        };
        if !reserved {
            self.attempts += 1;
            return true;
        }
        if *spent >= limit {
            return false;
        }
        // A forged series of batches cannot pile more requests and inline
        // replies onto a full fetch queue. Deferred bodies have their own
        // reader, document and process memory limits.
        if role == Role::Fetch
            && self.replies.len()
                + self
                    .queue
                    .iter()
                    .chain(self.loading.iter().map(|l| &l.request))
                    .filter(|r| r.role == Role::Fetch)
                    .count()
                >= FETCHES
        {
            return false;
        }
        *spent += 1;
        true
    }

    #[cfg(any(test, feature = "web-timing"))]
    pub(in crate::apps::browser) fn admission_counts(&self) -> (usize, usize) {
        (
            self.attempts
                + self.classic_tickets.len()
                + self.late.fetches
                + self.late.scripts
                + self.late.sheets,
            self.reserved_imports,
        )
    }
}

#[cfg(test)]
mod tests;
