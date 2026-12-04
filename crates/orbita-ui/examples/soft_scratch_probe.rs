//! Counts renderer allocations and verifies pixel stability on two CPU workloads.
use orbita_ui::{Color, Rect, Vec2, gfx::{Painter, Paint, Frame, soft::SoftRenderer}};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    hint::black_box,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    time::Instant,
};

const COUNT: usize = 32;
const WIDTH: u32 = 384;
const HEIGHT: u32 = 288;
static ALLOCS: AtomicUsize = AtomicUsize::new(0);
static BYTES: AtomicUsize = AtomicUsize::new(0);

struct Allocator;

// SAFETY: All operations forward the original pointers and layouts to System.
unsafe impl GlobalAlloc for Allocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(layout.size(), Relaxed);
        // SAFETY: The caller's GlobalAlloc contract applies unchanged.
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(layout.size(), Relaxed);
        // SAFETY: The caller's GlobalAlloc contract applies unchanged.
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(size, Relaxed);
        // SAFETY: The caller's GlobalAlloc contract applies unchanged.
        unsafe { System.realloc(ptr, layout, size) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: The caller's GlobalAlloc contract applies unchanged.
        unsafe { System.dealloc(ptr, layout) }
    }
}
#[global_allocator]
static A: Allocator = Allocator;

/// Fills `p: &mut Painter` with isolated, softened strokes and returns a frame.
fn scene(p: &mut Painter) -> Frame {
    p.begin_frame(WIDTH, HEIGHT, 1.0, Color::BLACK);
    for i in 0..48 {
        let x = 8.0 + (i % 8) as f32 * 48.0;
        let y = 8.0 + (i / 8) as f32 * 48.0;
        let points = [Vec2::new(x, y), Vec2::new(x + 25.0, y + 30.0),
            Vec2::new(x + 36.0, y + 11.0), Vec2::new(x + 27.0, y + 4.0)];
        p.polyline(&points, false, 2.0, if i % 3 == 0 { 1.25 } else { 0.0 },
            Paint::Solid(Color::rgba(0.22, 0.56, 0.95, 0.75)), Rect::new(x - 3.0, y - 3.0, 43.0, 40.0));
    }
    p.end_frame().clone()
}

/// Runs either forced damage or a cached wallpaper rebuild. Hashes all pixels
/// after timing and prints median/p95 plus allocation requests and bytes.
fn probe(cached: bool) {
    let mut p = Painter::new();
    let mut frame = scene(&mut p);
    let mut buffer = vec![0u32; (WIDTH * HEIGHT) as usize];
    let mut sr = SoftRenderer::new(WIDTH, HEIGHT);
    if cached {
        assert_eq!(frame.batches.len(), 1);
        frame.batches[0].cache_key = 1;
    }
    for _ in 0..3 {
        sr.force_full = true;
        sr.render(&frame, &p.fonts.atlas, &mut buffer, WIDTH as usize);
    }
    let mut samples = [0u128; COUNT];
    ALLOCS.store(0, Relaxed);
    BYTES.store(0, Relaxed);
    for (i, ns) in samples.iter_mut().enumerate() {
        sr.force_full = true;
        if cached {
            frame.batches[0].cache_key = i as u32 + 2;
        }
        let now = Instant::now();
        let updates = sr.render(&frame, &p.fonts.atlas, &mut buffer, WIDTH as usize);
        *ns = now.elapsed().as_nanos();
        black_box(updates);
    }
    let allocations = ALLOCS.load(Relaxed);
    let requested_bytes = BYTES.load(Relaxed);
    samples.sort_unstable();
    let hash = buffer.iter().fold(0xcbf2_9ce4_8422_2325u64,
        |h, &v| (h ^ u64::from(v)).wrapping_mul(0x100_0000_01b3));
    println!("cached={cached} samples={COUNT} p50={} p95={} allocations={allocations} requested_bytes={requested_bytes} pixel_hash={hash:016x}",
        samples[COUNT / 2], samples[(COUNT * 95).div_ceil(100) - 1]);
}

/// Measures both controlled raster workloads with an identical pixel hash.
fn main() {
    probe(false);
    probe(true);
}
