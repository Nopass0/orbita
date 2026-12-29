//! A fresh exec can fault on pages already resident in a stopped member
//! of the same family. Reuse the existing read-only alias transaction.
//! No physical frame number or user pointer enters this lookup.
use super::{FileSnapshot, Mapping, Memory, PAGE, Rc, down};
use crate::context::MAP_CHUNK;
use crate::store::pending::Installed;
use crate::time::Instant;

struct Run {
    source: u64,
    target: u64,
    len: u64,
}

impl Mapping {
    fn same_image(&self, other: &Self) -> bool {
        // Independently installed commands have distinct readers. Only
        // the same live admission may join them, even for identical files.
        #[cfg(feature = "source-reuse")]
        match (&self.selection, &other.selection) {
            (Some(a), Some(b)) => return a.ptr_eq(b) && a.strong_count() != 0
                && self.file.len == other.file.len
                && self.end - self.base == other.end - other.base,
            (None, None) => {}
            _ => return false,
        }
        Rc::ptr_eq(&self.file, &other.file)
    }
}

impl Memory {
    fn clean_run(&self, active: &Mapping, page: u64, rights: u32, peer: &Self) -> Option<Run> {
        let previous = peer.primary.as_ref()?;
        if peer.parked == 0 || !active.same_image(previous) {
            return None;
        }
        let offset = page.checked_sub(active.base)?;
        let from = previous.base.checked_add(offset)?;
        let area = peer.areas.get(peer.first(from))?;
        if from >= previous.end
            || area.lo > from
            || !area.program_pages()
            || !area.immutable
            || area.prot != rights
            || area.file != FileSnapshot::None
            || area.dont_fork
            || area.wipe_on_fork
        {
            return None;
        }
        // A new reader never inherits its peer's authority. The active
        // reader is also checked immediately before the alias transaction.
        #[cfg(feature = "source-reuse")]
        if previous.selection.is_some() && !previous.file.primary_authorized() {
            return None;
        }
        // Bound the same file offsets in both roots. Never cross a VMA
        // or PT, even if the two image bases have different alignment.
        let dest = self
            .cluster_bounds(active, page)
            .unwrap_or(page..page + PAGE);
        let table = from - from % MAP_CHUNK;
        let left = area.lo.max(previous.base).max(table);
        let right = area.hi.min(previous.end).min(table + MAP_CHUNK);
        let before = (page - dest.start).min(from.checked_sub(left)?);
        let after = (dest.end - page).min(right.checked_sub(from)?);
        if after < PAGE {
            return None;
        }
        Some(Run {
            source: from - before,
            target: page - before,
            len: before + after,
        })
    }

    pub(crate) fn fault_primary_from<'p>(
        &mut self,
        address: u64,
        error: u64,
        peers: impl Iterator<Item = &'p Self>,
    ) -> bool {
        let started = Instant::now();
        let Ok(rights) = self.request_rights(address, error) else {
            return false;
        };
        let Some(active) = &self.primary else {
            return false;
        };
        let page = down(address);
        for peer in peers {
            let Some(run) = self.clean_run(active, page, rights, peer) else {
                continue;
            };
            // A revoked device or foreign root invalidates even cached bytes.
            let file = active.file.clone();
            #[cfg(feature = "demand-block")]
            let first_page = (run.target - active.base) / PAGE;
            if !file.primary_authorized() {
                return false;
            }
            let publishing = Instant::now();
            if self
                .import_primary_chunk(peer, run.source, run.target, run.len, rights)
                .is_err()
            {
                return false;
            }
            #[cfg(feature = "source-reuse-stats")]
            self.published(rights, run.len / PAGE, true);
            file.installed_primary(Installed {
                #[cfg(feature = "demand-block")]
                first_page,
                hardware: Some(error),
                rights,
                pages: run.len / PAGE,
                publish_ns: publishing.elapsed().as_nanos() as u64,
                fault_ns: started.elapsed().as_nanos() as u64,
                reused: true,
            });
            return true;
        }
        self.fault_primary(address, error)
    }
}
