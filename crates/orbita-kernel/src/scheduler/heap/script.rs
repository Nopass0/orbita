//! Share only the immutable leaves of the exact pinned V8 executable.
//! Application data, relocations in RW segments, stacks, heap, translations
//! and all page tables stay private to one document. No strong global cache.

use super::{Arc, Mutex, Vec, free_frame};
use alloc::sync::Weak;
use orbita_mm::paging::immutable::{ImageBuilder, ImagePages};

static CURRENT: Mutex<Weak<Image>> = Mutex::new(Weak::new());

struct Image {
    source: Arc<Vec<u8>>,
    pages: ImagePages,
}

impl Drop for Image {
    fn drop(&mut self) {
        // Every participating root has already detached its leaves. Only
        // this owner returns the physical pages, exactly once per frame.
        for &frame in self.pages.frames() {
            free_frame(frame);
        }
        #[cfg(all(feature = "test-kit", feature = "web-online-trace"))]
        orbita_platform::log_line_fmt(format_args!(
            "desktop: v8 retired pages={}",
            self.pages.frames().len()
        ));
    }
}

fn current(bundle: &Arc<Vec<u8>>) -> Option<Arc<Image>> {
    CURRENT
        .lock()
        .upgrade()
        .filter(|image| Arc::ptr_eq(&image.source, bundle))
}

/// A strong reference spans admission and the first scheduled quantum.
/// Credited physical pages cannot disappear while the new job is queued.
#[derive(Clone)]
pub(crate) struct ScriptSource {
    bundle: Arc<Vec<u8>>,
    shared: Option<Arc<Image>>,
}

impl ScriptSource {
    pub(crate) fn new(bundle: Arc<Vec<u8>>) -> Self {
        Self {
            shared: current(&bundle),
            bundle,
        }
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        self.bundle.as_slice()
    }

    pub(crate) fn shared_pages(&self) -> usize {
        self.shared.as_ref().map_or(0, |v| v.pages.frames().len())
    }
}

#[derive(Default)]
enum State {
    #[default]
    Private,
    Collect(Arc<Vec<u8>>, ImageBuilder),
    Attached(Arc<Image>, usize),
}

#[derive(Default)]
pub(super) struct Mapping(State);

impl Mapping {
    pub(super) fn begin(source: &ScriptSource) -> Self {
        // Another document may have finished mapping while this job was
        // queued. This can only reduce the physical cost of the new root.
        let image = source.shared.clone().or_else(|| current(&source.bundle));
        Self(match image {
            Some(shared) => State::Attached(shared, 0),
            None => State::Collect(source.bundle.clone(), ImageBuilder::default()),
        })
    }

    #[cfg(any(feature = "test-source-prefix", feature = "test-source-leaves"))]
    pub(super) fn private(&self) -> bool {
        matches!(self.0, State::Private)
    }

    pub(super) fn pages(&self) -> Option<&ImagePages> {
        match &self.0 {
            State::Attached(owner, _) => Some(&owner.pages),
            _ => None,
        }
    }

    pub(super) fn borrowed(&self) -> usize {
        match &self.0 {
            State::Attached(_, count) => *count,
            _ => 0,
        }
    }

    pub(super) fn mapped(&mut self, n: usize) {
        if let State::Attached(_, used) = &mut self.0 {
            *used += n;
        }
    }

    // Only the trusted install path records newly allocated single-table
    // leaves. A failed index allocation leaves this process wholly private.
    pub(super) fn record(&mut self, at: u64, prot: u32, leaves: &[u64]) {
        if matches!(prot, 1 | 5)
            && let State::Collect(_, index) = &mut self.0
            && index.record(at, prot, leaves).is_none()
        {
            self.0 = State::Private;
        }
    }

    /// Transfer ownership only after the entire installation succeeded.
    /// A failed initial install never publishes a partially filled image.
    pub(super) fn seal(&mut self) -> Option<()> {
        if let State::Attached(owner, count) = &self.0 {
            if *count != owner.pages.frames().len() {
                return None;
            }
            #[cfg(all(feature = "test-kit", feature = "web-online-trace"))]
            orbita_platform::log_line_fmt(format_args!("desktop: v8 reused pages={count}"));
            return Some(());
        }
        if let State::Collect(source, index) = core::mem::take(&mut self.0)
            && let Some(pages) = index.finish()
        {
            let count = pages.frames().len();
            let image = Arc::new(Image { source, pages });
            *CURRENT.lock() = Arc::downgrade(&image);
            self.0 = State::Attached(image, count);
            #[cfg(all(feature = "test-kit", feature = "web-online-trace"))]
            orbita_platform::log_line_fmt(format_args!("desktop: v8 published pages={count}"));
        }
        Some(())
    }
}
