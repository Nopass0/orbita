//! One offline reopen from immutable blocks used before a first frame.
//! Process memory, descriptors, command-line data and network authority
//! never enter the object. Only the kernel can keep it between jobs.

use super::{Desktop, Duration, Instant, Startup};
use crate::runtime::console::linked::SourceWindow;
use alloc::{string::String, sync::Arc};
use orbita_fs::FileSource;

const MAX_BYTES: usize = 128 << 20;
const MAX_AGE_MS: u64 = 30_000;

type Epoch = (usize, u64);

/// Read-only file blocks returned with the first committed client frame.
/// Dropping the frame without accepting it must also drop these bytes.
pub struct ReadBlocks(Startup, usize);

/// A bounded, single-use set of verified bytes bound to one login session.
/// No references into the first or next process are kept.
pub struct RecentProgram {
    blocks: ReadBlocks,
    owner: Epoch,
    saved_ms: u64,
}

impl ReadBlocks {
    pub(super) fn from_verified(data: Arc<Startup>) -> Option<Self> {
        // The old weak file readers must expire at the first frame, even
        // when the data is subsequently consumed by a second job.
        let mut data = Arc::try_unwrap(data).ok()?;
        let retained = data.keep_recent(MAX_BYTES);
        (retained != 0).then_some(Self(data, retained))
    }

    /// Bytes charged to the one-use cache, excluding discarded blocks.
    pub fn retained_bytes(&self) -> usize {
        self.1
    }

    /// Bind the accepted first frame to its desktop volume and login
    /// epoch. Only the kernel can supply that pair and the system clock.
    pub fn save(self, owner: Epoch, now_ms: u64, free: usize) -> Option<RecentProgram> {
        (!Startup::under_pressure(free)).then_some(RecentProgram {
            blocks: self,
            owner,
            saved_ms: now_ms,
        })
    }
}

impl RecentProgram {
    /// Capacity still held for the next file check. No process or file contents.
    pub fn retained_bytes(&self) -> usize {
        self.blocks.retained_bytes()
    }

    /// Elapsed time since the first frame. A clock reset has no valid age.
    pub fn age_ms(&self, now_ms: u64) -> Option<u64> {
        now_ms.checked_sub(self.saved_ms)
    }

    /// Check age and available heap. A clock reset is a miss.
    pub fn expired(&self, now_ms: u64, free: usize) -> bool {
        Startup::under_pressure(free)
            || self.age_ms(now_ms).is_none_or(|ms| ms >= MAX_AGE_MS)
    }

    /// Compare only the weak handle. No file access is performed under
    /// the caller's slot lock. This is not a permission check.
    pub fn same_file(&self, file: &Arc<dyn FileSource>) -> bool {
        self.blocks.0.matches(file)
    }

    fn into_startup(
        self,
        file: &Arc<dyn FileSource>,
        owner: Epoch,
        now_ms: u64,
        free: usize,
    ) -> Option<Arc<Startup>> {
        if self.owner != owner
            || self.expired(now_ms, free)
            || !self.same_file(file)
            || file.range_failed()
            || !self.blocks.0.same_length(file.range_len()?)
        {
            return None;
        }
        Some(Arc::new(self.blocks.0))
    }

    /// Consume the saved bytes for one freshly admitted offline program.
    /// A miss follows the ordinary offline path. Each actual read still
    /// checks ownership and file availability before and after the copy.
    pub fn open(
        self,
        mut program: SourceWindow,
        arguments: &[String],
        owner: Epoch,
        now_ms: u64,
        free: usize,
    ) -> Result<Desktop<'static>, String> {
        let data = program
            .disk_source()
            .and_then(|file| self.into_startup(file, owner, now_ms, free));
        if let Some(bytes) = &data {
            program.retain_initial(bytes);
        }
        let mut app = Desktop::open_source(program, arguments)?;
        app.startup = data.map(|bytes| (bytes, Instant::now() + Duration::from_secs(5)));
        Ok(app)
    }
}

impl Desktop<'_> {
    /// Whether verified bytes were bound to the new root during open.
    /// This says nothing about the number of later reads served.
    pub fn has_startup_bytes(&self) -> bool {
        self.startup.is_some()
    }
}

#[cfg(test)]
mod tests;
