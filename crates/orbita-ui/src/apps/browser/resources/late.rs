//! A live script can need another chunk and an API reply after the parser
//! used the last ordinary ticket. Charge each admitted request once for the
//! lifetime of the document, even on cancellation or transport failure.
use super::{REQUESTS, Resources, Role, TOTAL};

// One full batch of fetches and a separate allowance for late script tags.
// Neither can spend the other one's tickets or the ES module reserve.
const FETCHES: usize = 16;
const SCRIPTS: usize = 16;

#[derive(Default)]
pub(super) struct Allowance {
    fetches: usize,
    scripts: usize,
    pub(super) sheets: usize,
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
