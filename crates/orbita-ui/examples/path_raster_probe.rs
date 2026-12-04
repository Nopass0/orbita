//! Measures software raster time for filled and stroked vector paths.
//! Input preparation and the full image hash are outside the measured interval.
use orbita_ui::{Color, Rect, Vec2, gfx::{Paint, Painter, soft::rasterize_range}};
use std::{hint::black_box, time::Instant};

/// Constructs known filled and softened stroked polygons in 12 separate boxes.
fn paths(p: &mut Painter) {
    p.begin_frame(448, 336, 1.0, Color::BLACK);
    for i in 0..12 {
        let (x, y) = (56.0 + (i % 4) as f32 * 112.0, 56.0 + (i / 4) as f32 * 112.0);
        let points: Vec<_> = (0..28).map(|k| {
            let a = k as f32 * core::f32::consts::TAU / 28.0;
            let r = if k % 2 == 0 { 47.0 } else { 32.0 };
            Vec2::new(x + a.cos() * r, y + a.sin() * r)
        }).collect();
        let c = Color::rgba(0.22, 0.56, 0.95, 0.75 + 0.01 * i as f32);
        p.polyline(&points, i % 3 != 0, 2.0, if i % 2 == 0 { 0.0 } else { 1.25 },
            Paint::Solid(c), Rect::new(x - 48.0, y - 48.0, 96.0, 96.0));
    }
    p.end_frame();
}

/// Reports p50/p95 per software raster and an FNV checksum of every pixel.
fn main() {
    const SAMPLES: usize = 24;
    let mut p = Painter::new();
    paths(&mut p);
    let f = p.frame();
    let mut target = vec![0u32; (f.width * f.height) as usize];
    let work = |target: &mut [u32]| {
        rasterize_range(f, &p.fonts.atlas, 0, f.instances.len(), target, f.width, f.height);
        black_box(&*target);
    };
    work(&mut target);
    let mut ns = [0u128; SAMPLES];
    for duration in &mut ns {
        let start = Instant::now();
        work(&mut target);
        *duration = start.elapsed().as_nanos();
    }
    ns.sort_unstable();
    let digest = target.iter().fold(0xcbf2_9ce4_8422_2325u64,
        |h, &v| (h ^ u64::from(v)).wrapping_mul(0x100_0000_01b3));
    println!("samples={SAMPLES} p50_ns={} p95_ns={} pixels={:016x} paths={} segments={}",
        ns[SAMPLES / 2], ns[(SAMPLES * 95).div_ceil(100) - 1], digest, f.instances.len(), f.segments.len());
}
