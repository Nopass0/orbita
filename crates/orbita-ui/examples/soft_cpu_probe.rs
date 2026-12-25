//! Small reproducible CPU-raster timing probe. Run it in release mode.
//! Measures raster work only, not input latency, system FPS, or display present.
//! Pass `--parallel` to use the same two-band path as the SMP compositor.
//! Pass `--drag` to move the top pane in a stack of six overlapping windows.
use orbita_ui::gfx::{Paint, Painter, soft::{RasterScratch, SoftRenderer, parallel_damage}};
use orbita_ui::{Color, Rect};
use std::{hint::black_box, time::Instant};

const WIDTH: u32 = 1920;
const HEIGHT: u32 = 1080;
const SAMPLES: usize = 24;

fn draw(p: &mut Painter, sequence: usize, drag: bool) {
    p.begin_frame(WIDTH, HEIGHT, 1.0, Color::BLACK);
    let screen = Rect::new(0.0, 0.0, WIDTH as f32, HEIGHT as f32);
    p.begin_cached(1);
    p.rect(screen, 0.0, Paint::Solid(Color::rgb_hex(0x273955)));
    p.rect(Rect::new(200.0, 160.0, 810.0, 620.0), 18.0,
        Paint::Solid(Color::rgb_hex(0x6387ad)));
    p.end_cached();
    if drag {
        use orbita_ui::gfx::{GlassStyle, Shadow};
        let glass = GlassStyle {
            fill: Color::rgb_hex(0x1f1f1f), border: Color::hex(0xffffff22),
            highlight: Color::hex(0xffffff11), blur: 0., saturate: 1., noise: 0.05,
        };
        let shadow = Shadow::new(0., 24., 70., -14., Color::hex(0x00000073));
        for i in 0..6 {
            let dx = if i == 5 { sequence as f32 * 3.25 } else { 0. };
            let pane = Rect::new(464.0 + i as f32 * 22.0 + dx, 223.0 + i as f32 * 15.0, 720., 460.);
            p.glass(pane, 18.0, &glass, &[shadow]);
        }
    } else if sequence % 2 == 0 {
        p.backdrop(screen, 0.0, 20.0, 1.5);
        p.rect(screen, 0.0, Paint::Solid(Color::hex(0x0b0f1c99)));
        p.noise(screen, 0.0, 0.05);
    }
    p.end_frame();
}

fn main() {
    let parallel = std::env::args().any(|s| s == "--parallel");
    let drag = std::env::args().any(|s| s == "--drag");
    let mut p = Painter::new();
    let mut r = SoftRenderer::new(WIDTH, HEIGHT);
    let mut target = vec![0; WIDTH as usize * HEIGHT as usize];
    let mut first = RasterScratch::default();
    let mut second = RasterScratch::default();
    let mut paint = |p: &Painter, target: &mut [u32]| {
        let (frame, atlas) = (p.frame(), &p.fonts.atlas);
        let stride = WIDTH as usize;
        if !parallel {
            r.render(frame, atlas, target, stride);
            return;
        }
        let damage = r.prepare_frame(frame, atlas);
        let split = HEIGHT as usize / 2;
        let (upper, lower) = target.split_at_mut(split * stride);
        let mut top = || r.paint_rows(frame, atlas, &damage, 0, upper, stride, &mut first);
        let mut bottom = || r.paint_rows(frame, atlas, &damage, split, lower, stride, &mut second);
        if parallel_damage(&damage, split) {
            std::thread::scope(|scope| {
                scope.spawn(bottom);
                top();
            });
        } else {
            top();
            bottom();
        }
    };
    draw(&mut p, 1, drag);
    let before = Instant::now();
    paint(&p, &mut target);
    let cold = before.elapsed();
    let mut opening = Vec::with_capacity(SAMPLES);
    let mut closing = Vec::with_capacity(SAMPLES);
    let mut checksum = 0u64;
    for k in 0..SAMPLES * 2 {
        draw(&mut p, k, drag);
        let start = Instant::now();
        paint(&p, &mut target);
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        if k % 2 == 0 { opening.push(ms); } else { closing.push(ms); }
        checksum = checksum.wrapping_add(black_box(target[(k * 4099) % target.len()]) as u64);
    }
    let report = |name: &str, values: &mut [f64]| {
        values.sort_by(f64::total_cmp);
        println!("{name}: p50={:.3}ms p95={:.3}ms", values[values.len()/2],
            values[(values.len() * 95).div_ceil(100) - 1]);
    };
    println!("software raster {WIDTH}x{HEIGHT}, {} frames, cold {:.3}ms",
        SAMPLES * 2, cold.as_secs_f64() * 1000.0);
    if drag {
        opening.extend(closing);
        report("drag", &mut opening);
        let hash = target.iter().fold(0u64, |h, &p| (h ^ p as u64).wrapping_mul(0x0100_0000_01b3));
        println!("final frame={hash:x}");
    } else {
        report("open", &mut opening);
        report("close", &mut closing);
    }
    println!("pixel checksum={checksum:x}");
}
