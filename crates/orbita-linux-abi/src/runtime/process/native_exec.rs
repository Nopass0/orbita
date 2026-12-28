//! Native commands run synchronously, before an image has been installed.
//! Hide close-on-exec descriptions while retaining their object identities
//! for rollback, including descriptors whose I/O goes through Events.
use super::{Machine, Result};
use alloc::{rc::Rc, vec::Vec};

impl Machine<'_> {
    pub(super) fn with_native_fds(
        &mut self,
        dispatch: impl FnOnce(&mut Self) -> Result<u64>,
    ) -> Result<u64> {
        let hidden: Vec<_> = self.fds.extract_if(.., |_, fd| fd.cloexec).collect();
        // The event table can dispatch an operation without looking at
        // fds first. Keep the old watches intact until the loader commits.
        let saved_events = (!hidden.is_empty()).then(|| self.events.clone());
        for (n, _) in &hidden {
            self.events.close(*n);
        }

        // Only stdin and stdout can be rebound by the shell. A transient
        // open never survives a command. Preserve the original open file
        // descriptions, including their shared offsets and lock leases.
        let io = [0, 1].map(|n| (n, self.fds.get(&n).cloned()));
        let cwd = self.cwd.clone();
        let result = dispatch(self);
        if result.is_err() {
            for (n, original) in io {
                self.fds.remove(&n);
                if let Some(fd) = original {
                    self.fds.insert(n, fd);
                }
            }
            self.fds.extend(hidden);
            if let Some(events) = saved_events {
                self.events = events;
            }
            if self.cwd != cwd {
                self.commit_cwd(cwd);
            }
        } else {
            let owner = self.family.pid();
            for (_, fd) in hidden {
                fd.release_pid(owner);
            }
            // A final redirected image inherits the new description.
            for (n, fd) in io {
                if let Some(fd) = fd
                    && let Some(lease) = &fd.lock
                    && self
                        .fds
                        .get(&n)
                        .and_then(|f| f.lock.as_ref())
                        .is_none_or(|current| !Rc::ptr_eq(current, lease))
                {
                    fd.release_pid(owner);
                }
            }
        }
        self.locks.collect(&mut self.fs, false);
        result
    }
}

#[cfg(test)]
mod tests;
