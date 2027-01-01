//! Explicit, single-use network admission for an unconverted desktop file.
//! Discovery and ordinary opens do not enter the reader. Only the same
//! immutable file object can reuse a successful digest, never a grant.
use super::Desktop;
use alloc::{
    string::String,
    sync::{Arc, Weak},
    vec::Vec,
};
use orbita_fs::FileSource;
use sha2::{Digest, Sha256};
use spin::Mutex;

#[cfg(feature = "source-tcp-work")]
mod work;

#[cfg(feature = "source-tcp-reuse")]
use super::Startup;
#[cfg(feature = "source-tcp-reuse")]
mod reuse;

const DENIED: &str = "network application identity unavailable";
const CHUNK: usize = 64 << 10;
#[cfg(feature = "source-tcp-pair")]
const PAIR: usize = 2 * CHUNK;
#[cfg(feature = "source-tcp-quad")]
const QUAD: usize = 2 * PAIR;
#[cfg(all(feature = "source-tcp-512k", not(feature = "source-tcp-work")))]
const HALF_MIB: usize = 2 * QUAD;
const MAX_BYTES: usize = 1 << 20;
const MAX_US: u64 = 4_000;

struct Profile {
    path: &'static str,
    title: &'static str,
    len: usize,
    digest: [u8; 32],
    #[cfg(feature = "source-tcp-pages")]
    pages: Option<[u8; 32]>,
}

// Original standalone Linux executables. The system volume is verified by
// its own loader. Never admit an argument, sidecar, directory or helper.
static PROFILES: &[Profile] = &[Profile {
    path: "/programs/Telegram",
    title: "Telegram Desktop 7.5.4",
    len: 279_234_536,
    // SHA-256 of the unpadded 4 KiB page digests of this exact release.
    #[cfg(feature = "source-tcp-pages")]
    pages: Some([
        0x62, 0xe3, 0x87, 0x3a, 0x6f, 0x43, 0xeb, 0x0e, 0x16, 0x10, 0xab, 0xb4, 0x9b, 0xc3, 0x9f,
        0xe7, 0x21, 0x2b, 0xfb, 0xd3, 0xf8, 0x1f, 0x43, 0xd5, 0x25, 0x0b, 0x8c, 0xc4, 0xe3, 0x36,
        0x85, 0x48,
    ]),
    digest: [
        0x73, 0x9b, 0xd1, 0x08, 0xee, 0xe6, 0xad, 0xe6, 0x27, 0x4f, 0x9b, 0xaa, 0x72, 0x04, 0x7e,
        0xd0, 0xc8, 0x2d, 0xb7, 0x8a, 0x53, 0x13, 0xc2, 0x9f, 0x33, 0x13, 0xad, 0xca, 0x3b, 0x27,
        0x18, 0xe2,
    ],
}];

struct Known {
    profile: &'static Profile,
    file: Weak<dyn FileSource>,
}
static KNOWN: Mutex<Option<Known>> = Mutex::new(None);

/// A pending identity check, never an active network permission. The
/// scheduler must reauthorize the source and the system before dispatch.
pub struct SourceTcp {
    profile: &'static Profile,
    file: Arc<dyn FileSource>,
    read: usize,
    buffer: Vec<u8>,
    #[cfg(feature = "source-tcp-work")]
    prior: work::Prior,
    #[cfg(feature = "source-tcp-reuse")]
    startup: Option<Startup>,
    #[cfg(feature = "source-tcp-pages")]
    paged: bool,
    hash: Sha256,
    failed: bool,
}

