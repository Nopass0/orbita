//! Volatile snapshots for inactive pages. Valid only for the exact reactor
//! loaded into this process. The only writable Wasm global is the C stack
//! pointer, which is reset on every completed call. All QuickJS heap state,
//! closures and C statics live in linear memory. The fixed function table
//! comes from the same module. A test checks these compiler assumptions.
//!
//! We never parse an image supplied by a caller, serialize to disk, or
//! permit access to an engine in the middle of a copy.
use super::{Host, Realm, limits::Limits};
use alloc::{boxed::Box, vec::Vec};
use miniz_oxide::{
    deflate::core::{
        CompressorOxide, TDEFLFlush, TDEFLStatus, compress_to_output,
        create_comp_flags_from_zip_params,
    },
    inflate::decompress_slice_iter_to_slice,
};
use zeroize::Zeroize;

const PAGE: usize = 64 * 1024;
const MAX_IMAGE: usize = 2 * 1024 * 1024;

struct Image {
    data: Vec<u8>,
    ends: Vec<u32>,
    charge: Limits,
}

impl Drop for Image {
    fn drop(&mut self) {
        self.data.as_mut_slice().zeroize();
    }
}

/// An idle page can be parked in small units, with no JavaScript re-entry.
pub enum Parking {
    /// A partial operation still owns the original store. Cancelling it
    /// returns that same store, including the original memory allocation.
    Pending(Box<Packing>),
    /// A compacted page, with its original memory reservation returned.
    Complete(Box<Parked>),
    /// An executing, suspended or incompressible realm stays resident.
    Unchanged(Box<Realm>),
}

/// One transfer in flight. The live realm remains intact until completion.
pub struct Packing {
    realm: Realm,
    image: Image,
}

/// An opaque, non-cloneable image. A failed wake retains ownership so that
/// the browser can retry when another tab has released its reservation.
pub struct Parked {
    host: Host,
    input: usize,
    startup_credit: Option<u64>,
    initial_graph: bool,
    image: Image,
}

impl Realm {
    /// Begin compressing a completed, idle evaluation. Use a single page on
    /// the UI thread, or a larger allowance on a background worker.
    pub fn park(self, pages: usize) -> Parking {
        if self.suspended() || self.stopped {
            return Parking::Unchanged(Box::new(self));
        }
        let Some(charge) = self.store.data().limits.reserve_image(MAX_IMAGE) else {
            return Parking::Unchanged(Box::new(self));
        };
        let mut data = Vec::new();
        if data.try_reserve_exact(charge.reserved()).is_err() || data.capacity() > charge.reserved()
        {
            return Parking::Unchanged(Box::new(self));
        }
        let count = self.memory.data_size(&self.store) / PAGE;
        let image = Image {
            data,
            ends: Vec::with_capacity(count),
            charge,
        };
        Box::new(Packing { realm: self, image }).advance(pages)
    }

    /// Linear memory charged to this page, including growth capacity.
    pub fn reserved(&self) -> usize {
        self.store.data().limits.reserved()
    }
}

impl Packing {
    /// Recover the exact live context without replaying its input.
    pub fn cancel(self: Box<Self>) -> Box<Realm> {
        Box::new(self.realm)
    }

    /// Compact at most `pages` further 64 KiB blocks. Zero-filled stack and
    /// mailbox blocks have a one-offset representation. Each other block has
    /// an independent zlib stream and checksum.
    pub fn advance(mut self: Box<Self>, pages: usize) -> Parking {
        let memory = self.realm.memory.data(&self.realm.store);
        let first = self.image.ends.len();
        let data = &mut self.image.data;
        let mut encoder = None;
        for block in memory.chunks_exact(PAGE).skip(first).take(pages.max(1)) {
            if block.iter().any(|&byte| byte != 0) {
                let encoder = encoder.get_or_insert_with(|| {
                    CompressorOxide::new(create_comp_flags_from_zip_params(1, 15, 0))
                });
                let result = compress_to_output(encoder, block, TDEFLFlush::Finish, |out| {
                    if out.len() > data.capacity() - data.len() {
                        return false;
                    }
                    data.extend_from_slice(out);
                    true
                });
                if result != (TDEFLStatus::Done, block.len()) {
                    return Parking::Unchanged(self.cancel());
                }
                encoder.reset();
            }
            self.image.ends.push(data.len() as u32);
        }
        if self.image.ends.len() * PAGE != memory.len() {
            return Parking::Pending(self);
        }
        data.shrink_to_fit();
        self.image.charge.shrink_image(data.capacity());
        let mut host = self.realm.store.into_data();
        host.limits = Limits::new(host.limits.pool());
        Parking::Complete(Box::new(Parked {
            host,
            input: self.realm.input,
            startup_credit: self.realm.startup_credit,
            initial_graph: self.realm.initial_graph,
            image: self.image,
        }))
    }
}

impl Parked {
    /// Bytes retained in the shared 48 MiB linear-memory budget.
    pub fn reserved(&self) -> usize {
        self.image.charge.reserved()
    }

    /// Instantiate the same pinned module and copy its state without calling
    /// any page code. No C constructors, timers, scripts or I/O are run.
    pub fn restore(mut self: Box<Self>) -> Result<Realm, Box<Self>> {
        let Ok(mut live) =
            Realm::instantiate(self.host.seed, self.host.limits.pool(), Some(self.input))
        else {
            return Err(self);
        };
        let pages = live.memory.data_size(&live.store) / PAGE;
        let Some(extra) = self.image.ends.len().checked_sub(pages) else {
            return Err(self);
        };
        if extra > 0 && live.memory.grow(&mut live.store, extra as u64).is_err() {
            return Err(self);
        }
        let bytes = live.memory.data_mut(&mut live.store);
        let mut start = 0;
        for (page, &end) in bytes.chunks_exact_mut(PAGE).zip(&self.image.ends) {
            let end = end as usize;
            if start == end {
                // A newly instantiated module already contains the static
                // data segments. Zero runs must overwrite those as well.
                page.fill(0);
            } else {
                let encoded = &self.image.data[start..end];
                if decompress_slice_iter_to_slice(page, core::iter::once(encoded), true, false)
                    != Ok(PAGE)
                {
                    return Err(self);
                }
            }
            start = end;
        }
        let state = live.store.data_mut();
        core::mem::swap(&mut self.host.limits, &mut state.limits);
        *state = self.host;
        live.startup_credit = self.startup_credit;
        live.initial_graph = self.initial_graph;
        Ok(live)
    }
}
