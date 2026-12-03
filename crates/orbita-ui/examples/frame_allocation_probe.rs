//! Measures allocations made by the CPU rasterizer in a fixed scene.
//! It excludes frame construction; timings are not display FPS.

use orbita_ui::gfx::{Paint, Painter, soft::SoftRenderer};
use orbita_ui::{Color, Rect};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering},
    time::Instant,
};
struct Count;
static CALLS: AtomicUsize = AtomicUsize::new(0);
static BYTES: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for Count {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        CALLS.fetch_add(1, Ordering::Relaxed);
        BYTES.fetch_add(l.size(), Ordering::Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        CALLS.fetch_add(1, Ordering::Relaxed);
        BYTES.fetch_add(n, Ordering::Relaxed);
        unsafe { System.realloc(p, l, n) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
}
#[global_allocator]
static ALLOC: Count = Count;
const SIZE: usize = 512;
const REPS: usize = 300;
/// Builds 128 rectangles, moving only the first by `delta` pixels.
fn draw(p: &mut Painter, delta: f32) {
    p.begin_frame(SIZE as u32, SIZE as u32, 1.0, Color::BLACK);
    for i in 0..128u32 {
        let x = (i % 16) as f32 * 30.0;
        let y = (i / 16) as f32 * 32.0;
        p.rect(
            Rect::new(x + if i == 0 { delta } else { 0.0 }, y, 18.0, 18.0),
            0.0,
            Paint::Solid(Color::rgb_hex(0xffffff)),
        );
    }
    p.end_frame();
}
/// Runs warmed static and moving scenarios; prints counts and a pixel check.
fn main() {
    let mut p = Painter::new();
    let mut sr = SoftRenderer::new(SIZE as u32, SIZE as u32);
    let mut out = vec![0u32; SIZE * SIZE];
    for mode in ["static", "moving"] {
        let (mut total, mut bytes, mut elapsed) = (0, 0, 0);
        for i in 0..REPS + 4 {
            draw(
                &mut p,
                if mode == "moving" {
                    (i % 2) as f32
                } else {
                    0.0
                },
            );
            CALLS.store(0, Ordering::Relaxed);
            BYTES.store(0, Ordering::Relaxed);
            let start = Instant::now();
            let d = sr.render(p.frame(), &p.fonts.atlas, &mut out, SIZE);
            if i >= 4 {
                total += CALLS.load(Ordering::Relaxed);
                bytes += BYTES.load(Ordering::Relaxed);
                elapsed += start.elapsed().as_nanos();
            }
            if i >= 4 && mode == "static" {
                assert!(d.is_empty());
            }
            std::hint::black_box(&d);
        }
        println!(
            "{mode}: alloc_calls={total} bytes={bytes} mean_ns={} checksum={:016x}",
            elapsed / REPS as u128,
            out.iter()
                .fold(0xcbf2_9ce4_8422_2325u64, |h, &px| (h ^ u64::from(px))
                    .wrapping_mul(0x100_0000_01b3))
        );
    }
}