impl SourceTcp {
    fn profile(path: &str, len: usize) -> Option<&'static Profile> {
        PROFILES.iter().find(|p| path == p.path && len == p.len)
    }

    /// Menu hint from metadata alone. The contents are still untrusted.
    pub fn candidate(path: &str, len: usize) -> Option<&'static str> {
        Self::profile(path, len).map(|p| p.title)
    }

    /// Start only after explicit consent and boot catalog authorization.
    /// No file transfer takes place on the UI thread.
    pub fn begin(path: &str, file: Arc<dyn FileSource>) -> Result<Self, &'static str> {
        let profile = Self::profile(path, file.range_len().ok_or(DENIED)?).ok_or(DENIED)?;
        Self::new(profile, file)
    }

    fn new(profile: &'static Profile, file: Arc<dyn FileSource>) -> Result<Self, &'static str> {
        if file.range_len() != Some(profile.len) || file.range_failed() {
            return Err(DENIED);
        }
        let known = KNOWN.lock().as_ref().is_some_and(|k| {
            core::ptr::eq(k.profile, profile) && k.file.ptr_eq(&Arc::downgrade(&file))
        });
        Ok(Self {
            profile,
            file,
            read: if known { profile.len } else { 0 },
            buffer: Vec::new(),
            #[cfg(feature = "source-tcp-work")]
            prior: work::Prior::default(),
            #[cfg(feature = "source-tcp-reuse")]
            startup: None,
            #[cfg(feature = "source-tcp-pages")]
            paged: false,
            hash: Sha256::new(),
            failed: false,
        })
    }

    /// Start a one-launch check of a sealed source after explicit consent.
    /// Every range, including every reader probe and page fault, must be
    /// served by this exact file version. A bad receipt is a hard failure.
    #[cfg(feature = "source-tcp-pages")]
    pub fn begin_paged(
        path: &str,
        file: Arc<dyn FileSource>,
        version: &orbita_compat::native::image::source::pages::Installed,
    ) -> Result<Self, &'static str> {
        Self::begin(path, file)?.verify_version(version)
    }

    #[cfg(feature = "source-tcp-pages")]
    fn verify_version(
        mut self,
        version: &orbita_compat::native::image::source::pages::Installed,
    ) -> Result<Self, &'static str> {
        let pin = self.profile.pages.as_ref().ok_or(DENIED)?;
        if !self.live() || !version.matches(&self.file, self.profile.len, pin) {
            return Err(DENIED);
        }
        // Do not claim a full-file hash or insert into the whole-file cache.
        self.paged = true;
        Ok(self)
    }

    fn ready(&self) -> bool {
        #[cfg(feature = "source-tcp-pages")]
        if self.paged {
            return true;
        }
        self.read == self.profile.len
    }

    /// Identity-check progress. A sealed page source needs no full scan.
    pub fn percent(&self) -> u8 {
        if self.ready() {
            return 100;
        }
        ((self.read as u64 * 100) / self.profile.len as u64) as u8
    }

    fn source_live(&self) -> bool {
        !self.file.range_failed() && self.file.range_len() == Some(self.profile.len)
    }

    fn live(&self) -> bool {
        !self.failed && self.source_live()
    }

    fn reserve_buffer(&mut self) -> Result<(), &'static str> {
        // Overlap is bounded to two 256 KiB buffers, even in a build
        // that also enables the independent 512 KiB transfer experiment.
        #[cfg(all(feature = "source-tcp-512k", not(feature = "source-tcp-work")))]
        if self.profile.len >= HALF_MIB && self.buffer.try_reserve_exact(HALF_MIB).is_ok() {
            self.buffer.resize(HALF_MIB, 0);
            return Ok(());
        }
        #[cfg(feature = "source-tcp-quad")]
        if self.profile.len >= QUAD && self.buffer.try_reserve_exact(QUAD).is_ok() {
            self.buffer.resize(QUAD, 0);
            #[cfg(feature = "source-tcp-work")]
            if self.profile.len >= QUAD + PAIR {
                self.prior.reserve(QUAD);
            }
            return Ok(());
        }
        // Failure to get the optional second half does not disqualify a
        // file. Keep the original bound when only a normal buffer fits.
        #[cfg(feature = "source-tcp-pair")]
        if self.profile.len >= PAIR && self.buffer.try_reserve_exact(PAIR).is_ok() {
            self.buffer.resize(PAIR, 0);
            #[cfg(feature = "source-tcp-work")]
            if self.profile.len >= 2 * PAIR {
                self.prior.reserve(PAIR);
            }
            return Ok(());
        }
        self.buffer.try_reserve_exact(CHUNK).map_err(|_| DENIED)?;
        self.buffer.resize(CHUNK, 0);
        Ok(())
    }

    fn transfer(&mut self, remaining: usize) -> Result<usize, &'static str> {
        // The immutable source owns adjacency and media checks. Only a
        // refusal *before* I/O allows a normal read. No partial pair or
        // transport error can reach the digest or cause another command.
        #[cfg(all(feature = "source-tcp-512k", not(feature = "source-tcp-work")))]
        if remaining >= HALF_MIB && self.buffer.len() >= HALF_MIB {
            match self.file.try_read_512k_at(self.read, &mut self.buffer[..HALF_MIB]) {
                Ok(Some(HALF_MIB)) => return Ok(HALF_MIB),
                Ok(None) if self.source_live() => {}
                _ => return Err(DENIED),
            }
        }
        #[cfg(feature = "source-tcp-quad")]
        if remaining >= QUAD && self.buffer.len() >= QUAD {
            #[cfg(feature = "source-tcp-work")]
            let result = self.prior.read(
                self.file.as_ref(),
                self.read,
                &mut self.buffer[..QUAD],
                &mut self.hash,
            );
            #[cfg(not(feature = "source-tcp-work"))]
            let result = self.file.try_read_quad_at(self.read, &mut self.buffer[..QUAD]);
            match result {
                Ok(Some(QUAD)) => return Ok(QUAD),
                Ok(None) if self.source_live() => {}
                _ => return Err(DENIED),
            }
        }
        #[cfg(feature = "source-tcp-pair")]
        if remaining >= PAIR && self.buffer.len() >= PAIR {
            #[cfg(feature = "source-tcp-work")]
            let result = self.prior.read(
                self.file.as_ref(),
                self.read,
                &mut self.buffer[..PAIR],
                &mut self.hash,
            );
            #[cfg(not(feature = "source-tcp-work"))]
            let result = self.file.try_read_pair_at(self.read, &mut self.buffer[..PAIR]);
            match result {
                Ok(Some(PAIR)) => return Ok(PAIR),
                Ok(None) if self.source_live() => {}
                _ => return Err(DENIED),
            }
        }
        let len = CHUNK.min(remaining);
        if self.file.read_at(self.read, &mut self.buffer[..len]) != Ok(len) {
            return Err(DENIED);
        }
        Ok(len)
    }

    /// Read at most one bounded turn. Return to the scheduler between turns
    /// to check cancellation and login changes. A failed read is terminal.
    pub fn advance(&mut self, now_us: impl Fn() -> u64) -> Result<bool, &'static str> {
        self.advance_bounded(MAX_BYTES, now_us)
    }

    /// Process up to four MiB while still stopping at the same four-ms
    /// deadline after each command. A stalled clock cannot remove the bound.
    /// Only used by the paired USB trial after explicit online admission.
    #[cfg(feature = "source-tcp-cache")]
    pub fn advance_burst(&mut self, now_us: impl Fn() -> u64) -> Result<bool, &'static str> {
        self.advance_bounded(4 * MAX_BYTES, now_us)
    }

    fn advance_bounded(&mut self, limit: usize, now_us: impl Fn() -> u64) -> Result<bool, &'static str> {
        if !self.live() {
            self.failed = true;
            return Err(DENIED);
        }
        if self.ready() {
            return Ok(true);
        }
        self.failed = true;
        if self.buffer.is_empty() {
            self.reserve_buffer()?;
        }
        let start = now_us();
        let end = self.profile.len.min(self.read.saturating_add(limit));
        while self.read < end {
            let len = self.transfer(end - self.read)?;
            if !self.source_live() {
                return Err(DENIED);
            }
            #[cfg(feature = "source-tcp-reuse")]
            if let Some(window) = &mut self.startup
                && window.collect(self.read, &self.buffer[..len]).is_none()
            {
                // Allocation failure only disables reuse. Still hash each
                // completed byte of the original transfer exactly once.
                self.startup = None;
            }
            self.read += len;
            #[cfg(feature = "source-tcp-work")]
            self.prior
                .accept(&mut self.buffer, len, end - self.read, &mut self.hash);
            #[cfg(not(feature = "source-tcp-work"))]
            self.hash.update(&self.buffer[..len]);
            if now_us().saturating_sub(start) >= MAX_US {
                break;
            }
        }
        #[cfg(feature = "source-tcp-work")]
        {
            // A time limit may have cut the turn short. Never carry deferred
            // bytes across cancellation checks or digest publication.
            self.prior.flush(&mut self.hash);
            if !self.source_live() {
                return Err(DENIED);
            }
        }
        let complete = self.read == self.profile.len;
        if complete {
            if self.hash.finalize_reset()[..] != self.profile.digest {
                return Err(DENIED);
            }
            *KNOWN.lock() = Some(Known {
                profile: self.profile,
                file: Arc::downgrade(&self.file),
            });
        }
        self.failed = false;
        Ok(complete)
    }

    fn admit(self, name: &str, file: &Arc<dyn FileSource>) -> Result<(), &'static str> {
        if !self.live()
            || !self.ready()
            || !Arc::ptr_eq(&self.file, file)
            || self.profile.path.strip_prefix("/programs/") != Some(name)
        {
            return Err(DENIED);
        }
        Ok(())
    }
}

