//! Measures CPU sprite-cache misses using deterministic paths and a mock GPU.

use orbita_ui::{color::Color, geom::{Rect, Vec2}, gfx::{Paint, Painter}};
use orbita_virgl::{GpuDevice, GpuRenderer, ResourceDesc, renderer::SPRITE_ATLAS};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering},
    time::Instant,
};

struct CountingAlloc;
static CALLS: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        CALLS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: forward the global allocator contract unchanged.
        unsafe { System.alloc(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        CALLS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: forward the allocated block and requested size unchanged.
        unsafe { System.realloc(ptr, layout, size) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: this is the same allocator that created the block.
        unsafe { System.dealloc(ptr, layout) };
    }
}

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

#[derive(Default)]
struct ProbeGpu {
    next: u32,
    digest: Option<u64>,
    sprite_id: u32,
    sprite_ptr: usize,
    sprite_words: usize,
    sprite_digest: Option<u64>,
}

impl GpuDevice for ProbeGpu {
    fn create_resource(&mut self, desc: ResourceDesc) -> Result<u32, String> {
        self.next += 1;
        if desc.width == SPRITE_ATLAS && desc.height == SPRITE_ATLAS && desc.format == orbita_virgl::encoder::fmt::B8G8R8A8_UNORM {
            self.sprite_id = self.next;
        }
        Ok(self.next)
    }
    fn destroy_resource(&mut self, _: u32) -> Result<(), String> {
        Ok(())
    }
    fn attach_backing(&mut self, resource: u32, addr: u64, len: u32) -> Result<(), String> {
        if resource == self.sprite_id {
            self.sprite_ptr = addr as usize;
            self.sprite_words = len as usize / 4;
        }
        Ok(())
    }
    fn upload(
        &mut self, resource: u32, _: u32, _: u32, width: u32, height: u32, offset: u64, stride: u32,
    ) -> Result<(), String> {
        if resource == self.sprite_id
            && let Some(hash) = &mut self.sprite_digest
        {
            let (w, h, offset, stride) = (width as usize, height as usize, offset as usize / 4, stride as usize / 4);
            assert_eq!(self.sprite_words, (SPRITE_ATLAS * SPRITE_ATLAS) as usize);
            assert_ne!(self.sprite_ptr, 0);
            for y in 0..h {
                let start = offset + y * stride;
                assert!(start + w <= self.sprite_words);
                // SAFETY: synchronous callback over GpuRenderer's attached stable Vec<u32>.
                // Bounds are checked above; no retained slice and no mutation through it.
                let row = unsafe { std::slice::from_raw_parts((self.sprite_ptr as *const u32).add(start), w) };
                for &pixel in row {
                    *hash = (*hash ^ u64::from(pixel)).wrapping_mul(0x100_0000_01b3);
                }
            }
        }
        Ok(())
    }
    fn submit(&mut self, words: &[u32]) -> Result<(), String> {
        if let Some(hash) = &mut self.digest {
            for &word in words {
                *hash = (*hash ^ u64::from(word)).wrapping_mul(0x100_0000_01b3);
            }
        }
        std::hint::black_box(words);
        Ok(())
    }
    fn set_scanout(&mut self, _: u32, _: u32, _: u32) -> Result<(), String> {
        Ok(())
    }
    fn present(&mut self, _: u32, _: u32, _: u32) -> Result<(), String> {
        Ok(())
    }
    fn finish(&mut self) -> Result<(), String> {
        Ok(())
    }
}


/// Generate graphics ahead of the timed renderer, with unique colors to force misses.
fn make_frames(painter: &mut Painter, n: usize) -> Vec<orbita_ui::gfx::Frame> {
    let mut frames = Vec::with_capacity(n);
    for frame in 0..n {
        painter.begin_frame(1280, 720, 1.0, Color::rgba(0.0, 0.0, 0.0, 1.0));
        for icon in 0..24 {
            let x = 12.0 + (icon % 8) as f32 * 148.0;
            let y = 12.0 + (icon / 8) as f32 * 156.0;
            let side = [22.0, 42.0, 72.0][icon % 3];
            let path = [Vec2::new(x, y), Vec2::new(x + side, y + side * 0.2),
                        Vec2::new(x + side * 0.7, y + side), Vec2::new(x, y + side * 0.5)];
            let color = Color::rgba((frame + 1) as f32 / 512.0, (icon + 1) as f32 / 25.0, 0.43, 1.0);
            painter.polyline(&path, true, 1.0, 0.0, Paint::Solid(color), Rect::new(x, y, side, side));
        }
        frames.push(painter.end_frame().clone());
    }
    frames
}

/// Reports CPU p50/p95, allocations, baked sprites and equivalence hashes.
fn main() {
    const N: usize = 160;
    let mut painter = Painter::new();
    let frames = make_frames(&mut painter, N + 8);
    let mut gpu = ProbeGpu::default();
    let mut renderer = GpuRenderer::new(&mut gpu, 1280, 720, &painter.fonts.atlas).unwrap();
    for f in &frames[..8] {
        renderer.render(&mut gpu, f, &mut painter.fonts.atlas).unwrap();
    }
    let mut elapsed = [0u128; N];
    let mut baked = 0;
    CALLS.store(0, Ordering::Relaxed);
    for (sample, f) in elapsed.iter_mut().zip(&frames[8..]) {
        let start = Instant::now();
        renderer.render(&mut gpu, f, &mut painter.fonts.atlas).unwrap();
        *sample = start.elapsed().as_nanos();
        baked += renderer.stats.baked;
    }
    let calls = CALLS.load(Ordering::Relaxed);
    assert_eq!(baked, N * 24);
    elapsed.sort_unstable();
    let mut gpu = ProbeGpu::default();
    let mut renderer = GpuRenderer::new(&mut gpu, 1280, 720, &painter.fonts.atlas).unwrap();
    gpu.digest = Some(0xcbf2_9ce4_8422_2325);
    gpu.sprite_digest = Some(0xcbf2_9ce4_8422_2325);
    for f in &frames[..24] {
        renderer.render(&mut gpu, f, &mut painter.fonts.atlas).unwrap();
    }
    println!("frames={N} p50_ns={} p95_ns={} alloc_calls={calls} baked={baked} wire={:016x} atlas={:016x}",
        elapsed[(N - 1) / 2], elapsed[N * 95 / 100 - 1], gpu.digest.unwrap(), gpu.sprite_digest.unwrap());
}
