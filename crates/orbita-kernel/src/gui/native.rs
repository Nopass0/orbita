//! Native VM Vulkan path. The vCPU publishes data, never shader programs.
//! Guest slices stay live until the synchronous port access completes.
use crate::vm;
use core::sync::atomic::{Ordering, compiler_fence};
use orbita_proto::vm::composite::*;
use orbita_virgl::renderer::compute::{Canvas, Images, SIZES, Tiles};

const _: () = assert!(SIZES[0] as usize == SCENE_BYTES && SIZES[1] as usize == IMAGE_BYTES);

pub(super) fn start(w: u32, h: u32) -> Option<Canvas> {
    if !vm::active()
        || cfg!(any(
            feature = "screenshot-preview",
            feature = "wallpaper-timing"
        ))
        || vm::input(VERSION_PORT) != VERSION
    {
        return None;
    }
    Canvas::new(w, h)
}

pub(super) fn submit(tiles: &Tiles, images: &Images<'_>) -> bool {
    let mut writes = 0;
    let mut invalid = false;
    let base = LIST as *mut u32;
    images.aligned_uploads(|target, data| {
        if data.is_empty() {
            return;
        }
        let address = data.as_ptr() as usize;
        if writes >= MAX_WRITES
            || (address | target | data.len()) & 3 != 0
            || address > u32::MAX as usize
        {
            invalid = true;
            return;
        }
        let entry = [target as u32, address as u32, data.len() as u32];
        // SAFETY: the single direct-boot vCPU owns this reserved range above
        // its stack. The limit and fixed entry size keep all writes in LIST.
        unsafe {
            base.add(HEADER + writes * ENTRY)
                .cast::<[u32; ENTRY]>()
                .write(entry);
        }
        writes += 1;
    });
    if invalid {
        return false;
    }
    let mut groups = [0; 2];
    let mut layers = 0;
    tiles.dispatches(|dims, phase| {
        if phase != u32::MAX {
            groups = dims;
            layers += 1;
        }
    });
    let [w, h, _, _, clear, _, _, tile_origin] = tiles.uniform();
    let header = Header {
        size: [w, h],
        clear,
        tile_origin,
        groups,
        update: tiles.update(),
        layers,
        address: tiles.words().as_ptr() as u32,
        bytes: core::mem::size_of_val(tiles.words()) as u32,
        writes: writes as u32,
    };
    // SAFETY: LIST begins with space for exactly HEADER words. Port I/O
    // is declared nomem, hence the compiler barriers around the doorbell.
    unsafe {
        base.cast::<[u32; HEADER]>().write(header.encode());
    }
    compiler_fence(Ordering::Release);
    vm::output(SUBMIT_PORT, VERSION);
    let accepted = vm::input(SUBMIT_PORT) == 1;
    compiler_fence(Ordering::Acquire);
    accepted
}