impl Desktop<'static> {
    /// Consume one completed, file-bound admission. The caller owns the
    /// per-job dial service and enforces its regular destination policy.
    pub fn open_source_with_tcp(
        program: crate::runtime::console::linked::SourceWindow,
        check: SourceTcp,
        dial: crate::kernel::tcp::Connect,
    ) -> Result<Self, String> {
        #[cfg(feature = "source-tcp-reuse")]
        let (program, startup) = check.admit_window(program)?;
        #[cfg(not(feature = "source-tcp-reuse"))]
        check.admit(program.name(), program.disk_source().ok_or(DENIED)?)?;
        #[cfg(feature = "source-tools")]
        if program.has_source_tool() {
            return Err(DENIED.into());
        }
        let mut app = Self::open_source(program, &[])?;
        #[cfg(feature = "source-resources")]
        if app.machine.fs.resources.is_some() {
            return Err(DENIED.into());
        }
        #[cfg(feature = "source-tcp-reuse")]
        if let Some(data) = startup {
            use crate::time::{Duration, Instant};
            app.startup = Some((data, Instant::now() + Duration::from_secs(5)));
        }
        app.machine.dial = Some(dial);
        app.machine.ip = crate::runtime::ip::Policy::Client;
        Ok(app)
    }
}

#[cfg(test)]
mod tests;
